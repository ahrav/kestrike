//! The flush behind a run's last line, and the wait behind that flush. A run reaches its final
//! flush where no write of a line of its samples file failed and the file's writer refused no
//! line. The driver hands the samples file its lines by that flush: behind the closing line of
//! a run that closed, behind the failed line of a run that stopped at one, and, in a file with
//! neither of those lines, behind the last line of a run that stopped on its client's
//! interface, at the saturation's budget or at its client's word of a stop. A writer that keeps
//! every byte until its flush holds the whole file behind each of those runs. A flush that
//! fails ends the run with the flush's error, in the place of the end it stood behind. A run
//! that reaches that flush with a writer of the load's progress makes its one wait for that
//! writer behind the flush and ahead of its return, whichever of the two ends it returns. The
//! wait is for the end of the writer's loop of writes: it ends where that loop has ended, and
//! at its timeout where the loop has not.
//!
//! Two cases hold the wait, each in a child whose load stops at its client's word behind the
//! hand-over of its one line of progress. Over a standard error that holds the writer inside
//! that line's write, the first rejects a driver that makes no wait, one that waits ahead of
//! the flush, one that returns the flush's error ahead of the wait, one that leaves the flush
//! out, one that returns the asked stop in the place of the refused flush's error, and one
//! that waits twice. Over a standard error with room for the line, the second rejects a driver
//! that sleeps for the wait's timeout in the place of its wait, and one that waits for
//! something other than the end of the writer's loop of writes, which never comes.

use std::io::{self, Write};

use super::support_tests::{Case, Change, ORIGIN_US, Rig};
use super::{Stop, driver};

/// A samples writer that keeps the bytes it takes and hands them to its file at a flush alone.
#[derive(Default)]
struct Kept {
    taken: Vec<u8>,
    file: Vec<u8>,
}

impl Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.taken.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.append(&mut self.taken);
        Ok(())
    }
}

/// A samples writer that takes every byte and whose flush fails.
#[derive(Default)]
struct Unflushed(Vec<u8>);

impl Write for Unflushed {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let kind = io::ErrorKind::StorageFull;
        Err(io::Error::new(kind, "the file takes no flush"))
    }
}

/// How a run ended, as one word: closed, or the variant of its stop.
fn end(ended: &Result<(), Stop>) -> &'static str {
    match ended {
        Ok(()) => "closed",
        Err(Stop::Failed { .. }) => "failed",
        Err(Stop::Client(_)) => "client",
        Err(Stop::Budget(_)) => "budget",
        Err(Stop::Asked(_)) => "asked",
        Err(Stop::Write(_)) => "write",
    }
}

