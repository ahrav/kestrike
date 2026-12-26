use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::super::children::tests::{HANG, released};
use super::super::inputs::tests::{complete, read as environment};
use super::*;
use crate::paths::tests::Scratch;

fn golden() -> Workload {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/measure/workload.json");
    let bytes = fs::read(&path).expect("the golden workload reads");
    Workload::read(&bytes).expect("the golden workload is taken")
}

fn admitted_in(scratch: &Scratch, reads: Duration, last: Duration) -> Run {
    let (state, tools) = (scratch.0.join("state"), scratch.0.join("tools"));
    fs::create_dir(&state).expect("the state directory is made");
    let private = fs::Permissions::from_mode(0o700);
    fs::set_permissions(&state, private.clone()).expect("the mode is set");
    fs::write(&tools, b"\x7fELF the bytes of a tools binary").expect("the tools file is written");
    fs::set_permissions(&tools, private).expect("the mode is set");
    let read = golden();
    let job = fio::job_file(&read).expect("the golden workload gives a job file");
    let now = Instant::now();
    let admitted = Admitted {
        opened: Opened::Block { rdev: 66305 },
        kind: read.kind().to_owned(),
        workload_sha256: read.sha256().to_owned(),
        job_sha256: sha256::hex(job.as_bytes()),
        need: Need::of(&read),
        read,
        workload: Vec::new(),
        targets: None,
        expected: fio::MEASURES.to_vec(),
        image: Image::of(&tools).expect("the tools file is imaged"),
        top: scratch.0.clone(),
        state: State::admitted(&state, &|| Ok(())).expect("the state directory is admitted"),
        bounds: Bounds {
            fio: now,
            judge: now,
            close: now,
            reads: now + reads,
            last: now + last,
            end: now + last + SAID,
        },
        starts: Starts::default(),
    };
    let inputs = environment(&complete()).expect("the environment is read");
    Run {
        inputs: Arc::new(inputs),
        admitted: Arc::new(admitted),
        err: standard_error,
        synced: File::sync_all,
    }
}

fn ungiven() -> Arc<Pair> {
    Arc::new(Pair {
        samples: Err("the samples were not given".to_owned()),
        receipt: Err("the receipt was not given".to_owned()),
    })
}

fn listed(state: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(state)
        .expect("the state directory lists")
        .map(|entry| entry.expect("an entry reads").file_name())
        .map(|name| name.into_string().expect("UTF-8"))
        .collect();
    names.sort();
    names
}

static SYNCS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// `first_fails` fails the first sync of the process's one case that counts in `SYNCS` and
/// passes each later one to the kernel.
fn first_fails(held: &File) -> io::Result<()> {
    match SYNCS.fetch_add(1, std::sync::atomic::Ordering::AcqRel) {
        0 => Err(io::Error::from_raw_os_error(libc::EIO)),
        _ => held.sync_all(),
    }
}

#[test]
fn a_record_of_exit_0_withdrawn_with_no_signal_gives_way_to_the_record_of_exit_1() {
    static HEARD: std::sync::OnceLock<Diagnostics> = std::sync::OnceLock::new();
    fn heard() -> io::Result<OwnedFd> {
        HEARD.get_or_init(Diagnostics::open).writer.try_clone()
    }
    let scratch = Scratch::new("measure-raw-run-withdrawn");
    let far = Duration::from_secs(600);
    let mut run = admitted_in(&scratch, far, far);
    run.synced = first_fails;
    run.err = heard;
    let state = scratch.0.join("state");
    let exit_0 = "{\"exit\": 0}\n".to_owned();
    let code = run.recorded(exit_0, Collected::default(), ungiven(), quiet());
    assert_eq!(code, Some(1), "the run is refused");
    let failed = io::Error::from_raw_os_error(libc::EIO);
    assert_eq!(
        HEARD.get_or_init(Diagnostics::open).said(),
        format!(
            "measure-raw: {RECORD} of exit 0 is not published: {RECORD}: {failed}; the installed \
             entry is removed again\n"
        )
    );
    assert_eq!(listed(&state), [RECORD], "one record and no staging name");
    let record = fs::read_to_string(state.join(RECORD)).expect("the record reads");
    assert!(
        record.ends_with("\"measures\": 0, \"exit\": 1}\n"),
        "{record}"
    );
    assert_eq!(
        SYNCS.load(std::sync::atomic::Ordering::Acquire),
        3,
        "the sync behind the link, the withdrawal's and the one behind the second record's link"
    );
}

/// `Diagnostics` is a pipe that a case gives a run as its standard error.
struct Diagnostics {
    reader: File,
    writer: OwnedFd,
}

impl Diagnostics {
    fn open() -> Diagnostics {
        let (reader, writer) = io::pipe().expect("a pipe opens");
        let reader = File::from(OwnedFd::from(reader));
        // SAFETY: `fcntl` with `F_SETFL` takes a descriptor and a flag word by value.
        let set = unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
        assert_eq!(set, 0, "the pipe's read end takes O_NONBLOCK");
        Diagnostics {
            reader,
            writer: OwnedFd::from(writer),
        }
    }

    /// `said` takes the bytes the pipe holds: each diagnostic a run has written and waited for.
    fn said(&self) -> String {
        let (mut text, mut block) = (Vec::new(), [0_u8; 4096]);
        loop {
            match (&self.reader).read(&mut block) {
                Ok(count) => text.extend_from_slice(block.get(..count).unwrap_or_default()),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => panic!("the diagnostics do not read: {error}"),
            }
        }
        String::from_utf8(text).expect("UTF-8")
    }
}

static TAKEN: std::sync::OnceLock<Diagnostics> = std::sync::OnceLock::new();

fn taken_err() -> io::Result<OwnedFd> {
    TAKEN.get_or_init(Diagnostics::open).writer.try_clone()
}

#[test]
fn a_refused_record_of_exit_0_that_leaves_an_entry_at_its_names_gets_no_second_record() {
    let scratch = Scratch::new("measure-raw-run-taken");
    let far = Duration::from_secs(600);
    let mut run = admitted_in(&scratch, far, far);
    run.err = taken_err;
    let said = || TAKEN.get_or_init(Diagnostics::open).said();
    let state = scratch.0.join("state");
    let exit_0 = || "{\"exit\": 0}\n".to_owned();
    let exists = io::Error::from_raw_os_error(libc::EEXIST);
    for name in [RECORD, "cell-record.tmp"] {
        fs::write(state.join(name), b"another writer's\n").expect("the entry is made");
        let code = run.recorded(exit_0(), Collected::default(), ungiven(), quiet());
        assert_eq!(code, Some(1), "{name}: the run is refused");
        assert_eq!(
            said(),
            format!("measure-raw: cell-record is not published: {name}: {exists}\n"),
            "{name}: the one diagnostic of one publication, with none of a second"
        );
        assert_eq!(listed(&state), [name], "{name}: no second record is made");
        let kept = fs::read(state.join(name)).expect("the entry reads");
        assert_eq!(kept, b"another writer's\n", "{name}");
        fs::remove_file(state.join(name)).expect("the entry is removed");
    }
    let published = run.recorded(exit_0(), Collected::default(), ungiven(), quiet());
    assert_eq!(published, None, "a record that is published is no refusal");
    assert_eq!(said(), "", "a published record has no diagnostic");
    let record = fs::read(state.join(RECORD)).expect("the record reads");
    assert_eq!(record, b"{\"exit\": 0}\n");
}

fn unsynced(_: &File) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::EIO))
}

#[test]
fn a_record_of_exit_0_left_at_its_withdrawn_name_by_a_failed_unlink_gets_no_second_record() {
    static HEARD: std::sync::OnceLock<Diagnostics> = std::sync::OnceLock::new();
    fn heard() -> io::Result<OwnedFd> {
        HEARD.get_or_init(Diagnostics::open).writer.try_clone()
    }
    let scratch = Scratch::new("measure-raw-run-withdrawn-kept");
    let far = Duration::from_secs(600);
    let mut run = admitted_in(&scratch, far, far);
    run.synced = unsynced;
    run.err = heard;
    let admitted = Arc::get_mut(&mut run.admitted).expect("the case alone holds the admission");
    admitted.state.keep_the_withdrawn_record();
    let state = scratch.0.join("state");
    let exit_0 = "{\"exit\": 0}\n";
    let text = exit_0.to_owned();
    let code = run.recorded(text, Collected::default(), ungiven(), quiet());
    assert_eq!(code, Some(1), "the run is refused");
    let failed = io::Error::from_raw_os_error(libc::EIO);
    assert_eq!(
        HEARD.get_or_init(Diagnostics::open).said(),
        format!(
            "measure-raw: {RECORD} is not published: {RECORD}: {failed}; the installed entry is \
             not removed for certain: {RECORD}.withdrawn is not unlinked: {failed}; its move is \
             not synced: {failed}, so {RECORD}.withdrawn may stand, and {RECORD} where the move \
             did not reach the disk\n"
        )
    );
    let entry = |name: String| {
        let text = fs::read_to_string(state.join(&name)).expect("an entry reads");
        (name, text)
    };
    let held: Vec<(String, String)> = listed(&state).into_iter().map(entry).collect();
    assert_eq!(
        held,
        [("cell-record.withdrawn".to_owned(), exit_0.to_owned())],
        "no record of exit 1 stands beside the record of exit 0"
    );
}

static UNREAD: std::sync::OnceLock<(io::PipeReader, OwnedFd)> = std::sync::OnceLock::new();

fn unread() -> io::Result<OwnedFd> {
    UNREAD.get_or_init(full_pipe).1.try_clone()
}

#[test]
fn a_refusal_that_replaces_a_record_of_exit_0_is_published_ahead_of_its_diagnostic() {
    static STATE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    static STOOD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    fn asked() -> io::Result<OwnedFd> {
        STOOD.get_or_init(|| STATE.get().is_some_and(|state| state.join(RECORD).exists()));
        unread()
    }
    let scratch = Scratch::new("measure-raw-run-superseded");
    STATE
        .set(scratch.0.join("state"))
        .expect("the case runs once in its process");
    let (reads, last) = (Duration::from_millis(200), Duration::from_secs(5));
    let mut run = admitted_in(&scratch, reads, last);
    run.err = asked;
    let pair = Arc::new(Pair {
        samples: Err("the samples were not given".to_owned()),
        receipt: Err("the receipt was not given".to_owned()),
    });
    let begun = Instant::now();
    let code = run.superseded("signal 15 arrived", Collected::default(), pair);
    assert_eq!(code, 1);
    assert!(
        begun.elapsed() >= SAID,
        "the diagnostic took the time a standard error that takes no byte leaves it"
    );
    assert_eq!(
        STOOD.get(),
        Some(&true),
        "the record of exit 1 stands when the first diagnostic asks for standard error"
    );
    let record = fs::read_to_string(scratch.0.join("state").join(RECORD))
        .expect("the record of exit 1 is published");
    assert!(record.ends_with("\"exit\": 1}\n"), "{record}");
}

#[test]
fn a_refused_run_s_read_held_past_its_bound_leaves_the_record_its_publication() {
    static HEARD: std::sync::OnceLock<Diagnostics> = std::sync::OnceLock::new();
    fn heard() -> io::Result<OwnedFd> {
        HEARD.get_or_init(Diagnostics::open).writer.try_clone()
    }
    let scratch = Scratch::new("measure-raw-run-reads");
    let (reads, last) = (Duration::from_millis(200), Duration::from_secs(600));
    let mut run = admitted_in(&scratch, reads, last);
    run.err = heard;
    let cutoff = run.admitted.bounds.reads;
    let (release, gate) = std::sync::mpsc::channel::<()>();
    let (leaves, left) = std::sync::mpsc::channel();
    let held = move |_: &Admitted, _: &Inputs, watch: &Watch| {
        let refused = || {
            let ahead = || watch.cutoff().saturating_duration_since(Instant::now());
            Ok(watch.open().is_err().then(ahead))
        };
        let pause = Duration::from_millis(1);
        let early = crate::process::polled(HANG / 2, pause, &|| false, refused);
        let opened = released(&gate).map_err(|error| error.kind());
        let _ = leaves.send((watch.cutoff(), early.ok().flatten(), opened));
        Collected::default()
    };
    let code = run.refused_by(Left::Unread, held);
    let ahead = cutoff.saturating_duration_since(Instant::now());
    assert!(
        ahead.is_zero(),
        "the command leaves a read held at its gate at the bound of the reads: it returned \
         {ahead:?} ahead of that bound"
    );
    assert_eq!(code, 1);
    assert_eq!(
        HEARD.get_or_init(Diagnostics::open).said(),
        "measure-raw: the read of the refused run's files did not return by the bound the \
         command holds it to, and the command left the call running\n"
    );
    let record = fs::read_to_string(scratch.0.join("state").join(RECORD))
        .expect("the record of exit 1 is published");
    assert!(
        record.contains("\"samples_sha256\": null, ") && record.ends_with("\"exit\": 1}\n"),
        "{record}"
    );
    assert_eq!(
        left.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty),
        "the read stays at its gate while the published record is read"
    );
    release.send(()).expect("the read holds its gate");
    let (seen, early, opened) = left.recv_timeout(HANG).expect("the read leaves its gate");
    assert_eq!(
        opened,
        Ok(()),
        "the read leaves its gate at the case's message"
    );
    assert_eq!(
        seen, cutoff,
        "the read's watch holds the bound of the reads"
    );
    assert_eq!(
        early,
        Some(Duration::ZERO),
        "the watch of a read held at its gate first refuses at or behind the bound of the reads"
    );
}