/// The five ends the driver flushes behind, each as the rig that brings it about and the
/// saturation's row budget of its run: a run that closes; one that stops at a steady hit whose
/// last byte differs, with the failed line; one whose client reports an engine's admission
/// ahead of the run's start, which stops it on the client's interface with neither last line;
/// one whose saturation spends a budget of 256 requests, fewer than it would admit; and one
/// whose client names what asks the run to stop, from its third turn on.
fn ends(case: &Case) -> [(&'static str, Rig, u64); 5] {
    let hit = &case.steady[0];
    let differs = Rig::get(hit.key, 0, Change::Flip(hit.metadata + hit.body - 1));
    let early = Rig::put(case.load[0].key, 0, Change::Engine(ORIGIN_US - 1));
    let mut asking = Rig::default();
    asking.asks = Some(3);
    [
        ("closed", Rig::default(), u64::MAX),
        ("failed", differs, u64::MAX),
        ("client", early, u64::MAX),
        ("budget", Rig::default(), 256),
        ("asked", asking, u64::MAX),
    ]
}

/// The driver on `rig` with `budget` as its saturation's row budget, writing to `out`.
fn drive(case: &Case, rig: &mut Rig, budget: u64, out: impl Write) -> Result<(), Stop> {
    driver::drive_within(rig, &case.tape, false, None, out, budget)
}

/// A writer that hands its bytes on at a flush alone holds, behind each end of a run, the file
/// that a writer which keeps nothing back holds, and no byte it has not handed on. A driver
/// that left the flush out behind one of the five ends leaves that run's file short of its last
/// lines. The closing line and the failed line stand last in their files, and the three other
/// stops leave neither.
#[test]
fn each_end_of_a_run_hands_the_file_its_lines_by_a_flush_behind_the_last_one() {
    let case = Case::new();
    for ((what, mut rig, budget), (_, mut again, _)) in ends(&case).into_iter().zip(ends(&case)) {
        let mut whole = Vec::new();
        let ended = drive(&case, &mut rig, budget, &mut whole);
        assert_eq!(end(&ended), what, "{ended:?}");
        let text = String::from_utf8(whole).expect("the samples file is UTF-8");
        let last = text.lines().last().expect("the file holds a line");
        let lasts = ["{\"closed\":", "{\"failed\":"].map(|opening| last.starts_with(opening));
        assert_eq!(
            lasts,
            [what == "closed", what == "failed"],
            "{what}: {last}"
        );
        let mut kept = Kept::default();
        let flushed = drive(&case, &mut again, budget, &mut kept);
        assert_eq!(end(&flushed), what, "{flushed:?}");
        assert_eq!(String::from_utf8_lossy(&kept.file), text, "{what}");
        assert!(kept.taken.is_empty(), "{what}: bytes are kept back");
    }
}

/// A flush that fails ends the run with the flush's own error, whichever end it stood behind:
/// the run that closes otherwise and each of the four that stop. The writer holds every line
/// that run writes, so the stop names a file that holds its last line and may still be short.
/// A driver that dropped a flush's error returns the run's own end.
#[test]
fn a_flush_that_fails_ends_the_run_with_the_flush_s_error_whatever_end_it_stood_behind() {
    let case = Case::new();
    for ((what, mut rig, budget), (_, mut again, _)) in ends(&case).into_iter().zip(ends(&case)) {
        let mut whole = Vec::new();
        let ended = drive(&case, &mut rig, budget, &mut whole);
        assert_eq!(end(&ended), what, "{ended:?}");
        let mut unflushed = Unflushed::default();
        let ended = drive(&case, &mut again, budget, &mut unflushed);
        let Err(Stop::Write(error)) = ended else {
            panic!("{what}: the run gives {ended:?}");
        };
        let stated = (error.kind(), error.to_string());
        let flush = "the file takes no flush".to_owned();
        assert_eq!(stated, (io::ErrorKind::StorageFull, flush), "{what}");
        assert_eq!(unflushed.0, whole, "{what}");
    }
}

/// The flush and the wait behind a stop of a run that has a writer of the load's progress: a run
/// whose standard error holds the writer inside its line's write, and a run whose standard
/// error has room for the line. Each case starts its test executable again, which the
/// library's cases do on Linux alone.
#[cfg(target_os = "linux")]
mod writer {
    use std::collections::BTreeMap;
    use std::fs::{self, OpenOptions};
    use std::io::{self, PipeReader, PipeWriter, Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::os::unix::process::CommandExt;
    use std::path::Path;
    use std::process::Command;
    use std::time::{Duration, Instant};

    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};

    use super::super::support_tests::{Case, File, WORKLOAD};
    use super::super::{Admission, Bound, Client, Counters, Decided, Phase, StandIn, Stop, driver};
    use super::{Kept, Unflushed};
    use crate::restart::{case_id, rerun, started_again, started_alone};

    /// The count of ended fills that calls for the first line of a load's progress.
    const LINE: usize = 65_536;

    /// The fills that have ended where a run on [`Asking`] stops. A turn decides the three
    /// fills in flight, so the turn that decides fill 65,536 decides the two behind it.
    const ENDED: usize = 65_538;

    /// The timeout of the driver's one wait for the writer of the load's progress, which its
    /// file names `PROGRESS_END`.
    const WAIT: Duration = Duration::from_secs(1);

    /// The name [`Asking`] gives of what asks its run to stop.
    const ASKS: &str = "the case";

    /// The variable that names a start of the held case to its child.
    const START: &str = "KESTRIKE_TOOLS_MEASURE_DRIVE_HELD_WRITER";

    /// The variable that names a start of the case of a standard error with room to its child.
    const START_WITH_ROOM: &str = "KESTRIKE_TOOLS_MEASURE_DRIVE_WRITER_WITH_ROOM";

    /// The most held runs the held case makes for one that returns sooner than twice [`WAIT`]
    /// behind its last flush: the two it makes for their ends and two more.
    const HELD_RUNS: usize = 4;

    /// The most runs the case of a standard error with room makes for one that returns sooner
    /// than [`WAIT`] behind its last flush.
    const ROOM_RUNS: usize = 20;

    /// The stand-in with a count of the decisions it has handed over. From the turn that takes
    /// that count to [`LINE`] on it names itself as what asks the run to stop, so the driver's
    /// first ask behind the hand-over of the load's first line of progress reads a stop. It
    /// answers a phase's bound as the stand-in does.
    #[derive(Default)]
    struct Asking {
        inner: StandIn,
        decided: usize,
    }

    impl Client for Asking {
        fn get(&mut self, token: u64, key: u64) -> Admission {
            self.inner.get(token, key)
        }

        fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
            self.inner.put(token, key, metadata, body)
        }

        fn poll(&mut self, decided: &mut Vec<Decided>) {
            let ahead = decided.len();
            self.inner.poll(decided);
            self.decided += decided.len() - ahead;
        }

        fn members(&self) -> BTreeMap<String, u64> {
            self.inner.members()
        }

        fn now_us(&self) -> u64 {
            self.inner.now_us()
        }

        fn unix_us(&self) -> u64 {
            self.inner.unix_us()
        }

        fn bound(&mut self, phase: Phase, bound: Bound) -> Counters {
            self.inner.bound(phase, bound)
        }

        fn asked_to_stop(&self) -> Option<&'static str> {
            (self.decided >= LINE).then_some(ASKS)
        }
    }

    /// A samples writer over `out` that keeps the instant of the last flush it was asked for.
    struct Stamped<W> {
        out: W,
        flushed: Option<Instant>,
    }

    impl<W: Write> Write for Stamped<W> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.out.write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.flushed = Some(Instant::now());
            self.out.flush()
        }
    }

    /// Runs the driver on a new [`Asking`] over the tape of `case`, writing to `out`. Returns
    /// how the run ended, the writer, and the time from the last flush the run asked of the
    /// writer to the run's return.
    fn stopped<W: Write>(case: &Case, out: W) -> (Result<(), Stop>, W, Duration) {
        let mut out = Stamped { out, flushed: None };
        let mut client = Asking::default();
        let ended = driver::drive(&mut client, &case.tape, false, None, &mut out);
        let flushed = out.flushed.expect("the run asked for a flush");
        (ended, out.out, flushed.elapsed())
    }

    /// The two ends of a pipe that is full to its last byte, with the count of the zero bytes
    /// it holds. Both ends block, so a write of one byte to it waits for a read. The bytes go
    /// in through a second open of the write end, the one descriptor that waits for no room.
    fn full_pipe() -> (PipeReader, PipeWriter, usize) {
        let (unread, full) = io::pipe().expect("the pipe is made");
        let again = format!("/proc/self/fd/{}", full.as_raw_fd());
        let mut filler = OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(again)
            .expect("the write end opens again");
        let mut held = 0;
        for size in [4096, 1] {
            loop {
                match filler.write(&[0; 4096][..size]) {
                    Ok(taken) => held += taken,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => panic!("the pipe is filled: {error}"),
                }
            }
        }
        (unread, full, held)
    }

    /// The case of [`WORKLOAD`] with `objects` as its population in the place of the fixture's
    /// 12, whose tape plans that many fills of the load.
    fn populous(objects: usize) -> Case {
        let few = "\"population_objects\": 12,";
        assert_eq!(WORKLOAD.matches(few).count(), 1, "{few} stands once");
        let many = format!("\"population_objects\": {objects},");
        let case = Case::of(&WORKLOAD.replacen(few, &many, 1));
        assert_eq!(
            case.load.len(),
            objects,
            "the tape plans the population's fills"
        );
        case
    }

    /// The bytes `pipe` holds, read to the end of its stream or to the first read that would
    /// block. The read end is set to wait for no byte, so the read waits for no process that
    /// still holds the pipe's other end.
    fn drained(pipe: &mut PipeReader) -> Vec<u8> {
        let flags = fcntl_getfl(&*pipe).expect("the read end's flags read");
        fcntl_setfl(&*pipe, flags | OFlags::NONBLOCK).expect("the read end takes O_NONBLOCK");
        let mut held = Vec::new();
        let mut some = [0; 4096];
        loop {
            match pipe.read(&mut some) {
                Ok(0) => return held,
                Ok(taken) => held.extend_from_slice(&some[..taken]),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return held,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => panic!("the pipe is read: {error}"),
            }
        }
    }

    /// The count of this process's open descriptors that name the file its standard error
    /// names, standard error's own among them.
    fn on_standard_error() -> usize {
        let named = |path: &Path| {
            let file = fs::metadata(path).ok()?;
            Some((file.dev(), file.ino()))
        };
        let sink = named(Path::new("/proc/self/fd/2")).expect("standard error is open");
        let open = fs::read_dir("/proc/self/fd").expect("the process lists its descriptors");
        open.filter_map(Result::ok)
            .filter(|entry| named(&entry.path()) == Some(sink))
            .count()
    }

    /// [`stopped`] for a run whose standard error holds its writer of the load's progress,
    /// with that premise read behind the run: one more descriptor names standard error's file
    /// than ahead of the run, the duplicate that the run's writer holds until its loop of
    /// writes ends, which the held write of the run's line keeps from ending.
    ///
    /// # Panics
    ///
    /// With `what` and the word that no writer stands inside a write, where the run left no
    /// such descriptor: the case then reads no wait of that run.
    fn stopped_held<W: Write>(case: &Case, out: W, what: &str) -> (Result<(), Stop>, W, Duration) {
        let ahead = on_standard_error();
        let run = stopped(case, out);
        assert_eq!(
            on_standard_error(),
            ahead + 1,
            "{what}: behind the run no writer of the load's progress stands inside a write to \
             standard error, so the case reads no wait for one: the run had no writer, which \
             a refused duplicate of standard error or a refused thread leaves, or its writer \
             was handed no line"
        );
        run
    }

    /// Of a run that reaches its final flush while standard error holds its writer of the
    /// load's progress: a stop that is asked ends the run as that stop, behind the flush of
    /// the samples file and one wait for the writer; and a refusal of that flush ends the run
    /// with the flush's error, behind the same wait.
    ///
    /// The case starts itself again as a child whose standard error is a pipe that the case
    /// filled to its last byte and reads only behind the child's end. The child drives a load
    /// of 70,000 planned fills on a client that asks for a stop from the turn on that decides
    /// fill 65,536. The run hands its one line of progress to its writer in that turn, and the
    /// pipe holds the writer inside the line's write, so the writer lives past the run's
    /// return. The driver's next ask still reads the stop: the run stops in the load with the
    /// rows of the 65,538 fills that had ended. Behind each run the case reads that the run
    /// had such a writer: one more descriptor of standard error's pipe stands open than ahead
    /// of the run, the duplicate that the writer holds inside its write. A run that leaves
    /// none had no writer, which a refused duplicate or a refused thread leaves, or handed its
    /// writer no line, and the case ends there with those words and reads no wait of that run.
    ///
    /// The first run writes to a writer that hands its bytes on at a flush alone. It returns
    /// the stop that was asked, the writer holds no byte back, and the file holds the header,
    /// the load's opening line with the count of the stand-in's turns and those rows, each a
    /// fill that was acknowledged, by the keys of the tape's first fills in the tape's order.
    /// The second run writes to a writer whose flush fails. It returns the flush's error and
    /// not the stop, and its writer took the first run's file byte for byte. Each run returns
    /// no sooner than the wait's timeout behind its last flush: the writer cannot finish, so
    /// the wait runs to its end. One of the held runs returns sooner than twice that timeout
    /// behind its last flush: where neither of the two did, the child makes two more at the
    /// most and ends at the first that does. Behind the child's end the pipe holds the case's
    /// own bytes and none of a run's, by a read that waits for no holder of the pipe's other
    /// end.
    ///
    /// A driver that passed over the flush's error behind its wait for a writer, and returned
    /// the run's own end there, fails at the second run's end. One that left the flush out,
    /// that made no wait for a writer that lives, or that made its wait ahead of the flush,
    /// fails at the first run. One that waits twice returns no sooner than twice the timeout
    /// behind the last flush of every held run, and fails behind the fourth. One that waited
    /// with no bound is stopped at the limit of the child's start. A driver that makes the
    /// one wait, in a child whose every run has its writer, fails only where the host keeps
    /// its thread from running, behind the wait's end, for a further timeout in each of the
    /// four runs.
    ///
    /// The case passes a driver that sleeps for the timeout in the place of its wait, and one
    /// that waits for something other than the end of the writer's loop of writes: over this
    /// standard error that end never comes, and the case of a standard error with room
    /// rejects both.
    #[test]
    fn behind_one_wait_for_its_held_progress_writer_a_run_returns_its_stop_or_its_refused_flush() {
        const NAME: &str = "behind_one_wait_for_its_held_progress_writer_a_run_returns_its_stop_or_its_refused_flush";
        if started_again(START).is_none() {
            let (mut unread, full, held) = full_pipe();
            let mut role = Command::new(std::env::current_exe().expect("the test executable"));
            let sink = full.as_raw_fd();
            // SAFETY: `pre_exec` runs the hook in the forked child ahead of `exec`. The hook
            // calls `dup2` alone, which is async-signal-safe, on a descriptor that the case
            // holds open across the start.
            unsafe {
                role.pre_exec(move || match libc::dup2(sink, libc::STDERR_FILENO) {
                    -1 => Err(io::Error::last_os_error()),
                    _ => Ok(()),
                });
            }
            rerun(role, module_path!(), NAME, START);
            // The child has ended and the case's own write end closes here. The read waits
            // for no other holder of that end: it ends at the last byte the pipe holds.
            drop(full);
            let taken = drained(&mut unread);
            assert_eq!(taken.len(), held, "the pipe took no byte of a run");
            assert!(taken.iter().all(|byte| *byte == 0), "the pipe's bytes");
            return;
        }
        let case = populous(70_000);
        let planned: Vec<u64> = case.load.iter().map(|asked| asked.key).collect();

        let (asked, kept, waited) = stopped_held(&case, Kept::default(), "the asked stop");
        let said = asked.as_ref().map_err(ToString::to_string);
        assert_eq!(said, Err(format!("the run was asked to stop: {ASKS}")));
        assert!(matches!(asked, Err(Stop::Asked(ASKS))), "{asked:?}");
        assert!(kept.taken.is_empty(), "the asked stop: bytes are kept back");
        assert!(
            waited >= WAIT,
            "the asked stop: the run returned {waited:?} behind its flush"
        );
        let text = String::from_utf8(kept.file).expect("the samples file is UTF-8");
        let file = File::read(&text);
        let load = file.span("load");
        let shape = (file.lines.len(), file.spans.len(), file.edges.len());
        assert_eq!((shape, load.end_us), ((2 + ENDED, 1, 1), None));
        let opening = &file.edges[0];
        assert_eq!(
            (opening.phase.as_str(), opening.closes, opening.poll_turns),
            ("load", false, Some(0)),
            "the load's opening line states the count of the stand-in's turns ahead of it"
        );
        let written = load.rows.iter();
        let written: Vec<(&str, &str, u64)> = written
            .map(|row| (row.op.as_str(), row.outcome.as_str(), row.key))
            .collect();
        let ended = planned[..ENDED].iter();
        let ended: Vec<(&str, &str, u64)> = ended.map(|key| ("fill", "acked", *key)).collect();
        assert!(
            written == ended,
            "the asked stop: the rows are those of the fills that had ended, each acknowledged"
        );
        let first = waited;

        let (refused, unflushed, waited) =
            stopped_held(&case, Unflushed::default(), "the refused flush");
        let Err(Stop::Write(error)) = refused else {
            panic!("the refused flush: the run gives {refused:?}");
        };
        let stated = (error.kind(), error.to_string());
        let flush = "the file takes no flush".to_owned();
        assert_eq!(stated, (io::ErrorKind::StorageFull, flush));
        assert!(
            unflushed.0 == text.as_bytes(),
            "the refused flush: the writer took the lines of the stopped run"
        );
        assert!(
            waited >= WAIT,
            "the refused flush: the run returned {waited:?} behind its flush"
        );

        let mut soonest = first.min(waited);
        let mut runs = 2;
        while soonest >= 2 * WAIT && runs < HELD_RUNS {
            let (asked, _, waited) = stopped_held(&case, Kept::default(), "a further held run");
            assert!(matches!(asked, Err(Stop::Asked(ASKS))), "{asked:?}");
            assert!(
                waited >= WAIT,
                "a further held run: the run returned {waited:?} behind its flush"
            );
            soonest = soonest.min(waited);
            runs += 1;
        }
        assert!(
            soonest < 2 * WAIT,
            "none of {runs} held runs returned sooner than twice the wait's timeout behind its \
             last flush: the soonest returned {soonest:?} behind it"
        );
    }

    /// The wait of a run that reaches its final flush ends with the writer's loop of writes:
    /// of at most twenty runs whose standard error has room for the run's line of progress,
    /// one returns sooner than the wait's timeout behind its last flush, and the pipe then
    /// holds that run's line whole.
    ///
    /// The case starts itself again as a child that runs this case alone and sets an empty
    /// pipe of its own as its standard error. The child drives the held case's load on the
    /// held case's client, each run on a tape of its own count of planned fills, from 70,000
    /// up, so a run's line of progress names its run. The write of the line finds room, so
    /// the writer's loop of writes ends once the run has closed the hand-over, ahead of the
    /// wait's timeout unless the host keeps the writer from running. The child ends at the
    /// first run that returned sooner than the timeout behind its last flush and reads the
    /// pipe there, up to the first read that would block: the pipe holds that run's line
    /// whole, which shows that the run had a writer and that the writer took the line. A run
    /// that left no such line had no writer, which a refused duplicate or a refused thread
    /// leaves, or its writer wrote no line, and the case ends with those words.
    ///
    /// A driver that sleeps for the timeout in the place of its wait, and one whose wait is
    /// for something other than the end of the writer's loop of writes, which never comes,
    /// return no sooner than the timeout behind the last flush of every run that has a
    /// writer, and fail behind the twentieth. A driver that makes the one wait, in a child
    /// whose every run has its writer, fails only where the host keeps the writer's thread or
    /// the waiting thread from running for the timeout in each of twenty runs. The case passes
    /// a driver that waits twice, and one that makes no wait wherever the writer wrote the
    /// line ahead of the run's return; the held case rejects both.
    #[test]
    fn the_wait_for_a_progress_writer_ends_with_the_writer_s_writes_in_one_of_twenty_runs() {
        const NAME: &str =
            "the_wait_for_a_progress_writer_ends_with_the_writer_s_writes_in_one_of_twenty_runs";
        if started_alone(START_WITH_ROOM, &case_id(module_path!(), NAME)).is_none() {
            let role = Command::new(std::env::current_exe().expect("the test executable"));
            rerun(role, module_path!(), NAME, START_WITH_ROOM);
            return;
        }
        let (mut lines, room) = io::pipe().expect("the pipe is made");
        // SAFETY: `dup2` takes two descriptors and no pointer, and `room` stays open across
        // the call. The child runs this case alone, so the call takes standard error from no
        // other case.
        let over = unsafe { libc::dup2(room.as_raw_fd(), libc::STDERR_FILENO) };
        let refused = io::Error::last_os_error();
        assert_eq!(
            over,
            libc::STDERR_FILENO,
            "standard error takes the pipe: {refused}"
        );
        drop(room);
        let mut soonest = Duration::MAX;
        for run in 0..ROOM_RUNS {
            let planned = 70_000 + run;
            let case = populous(planned);
            let (asked, _, waited) = stopped(&case, Kept::default());
            assert!(matches!(asked, Err(Stop::Asked(ASKS))), "{asked:?}");
            soonest = soonest.min(waited);
            if waited >= WAIT {
                continue;
            }
            let line = format!("load: {LINE} of {planned} fills ended, 0 refused or failed\n");
            let taken = String::from_utf8_lossy(&drained(&mut lines)).into_owned();
            assert!(
                taken.split_inclusive('\n').any(|held| held == line),
                "the run had no writer of the load's progress, which a refused duplicate of \
                 standard error or a refused thread leaves, or its writer wrote no line: \
                 behind the run the pipe holds {taken:?} and not {line:?} whole"
            );
            return;
        }
        panic!(
            "none of {ROOM_RUNS} runs whose standard error has room returned sooner than the \
             wait's timeout behind its last flush: the soonest returned {soonest:?} behind it"
        );
    }
}