#[test]
fn an_admission_that_does_not_return_by_its_bound_or_ahead_of_a_signal_is_refused() {
    let slow = |_: &Watch| {
        std::thread::sleep(Duration::from_secs(5));
        Ok(())
    };
    let begun = Instant::now();
    let cutoff = begun + Duration::from_millis(200);
    let late = held("the admission", cutoff, &|| false, slow).expect_err("the bound is passed");
    assert_eq!(
        late,
        "the admission did not return by the bound the command holds it to, and the command \
         left the call running"
    );
    let took = begun.elapsed();
    assert!(
        took >= Duration::from_millis(200) && took < Duration::from_secs(4),
        "{took:?}"
    );
    let far = Instant::now() + Duration::from_secs(600);
    let stopped = held("the admission", far, &|| true, slow).expect_err("a signal is recorded");
    assert_eq!(
        stopped,
        "the admission did not return ahead of a recorded signal"
    );
    let quick = held("the admission", far, &|| false, |_| Ok(7_u8));
    assert_eq!(quick, Ok(7));
    let refusing = |_: &Watch| Err::<u8, _>("the workload is refused".to_owned());
    let refused = held("the admission", far, &|| false, refusing);
    assert_eq!(refused, Err("the workload is refused".to_owned()));
}

#[test]
fn the_reserve_is_the_sum_of_its_parts_and_the_usage_text_states_it() {
    assert_eq!(OVERHEAD_S, 120);
    assert_eq!(STOP_S, 55);
    assert_eq!(RESERVE_S, 365);
    assert!(USAGE.contains("KESTRIKE_CELL_LIMIT_S of 365 or less"));
    assert!(USAGE.contains(
        "1 to 604800 and above 365 plus the prefill's seconds plus the\n                          \
         workload's timed sections"
    ));
    assert_eq!(PREFILL_GIB_PER_S, 4);
    assert!(USAGE.contains(
        "refuses a limit that is not above 365 plus the prefill's seconds, one for each\n4 GiB \
         of the span, rounded up, plus the workload's timed sections"
    ));
    assert!(USAGE.contains("the span at 4 GiB a second"));
    assert_eq!(RELEASE_S, 10);
    assert_eq!(ASKED.term.as_secs(), 2);
    assert_eq!(ASKED.kill.as_secs(), 10);
    assert_eq!(ASKED.drain.as_secs(), 2);
    assert!(USAGE.contains(
        "waits up to 10\nseconds for its exit 0, and refuses a program whose standard output is \
         anything but the one\nline fio-3.32"
    ));
    assert!(USAGE.contains(
        "sends it\nSIGTERM through a process descriptor, SIGKILL 2 seconds later to a child that \
         still runs, waits\nup to 10 seconds more and refuses the run. A process that holds its \
         standard output open 2\nseconds behind its exit refuses the run as well"
    ));
    assert_eq!(ASKED.term.as_secs() + ASKED.kill.as_secs(), 12);
    assert!(USAGE.contains(
        "waits up to 12 seconds for the thread to end it, so the command exits behind that\n\
         fio's reap or says that it may still run"
    ));
    assert!(USAGE.contains(
        "120 for each step's supervisor beside its limit (its probe, launch, stop\ngrace and \
         reap), 60 for the judge, 55 for one stop of a child by the command and 10 for the\n\
         record, the lines and the command's last diagnostic"
    ));
    assert_eq!(SETTLE.as_secs(), 10);
    assert!(USAGE.contains(
        "at the latest at the limit's last 10 seconds or 10 seconds behind the command's\nfirst \
         reading there of a recorded signal"
    ));
    assert_eq!(SAID.as_secs(), 1);
    assert!(USAGE.contains("1 second for a diagnostic"));
    assert_eq!(CLOSE_S - SAID.as_secs() - PUBLISH_S, 5);
    assert!(USAGE.contains(
        "the limit's last 5 seconds for a refused run's reads,\nwhich leaves that run's record \
         4 seconds"
    ));
    assert!(USAGE.contains("So an exit 0 means that\nno process of the run lives."));
    let order = [
        "takes an exclusive lock on it, which a second\nrun meets as a refusal ahead of the \
         device's open and of every start of fio",
        "opens the device for reading and writing",
        "with the one word --version, the null device as standard input and the state\n\
         directory it holds as the working directory",
        "requires the state directory empty once more, creates the file cell-probe there",
    ];
    let places = order.map(|words| USAGE.find(words));
    assert!(places.iter().all(Option::is_some), "{places:?}");
    assert!(places.is_sorted(), "the admission's order: {places:?}");
}

#[test]
fn a_step_is_granted_the_seconds_left_at_its_floor_and_refused_one_nanosecond_below_it() {
    let need = Need {
        prefill_s: 2,
        timed_s: 4,
    };
    let floor = Duration::from_secs(OVERHEAD_S + need.total_s());
    let fio = |left: Duration| granted("fio-run", left, u64::MAX, Some(need));
    assert_eq!(fio(floor), Ok(6), "the seconds left equal the floor");
    assert_eq!(
        fio(floor - Duration::from_nanos(1)),
        Err(
            "fio-run is not started: 5 s of the limit are left for it at its start, below the \
             2 s of the prefill and the 4 s of the workload's timed sections together"
                .to_owned()
        )
    );
    assert_eq!(fio(floor + Duration::from_secs(1)), Ok(7));
    assert_eq!(fio(Duration::MAX), Ok(u64::MAX - OVERHEAD_S));
    let none = "is not started: no second of the limit is left for it at its start";
    let second = Duration::from_secs(OVERHEAD_S + 1);
    let judge = |left: Duration| granted("the judge", left, JUDGE_S, None);
    assert_eq!(
        judge(second),
        Ok(1),
        "a step with no floor takes one second"
    );
    assert_eq!(
        judge(second - Duration::from_nanos(1)),
        Err(format!("the judge {none}"))
    );
    assert_eq!(judge(Duration::ZERO), Err(format!("the judge {none}")));
    assert_eq!(judge(Duration::MAX), Ok(JUDGE_S), "the cap holds");
    assert_eq!(
        fio(second - Duration::from_nanos(1)),
        Err(format!("fio-run {none}")),
        "no second left is named ahead of the floor"
    );
    let free = Need {
        prefill_s: 0,
        timed_s: 0,
    };
    assert_eq!(
        granted("fio-run", Duration::ZERO, u64::MAX, Some(free)),
        Err(format!("fio-run {none}")),
        "a floor of no second starts no step with no second"
    );
}

#[test]
fn a_step_gets_the_whole_seconds_left_to_its_bound_less_the_overhead_and_at_most_its_cap() {
    let seconds = Duration::from_secs;
    assert_eq!(allowed(seconds(OVERHEAD_S + 9), u64::MAX), 9);
    let nearly = Duration::from_millis((OVERHEAD_S + 9) * 1_000 + 999);
    assert_eq!(allowed(nearly, u64::MAX), 9);
    assert_eq!(allowed(seconds(OVERHEAD_S), u64::MAX), 0);
    assert_eq!(allowed(Duration::ZERO, u64::MAX), 0);
    assert_eq!(allowed(seconds(OVERHEAD_S + 600), JUDGE_S), JUDGE_S);
    assert_eq!(allowed(seconds(OVERHEAD_S + 7), JUDGE_S), 7);
    assert_eq!(allowed(Duration::MAX, u64::MAX), u64::MAX - OVERHEAD_S);
    let spent = Duration::from_millis(2_500);
    let split = budget(1_000, spent, TIMED).expect("the limit fits the run");
    assert_eq!(allowed(split.fio - spent, u64::MAX), split.fio_s);
    let later = spent + seconds(40);
    assert_eq!(allowed(split.fio - later, u64::MAX), split.fio_s - 40);
}

const TIMED: Need = Need {
    prefill_s: 0,
    timed_s: 8,
};

fn spanning(volume_gib: u64) -> Workload {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/measure/workload.json");
    let text = fs::read_to_string(&path).expect("the golden workload reads");
    assert_eq!(text.matches("\"volume_gib\": 1,").count(), 1);
    let wider = text.replacen(
        "\"volume_gib\": 1,",
        &format!("\"volume_gib\": {volume_gib},"),
        1,
    );
    Workload::read(wider.as_bytes()).expect("the workload is taken")
}

#[test]
fn the_prefill_s_seconds_are_one_for_each_four_gib_of_the_span_rounded_up() {
    for (volume_gib, seconds) in [
        (1, 1),
        (4, 1),
        (5, 2),
        (64, 16),
        (65, 17),
        (u64::MAX, u64::MAX / 4 + 1),
    ] {
        assert_eq!(prefill_s(&spanning(volume_gib)), seconds, "{volume_gib}");
    }
    let golden = golden();
    let need = Need::of(&golden);
    assert_eq!((need.prefill_s, need.timed_s, need.total_s()), (1, 8, 9));
    let widest = Need {
        prefill_s: u64::MAX,
        timed_s: 8,
    };
    assert_eq!(widest.total_s(), u64::MAX, "the sum saturates");
    let job = fio::job_file(&golden).expect("the golden workload fits");
    let prefill = job
        .split("\n\n")
        .next()
        .expect("the job file's first section");
    assert!(prefill.starts_with("[prefill]\n"), "{prefill}");
    assert!(
        prefill.ends_with("rw=write\nbs=1048576") && !prefill.contains("runtime="),
        "the prefill writes the span with no time of its own: {prefill}"
    );
}

#[test]
fn the_release_the_command_takes_is_the_one_the_judge_takes() {
    let workload = golden();
    let stating = |release: &str| format!("{{\"fio version\": {release:?}}}");
    let other = fio::judge(&workload, stating("fio-0.0").as_bytes()).expect_err("a refusal");
    assert_eq!(other, fio::Refusal::Release("fio-0.0".to_owned()));
    assert_eq!(
        other.to_string(),
        format!("output: fio version is \"fio-0.0\" where the judge takes {RELEASE:?}")
    );
    let own = fio::judge(&workload, stating(RELEASE).as_bytes()).expect_err("a refusal");
    assert_eq!(
        own,
        fio::Refusal::Shape("output.global options".to_owned()),
        "the judge reads on behind the release"
    );
    let number = RELEASE.strip_prefix("fio-").expect("the release's form");
    assert!(USAGE.contains(&format!("judge takes the output of fio {number} alone")));
    assert!(USAGE.contains(&format!("anything but the one\nline {RELEASE},")));
}

#[test]
fn a_shut_asking_admits_no_start_of_fio_and_a_live_one_is_not_shut() {
    let asking = Arc::new(Asking::default());
    assert!(asking.begun());
    assert!(!asking.shut_unless_live(), "a live start holds the command");
    asking.ended(None);
    assert!(asking.shut_unless_live(), "an idle asking is shut");
    assert!(!asking.begun(), "a shut asking admits no start");
    let scratch = Scratch::new("measure-raw-run-shut");
    let (program, mark) = (scratch.0.join("fio"), scratch.0.join("started"));
    let home = scratch.0.join("home");
    fs::create_dir(&home).expect("the working directory is made");
    let body = format!(
        "#!/bin/sh\nreadlink /proc/self/cwd > {:?}\necho fio-3.32\n",
        mark
    );
    crate::stand_in::executable(&program, &body);
    let fio = program.to_str().expect("UTF-8").to_owned();
    let far = Instant::now() + Duration::from_secs(600);
    let ask = |asking: Arc<Asking>| {
        let (fio, home) = (fio.clone(), home.to_str().expect("UTF-8").to_owned());
        within(far, &|| false, None, move |watch| {
            super::released(&fio, &home, watch, &asking)
        })
        .expect("the call returns")
    };
    assert_eq!(
        ask(Arc::clone(&asking)),
        Err(format!(
            "KESTRIKE_CELL_FIO {fio:?}: the fio that states its release is not started: the \
             command left the admission"
        ))
    );
    assert!(!mark.exists(), "a shut asking started the program");
    let open = Arc::new(Asking::default());
    assert_eq!(ask(Arc::clone(&open)), Ok(()));
    let ran = fs::read_to_string(&mark).expect("the program ran for an open asking");
    assert_eq!(
        Path::new(ran.trim_end()),
        fs::canonicalize(&home).expect("the working directory resolves"),
        "the fio that states its release runs in the directory it is given"
    );
    assert!(
        open.shut_unless_live(),
        "the start is ended behind its answer"
    );
}

#[test]
fn a_command_that_left_the_admission_says_how_the_fio_that_states_its_release_ended() {
    let scratch = Scratch::new("measure-raw-run-left");
    let program = scratch.0.join("fio");
    crate::stand_in::executable(&program, "#!/bin/sh\nexit 3\n");
    let fio = program.to_str().expect("UTF-8").to_owned();
    let home = scratch.0.to_str().expect("UTF-8").to_owned();
    let asking = Arc::new(Asking::default());
    let far = Instant::now() + Duration::from_secs(600);
    let (asked, probe) = (fio.clone(), Arc::clone(&asking));
    let refused = within(far, &|| false, None, move |watch| {
        super::released(&asked, &home, watch, &probe)
    })
    .expect("the call returns");
    let ended = "the fio that states its release ended with exit status: 3";
    assert_eq!(refused, Err(format!("KESTRIKE_CELL_FIO {fio:?}: {ended}")));
    assert_eq!(
        settled(&asking, "the command left the admission".to_owned()),
        format!("the command left the admission; {ended}"),
        "the command that left the admission's thread names the end of that thread's fio"
    );
    let idle = Asking::default();
    assert_eq!(settled(&idle, "a refusal".to_owned()), "a refusal");
}

#[test]
fn an_answer_to_version_other_than_the_release_s_one_line_is_refused_with_both() {
    assert_eq!(taken("/opt/fio", b"fio-3.32\n"), Ok(()));
    let long = [b'x'; 70];
    let rows: [(&[u8], &str); 8] = [
        (b"fio-3.36\n", "\"fio-3.36\\n\""),
        (b"fio-3.32", "\"fio-3.32\""),
        (b"fio-3.32\n\n", "\"fio-3.32\\n\\n\""),
        (b"fio-3.32\r\n", "\"fio-3.32\\r\\n\""),
        (b" fio-3.32\n", "\" fio-3.32\\n\""),
        (b"fio-3.32-dirty\n", "\"fio-3.32-dirty\\n\""),
        (b"", "\"\""),
        (b"\xff\n", "\"\u{fffd}\\n\""),
    ];
    for (output, shown) in rows {
        assert_eq!(
            taken("/opt/fio", output),
            Err(format!(
                "KESTRIKE_CELL_FIO \"/opt/fio\" answers --version with {shown}, and the judge \
                 takes the fio that answers with the one line \"fio-3.32\""
            )),
            "{output:?}"
        );
    }
    let reason = taken("/opt/fio", &long).expect_err("a long answer");
    let head = "x".repeat(SHOWN_MAX_BYTES);
    assert!(
        reason.contains(&format!("with \"{head}\" and 6 bytes more, and the judge")),
        "{reason}"
    );
}

#[test]
fn the_timed_seconds_are_the_runtimes_of_the_job_file() {
    let workload = golden();
    let job = fio::job_file(&workload).expect("the golden workload fits");
    let runtimes: Vec<u64> = job
        .lines()
        .filter_map(|line| line.strip_prefix("runtime="))
        .map(|seconds| seconds.parse().expect("a runtime is a whole number"))
        .collect();
    assert_eq!(runtimes.len(), 5);
    assert_eq!(timed_s(&workload), runtimes.iter().sum::<u64>());
    assert_eq!(job.matches("stonewall=1\n").count(), 6);
}

#[test]
fn a_budget_gives_fio_the_seconds_left_less_the_reserve_and_orders_its_bounds() {
    let seconds = Duration::from_secs;
    let spent = Duration::from_millis(2_500);
    let split = budget(1_000, spent, TIMED).expect("the limit fits the run");
    assert_eq!(split.fio_s, 1_000 - 3 - RESERVE_S);
    assert_eq!(split.end, seconds(1_000));
    assert_eq!(split.close + seconds(CLOSE_S), split.end);
    assert_eq!(split.last + SAID, split.end);
    assert_eq!(split.reads + seconds(PUBLISH_S), split.last);
    assert!(split.close < split.reads, "{split:?}");
    assert_eq!(split.judge + seconds(STOP_S), split.close);
    assert_eq!(split.fio + seconds(JUDGE_S + OVERHEAD_S), split.judge);
    assert!(spent + seconds(split.fio_s + OVERHEAD_S) <= split.fio);
}

#[test]
fn a_limit_at_the_bound_s_least_value_is_admitted_and_one_below_it_is_refused_with_both_figures() {
    let need = Need::of(&golden());
    let least = RESERVE_S + need.prefill_s + need.timed_s + 1;
    assert_eq!(least, 375);
    assert_eq!(admissible(least, need), Ok(()));
    assert_eq!(admissible(super::super::inputs::LIMIT_MAX_S, need), Ok(()));
    assert_eq!(
        admissible(least - 1, need),
        Err(
            "KESTRIKE_CELL_LIMIT_S of 374 is not above 374, the sum of 365, the 1 s of the \
             prefill and the 8 s of the workload's timed sections: fio-run gets the seconds \
             left of the limit less 365"
                .to_owned()
        )
    );
    for limit_s in [0, 1, RESERVE_S, RESERVE_S + need.timed_s + 1] {
        let reason = admissible(limit_s, need).expect_err("the limit is refused");
        let stated = format!("KESTRIKE_CELL_LIMIT_S of {limit_s} is not above 374, the sum");
        assert!(reason.starts_with(&stated), "{reason}");
    }
    let sealed = Need::of(&spanning(64));
    assert_eq!(sealed.prefill_s, 16);
    let floor = RESERVE_S + 16 + sealed.timed_s;
    assert!(admissible(floor, sealed).is_err() && admissible(floor + 1, sealed).is_ok());
    let widest = Need {
        prefill_s: u64::MAX,
        timed_s: u64::MAX,
    };
    let reason = admissible(u64::MAX, widest).expect_err("no limit is above the widest need");
    assert!(
        reason.contains(&format!("is not above {}, the sum", u64::MAX)),
        "{reason}"
    );
}

#[test]
fn a_budget_refuses_the_seconds_left_that_are_below_the_prefill_and_the_timed_sections() {
    let need = Need::of(&golden());
    let least = RESERVE_S + need.total_s() + 1;
    let second = Duration::from_secs(1);
    for spent in [Duration::ZERO, Duration::from_millis(1), second] {
        let fits = budget(least, spent, need).expect("the admission's second is left");
        assert!(fits.fio_s >= need.total_s(), "{spent:?}: {fits:?}");
    }
    assert_eq!(budget(least, second, need).map(|fits| fits.fio_s), Ok(9));
    for (limit_s, spent, left) in [
        (least, second + Duration::from_millis(1), 8),
        (least + 2, Duration::from_millis(5_001), 6),
        (least, Duration::from_secs(u64::MAX), 0),
        (RESERVE_S, Duration::ZERO, 0),
        (1, Duration::ZERO, 0),
    ] {
        let reason = budget(limit_s, spent, need).expect_err("the seconds left are refused");
        assert_eq!(
            reason,
            format!(
                "KESTRIKE_CELL_LIMIT_S of {limit_s} leaves fio-run {left} s at the admission's \
                 end, below the 1 s of the prefill and the 8 s of the workload's timed sections \
                 together: fio-run gets the seconds left of the limit less 365"
            )
        );
    }
    let widest = Need {
        prefill_s: u64::MAX,
        timed_s: 1,
    };
    let reason = budget(u64::MAX, Duration::ZERO, widest).expect_err("no second is left");
    assert!(reason.contains("below the 18446744073709551615 s of the prefill"));
}

/// `full_pipe` returns a pipe whose write end takes no further byte while the read end stays
/// unread, with the write end blocking again.
fn full_pipe() -> (io::PipeReader, OwnedFd) {
    let (reader, writer) = io::pipe().expect("a pipe opens");
    let mut writer = File::from(OwnedFd::from(writer));
    let flags = |file: &File, flags: libc::c_int| {
        // SAFETY: `fcntl` with `F_SETFL` takes a descriptor and a flag word by value.
        assert_eq!(
            unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFL, flags) },
            0
        );
    };
    flags(&writer, libc::O_WRONLY | libc::O_NONBLOCK);
    loop {
        match writer.write(&[b'x'; 4096]) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) => panic!("the pipe is not filled: {error}"),
        }
    }
    flags(&writer, libc::O_WRONLY);
    (reader, OwnedFd::from(writer))
}

fn quiet() -> &'static Interrupt {
    Box::leak(Box::new(Interrupt::new()))
}

#[test]
fn the_lines_to_a_standard_output_that_takes_no_byte_end_at_their_bound_and_at_a_signal() {
    let lines = b"MEASURE {\"target\": \"made.raw-read-p50\"}\n".to_vec();
    let (reader, writer) = full_pipe();
    let begun = Instant::now();
    let last = begun + Duration::from_millis(300);
    let reason = printed(Ok(writer), lines.clone(), last, quiet());
    assert_eq!(
        reason,
        Err(
            "standard output takes no byte ahead of the last 1 s of KESTRIKE_CELL_LIMIT_S"
                .to_owned()
        )
    );
    let took = begun.elapsed();
    assert!(
        took >= Duration::from_millis(300) && took < Duration::from_secs(30),
        "{took:?}"
    );
    drop(reader);

    let (reader, writer) = full_pipe();
    let interrupt = quiet();
    let begun = Instant::now();
    let far = begun + Duration::from_secs(600);
    let pause = Duration::from_millis(200);
    let reason = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(pause);
            interrupt.record(libc::SIGTERM);
        });
        printed(Ok(writer), lines.clone(), far, interrupt)
    });
    assert_eq!(reason, Err("signal 15 arrived".to_owned()));
    let took = begun.elapsed();
    assert!(took >= pause && took < Duration::from_secs(30), "{took:?}");
    drop(reader);

    let (mut reader, writer) = io::pipe().expect("a pipe opens");
    let far = Instant::now() + Duration::from_secs(600);
    let written = printed(Ok(OwnedFd::from(writer)), lines.clone(), far, quiet());
    assert_eq!(written, Ok(()));
    let mut read = Vec::new();
    reader.read_to_end(&mut read).expect("the pipe reads");
    assert_eq!(read, lines);

    let (mut reader, writer) = io::pipe().expect("a pipe opens");
    let past = Instant::now();
    std::thread::sleep(Duration::from_millis(20));
    let late = printed(Ok(OwnedFd::from(writer)), lines.clone(), past, quiet());
    assert_eq!(
        late,
        Err(
            "the write of the lines did not start ahead of the last 1 s of \
             KESTRIKE_CELL_LIMIT_S"
                .to_owned()
        )
    );
    let mut read = Vec::new();
    reader.read_to_end(&mut read).expect("the pipe reads");
    assert_eq!(
        read, b"",
        "a write behind its bound puts a byte into the pipe"
    );

    let closed = printed(
        Err(io::Error::from_raw_os_error(libc::EBADF)),
        lines,
        far,
        quiet(),
    );
    assert!(closed.is_err());
}

#[test]
fn a_step_with_no_second_or_too_few_left_at_its_start_is_refused_with_no_start() {
    let scratch = Scratch::new("measure-raw-run-stepped");
    let far = Duration::from_secs(600);
    let run = admitted_in(&scratch, far, far);
    let words = [OsStr::new("fio-run")];
    let step = |bound: Instant, need: Option<Need>| {
        let range = (u64::MAX, need);
        run.admitted
            .stepped("fio-run", range, bound, &words, Output::Passed)
    };
    assert_eq!(
        step(Instant::now(), None),
        Err(
            "fio-run is not started: no second of the limit is left for it at its start".to_owned()
        )
    );
    let at_overhead = Instant::now() + Duration::from_secs(OVERHEAD_S);
    assert!(
        step(at_overhead, None).is_err(),
        "the overhead alone is left"
    );
    let ahead = Instant::now() + Duration::from_secs(OVERHEAD_S + 6);
    let need = Need {
        prefill_s: 2,
        timed_s: 600,
    };
    let reason = step(ahead, Some(need)).expect_err("a bound below the step's floor");
    assert!(
        reason.starts_with("fio-run is not started: ")
            && reason.ends_with(
                " s of the limit are left for it at its start, below the 2 s of the prefill \
                 and the 600 s of the workload's timed sections together"
            ),
        "{reason}"
    );
    let names = fs::read_dir(scratch.0.join("state")).expect("the state directory lists");
    assert_eq!(names.count(), 0, "a refused step leaves no file");
}

#[test]
fn a_write_whose_watch_refuses_between_two_writes_leaves_the_rest_unwritten() {
    let (mut reader, writer) = io::pipe().expect("a pipe opens");
    let mut out = File::from(OwnedFd::from(writer));
    // The stop holds once the first write has returned, and the worker starts its second write
    // once the case has sent its word, behind the return of `within`.
    use std::sync::atomic::{AtomicBool, Ordering};
    let (told, heard) = std::sync::mpsc::channel();
    let (word, returned) = std::sync::mpsc::channel::<()>();
    let wrote = Arc::new(AtomicBool::new(false));
    let first_returned = Arc::clone(&wrote);
    let (far, patient) = (
        Instant::now() + Duration::from_secs(600),
        Duration::from_secs(30),
    );
    let stop = || wrote.load(Ordering::Acquire);
    let written = within(far, &stop, None, move |watch| {
        let text = |answer: io::Result<()>| answer.map_err(|error| error.to_string());
        let first = text(written(&mut out, b"first\n", watch));
        first_returned.store(true, Ordering::Release);
        let second = returned
            .recv_timeout(patient)
            .map(|()| text(written(&mut out, b"second\n", watch)));
        let _ = told.send((first, second));
    });
    assert!(matches!(written, Err(Unfinished::Stopped)), "{written:?}");
    word.send(()).expect("the worker waits for the word");
    let (first, second) = heard.recv_timeout(patient).expect("the worker answers");
    assert_eq!(first, Ok(()));
    assert_eq!(
        second,
        Ok(Err(
            "the command left the call at its bound, ahead of the call's next step".to_owned()
        ))
    );
    let mut read = Vec::new();
    reader.read_to_end(&mut read).expect("the pipe reads");
    assert_eq!(read, b"first\n");
}

/// The command leaves the read once the read has made its seventh reading, the one ahead of
/// its sync, and the read goes on once the case has sent its word, behind the return of
/// `within`. So the sync returns behind the command's leaving, whenever the read's thread
/// starts, and the watch then refuses as it does behind the judge's bound.
#[test]
fn a_read_for_the_judge_that_returns_behind_its_bound_makes_no_memory_file() {
    let scratch = Scratch::new("measure-raw-run-sealed");
    let far = Duration::from_secs(600);
    let run = admitted_in(&scratch, far, far);
    let samples = scratch.0.join("state").join(SAMPLES);
    fs::write(&samples, b"{\"jobs\": []}\n").expect("the samples are written");
    let admitted = Arc::clone(&run.admitted);
    use std::sync::atomic::{AtomicBool, Ordering};
    let (told, heard) = std::sync::mpsc::channel();
    let (word, returned) = std::sync::mpsc::channel::<()>();
    let seventh = Arc::new(AtomicBool::new(false));
    let made_seventh = Arc::clone(&seventh);
    let (judge, patient) = (Instant::now() + far, Duration::from_secs(30));
    let stop = || seventh.load(Ordering::Acquire);
    let read = within(judge, &stop, None, move |watch| {
        let (readings, made) = (std::cell::Cell::new(0_u32), std::cell::Cell::new(0_u32));
        let go = || {
            readings.set(readings.get() + 1);
            let open = watch.open();
            if readings.get() == 7 {
                made_seventh.store(true, Ordering::Release);
                let _ = returned.recv_timeout(patient);
            }
            open
        };
        let counted = |bytes: Vec<u8>| {
            made.set(made.get() + 1);
            Taken::of(bytes)
        };
        let sealed = admitted.sealed(SAMPLES, OUTPUT_MAX_BYTES, &go, &counted);
        let sealed = sealed.map(|taken| taken.bytes().len());
        let _ = told.send((sealed, readings.get(), made.get()));
    });
    assert!(matches!(read, Err(Unfinished::Stopped)), "{read:?}");
    word.send(()).expect("the read waits for the word");
    let (sealed, readings, made) = heard.recv_timeout(patient).expect("the worker answers");
    assert_eq!(made, 0, "a memory file was made behind the judge's bound");
    assert_eq!(
        sealed,
        Err(
            "cell-samples: its sealed copy is not made: the command left the call at its \
             bound, ahead of the call's next step"
                .to_owned()
        )
    );
    assert_eq!(
        readings, 8,
        "the read takes seven readings and the memory file one"
    );
}

#[test]
fn a_record_s_text_that_forms_past_the_publication_s_bound_leaves_the_command_at_that_bound() {
    let scratch = Scratch::new("measure-raw-run-formed");
    let (reads, last) = (Duration::from_millis(100), Duration::from_millis(400));
    let run = admitted_in(&scratch, reads, last);
    let formation = Duration::from_millis(1_500);
    let slow = move |_: &Admitted, _: &Inputs| {
        std::thread::sleep(formation);
        Ok("{\"exit\": 1}\n".to_owned())
    };
    let begun = Instant::now();
    let published = run.published(slow, None);
    let (took, returned) = (begun.elapsed(), Instant::now());
    assert!(
        returned >= run.admitted.bounds.last,
        "the command left the publication ahead of its bound"
    );
    assert!(
        took < formation,
        "the text's formation held the command for {took:?}"
    );
    let reason = match published {
        Err(Unpublished::Unsure(reason)) => reason,
        Err(Unpublished::Refused(reason) | Unpublished::Vacant(reason)) => {
            panic!("the publication is refused: {reason}")
        }
        Ok(()) => panic!("the record is published behind its bound"),
    };
    assert_eq!(
        reason,
        "its publication did not return by the bound the command holds it to, and the command \
         left the call running, so cell-record may stand"
    );
    std::thread::sleep(formation);
    let names = fs::read_dir(scratch.0.join("state")).expect("the state directory lists");
    assert_eq!(
        names.count(),
        0,
        "the left thread wrote a file behind the publication's bound"
    );

    let far = Duration::from_secs(600);
    let run = admitted_in(&Scratch::new("measure-raw-run-formed-refused"), far, far);
    let refused = |_: &Admitted, _: &Inputs| Err("the record holds too many bytes".to_owned());
    let reason = match run.published(refused, None) {
        Err(Unpublished::Refused(reason)) => reason,
        _ => panic!("a text that does not form is a refusal"),
    };
    assert_eq!(reason, "the record holds too many bytes");
}

#[test]
fn a_signal_recorded_ahead_of_the_lines_or_by_their_write_s_return_refuses_them() {
    let lines = b"MEASURE {\"target\": \"made.raw-read-p50\"}\n".to_vec();
    let far = Instant::now() + Duration::from_secs(600);
    let refused: Result<(), String> = Err("signal 15 arrived".to_owned());

    let (mut reader, writer) = io::pipe().expect("a pipe opens");
    let ahead = quiet();
    ahead.record(libc::SIGTERM);
    let writer = Ok(OwnedFd::from(writer));
    assert_eq!(printed(writer, lines, far, ahead), refused);
    let mut read = Vec::new();
    reader.read_to_end(&mut read).expect("the pipe reads");
    assert_eq!(read, b"", "the pipe holds a byte of a line");

    static DURING: Interrupt = Interrupt::new();
    let during = unsignalled(far, &DURING, |_| {
        DURING.record(libc::SIGTERM);
        Ok(())
    });
    assert_eq!(during, refused);
    assert_eq!(unsignalled(far, quiet(), |_| Ok(())), Ok(()));
}

/// Each call writes on a thread of its own. The first call waits to [`SAID`] and the second to the
/// earlier end the case gives it, 200 ms behind its start; a write that still blocks there stays
/// on its thread. The case checks how long those two calls take and the bytes of the third.
#[test]
fn a_diagnostic_to_a_standard_error_that_takes_no_byte_is_left_behind_at_its_bound() {
    let (reader, writer) = full_pipe();
    let begun = Instant::now();
    said_to(Ok(writer), "a line\n".to_owned(), None);
    let took = begun.elapsed();
    assert!(took >= SAID && took < Duration::from_secs(30), "{took:?}");
    drop(reader);

    let (reader, writer) = full_pipe();
    let begun = Instant::now();
    let end = begun + Duration::from_millis(200);
    said_to(Ok(writer), "a line\n".to_owned(), Some(end));
    let took = begun.elapsed();
    assert!(
        took >= Duration::from_millis(200) && took < SAID,
        "{took:?}"
    );
    drop(reader);

    let (mut reader, writer) = io::pipe().expect("a pipe opens");
    said_to(Ok(OwnedFd::from(writer)), "a line\n".to_owned(), None);
    let mut read = Vec::new();
    reader.read_to_end(&mut read).expect("the pipe reads");
    assert_eq!(read, b"a line\n");
}

fn reported(report: Option<&str>) -> Scratch {
    let scratch = Scratch::new("measure-raw-write-cache");
    let (disk, nodes) = (scratch.0.join("disk"), scratch.0.join("dev/block"));
    fs::create_dir_all(disk.join("queue")).expect("the disk's queue is made");
    fs::create_dir_all(disk.join("part")).expect("the partition is made");
    fs::write(disk.join("part/partition"), "1\n").expect("the partition's number is written");
    fs::create_dir_all(&nodes).expect("the device numbers are made");
    std::os::unix::fs::symlink("../../disk", nodes.join("259:7")).expect("the disk is linked");
    std::os::unix::fs::symlink("../../disk/part", nodes.join("259:8"))
        .expect("the partition is linked");
    if let Some(report) = report {
        fs::write(disk.join("queue/write_cache"), report).expect("the report is written");
    }
    scratch
}

#[test]
fn an_unflushed_run_is_admitted_to_a_block_device_whose_report_reads_write_through_alone() {
    let (disk, part) = (libc::makedev(259, 7), libc::makedev(259, 8));
    let through = reported(Some("write through\n"));
    for rdev in [disk, part] {
        assert_eq!(unflushed(&through.0, "/dev/cell", rdev), Ok(()), "{rdev}");
    }
    let needs = "rates.raw_flush of the workload is false, and a run that flushes no write \
                 times durable writes only where that report, the kernel's reading of the cache \
                 as the device's driver set it, reads \"write through\"";
    for held in [
        "write back\n",
        "write through",
        "write through\n\n",
        " write through\n",
        "",
    ] {
        let sys = reported(Some(held));
        for (rdev, node) in [(disk, "259:7"), (part, "259:8/..")] {
            let report = sys.0.join("dev/block").join(node).join("queue/write_cache");
            assert_eq!(
                unflushed(&sys.0, "/dev/cell", rdev),
                Err(format!(
                    "KESTRIKE_CELL_DEVICE \"/dev/cell\": its write-cache report {report:?} holds \
                     {held:?}; {needs}"
                )),
                "{held:?} under {node}"
            );
        }
    }
    let absent = reported(None);
    let gone = io::Error::from_raw_os_error(libc::ENOENT);
    for (rdev, node) in [
        (disk, "259:7"),
        (part, "259:8/.."),
        (libc::makedev(8, 0), "8:0"),
    ] {
        let report = absent
            .0
            .join("dev/block")
            .join(node)
            .join("queue/write_cache");
        assert_eq!(
            unflushed(&absent.0, "/dev/cell", rdev),
            Err(format!(
                "KESTRIKE_CELL_DEVICE \"/dev/cell\": its write-cache report {report:?} does not \
                 read: {gone}; {needs}"
            )),
            "{node}"
        );
    }
    let long = reported(Some(&format!("write through\n{}", "x".repeat(4096))));
    let refused = unflushed(&long.0, "/dev/cell", disk).expect_err("a longer report");
    assert!(
        refused.len() < 512,
        "the refusal holds the report's first bytes: {refused}"
    );
}

#[test]
fn a_regular_file_and_a_flushed_run_are_asked_for_no_write_cache_report() {
    let scratch = Scratch::new("measure-raw-writable");
    let device = scratch.0.join("device.img");
    fs::write(&device, b"").expect("the device file is written");
    let device = device.to_str().expect("the path is UTF-8");
    let empty = scratch.0.join("sys");
    for flushed in [false, true] {
        let status = fs::metadata(device).expect("the device file is read");
        let opened = Opened::Regular {
            dev: status.dev(),
            ino: status.ino(),
        };
        assert_eq!(writable(device, flushed, &empty), Ok(opened), "{flushed}");
    }
    assert!(USAGE.contains(
        "where the workload's rates.raw_flush is\nfalse and the opened file is a block device, \
         reads the device's write-cache report,\nqueue/write_cache below \
         /sys/dev/block/<major>:<minor>, the whole disk's for a partition, and\nrefuses a \
         report that is anything but the one line write through"
    ));
    assert!(USAGE.contains(
        "The report is the kernel's reading of\nthe queue: a write to that file changes the \
         reading and leaves the device's cache as it is,\nso the caller leaves the report as the \
         driver set it, and a report that reads write through\nis a condition of durable writes \
         that this command checks and no proof of them."
    ));
    assert_eq!((SYS, THROUGH), ("/sys", "write through"));
    let order = [
        "opens the device for reading and writing",
        "reads the device's write-cache report",
        "with the one word --version",
    ];
    let places = order.map(|words| USAGE.find(words));
    assert!(places.iter().all(Option::is_some), "{places:?}");
    assert!(places.is_sorted(), "the admission's order: {places:?}");
}

/// The cases of `measure-raw` run in a child of the test executable, and the child's standard
/// error stays empty.
#[test]
fn the_cases_of_measure_raw_leave_the_standard_error_of_their_process_empty() {
    use crate::restart::case_id;
    const NAME: &str = "the_cases_of_measure_raw_leave_the_standard_error_of_their_process_empty";
    let refusals = [
        "a_record_of_exit_0_withdrawn_with_no_signal_gives_way_to_the_record_of_exit_1",
        "a_record_of_exit_0_left_at_its_withdrawn_name_by_a_failed_unlink_gets_no_second_record",
        "a_refused_run_s_read_held_past_its_bound_leaves_the_record_its_publication",
    ]
    .map(|name| case_id(module_path!(), name));
    let cases: Vec<&str> = refusals.iter().map(String::as_str).collect();
    crate::restart::quiet(
        "tools::measure_raw::",
        &case_id(module_path!(), NAME),
        &cases,
    );
}

#[test]
fn the_admission_asks_the_report_of_an_unflushed_block_device_alone() {
    let (disk, file) = (libc::makedev(259, 7), Opened::Regular { dev: 5, ino: 77 });
    let device = Opened::Block { rdev: disk };
    let block = Ok(device);
    let back = reported(Some("write back\n"));
    let through = reported(Some("write through\n"));
    let at = |sys: &Scratch, opened, flushed| identified(opened, flushed, &sys.0, "/dev/cell");
    assert_eq!(at(&through, Some(device), false), block);
    assert_eq!(at(&back, Some(device), true), block);
    let refused = at(&back, Some(device), false).expect_err("a volatile write cache");
    assert!(refused.contains("holds \"write back\\n\""), "{refused}");
    for flushed in [false, true] {
        assert_eq!(at(&back, Some(file), flushed), Ok(file), "{flushed}");
        let neither = at(&through, None, flushed).expect_err("another kind of file");
        assert!(
            neither.contains("names neither a block device"),
            "{neither}"
        );
    }
}
