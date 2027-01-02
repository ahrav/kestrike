//! The program's cases over the double: the first activation, the run of a small tape through
//! the driver and the adapter, the lines the program prints and its exit status; and with no
//! double, the entry ahead of the client's start, the words, a sentence's delivery and what the
//! program does behind its client's start and stop, by the decision alone: no case starts a
//! runtime. A case that changes a signal's action, a limit of its process or a standard
//! descriptor of it runs the
//! program's body in a child of its own: this executable started again on that case alone, or
//! `kept_threads::child`. The tape is the
//! fixture's: `fixture/workload.json` with the plan and the tape that
//! the tools crate's `measure-drive plan` and `measure-tape tape` give for it at seed 1. Its
//! steady section holds 40 GETs, 35 of them of the eight keys of the load and one of each of
//! five new keys.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::{self, Read as _, Write as _};
use std::os::fd::{AsFd, AsRawFd as _, OwnedFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt as _};
use std::os::unix::process::ExitStatusExt as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

use kestrike::failover::rollout::{Family, Versions};
use kestrike::native::hosted::{
    ConfigError, Failure, Outcome, Stage, StageRefusal, StartError, StopReport,
};
use kestrike::native::{Cause, Held, ReleaseReport, ReleaseStage, StopRequest};
use kestrike::version::{self, Access, Format};
use sha2::{Digest as _, Sha256};

use super::adapter::Adapter;
use super::client::{Admission, Bound, Client, Counters, Decided, Decision};
use super::double_tests::{Call, Double, Step};
use super::driver::{Stop, drive};
use super::page::{Children, WAIT_US};
use super::page_tests::{
    CLOSE, CLOSE_PAGE, OPEN, Shown, answers, command, gone, killed, living, runs,
};
use super::plan::Plan;
use super::program::{
    Behind, Order, Running, Unstarted, behind, closed, entered, held_at, order, printed, ran, run,
    sentence, started, streams,
};
use super::samples::{Pair, Patches, Phase};
use super::settings::Settings;
use super::settings_tests::{LINES, text};
use super::tape::Tape;

const PLAN: &str = include_str!("fixture/plan");
const TAPE: &str = include_str!("fixture/tape");

/// Four digests in the form a pair takes, each of its own digits: the client's install and
/// commit, then the owner's.
const DIGESTS: [&str; 4] = [
    "abababababababababababababababababababababababababababababababab",
    "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
    "efefefefefefefefefefefefefefefefefefefefefefefefefefefefefefefef",
    "0101010101010101010101010101010101010101010101010101010101010101",
];

/// The pair of the install digest `install` and the commit digest `commit`.
fn pair(install: &str, commit: &str) -> Pair {
    Pair::new(Some(install), commit).expect("a pair of two digests")
}

/// The text of a pair in a samples header.
fn stated(install: &str, commit: &str) -> String {
    format!("{{\"install\":\"{install}\",\"commit\":\"{commit}\"}}")
}

/// The names [`scratch`] draws for one directory before it gives up.
const DRAWS: u32 = 16;

/// A directory of one case, which the call that returned it created and which is removed with
/// the value, also where an assertion of the case fails.
pub(super) struct CaseDirectory(pub(super) PathBuf);

impl Drop for CaseDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A directory of the case `name` under the scratch root, of mode 0700, that this call alone
/// created. Two processes of one PID number in separate PID namespaces can share the root, and
/// a run that was killed leaves its directory, so a name of the PID alone can stand: the name
/// holds a number drawn from the system as well, the directory is made by a call that fails
/// on a name that stands, and a name that stands is drawn again.
pub(super) fn scratch(name: &str) -> CaseDirectory {
    let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let mut urandom = fs::File::open("/dev/urandom").expect("premise: /dev/urandom opens");
    for _ in 0..DRAWS {
        let mut drawn = [0; 8];
        let read = urandom.read_exact(&mut drawn);
        read.expect("premise: /dev/urandom reads");
        let (pid, drawn) = (std::process::id(), u64::from_ne_bytes(drawn));
        let dir = base.join(format!("kestrike-end-to-end-{name}-{pid}-{drawn:016x}"));
        match DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return CaseDirectory(dir),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("premise: a fresh directory of this case: {error}"),
        }
    }
    panic!("premise: a name of {DRAWS} draws that does not stand under the scratch root");
}

/// The fixture's tape under its plan.
fn tape() -> Tape {
    let plan = Plan::read(PLAN).expect("the fixture's plan reads");
    Tape::read(TAPE, plan).expect("the fixture's tape reads")
}

/// An order of the fixture's tape with the settings of the reader's cases, the samples file at
/// `samples` and one patch set for the client and for the owner: one digest in each of the
/// four places, the one form of `patches` whose file the pair program reads.
fn ordered(load: bool, samples: &Path) -> Order {
    let mut settings = Settings::read(&text(&LINES)).expect("the lines are a settings file");
    settings.samples = samples.to_owned();
    let patches = Patches {
        client: pair(DIGESTS[0], DIGESTS[0]),
        owner: Some(pair(DIGESTS[0], DIGESTS[0])),
    };
    Order {
        load,
        settings,
        tape: tape(),
        patches,
    }
}

/// A double that serves the fixture's tape: eight entries that hold the largest class, a clock
/// that steps 250 microseconds at each reading, a count of the poll's turns that starts at a
/// million, far above a run's own count of its calls, and rises by three with each snapshot,
/// and `active` as the answers of its peer rows.
fn serving(active: &[Option<bool>]) -> Double {
    let double = Double::default();
    {
        let mut table = double.0.borrow_mut();
        (table.entries, table.room, table.tick_us) = (8, 300_000, 250);
        table.active = active.iter().copied().collect();
        table.turns = Some(|call| Some(1_000_000 + 3 * call));
    }
    double
}

/// The rows of `phase` in the text of a samples file: the lines between its two phase lines.
fn rows<'t>(file: &'t str, phase: &str) -> Vec<&'t str> {
    let bound = |line: &&str| line.starts_with(&format!("{{\"phase\":\"{phase}\","));
    let lines = file.lines().skip_while(|line| !bound(line)).skip(1);
    lines.take_while(|line| !bound(line)).collect()
}

/// How many of `rows` hold both `op` and `outcome`.
fn count(rows: &[&str], op: &str, outcome: &str) -> usize {
    let held = |row: &&&str| row.contains(&format!("\"{op}\"")) && row.contains(outcome);
    rows.iter().filter(held).count()
}

/// ACTIVATION FIRST: the peer rows show no active session twice and then one, and the first
/// request reaches the handle behind that third read. With rows that never show one, and with
/// no peer row at all, the run ends at status 2 once `start_wait_us` has passed, with its
/// reason, no samples file and no request submitted: no key of the tape is spent. A program
/// that called the driver at once, or that created its file ahead of the wait, fails.
#[test]
fn the_first_request_is_offered_behind_the_first_active_session() {
    let dir = scratch("activation");
    let samples = dir.0.join("samples");
    let double = serving(&[Some(false), Some(false), Some(true)]);
    let (_, ended) = ran(double.clone(), &ordered(false, &samples), None);
    assert_eq!(ended, (0, None));
    let calls = double.0.borrow().calls.clone();
    let rows = [Some(false), Some(false), Some(true)].map(Call::Active);
    assert_eq!(calls[..3], rows);
    let submit = |call: &Call| matches!(call, Call::Get(_) | Call::Lend | Call::Put(_));
    assert!(calls.iter().position(submit) > Some(2));
    fs::remove_file(&samples).expect("the run created its samples file");

    let none = "no peer row of the handle's counters shows an active session";
    let absent = "the handle's counters hold no peer row";
    for (rows, seen) in [(Some(false), none), (None, absent)] {
        let double = serving(&[rows]);
        let (lines, ended) = ran(double.clone(), &ordered(false, &samples), None);
        let said = format!("{seen} inside start_wait_us, so no request was submitted");
        assert_eq!(ended, (2, Some(said)));
        assert!(!samples.exists() && lines.is_empty());
        let calls = double.0.borrow().calls.clone();
        assert!(calls.len() > 1 && calls.iter().all(|call| *call == Call::Active(rows)));
    }
    fs::remove_dir(&dir.0).expect("the case's directory holds no file");
}

/// ACTIVATION FIRST, the bound: a read of the peer rows counts where the clock, read behind
/// it, still stands inside the wait. The double's clock steps 250 at each reading, so the wait
/// begins at 250, and `start_wait_us` is 1,005. Four reads show no session, and behind the
/// fourth the clock reads 1,250, which is 1,000 into the wait. The fifth read shows a session,
/// and behind it the clock reads 1,500, which is 1,250 into the wait: the session was seen
/// behind the bound, and the run ends at status 2 with no samples file and no request, as it
/// does where no row ever shows one. At the bound itself a read counts no more: under a wait
/// of 250 a session that the first read shows, behind which the clock reads 250 into the wait,
/// starts no run, and under a wait of 251 the same read starts one. A program that read the
/// clock only behind a read that showed no session takes the fifth read and the read at the
/// bound, and fails.
#[test]
fn a_session_first_shown_at_or_behind_the_wait_s_bound_starts_no_run() {
    let dir = scratch("bound");
    let samples = dir.0.join("samples");
    let said = "no peer row of the handle's counters shows an active session inside \
                start_wait_us, so no request was submitted";
    let rows = [
        Some(false),
        Some(false),
        Some(false),
        Some(false),
        Some(true),
    ];
    let double = serving(&rows);
    let (lines, ended) = ran(double.clone(), &ordered(false, &samples), None);
    assert_eq!(ended, (2, Some(said.to_owned())));
    assert!(!samples.exists() && lines.is_empty());
    assert_eq!(double.0.borrow().calls, rows.map(Call::Active));

    for (wait_us, status) in [(250, 2), (251, 0)] {
        let mut order = ordered(false, &samples);
        order.settings.start_wait_us = wait_us;
        let double = serving(&[Some(true)]);
        let (_, ended) = ran(double.clone(), &order, None);
        let reason = (status == 2).then(|| said.to_owned());
        assert_eq!(ended, (status, reason), "a wait of {wait_us}");
        assert_eq!(samples.exists(), status == 0, "a wait of {wait_us}");
        let calls = double.0.borrow().calls.clone();
        assert_eq!(calls[0], Call::Active(Some(true)));
        assert_eq!(calls.len() > 1, status == 0, "a wait of {wait_us}");
    }
}

/// The whole path with no pair of hosts: the fixture's tape through the driver and the adapter
/// over the double closes its samples file at status 0. The program prints a `statuses` line
/// for each of the three measured phases and none for the read-back, and then the SHA-256 of
/// the file's bytes, which the case takes of the file itself. The header states each whole
/// number of the settings file, the adapter's two members, this build's word on debug
/// assertions and both pairs, of one patch set, as the pair program reads a file. The steady
/// rows are the tape's: 35 hits, five misses and five fills, each read back. Each of the eight
/// phase lines states the count of the poll's turns, and no count stands under the one ahead
/// of it.
///
/// Where `KESTRIKE_END_TO_END_KEEP` names a path, the case leaves a copy of the samples file
/// there, for the pair program to read. The copy is created new, as the program creates a
/// samples file: a path that stands, a link among them, is refused with its bytes kept.
#[test]
fn a_run_over_the_double_closes_a_samples_file_and_prints_its_lines() {
    let dir = scratch("closed");
    let samples = dir.0.join("samples");
    let double = serving(&[Some(true)]);
    let (lines, ended) = ran(double, &ordered(false, &samples), None);
    assert_eq!(ended, (0, None));
    let bytes = fs::read(&samples).expect("the run created its samples file");
    if let Some(keep) = std::env::var_os("KESTRIKE_END_TO_END_KEEP") {
        let copy = OpenOptions::new().write(true).create_new(true).open(keep);
        let mut copy = copy.expect("a new file for the pair program's copy");
        copy.write_all(&bytes)
            .expect("the copy for the pair program");
    }
    let digest: String = (Sha256::digest(&bytes).iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let printed = format!(
        "statuses load {{}}\nstatuses steady {{}}\nstatuses saturation {{}}\nsamples_sha256 {digest}\n"
    );
    assert_eq!(lines, printed);

    let file = String::from_utf8(bytes).expect("a samples file is text");
    let header = file.lines().next().expect("the header");
    let numbers = LINES
        .iter()
        .filter(|(_, value)| value.parse::<u64>().is_ok());
    for (name, value) in numbers {
        assert!(header.contains(&format!("\"{name}\":{value}")), "{name}");
    }
    let one = stated(DIGESTS[0], DIGESTS[0]);
    for member in [
        "\"put_refused_statuses\":2040".to_owned(),
        "\"put_staging_copies\":1".to_owned(),
        format!("\"patches\":{{\"client\":{one},\"owner\":{one}}}"),
        format!("\"debug_assertions\":{}}}", cfg!(debug_assertions)),
    ] {
        assert!(header.contains(&member), "{member} in {header}");
    }

    let steady = rows(&file, "steady");
    let counted = [
        ("get", "\"hit\""),
        ("get", "\"miss\""),
        ("fill", "\"acked\""),
    ];
    assert_eq!(
        counted.map(|(op, outcome)| count(&steady, op, outcome)),
        [35, 5, 5]
    );
    assert_eq!(count(&rows(&file, "load"), "fill", "\"acked\""), 8);
    assert!(file.ends_with("\"fills\":13,\"read_back\":5}}\n"), "{file}");

    let turned = turned(&file);
    assert_eq!(turned.len(), 8);
    assert!(turned.iter().all(Option::is_some), "{turned:?}");
    assert!(turned.is_sorted(), "{turned:?}");
}

/// The samples file of a run of the fixture's tape on `client`, which closes.
fn driven(client: &mut impl Client) -> String {
    let mut file = Vec::new();
    let ended = drive(client, &tape(), cfg!(debug_assertions), None, &mut file);
    assert!(ended.is_ok(), "{ended:?}");
    String::from_utf8(file).expect("a samples file is text")
}

/// The whole number that the phase line `line` states under `name`, and `None` where the line
/// holds no such member. A member that states anything but a whole number fails the case.
fn numbered(line: &str, name: &str) -> Option<u64> {
    let (_, behind) = line.split_once(&format!(",\"{name}\":"))?;
    let end = behind.find([',', '}']).expect("a member ends");
    let number = behind[..end].parse();
    Some(number.unwrap_or_else(|_| panic!("{name} states {:?}", &behind[..end])))
}

/// The count of the poll's turns that each phase line of `file` states.
fn turned(file: &str) -> Vec<Option<u64>> {
    let bounds = file.lines().filter(|line| line.starts_with("{\"phase\":"));
    bounds.map(|line| numbered(line, "poll_turns")).collect()
}

/// An adapter over a double that serves the fixture's tape.
fn adapter(double: &Double) -> Adapter<Double> {
    let settings = Settings::read(&text(&LINES)).expect("the lines are a settings file");
    Adapter::new(double.clone(), settings.tuning, settings.members)
}

/// A planted adapter that keeps the interface's provided body of `bound`: it states no thread
/// of a runtime.
struct Unbound(Adapter<Double>);

/// A planted adapter that hands a failed get over as a miss.
struct Missed(Adapter<Double>, BTreeSet<u64>);

impl Client for Unbound {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.0.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        self.0.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        self.0.poll(decided);
    }

    fn members(&self) -> std::collections::BTreeMap<String, u64> {
        self.0.members()
    }

    fn now_us(&self) -> u64 {
        self.0.now_us()
    }

    fn unix_us(&self) -> u64 {
        self.0.unix_us()
    }
}

impl Client for Missed {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        let admission = self.0.get(token, key);
        if admission == Admission::Admitted {
            self.1.insert(token);
        }
        admission
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        self.0.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        let from = decided.len();
        self.0.poll(decided);
        for one in &mut decided[from..] {
            if one.decision == Decision::Failed && self.1.contains(&one.token) {
                one.decision = Decision::Miss;
            }
        }
    }

    fn members(&self) -> std::collections::BTreeMap<String, u64> {
        self.0.members()
    }

    fn now_us(&self) -> u64 {
        self.0.now_us()
    }

    fn unix_us(&self) -> u64 {
        self.0.unix_us()
    }

    fn bound(&mut self, phase: Phase, bound: Bound) -> Counters {
        self.0.bound(phase, bound)
    }
}

/// A phase line states the runtime's count of its polling thread's turns as the handle gives
/// it at that bound: the double counts a million turns and three more for each snapshot, and
/// a run asks eight bounds. Two controls: a double whose count falls once gives a file in
/// which a count stands under the one ahead of it, which the check of the case above
/// refuses; and an adapter that keeps the interface's provided body states the runtime's
/// count on no line, whichever thread or none that body names.
#[test]
fn a_phase_line_states_the_runtime_s_count_of_the_poll_s_turns() {
    let counted: Vec<Option<u64>> = (0..8).map(|call| Some(1_000_000 + 3 * call)).collect();
    let double = serving(&[Some(true)]);
    assert_eq!(turned(&driven(&mut adapter(&double))), counted);

    let falling = serving(&[Some(true)]);
    falling.0.borrow_mut().turns = Some(|call| Some(if call == 4 { 2 } else { 3 * call }));
    let fell = turned(&driven(&mut adapter(&falling)));
    assert_eq!(fell, [0, 3, 6, 9, 2, 15, 18, 21].map(Some));
    assert!(!fell.is_sorted());

    let double = serving(&[Some(true)]);
    let kept = turned(&driven(&mut Unbound(adapter(&double))));
    assert_eq!(kept.len(), 8);
    assert!(
        kept.iter()
            .zip(&counted)
            .all(|(kept, counted)| kept != counted),
        "{kept:?}"
    );
}

/// The polling thread's CPU time and its longest turn that each phase line of `file` states,
/// each `None` where the line holds no such member.
fn timed(file: &str) -> Vec<(Option<u64>, Option<u64>)> {
    let bounds = file.lines().filter(|line| line.starts_with("{\"phase\":"));
    let both = |line| {
        (
            numbered(line, "poll_cpu_us"),
            numbered(line, "poll_longest_us"),
        )
    };
    bounds.map(both).collect()
}

/// A double that serves the fixture's tape and gives the polling thread's two readings: a
/// CPU time of 5,000 microseconds at the first read of the thread's clock and 70 more at
/// each later one, and at each bound one turn of 100 microseconds and one more for each
/// bound ahead of it, which the bound's snapshot counts and returns ahead of its own read.
fn timing() -> Double {
    let double = serving(&[Some(true)]);
    {
        let mut table = double.0.borrow_mut();
        table.cpu_us = Some(|read, _| Some(5_000 + 70 * read));
        table.turn_us = Some(|bound| 100 + bound);
    }
    double
}

/// A phase line states the polling thread's CPU time as the seam read it from that thread's
/// clock at that bound, and a closing line the longest turn that the bound's snapshot states
/// of the span the phase's opening snapshot began, here the one turn counted at the closing
/// bound; an opening line states no longest turn. A
/// run asks eight bounds of [`timing`], so the eight lines state 5,000 to 5,490 and the four
/// closing lines 101, 103, 105 and 107. Each line states its time behind the count of the
/// poll's turns, which stands as the double counts it.
///
/// Two controls: a double that gives neither reading leaves both members off every line,
/// and never a zero in their place; and an adapter that keeps the interface's provided body
/// states neither on any line of a double that gives both.
#[test]
fn a_phase_line_states_the_polling_thread_s_cpu_time_and_a_closing_line_its_longest_turn() {
    let file = driven(&mut adapter(&timing()));
    let made: Vec<(Option<u64>, Option<u64>)> = (0..8)
        .map(|bound| {
            let longest = (bound % 2 == 1).then_some(100 + bound);
            (Some(5_000 + 70 * bound), longest)
        })
        .collect();
    assert_eq!(timed(&file), made);
    let counted: Vec<Option<u64>> = (0..8).map(|call| Some(1_000_000 + 3 * call)).collect();
    assert_eq!(
        turned(&file),
        counted,
        "the count stands beside the two times"
    );
    let opening = file.lines().find(|line| line.starts_with("{\"phase\":"));
    let opening = opening.expect("the load opens");
    assert!(
        opening.ends_with(",\"poll_turns\":1000000,\"poll_cpu_us\":5000}"),
        "{opening}"
    );

    let unread = timed(&driven(&mut adapter(&serving(&[Some(true)]))));
    assert_eq!(unread, [(None, None); 8]);
    let kept = timed(&driven(&mut Unbound(adapter(&timing()))));
    assert_eq!(kept, [(None, None); 8]);
}

/// The control of the whole path: the first steady GET of key 7, a key of the load, ends
/// `Failed`. The adapter hands it over as failed, so the steady rows hold one error beside 34
/// hits, and the tape's five misses get their five fills and five read-backs. A planted adapter
/// that hands that failed get over as a miss makes the driver fill and read back a sixth key:
/// its file fails the tape's count.
#[test]
fn a_planted_adapter_that_hands_a_failed_get_over_as_a_miss_fails_the_driver_s_count() {
    let failing = || {
        let double = serving(&[Some(true)]);
        let failed = Step::End((Outcome::Failed, Some(19), None, None));
        (double.0.borrow_mut().script).insert(7, [Step::Store, failed].into());
        double
    };
    let counts = |file: &str| {
        let steady = rows(file, "steady");
        let kinds = [
            ("get", "\"hit\""),
            ("get", "\"error\""),
            ("get", "\"miss\""),
            ("fill", "\"acked\""),
        ];
        let read_back = file.ends_with("\"read_back\":5}}\n");
        (
            kinds.map(|(op, outcome)| count(&steady, op, outcome)),
            read_back,
        )
    };
    let file = driven(&mut adapter(&failing()));
    assert_eq!(counts(&file), ([34, 1, 5, 5], true));
    let planted = driven(&mut Missed(adapter(&failing()), BTreeSet::new()));
    assert_eq!(counts(&planted), ([34, 0, 6, 6], false));
    assert!(planted.ends_with("\"read_back\":6}}\n"), "{planted}");
}

/// Under `load` a read-back that is no hit is the exercise's own end: the read-back of key 8,
/// the tape's first new key, misses, and the run ends at status 0 with the driver's sentence,
/// where `measure` ends at 1. A failed read-back leaves its opening ahead of the final failed
/// line in the samples file. The program prints the `statuses` lines of the load and of the
/// steady phase and none for the read-back, which opens no phase, none for the saturation,
/// which was not reached, and no digest of a file that did not close. The steady line holds
/// the phase's two failed fills, of keys 9 and 10, one under its wire status 5 and one under
/// `none`. Its header states the order's four digests, each of its own digits, each in its own
/// place. A program that printed an empty object, dropped a count, named a missing status
/// otherwise or stated one pair in the other's place fails.
#[test]
fn under_load_a_read_back_that_is_no_hit_ends_the_run_at_status_0() {
    let dir = scratch("load");
    for (load, status) in [(true, 0), (false, 1)] {
        let samples = dir.0.join(format!("samples-{status}"));
        let double = serving(&[Some(true)]);
        let missing = Step::End((Outcome::Missing, None, Some(0), None));
        let failed = |status| Step::End((Outcome::Failed, status, None, None));
        {
            let script = &mut double.0.borrow_mut().script;
            script.insert(8, [Step::Store, Step::Store, missing].into());
            script.insert(9, [Step::Store, failed(Some(5))].into());
            script.insert(10, [Step::Store, failed(None)].into());
        }
        // Four digests of their own digits, so the header shows each in its own place.
        let mut order = ordered(load, &samples);
        order.patches = Patches {
            client: pair(DIGESTS[0], DIGESTS[1]),
            owner: Some(pair(DIGESTS[2], DIGESTS[3])),
        };
        let (lines, ended) = ran(double, &order, None);
        let said = "the run stopped in read_back at the GET of key 8: miss".to_owned();
        assert_eq!(ended, (status, Some(said)));
        let printed = "statuses load {}\nstatuses steady {\"none\":1,\"5\":1}\n";
        assert_eq!(lines, printed);
        let file = fs::read_to_string(&samples).expect("the run created its samples file");
        let (client, owner) = (
            stated(DIGESTS[0], DIGESTS[1]),
            stated(DIGESTS[2], DIGESTS[3]),
        );
        let patches = format!("\"patches\":{{\"client\":{client},\"owner\":{owner}}}");
        let header = file.lines().next().expect("the header");
        assert!(header.contains(&patches), "{header}");
        let last: Vec<&str> = file.lines().rev().take(2).collect();
        let failed =
            "{\"failed\":{\"phase\":\"read_back\",\"key\":8,\"why\":\"miss\",\"offset\":null}}";
        assert_eq!(last[0], failed);
        assert!(
            last[1].starts_with("{\"phase\":\"read_back\",\"begin_us\":"),
            "{}",
            last[1]
        );
    }
}

/// An output that takes no byte.
struct Shut;

impl io::Write for Shut {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("shut"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Status 1 is every other end. Under `load` a read-back that is a hit of other bytes stays at
/// 1: the fill of key 8 is published and stores nothing, so its read-back is a complete get of
/// no byte, which differs from the key's content at offset 0. And a run whose lines the output
/// does not take ends at 1 with the output's word, though its samples file closed and the run
/// itself ended at 0. A program
/// that ended every stop under `load` at 0, every stop of the read-back, or that dropped the
/// result of the lines' write, fails.
#[test]
fn under_load_another_stop_and_a_line_not_written_whole_each_end_at_status_1() {
    let dir = scratch("other");
    let samples = dir.0.join("samples");
    let double = serving(&[Some(true)]);
    let published = Step::End((Outcome::Published, None, Some(0), None));
    let empty = Step::End((Outcome::Complete, None, Some(0), None));
    (double.0.borrow_mut().script).insert(8, [Step::Store, published, empty].into());
    let (_, ended) = ran(double, &ordered(true, &samples), None);
    let said = "the run stopped in read_back at the GET of key 8: differs at offset 0";
    assert_eq!(ended, (1, Some(said.to_owned())));
    fs::remove_file(&samples).expect("the run created its samples file");

    let (lines, ended) = ran(serving(&[Some(true)]), &ordered(false, &samples), None);
    assert_eq!(ended, (0, None));
    let said = "a line is not written whole: shut".to_owned();
    assert_eq!(printed(&lines, ended, &mut Shut), (1, Some(said)));
}

/// Under `load` a read-back of other bytes ends the run at status 1 also where a read-back of
/// its turn is no hit. The plan's concurrency is 2, so the read-backs of keys 8 and 9, the
/// tape's first two new keys, are admitted in one pass and decided in one turn, key 8's
/// first. One of the two misses; the fill of the other is published and stores nothing, so
/// its read-back is a complete get of no byte, which differs from the key's content at offset
/// 0. Whichever key holds which fault, the run's sentence and the file's failed line are the
/// differing key's, at status 1. A driver that keeps the first stop of a turn ends the run
/// with the miss of key 8 ahead of the other bytes of key 9, at status 0, as the exercise's
/// own end.
#[test]
fn under_load_a_read_back_of_other_bytes_ends_at_status_1_whatever_misses_in_its_turn() {
    let dir = scratch("outranked");
    for (missed, wrong) in [(8, 9), (9, 8)] {
        let samples = dir.0.join(format!("samples-{wrong}"));
        let double = serving(&[Some(true)]);
        let missing = Step::End((Outcome::Missing, None, Some(0), None));
        let published = Step::End((Outcome::Published, None, Some(0), None));
        let empty = Step::End((Outcome::Complete, None, Some(0), None));
        {
            let script = &mut double.0.borrow_mut().script;
            script.insert(missed, [Step::Store, Step::Store, missing].into());
            script.insert(wrong, [Step::Store, published, empty].into());
        }
        let (_, ended) = ran(double, &ordered(true, &samples), None);
        let said =
            format!("the run stopped in read_back at the GET of key {wrong}: differs at offset 0");
        assert_eq!(ended, (1, Some(said)), "a miss of key {missed}");
        let file = fs::read_to_string(&samples).expect("the run created its samples file");
        let failed = format!(
            "{{\"failed\":{{\"phase\":\"read_back\",\"key\":{wrong},\"why\":\"differs\",\"offset\":0}}}}"
        );
        assert_eq!(file.lines().last(), Some(&failed[..]));
    }
}

/// A run's sentence that the error stream does not take leaves no status 0. Under `load` a
/// read-back that is no hit ends at 0 with the driver's sentence, which is the one word of
/// that stop: on a stream that takes it the status stays 0 and the stream holds the program's
/// name, the sentence and a line's end, and on a stream that takes no byte the status is 1.
/// Status 1 and status 2 stay as they are on such a stream, and a run with no sentence writes
/// nothing, so it ends at 0 there too. A program that dropped the result of the sentence's
/// write ends the lost stop at 0; one that turned every status into 1 on such a stream, or
/// failed a run that has no sentence, fails as well.
#[test]
fn a_sentence_the_error_stream_does_not_take_leaves_no_status_0() {
    let said = || Some("the run stopped in read_back at the GET of key 8: miss".to_owned());
    let mut taken = Vec::new();
    assert_eq!(closed((0, said()), &mut taken), 0);
    let line = "kestrike-end-to-end: the run stopped in read_back at the GET of key 8: miss\n";
    assert_eq!(String::from_utf8(taken).as_deref(), Ok(line));
    let shut = [0, 1, 2].map(|status| closed((status, said()), &mut Shut));
    assert_eq!(shut, [1, 1, 2]);
    assert_eq!(closed((0, None), &mut Shut), 0);
}

/// A CONTAINED CLIENT KEEPS ITS PROCESS, by rows written out here. Of a start's refusals, a
/// refused configuration, a second start and a refused stage each end at status 2, and a
/// contained start keeps the process, whether it names a held stage or none. Of a stop's
/// reports, one whose release ran to its end ends at the status the run left, 0 or 1. One
/// whose release a stage held ends the process as well, at that status or at 1, whichever is
/// higher: at 1 behind a run that left 0 or 1 and at 2 behind one that left 2. The rows hold
/// a release held behind the registration's undo, where the port's stop is proven, and one
/// held at the undo itself, which shows no such stop and reads `Contained`. The sentence of
/// each names its held stage in the library's word for it and nothing else of the report,
/// and no other report has a sentence here. A report
/// that holds no release keeps the process at either status. Each stay carries its sentence,
/// which gives the reason in the runtime's words: no release is known to have run, and the
/// process stays until the host or the device is confirmed contained from outside.
///
/// The plant is the program as it stood ahead of the runtime's notice: it reads no member of a
/// report and no kind of a refusal, so the run's status follows every stop and status 2 every
/// refused start. It differs from the rows at the four that stay, at the held release of a
/// run that left 0 and at no other, so a program that dropped the stop's report unread, took
/// a contained start for a refused one or ended a held release at a run's status 0 fails,
/// and so does one that ended every held release at 1, by the row of a run that left 2.
#[test]
fn a_contained_start_and_a_stop_that_returns_no_release_keep_the_process() {
    use Behind::{Ends, Stays};
    const START: &str = "the hosted client's start was contained: no release is known to have \
                         run, and the process stays until the host or the device is confirmed \
                         contained from outside";
    const STOP: &str = "the hosted client's stop returned on a containment's notice: no release \
                        is known to have run, and the process stays until the host or the device \
                        is confirmed contained from outside";
    let ran = [
        ReleaseStage::PortBack,
        ReleaseStage::CallerStop,
        ReleaseStage::PortStop,
        ReleaseStage::ReceivePool,
        ReleaseStage::HeaderPool,
        ReleaseStage::PayloadPool,
        ReleaseStage::Undo,
        ReleaseStage::PortClose,
        ReleaseStage::CallerDetach,
        ReleaseStage::EnvironmentFinish,
        ReleaseStage::ViewDrop,
        ReleaseStage::ArenaRelease,
    ];
    let whole = ReleaseReport {
        stages: ran.to_vec(),
    };
    // The environment refused to finish: the undo ran behind the port's stop.
    let behind_the_undo = Held {
        stage: ReleaseStage::EnvironmentFinish,
        cause: Cause::Registered(1),
        ran: ran[..9].to_vec(),
    };
    // The teardown watchdog did not start: the release is held at the undo itself.
    let at_the_undo = Held {
        stage: ReleaseStage::Undo,
        cause: Cause::Watchdog(io::ErrorKind::WouldBlock),
        ran: ran[..6].to_vec(),
    };
    let stage = StageRefusal {
        stage: Stage::Thread,
        cause: Failure::Spawn(io::ErrorKind::WouldBlock),
        release: Ok(ReleaseReport::default()),
        times: Vec::new(),
    };
    let refusals = [
        (StartError::Config(ConfigError::Recovery), Ends(2)),
        (StartError::Started, Ends(2)),
        (StartError::Stage(Box::new(stage)), Ends(2)),
        (StartError::Contained { held: Vec::new() }, Stays(START)),
        (
            StartError::Contained {
                held: vec![kestrike::native::Stage::Arena],
            },
            Stays(START),
        ),
    ];
    let stops = [
        (Outcome::Stopped, Some(Ok(whole.clone())), 0, Ends(0)),
        (Outcome::Stopped, Some(Ok(whole)), 1, Ends(1)),
        (Outcome::Stopped, Some(Err(behind_the_undo)), 0, Ends(1)),
        (
            Outcome::Contained,
            Some(Err(at_the_undo.clone())),
            1,
            Ends(1),
        ),
        (Outcome::Contained, Some(Err(at_the_undo)), 2, Ends(2)),
        (Outcome::Contained, None, 0, Stays(STOP)),
        (Outcome::Contained, None, 1, Stays(STOP)),
    ];
    let stops = stops
        .map(|(outcome, release, status, then)| (StopReport { outcome, release }, status, then));
    // The decision `decide` gives for each row, the refusals' ahead of the reports'.
    let decided = |decide: fn(Result<(&StopReport, u8), &StartError>) -> Behind| {
        let refused = refusals.iter().map(|(refused, _)| decide(Err(refused)));
        let stopped = stops
            .iter()
            .map(|(report, status, _)| decide(Ok((report, *status))));
        refused.chain(stopped).collect::<Vec<Behind>>()
    };
    let rows = (refusals.iter().map(|(_, then)| then)).chain(stops.iter().map(|(.., then)| then));
    let rows: Vec<&Behind> = rows.collect();
    assert_eq!(decided(behind).iter().collect::<Vec<_>>(), rows);
    let unread = |client: Result<(&StopReport, u8), &StartError>| match client {
        Ok((_, status)) => Ends(status),
        Err(_) => Ends(2),
    };
    let planted = decided(unread);
    let differs = (0..rows.len()).filter(|&row| planted[row] != *rows[row]);
    assert_eq!(differs.collect::<Vec<usize>>(), [3, 4, 7, 10, 11]);
    // The sentence of each report: of a held release alone, with its stage.
    let said: Vec<Option<String>> = stops.iter().map(|(report, ..)| held_at(report)).collect();
    let at = |stage: &str| {
        Some(format!(
            "the hosted client's stop held its release at the stage {stage}"
        ))
    };
    let undo = at("Undo");
    let sentences = [
        None,
        None,
        at("EnvironmentFinish"),
        undo.clone(),
        undo,
        None,
        None,
    ];
    assert_eq!(said, sentences);
}

/// A client whose stop holds its release at the environment's finish, behind a proven stop of
/// its port.
struct Holding(Double);

impl Running for Holding {
    type Handle = Double;

    fn handle(&self) -> Double {
        self.0.clone()
    }

    fn stop(self) -> StopReport {
        self.0.0.borrow_mut().stopped = true;
        let held = Held {
            stage: ReleaseStage::EnvironmentFinish,
            cause: Cause::Registered(1),
            ran: vec![ReleaseStage::PortBack, ReleaseStage::PortStop],
        };
        StopReport {
            outcome: Outcome::Stopped,
            release: Some(Err(held)),
        }
    }
}

/// A stop that held its release is said once and ends the program at status 1: the body runs
/// the fixture's tape to a closed samples file, at the run's status 0 with no sentence, over
/// a client whose stop then holds its release. The error stream holds the one sentence of
/// that stage, under the program's name, and the lines of the run end with the file's digest
/// as behind any run that closed. A body that ended at the run's status ends this one at 0,
/// and one that said nothing leaves the error stream empty.
#[test]
fn a_stop_that_held_its_release_is_said_once_and_ends_at_status_1() {
    let dir = scratch("held");
    let words = worded(&dir.0, "measure");
    let double = serving(&[Some(true)]);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let ended = run(
        &words,
        |_, _, _| panic!("the words hold no version word"),
        || Ok(true),
        || Ok(()),
        || Ok(()),
        |_| Ok(Holding(double.clone())),
        &mut out,
        &mut err,
    );
    assert_eq!(ended, Behind::Ends(1));
    assert!(double.0.borrow().stopped, "the client is stopped");
    let said = "kestrike-end-to-end: the hosted client's stop held its release at the stage \
                EnvironmentFinish\n";
    assert_eq!(String::from_utf8(err).as_deref(), Ok(said));
    let printed = String::from_utf8(out).expect("the lines are text");
    assert!(printed.contains("\nsamples_sha256 "), "{printed}");
}

/// NO KEY IN A CORE FILE: the program's entry sets the core limit ahead of its read of the
/// settings file, which holds the credential. The settings file of this case stands only once
/// the entry's bound has run, which writes it: the entry reads its order behind a bound that
/// set the limit, with no line, and behind one that found a hard limit of zero, with the
/// library's warning under the program's name. A bound that is refused ends the entry at
/// status 2 with the limit's sentence, though no settings file stands for a read to fail on.
/// An entry that read its settings ahead of the bound or called none finds no file; one that
/// went on behind a refused bound, stopped at a hard limit of zero or wrote no warning fails
/// its row.
#[test]
fn the_entry_bounds_the_core_file_ahead_of_the_read_of_the_settings_file() {
    let dir = scratch("core");
    let path = |name: &str| dir.0.join(name).display().to_string();
    let (plan, tape, settings) = (path("plan"), path("tape"), path("settings"));
    fs::write(&plan, PLAN).expect("the plan's file");
    fs::write(&tape, TAPE).expect("the tape's file");
    let lines = LINES.map(|(name, value)| match name {
        "plan" => (name, &plan[..]),
        "tape" => (name, &tape[..]),
        _ => (name, value),
    });
    let words = ["measure", &settings].map(OsString::from);
    let client = || Ok(pair(DIGESTS[0], DIGESTS[1]));
    let stays = kestrike::soak::CORE_AT_ZERO;
    let warning = format!("kestrike-end-to-end: the core limit: {stays}\n");
    for (set, warned) in [(true, String::new()), (false, warning)] {
        assert!(!Path::new(&settings).exists(), "premise: no settings file");
        let bound = || fs::write(&settings, text(&lines)).map(|()| set);
        let mut err = Vec::new();
        let refused = entered(bound, &words, client(), &mut err).err();
        assert_eq!(refused, None, "the limit is set: {set}");
        assert_eq!(String::from_utf8(err), Ok(warned));
        fs::remove_file(&settings).expect("the bound wrote the settings file");
    }
    let bound = || Err(io::Error::other("refused"));
    let mut err = Vec::new();
    let refused = entered(bound, &words, client(), &mut err).err();
    let said = "the core limit: refused".to_owned();
    assert_eq!((refused, err), (Some((2, Some(said))), Vec::new()));
}

/// A fault of a file that the settings file names is told by the setting and the system's
/// word, and never by the path, which is a value of the file that holds the credential: here
/// the key's own digits stand on the line of `plan`, of `tape` and, as a directory, of
/// `samples`, where no file stands. A plan that is read and refused, the settings file under
/// its own path, is told by the setting and the plan reader's word. A program that named such
/// a fault by the path it was given, as it names the settings file that its words give,
/// writes the credential into its sentence.
#[test]
fn a_fault_of_a_file_the_settings_name_is_told_by_its_setting_and_never_by_its_path() {
    let dir = scratch("paths");
    let path = |name: &str| dir.0.join(name).display().to_string();
    let (plan, settings) = (path("plan"), path("settings"));
    fs::write(&plan, PLAN).expect("the plan's file");
    let key = LINES.iter().find(|(name, _)| *name == "key");
    let key = key.expect("the key's line").1;
    // The system's word for a path whose file or directory does not stand, ENOENT.
    let absent = io::Error::from_raw_os_error(2);
    let written = |plan: &str, tape: &str| {
        let lines = LINES.map(|(name, value)| match name {
            "plan" => (name, plan),
            "tape" => (name, tape),
            _ => (name, value),
        });
        text(&lines)
    };
    let read = |text: &str| {
        fs::write(&settings, text).expect("the settings file");
        let words = ["measure", &settings].map(OsString::from);
        order(&words, pair(DIGESTS[0], DIGESTS[1])).err()
    };
    let unread = |setting: &str| format!("the file of the setting {setting} is not read: {absent}");
    let mut sentences = Vec::new();
    sentences.push((read(&written(key, "/run/tape")), unread("plan")));
    sentences.push((read(&written(&plan, key)), unread("tape")));
    let own = written(&settings, key);
    let reason = Plan::read(&own).err();
    let reason = reason.expect("premise: a settings file is no plan");
    let refused = format!("the file of the setting plan: {reason}");
    sentences.push((read(&own), refused));
    let samples = Path::new(key).join("samples");
    let (_, (status, said)) = ran(serving(&[Some(true)]), &ordered(false, &samples), None);
    assert_eq!(status, 2);
    let uncreated = format!("the file of the setting samples is not created: {absent}");
    sentences.push((said, uncreated));
    for (said, expected) in sentences {
        assert!(!expected.contains(key) && !expected.contains(&settings));
        assert_eq!(said, Some(expected));
    }
}

/// The program's words: `measure` or `load`, the settings file, and two further words or
/// none, the owner's pair. The header states no pair for the owner where the words give none.
/// Words outside that form, a digest out of its form, a file that is not read and a count of
/// the adapter's slots under the plan's concurrency of 2, zero among them, are each refused
/// ahead of any start.
#[test]
fn the_words_name_the_run_and_the_owner_s_pair_and_a_fault_of_them_is_refused() {
    let dir = scratch("words");
    let path = |name: &str| dir.0.join(name).display().to_string();
    let (plan, tape, settings) = (path("plan"), path("tape"), path("settings"));
    fs::write(&plan, PLAN).expect("the plan's file");
    fs::write(&tape, TAPE).expect("the tape's file");
    let written = |slots: &'static str| {
        let lines = LINES.map(|(name, value)| match name {
            "plan" => (name, &plan[..]),
            "tape" => (name, &tape[..]),
            "adapter_slots" => (name, slots),
            _ => (name, value),
        });
        fs::write(&settings, text(&lines)).expect("the settings file");
    };
    let read = |words: &[&str]| {
        let words: Vec<OsString> = words.iter().map(OsString::from).collect();
        order(&words, pair(DIGESTS[0], DIGESTS[1]))
    };
    // The plan's concurrency is 2, and two slots hold it.
    written("2");
    let run = read(&["measure", &settings]).expect("the words of a run");
    assert!(!run.load && run.patches.owner.is_none());
    assert_eq!(run.settings.samples, Path::new("/run/samples"));
    let run = read(&["load", &settings, DIGESTS[2], DIGESTS[3]]).expect("the words of a run");
    assert!(run.load && run.patches.owner == Some(pair(DIGESTS[2], DIGESTS[3])));
    assert!(run.patches.client == pair(DIGESTS[0], DIGESTS[1]));
    let usage = |words: &[&str]| {
        let refused = read(words).err().unwrap_or_default();
        refused.starts_with("usage: kestrike-end-to-end measure SETTINGS")
    };
    assert!(usage(&[]) && usage(&["measure"]) && usage(&["dry", &settings]));
    assert!(usage(&["load", &settings, DIGESTS[2]]));
    assert!(usage(&[
        "load", &settings, DIGESTS[2], DIGESTS[3], DIGESTS[0]
    ]));
    let refused = |words: &[&str]| read(words).err();
    let digits = "install is not 64 lowercase hexadecimal digits".to_owned();
    assert_eq!(
        refused(&["measure", &settings, "abab", DIGESTS[3]]),
        Some(digits)
    );
    let absent = refused(&["measure", &path("absent")]).unwrap_or_default();
    assert!(absent.starts_with(&path("absent")), "{absent}");
    for slots in ["1", "0"] {
        written(slots);
        let under = format!("adapter_slots is {slots}, under the plan's concurrency of 2");
        assert_eq!(refused(&["measure", &settings]), Some(under));
    }
}

/// The SHA-256 of the samples file that a run of the fixture's tape over [`serving`] writes
/// where nothing answers the driver's asks of the volume's page, taken of the program as it
/// stood ahead of the setting `page_command`, in a build with debug assertions.
const UNASKED_SHA256: &str = "fd225fb6838af8001d4d9b8765afb88b3883dc5051a775955401171cce00cd94";

/// The SHA-256 of `file`, the text of a samples file, with the header's word on debug
/// assertions read as `true`, the word [`UNASKED_SHA256`] was taken under.
fn digest(file: &str) -> String {
    let (stated, debug) = ("\"debug_assertions\":false}", "\"debug_assertions\":true}");
    let digest = Sha256::digest(file.replacen(stated, debug, 1));
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Without `page_command` a run writes the bytes it wrote ahead of the setting: the file of
/// the fixture's tape over the double has the digest taken of the earlier program. A program
/// that stated the setting in the header, asked a page of a run with no child or wrote a line
/// for a reading that nothing gave fails.
#[test]
fn without_page_command_a_run_writes_the_bytes_it_wrote_ahead_of_the_setting() {
    let dir = scratch("unasked");
    let samples = dir.0.join("samples");
    let double = serving(&[Some(true)]);
    let (_, ended) = ran(double, &ordered(false, &samples), None);
    assert_eq!(ended, (0, None));
    let file = fs::read_to_string(&samples).expect("the run created its samples file");
    assert_eq!(digest(&file), UNASKED_SHA256);
}

/// `page_command` leads to a regular file with an execute bit, or the entry refuses the run
/// at status 2, ahead of the client's start and of any child, by the setting and never by the
/// path: here the key's own digits name the directory of each path. A path that leads to no
/// file is told with the system's word, as a plan that is not read is, and a directory and a
/// file with no execute bit as no file to run. A program that took such a path, to fail at
/// its child, or that named the fault by the path fails.
#[test]
fn a_page_command_that_leads_to_no_file_to_run_is_refused_by_its_setting_at_status_2() {
    let dir = scratch("command");
    let key = LINES.iter().find(|(name, _)| *name == "key");
    let key = key.expect("the key's line").1;
    let held = dir.0.join(key);
    fs::create_dir(&held).expect("the directory of the case's paths");
    let path = |name: &str| held.join(name).display().to_string();
    let (plan, tape, settings) = (path("plan"), path("tape"), path("settings"));
    fs::write(&plan, PLAN).expect("the plan's file");
    fs::write(&tape, TAPE).expect("the tape's file");
    for (name, mode) in [("plain", 0o644), ("runs", 0o755)] {
        fs::write(path(name), "#!/bin/sh\n").expect("a file of the case");
        let mode = Permissions::from_mode(mode);
        fs::set_permissions(path(name), mode).expect("the file's mode");
    }
    let read = |command: &str| {
        let lines = LINES.map(|(name, value)| match name {
            "plan" => (name, &plan[..]),
            "tape" => (name, &tape[..]),
            _ => (name, value),
        });
        let text = format!("{}page_command {command}\n", text(&lines));
        fs::write(&settings, text).expect("the settings file");
        let words = ["measure", &settings].map(OsString::from);
        let client = Ok(pair(DIGESTS[0], DIGESTS[1]));
        entered(|| Ok(true), &words, client, &mut Vec::new()).err()
    };
    // The system's word for a path whose file does not stand, ENOENT.
    let absent = io::Error::from_raw_os_error(2);
    let unread = format!("the file of the setting page_command is not read: {absent}");
    let unfit = "the file of the setting page_command: no regular file with an execute bit";
    for (command, said) in [
        (path("absent"), unread),
        (path(""), unfit.to_owned()),
        (path("plain"), unfit.to_owned()),
    ] {
        assert!(!said.contains(key), "{said}");
        assert_eq!(read(&command), Some((2, Some(said))));
    }
    assert_eq!(read(&path("runs")), None);
}

/// NO PROCESS BEHIND THE START: with no `page_command` the program's starts make no child.
/// With one, the client's start finds both children waiting, one of each edge, and the
/// command has not run; the children that no ask reached end at their drop. A start that is
/// refused and one that unwinds each leave no child at the return: as the drop, the refusal
/// and the unwinding each return, the system holds no entry of a child that the start saw, a
/// zombie's among them. The call that sets the signals of a refused write ignored finds both
/// children as well, and its refusal ends the run at status 2 with the system's word: both
/// children have ended at the return, neither command has run and no start is called. A
/// child that is not made ends the run at status 2 with the setting's
/// name and the system's word, here for a path longer than one word of a command line, and
/// calls neither. A program that started its client first, kept a child across a refused
/// start, killed a child and left it unreaped or named the path fails, and so does one that
/// set the signals ignored ahead of its children or started its client behind a refusal of
/// that call.
#[test]
fn the_children_start_ahead_of_the_client_and_none_outlives_a_start_that_fails() {
    let dir = scratch("started");
    let command = command(&dir.0, "exit 0", "exit 0");
    let mut order = ordered(false, &dir.0.join("samples"));
    assert!(matches!(
        started(&order, || Ok(()), |_| Ok(())),
        Ok(((), None))
    ));
    order.settings.page_command = Some(command.clone());
    let Ok((born, children)) = started(&order, || Ok(()), |_| Ok(living(&dir.0))) else {
        panic!("the children and the client start");
    };
    let edges: Vec<&str> = born.iter().map(|child| &child.words[4][..]).collect();
    assert_eq!(
        BTreeSet::from_iter(edges),
        BTreeSet::from(["close", "open"])
    );
    assert!(born.len() == 2 && children.is_some() && runs(&command).is_empty());
    drop(children);
    assert!(gone(&born) && living(&dir.0).is_empty(), "{born:?}");

    let mut born = Vec::new();
    let refused = started(
        &order,
        || Ok(()),
        |_| -> Result<(), StartError> {
            born = living(&dir.0);
            Err(StartError::Started)
        },
    );
    assert!(gone(&born) && living(&dir.0).is_empty(), "{born:?}");
    assert!(matches!(
        refused,
        Err(Unstarted::Client(StartError::Started))
    ));
    assert_eq!(born.len(), 2);
    let mut born = Vec::new();
    let unwinds = |_| -> Result<(), StartError> {
        born = living(&dir.0);
        panic!("the start unwinds")
    };
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        started(&order, || Ok(()), unwinds).is_ok()
    }));
    assert!(gone(&born) && living(&dir.0).is_empty(), "{born:?}");
    assert!(unwound.is_err() && born.len() == 2);

    // The signals of a refused write: the call stands behind both children, and its refusal
    // ends them and calls no start.
    let mut born = Vec::new();
    let unset = started(
        &order,
        || {
            born = living(&dir.0);
            Err(io::Error::other("refused"))
        },
        |_| -> Result<(), StartError> { panic!("no client is started") },
    );
    assert!(gone(&born) && living(&dir.0).is_empty(), "{born:?}");
    let said = "the write signals: refused";
    assert!(matches!(unset, Err(Unstarted::Signals((2, Some(reason)))) if reason == said));
    assert!(born.len() == 2 && runs(&command).is_empty());

    // One word of a command line holds at most 32 pages, and a page at most 64 KiB.
    let long = format!("{}/{}", dir.0.display(), "k".repeat(4 << 20));
    order.settings.page_command = Some(PathBuf::from(long));
    let unmade = started(
        &order,
        || -> io::Result<()> { panic!("no signal is set ignored") },
        |_| -> Result<(), StartError> { panic!("no client is started") },
    );
    // The system's word for a list of words that is too long, E2BIG.
    let said = format!(
        "page_command did not start: {}",
        io::Error::from_raw_os_error(7)
    );
    assert!(matches!(unmade, Err(Unstarted::Children((2, Some(reason)))) if reason == said));
    assert!(living(&dir.0).is_empty());
}

/// The children of `command` for the fixture's run, an ask of which waits `wait_us`, and the
/// two as the system shows them.
fn waiting(dir: &CaseDirectory, command: &Path, wait_us: u64) -> (Children, Born) {
    let started = Children::start(command, "end-to-end-double", wait_us);
    (started.expect("the children start"), living(&dir.0))
}

/// The children of a case as [`living`] found them.
type Born = Vec<Shown>;

/// Ends the child of `edge` among `born`, so that its ask writes no line.
fn unasked(born: &Born, edge: &str) {
    let child = born.iter().find(|child| child.words[4] == edge);
    killed(child.expect("the edge's child").pid);
}

/// Holds the clock of `double` at the two asks of a run with the children of `command`. The
/// driver asks the open behind its sixth read of the counters, the read-back's last, and
/// the close behind its eighth, the saturation's last, and waits on the clock nowhere
/// between such a read and its ask. From each of those reads the clock stands still until
/// the command's line of that edge stands in the file of its runs. So the wait of an ask
/// begins to pass only once its command runs, and a short wait does not pass ahead of the
/// command on a host that runs the child late. An ask that writes no line reads no clock.
fn held(double: &Double, command: &Path) {
    let command = command.to_owned();
    let unentered = move |taken| {
        let edge = match taken {
            6 => "open ",
            8 => "close ",
            _ => return false,
        };
        !runs(&command).lines().any(|line| line.starts_with(edge))
    };
    double.0.borrow_mut().held = Some(Box::new(unentered));
}

/// A run of the fixture's tape over `double` with the children of `command`, the clock held
/// at each ask as [`held`] holds it: how the run ended, what it printed and its samples
/// file. NO CHILD OUTLIVES ITS RUN: as the run returns, the system holds no entry of a
/// child of `born`, a zombie's among them.
fn asked(
    dir: &CaseDirectory,
    command: &Path,
    (children, born): (Children, Born),
    double: Double,
    load: bool,
) -> (Ended, String, String) {
    let samples = dir.0.join("samples");
    held(&double, command);
    let (lines, ended) = ran(double, &ordered(load, &samples), Some(children));
    assert!(gone(&born), "{born:?}");
    let file = fs::read_to_string(&samples).unwrap_or_default();
    (ended, lines, file)
}

/// A run's exit status with its sentence, as the program's `Ended`.
type Ended = (u8, Option<String>);

/// `bytes` without `group`, which stands in them at one place, and that place.
fn without(bytes: &[u8], group: &[u8]) -> (Vec<u8>, usize) {
    let last = bytes.len().saturating_sub(group.len());
    let stands = |at: &usize| bytes[*at..].starts_with(group);
    let places: Vec<usize> = (0..=last).filter(stands).collect();
    let [at] = places[..] else {
        panic!("the group stands at {} places", places.len());
    };
    ([&bytes[..at], &bytes[at + group.len()..]].concat(), at)
}

/// With `page_command` a run writes the command's two answers around its saturation span and
/// no other byte, for a close that gave no page and for one that returned a page. The bytes
/// of the open's three lines, each with its line feed, stand in the file once, directly
/// ahead of the span's opening line, line 61 of the file with no group, and the bytes of the
/// close's lines once, directly ahead of the file's last line, which is directly behind the
/// span's closing line; the file without those bytes has the digest of a run with no
/// setting. The wait of the open reads the double's clock, which steps 250 at each reading.
/// A run with no setting reads the span's begin at 992,500 past its zero, the double's third
/// reading, 750: that is the reading 993,250, one behind the seventh snapshot, so the case
/// sets the clock to 993,000 at that snapshot. Each command ran once, the open's first. An
/// adapter that kept the provided answer, wrote a group inside the span's two lines, ended a
/// line of a group with another byte than the line feed alone, as a carriage return ahead of
/// it, or stated the setting in the header fails.
#[test]
fn a_run_with_both_answers_writes_the_two_groups_around_its_span_and_no_other_byte() {
    for close in [&CLOSE[..], &CLOSE_PAGE[..]] {
        let dir = scratch("answered");
        let command = command(&dir.0, &answers(&OPEN), &answers(close));
        let double = serving(&[Some(true)]);
        double.0.borrow_mut().set = Some((6, 993_000));
        let started = waiting(&dir, &command, WAIT_US);
        let (ended, _, file) = asked(&dir, &command, started, double, false);
        assert_eq!(ended, (0, None));
        let words = "open end-to-end-double\nclose end-to-end-double\n";
        assert_eq!(runs(&command), words);
        let group =
            |lines: &[&str]| -> String { lines.iter().map(|line| format!("{line}\n")).collect() };
        let (open, close) = (group(&OPEN), group(close));
        let (rest, closed) = without(file.as_bytes(), close.as_bytes());
        let (rest, opened) = without(&rest, open.as_bytes());
        let rest = String::from_utf8(rest).expect("the rest is text");
        assert_eq!(digest(&rest), UNASKED_SHA256);
        // Where each line of the file with no group begins.
        let mut begins = vec![0];
        for line in rest.split_inclusive('\n') {
            begins.push(begins[begins.len() - 1] + line.len());
        }
        let last = begins[begins.len() - 2];
        assert_eq!((opened, closed), (begins[60], open.len() + last));
        assert!(living(&dir.0).is_empty());
    }
}

/// AN OPEN IS ANSWERED OR STOPS: an open with no answer, for each of the four reasons and
/// under `load` as well, ends the run at status 1 with the reason in the place of the
/// driver's sentence. The file ends with the read-back's closing line, the program prints
/// the `statuses` lines of `load` and `steady` and no digest, the close's command never ran,
/// and no child is left, the command that passed its wait among them. An adapter that
/// wrote a line for the open and went on into the span, or that asked the close, fails.
#[test]
fn an_open_with_no_answer_stops_the_run_ahead_of_its_saturation_span_at_status_1() {
    let status = "page_command ended with another status than 0";
    for (does, wait_us, load, reason) in [
        ("exit 3", WAIT_US, false, status),
        ("exit 3", WAIT_US, true, status),
        (
            "while :; do :; done",
            5_000,
            false,
            "page_command passed its wait",
        ),
        (
            "printf 'x\\n'",
            WAIT_US,
            false,
            "page_command answered outside the form",
        ),
        ("exit 0", WAIT_US, false, "page_command took no ask"),
    ] {
        let dir = scratch("unopened");
        let command = command(&dir.0, does, &answers(&CLOSE));
        let started = waiting(&dir, &command, wait_us);
        let dead = reason == "page_command took no ask";
        if dead {
            unasked(&started.1, "open");
        }
        let (ended, out, file) = asked(&dir, &command, started, serving(&[Some(true)]), load);
        let said = format!("the run stopped ahead of saturation: {reason}");
        assert_eq!(ended, (1, Some(said)), "{does}");
        assert_eq!(out, "statuses load {}\nstatuses steady {}\n", "{does}");
        let last = file.lines().last().unwrap_or_default();
        let closing = "{\"phase\":\"read_back\",\"end_us\":";
        assert!(last.starts_with(closing), "{does}: {last}");
        let words = if dead { "" } else { "open end-to-end-double\n" };
        assert_eq!(runs(&command), words, "{does}");
        assert!(living(&dir.0).is_empty(), "{does}");
    }
}

/// An open that says why it gave no page is an answer in the form: for each of the five
/// states the one line stands directly ahead of the span's opening line, the close's line
/// behind its closing line, and the run closes at status 0. An adapter that stopped the run
/// at a reading that gave none, or took a state out of the closed set, fails.
#[test]
fn an_open_that_says_why_it_gave_no_page_is_written_and_the_run_goes_on() {
    for state in ["unanswered", "out-of-sequence", "unasked", "lost", "failed"] {
        let dir = scratch("pageless");
        let line = format!(r#"{{"page":"open","state":"{state}","failed":"no page"}}"#);
        let command = command(&dir.0, &answers(&[&line]), &answers(&CLOSE));
        let started = waiting(&dir, &command, WAIT_US);
        let (ended, _, file) = asked(&dir, &command, started, serving(&[Some(true)]), false);
        assert_eq!(ended, (0, None), "{state}");
        let lines: Vec<&str> = file.lines().collect();
        assert_eq!([lines[60], lines[lines.len() - 2]], [&line[..], CLOSE[0]]);
    }
}

/// A close with no answer is written as the one line of a reading that gave none, of the
/// state `unanswered` with the reason, each line written out here, directly behind the
/// span's closing line; the run closes at status 0 and prints its digest, and no child is
/// left. An adapter that stopped the run at the close, wrote no line or left the reason out
/// fails.
#[test]
fn a_close_with_no_answer_is_written_as_one_line_unanswered_and_the_run_closes() {
    for (does, wait_us, line) in [
        (
            "exit 3",
            WAIT_US,
            r#"{"page":"close","state":"unanswered","failed":"page_command ended with another status than 0"}"#,
        ),
        (
            "while :; do :; done",
            250_000,
            r#"{"page":"close","state":"unanswered","failed":"page_command passed its wait"}"#,
        ),
        (
            "printf 'x\\n'",
            WAIT_US,
            r#"{"page":"close","state":"unanswered","failed":"page_command answered outside the form"}"#,
        ),
        (
            "exit 0",
            WAIT_US,
            r#"{"page":"close","state":"unanswered","failed":"page_command took no ask"}"#,
        ),
    ] {
        let dir = scratch("unclosed");
        let command = command(&dir.0, &answers(&OPEN), does);
        let started = waiting(&dir, &command, wait_us);
        if line.contains("took no ask") {
            unasked(&started.1, "close");
        }
        let (ended, out, file) = asked(&dir, &command, started, serving(&[Some(true)]), false);
        assert_eq!(ended, (0, None), "{does}");
        let lines: Vec<&str> = file.lines().collect();
        assert_eq!(lines[lines.len() - 2], line);
        assert!(out.contains("\nsamples_sha256 "), "{does}: {out}");
        assert!(living(&dir.0).is_empty(), "{does}");
    }
}

/// NO CHILD OUTLIVES ITS RUN: behind a run that found no session, at status 2, and behind a
/// run that the driver stopped at a read-back, with the driver's own sentence, no child is
/// left and no command ran. A run that kept its children past its end fails.
#[test]
fn no_child_outlives_a_run_with_no_session_or_a_run_stopped_at_a_read_back() {
    for (active, status) in [(false, 2), (true, 1)] {
        let dir = scratch("ended");
        let command = command(&dir.0, &answers(&OPEN), &answers(&CLOSE));
        let started = waiting(&dir, &command, WAIT_US);
        assert_eq!(started.1.len(), 2);
        let double = serving(&[Some(active)]);
        let missing = Step::End((Outcome::Missing, None, Some(0), None));
        (double.0.borrow_mut().script).insert(8, [Step::Store, Step::Store, missing].into());
        let (ended, ..) = asked(&dir, &command, started, double, false);
        let stopped = "the run stopped in read_back at the GET of key 8: miss";
        assert!(ended.0 == status && (!active || ended.1.as_deref() == Some(stopped)));
        assert!(living(&dir.0).is_empty() && runs(&command).is_empty());
    }
}

/// AN OPEN IS ANSWERED OR STOPS, the stop's sentence: the reason of an open with no answer
/// stands in the place of the driver's sentence on an answer of no line, and of no other.
/// Behind that answer the driver flushes the samples file, and where the flush fails the
/// run's stop is the write's: its sentence names the file's fault, with the system's word,
/// and not the page's reason. With no open that went unanswered, the driver's stop on its
/// client's interface keeps its own sentence as well. A program that gave the open's reason
/// for every stop behind an open with no answer names the page for a fault of the file.
#[test]
fn the_reason_of_an_open_with_no_answer_stands_for_the_driver_s_stop_on_it_alone() {
    let reason = Some("page_command passed its wait");
    let broke = Stop::Client("an answer of no line");
    let unwritten = Stop::Write(io::Error::other("refused"));
    let said = [
        sentence(&broke, reason),
        sentence(&unwritten, reason),
        sentence(&broke, None),
    ];
    let expected = [
        "the run stopped ahead of saturation: page_command passed its wait",
        "the samples file is not written whole: refused",
        "the client broke its interface: an answer of no line",
    ];
    assert_eq!(said, expected);
}

/// The program's own dispatch of a run: [`run`] is the body of `main` behind its words. With
/// the words of a run, a settings file that names `page_command` and the cases' double as
/// the client that the start returns, it calls the core's bound once, takes the guard of the
/// stop signals once, with no child standing yet, and calls the start once,
/// runs the order over the double with the two children, stops the client and ends at the
/// run's status, 0. The samples file holds the open's three lines directly ahead of the
/// span's opening line and the close's line directly behind its closing line, each command
/// ran once, the open's first, and the lines the run printed end with the file's digest. A
/// body that handed the run no children, that started its client ahead of them, that made
/// a child ahead of the guard or that left the client unstopped fails.
#[test]
fn the_program_s_body_takes_a_run_with_page_command_from_its_words_to_its_client_s_stop() {
    let dir = scratch("dispatch");
    let command = command(&dir.0, &answers(&OPEN), &answers(&CLOSE));
    let path = |name: &str| dir.0.join(name).display().to_string();
    let (plan, tape) = (path("plan"), path("tape"));
    let (settings, samples) = (path("settings"), path("samples"));
    fs::write(&plan, PLAN).expect("the plan's file");
    fs::write(&tape, TAPE).expect("the tape's file");
    let lines = LINES.map(|(name, value)| match name {
        "plan" => (name, &plan[..]),
        "tape" => (name, &tape[..]),
        "samples" => (name, &samples[..]),
        _ => (name, value),
    });
    let named = format!("{}page_command {}\n", text(&lines), command.display());
    fs::write(&settings, named).expect("the settings file");
    let words = ["measure", &settings].map(OsString::from);
    let double = serving(&[Some(true)]);
    held(&double, &command);
    let (mut bounds, mut guards, mut starts) = (0, 0, 0);
    let ignores = Cell::new(0);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let ended = run(
        &words,
        |_, _, _| panic!("the words hold no version word"),
        || {
            bounds += 1;
            Ok(true)
        },
        || {
            guards += 1;
            // The guard of the stop signals stands ahead of the children.
            assert!(living(&dir.0).is_empty());
            Ok(())
        },
        || {
            ignores.set(ignores.get() + 1);
            // The signals of a refused write are set ignored behind the children.
            assert_eq!(living(&dir.0).len(), 2);
            Ok(())
        },
        |_| {
            starts += 1;
            // The children stand ahead of the client's start, and neither command has run.
            assert!(living(&dir.0).len() == 2 && runs(&command).is_empty());
            // The signals of a refused write were set ignored ahead of it.
            assert_eq!(ignores.get(), 1);
            Ok(double.clone())
        },
        &mut out,
        &mut err,
    );
    assert_eq!((ended, bounds, guards, starts), (Behind::Ends(0), 1, 1, 1));
    assert_eq!(ignores.get(), 1);
    assert!(double.0.borrow().stopped && err.is_empty(), "{err:?}");
    let file = fs::read_to_string(&samples).expect("the run created its samples file");
    let lines: Vec<&str> = file.lines().collect();
    assert_eq!(lines[60..63], OPEN);
    assert_eq!(lines[lines.len() - 2], CLOSE[0]);
    let words = "open end-to-end-double\nclose end-to-end-double\n";
    assert_eq!(runs(&command), words);
    let digest: String = (Sha256::digest(&file).iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let printed = String::from_utf8(out).expect("the lines are text");
    assert!(printed.ends_with(&format!("\nsamples_sha256 {digest}\n")));
    assert!(living(&dir.0).is_empty());
}

/// The soft file size limit of the case below, in bytes: under the length of the samples file
/// that a run of the fixture's tape writes.
const LIMIT: libc::rlim_t = 4096;

/// Sets the soft limit of this process's file size to `bytes` and returns the one it replaced.
fn file_size_limit(bytes: libc::rlim_t) -> libc::rlim_t {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid place for the call to write the process's limit to.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) };
    assert_eq!(read, 0, "the file size limit reads");
    let replaced = limit.rlim_cur;
    limit.rlim_cur = bytes;
    // SAFETY: `limit` is a valid limit for the call to read.
    let set = unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) };
    assert_eq!(set, 0, "the file size limit is set");
    replaced
}

/// Sets `signal` to its default action for this process and opens it on the calling thread.
fn at_its_default_and_open(signal: libc::c_int) {
    let mut open = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: `SIG_DFL` selects the kernel's default action for `signal` alone. `sigemptyset`
    // initializes `open` ahead of every read of it, and a null old mask is valid.
    unsafe {
        assert_ne!(libc::signal(signal, libc::SIG_DFL), libc::SIG_ERR);
        assert_eq!(libc::sigemptyset(open.as_mut_ptr()), 0);
        assert_eq!(libc::sigaddset(open.as_mut_ptr(), signal), 0);
        let opened = libc::pthread_sigmask(libc::SIG_UNBLOCK, open.as_ptr(), std::ptr::null_mut());
        assert_eq!(opened, 0, "signal {signal} is open on this thread");
    }
}

/// NO WRITE ENDS A PROGRAM THAT HOLDS A CLIENT: a run whose samples file meets the
/// process's file size limit ends at status 1, with the driver's sentence of a file that is
/// not written whole and the system's word for a file too large, and its client is stopped.
/// The case runs in a child of its own, where `SIGXFSZ` stands at its default action, which
/// ends the process, and open on the case's thread, as where a program is started. The soft
/// limit is 4,096 bytes, and the file holds that many at the end, so the limit cut a write of
/// the file. The program's body runs whole over the double. A body that leaves the signal at
/// its default action ends the child by the signal at the first write past the limit, with
/// its client unstopped, and the parent then credits no passed case.
#[test]
fn a_samples_file_at_the_file_size_limit_stops_the_run_at_status_1_and_ends_no_process() {
    const ID: &str = "end_to_end::program_tests::\
                      a_samples_file_at_the_file_size_limit_stops_the_run_at_status_1_and_ends_no_process";
    kept_threads::child::run(ID, Duration::from_secs(60), || {
        let dir = scratch("limit");
        let (words, samples) = (worded(&dir.0, "measure"), dir.0.join("samples"));
        let double = serving(&[Some(true)]);
        // No core file of this child where the signal ends it.
        let _ = kestrike::soak::core_bounded();
        at_its_default_and_open(libc::SIGXFSZ);
        let replaced = file_size_limit(LIMIT);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let ended = run(
            &words,
            |_, _, _| panic!("the words hold no version word"),
            || Ok(true),
            || Ok(()),
            kestrike::native::ignore_write_signals,
            |_| Ok(double.clone()),
            &mut out,
            &mut err,
        );
        file_size_limit(replaced);
        assert_eq!(ended, Behind::Ends(1));
        assert!(double.0.borrow().stopped, "the client is stopped");
        // The system's word for a write at the file size limit, EFBIG.
        let large = io::Error::from_raw_os_error(libc::EFBIG);
        let said = format!("kestrike-end-to-end: the samples file is not written whole: {large}\n");
        assert_eq!(String::from_utf8(err).as_deref(), Ok(&said[..]));
        let written = fs::metadata(&samples).expect("the run created its samples file");
        assert_eq!(written.len(), LIMIT);
    });
}

/// A standard descriptor of this process that takes no write until the value drops, which
/// points the descriptor back at the file it named.
struct Unwritable {
    descriptor: RawFd,
    kept: OwnedFd,
}

/// Makes the descriptor of `stream` take no write: closed where `closed`, and else open for
/// reading alone, on `/dev/null`.
fn unwritable(stream: impl AsFd, closed: bool) -> Unwritable {
    let kept = stream.as_fd().try_clone_to_owned();
    let kept = kept.expect("the descriptor is saved");
    let descriptor = stream.as_fd().as_raw_fd();
    if closed {
        // SAFETY: the case's child owns its process's standard descriptors, and `kept` holds
        // the file open.
        assert_eq!(unsafe { libc::close(descriptor) }, 0);
    } else {
        let null = fs::File::open("/dev/null").expect("/dev/null opens for reading");
        // SAFETY: `null` is a live descriptor, and `dup2` points `descriptor` at its file.
        let pointed = unsafe { libc::dup2(null.as_raw_fd(), descriptor) };
        assert_eq!(pointed, descriptor, "the descriptor reads alone");
    }
    Unwritable { descriptor, kept }
}

impl Drop for Unwritable {
    fn drop(&mut self) {
        // SAFETY: `kept` is a live descriptor this value owns, and `dup2` points the
        // descriptor back at its file.
        let restored = unsafe { libc::dup2(self.kept.as_raw_fd(), self.descriptor) };
        assert!(
            restored == self.descriptor || std::thread::panicking(),
            "the descriptor is restored"
        );
    }
}

/// THE STREAMS ARE FILES: a standard stream that takes no write ends a run at status 1 and
/// never at 0, through the program's own two streams and its body over the double. The case
/// runs in a child of its own, which owns its standard descriptors. With descriptor 1 open
/// for reading alone, the lines of a run whose samples file closed are not written, and the
/// run ends at 1 with the sentence of a line that is not written whole and the system's word
/// for such a descriptor. With descriptor 2 open for reading alone, under `load`, the
/// sentence of a read-back that is no hit is not taken, and the run ends at 1 where a stream
/// that takes the sentence leaves it at 0. With descriptor 1 closed, which gives no
/// duplicate, the run ends as with the first. The three statuses are held together, so a
/// program that fails one names it. A program that writes through the standard library's
/// handles, which take a write to such a descriptor as done, ends each of the three at 0.
#[test]
fn a_standard_stream_that_takes_no_write_ends_the_run_at_status_1() {
    const ID: &str = "end_to_end::program_tests::\
                      a_standard_stream_that_takes_no_write_ends_the_run_at_status_1";
    kept_threads::child::run(ID, Duration::from_secs(60), || {
        let rooms = ["unwritten", "unsaid", "closed"].map(scratch);
        let body = |words: &[OsString],
                    double: Double,
                    out: &mut dyn io::Write,
                    err: &mut dyn io::Write| {
            run(
                words,
                |_, _, _| panic!("the words hold no version word"),
                || Ok(true),
                || Ok(()),
                || Ok(()),
                |_| Ok(double),
                out,
                err,
            )
        };
        let words = worded(&rooms[0].0, "measure");
        let mut unwritten_said = Vec::new();
        let unwritten = {
            let _reads = unwritable(io::stdout(), false);
            let (mut out, _) = streams();
            body(
                &words,
                serving(&[Some(true)]),
                &mut out,
                &mut unwritten_said,
            )
        };
        // The read-back of key 8 misses, which under `load` ends a run at status 0 behind
        // its sentence.
        let words = worded(&rooms[1].0, "load");
        let double = serving(&[Some(true)]);
        let missing = Step::End((Outcome::Missing, None, Some(0), None));
        (double.0.borrow_mut().script).insert(8, [Step::Store, Step::Store, missing].into());
        let unsaid = {
            let _reads = unwritable(io::stderr(), false);
            let (_, mut err) = streams();
            body(&words, double, &mut Vec::new(), &mut err)
        };
        let words = worded(&rooms[2].0, "measure");
        let mut closed_said = Vec::new();
        let closed = {
            let _closed = unwritable(io::stdout(), true);
            let (mut out, _) = streams();
            body(&words, serving(&[Some(true)]), &mut out, &mut closed_said)
        };
        let ends = [Behind::Ends(1), Behind::Ends(1), Behind::Ends(1)];
        assert_eq!([unwritten, unsaid, closed], ends);
        // The system's word for a descriptor that is closed or open for no writing, EBADF.
        let refused = io::Error::from_raw_os_error(libc::EBADF);
        let line = format!("kestrike-end-to-end: a line is not written whole: {refused}\n");
        for said in [unwritten_said, closed_said] {
            assert_eq!(String::from_utf8(said).as_deref(), Ok(&line[..]));
        }
    });
}

/// The program's own dispatch of a version word: `--version` and `-V`, alone and behind the
/// words of a run whose settings file does not stand, are answered through the answer the
/// body was given, once, with the program's name, its build's revision and its three
/// formats, which is the text `version::answer` prints for them, and the body ends at that
/// answer's status. The core's bound, the guard of the stop signals and the start are called
/// zero times, and nothing is written. The same words of a run without the version word take
/// no answer: the bound runs once and the run ends at status 2 on the settings file that
/// does not stand, with no guard taken and no start. A body that read its settings ahead of
/// the version word, or read the word as a usage fault, ends such words at status 2.
#[test]
fn a_version_word_is_answered_ahead_of_the_entry_and_of_every_start() {
    let revision = version::revision(option_env!("KESTRIKE_SOURCE_REVISION"));
    let formats = [
        Format::Family(Family::Mappings, Access::Reads),
        Format::Family(Family::Frame, Access::Both),
        Format::Own("samples", Versions::one(2), Access::Writes),
    ];
    let printed = version::text("kestrike-end-to-end", revision, &formats);
    let unstarted = |_| -> Result<Double, StartError> { panic!("no client is started") };
    let unheld = || -> io::Result<()> { panic!("no guard of the stop signals is taken") };
    let unset = || -> io::Result<()> { panic!("no signal is set ignored") };
    let measure = ["measure", "/absent/settings"].map(OsString::from);
    for word in ["--version", "-V"].map(OsString::from) {
        let among = [&measure[..], std::slice::from_ref(&word)].concat();
        for words in [vec![word.clone()], among] {
            let (mut answered, mut bounds) = (Vec::new(), 0);
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let ended = run(
                &words,
                |name, revision, formats| {
                    answered.push(version::text(name, revision, formats));
                    7
                },
                || {
                    bounds += 1;
                    Ok(true)
                },
                unheld,
                unset,
                unstarted,
                &mut out,
                &mut err,
            );
            assert_eq!((ended, bounds), (Behind::Ends(7), 0), "{words:?}");
            assert_eq!(answered, [&printed[..]], "{words:?}");
            assert!(out.is_empty() && err.is_empty(), "{words:?}");
        }
    }
    let mut bounds = 0;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let ended = run(
        &measure,
        |_, _, _| panic!("the words hold no version word"),
        || {
            bounds += 1;
            Ok(true)
        },
        unheld,
        unset,
        unstarted,
        &mut out,
        &mut err,
    );
    assert_eq!((ended, bounds), (Behind::Ends(2), 1));
    let said = String::from_utf8(err).expect("the sentence is text");
    assert!(
        said.starts_with("kestrike-end-to-end: /absent/settings: "),
        "{said}"
    );
}

/// The variable that names the row a child of a case plays, and the variable that names the
/// directory its case made for it. A case that finds both set is the child.
const ROW: &str = "KESTRIKE_END_TO_END_ROW";
const ROOM: &str = "KESTRIKE_END_TO_END_ROOM";

/// The looks a case takes at a child it started, and a child at its own signal's record, a
/// millisecond apart, before it gives up: two minutes and more, where a child of these cases
/// ends inside a second.
const LOOKS: u32 = 120_000;

/// Starts this test executable again on the case `name` of this module alone, through
/// `/usr/bin/env` with `options`, which set the signals the child is started with, and with
/// `row` and `room` in the two variables. The child's two streams go to the files `stdout`
/// and `stderr` of `room`. Returns the child's exit status and the signal that ended it,
/// each `None` where it has none, and `None` twice for a child that had not ended behind
/// [`LOOKS`] looks, which is killed.
fn again(name: &str, options: &[&str], row: &str, room: &Path) -> (Option<i32>, Option<i32>) {
    // The test executable names a case by its module's path behind the crate's name.
    let module = module_path!().split_once("::");
    let (_, module) = module.expect("a module of the program");
    let executable = std::env::current_exe().expect("premise: the test executable's path");
    let stream = |name: &str| fs::File::create(room.join(name)).expect("a stream's file");
    let mut child = Command::new("/usr/bin/env");
    child.args(options).arg(executable);
    child.args(["--exact", &format!("{module}::{name}")]);
    child.env(ROW, row).env(ROOM, room).stdin(Stdio::null());
    let child = child.stdout(stream("stdout")).stderr(stream("stderr"));
    let mut child = child.spawn().expect("premise: the child starts");
    for _ in 0..LOOKS {
        let ended = child.try_wait().expect("premise: the child's status reads");
        if let Some(ended) = ended {
            return (ended.code(), ended.signal());
        }
        std::thread::park_timeout(Duration::from_millis(1));
    }
    let _ = child.kill();
    let _ = child.wait();
    (None, None)
}

/// Sends this process the signal `name` through a shell's `kill` and returns behind the
/// shell's end: the signal was sent then, which does not say that its handler has run.
fn signalled(name: &str) {
    let process = std::process::id().to_string();
    let kill = r#"kill -s "$1" "$2""#;
    let sent = Command::new("/bin/sh")
        .args(["-c", kill, "sh", name, &process])
        .status();
    assert!(sent.is_ok_and(|sent| sent.success()), "premise: the signal");
}

/// Returns once the guard of the stop signals has recorded a signal: one that [`signalled`]
/// sent has then reached the handler, which the kernel may run on another thread a moment
/// behind the shell's end.
fn recorded() {
    for _ in 0..LOOKS {
        if StopRequest::asked().is_some() {
            return;
        }
        std::thread::park_timeout(Duration::from_millis(1));
    }
    panic!("premise: the handler takes the signal");
}

/// Writes the fixture's plan and tape into `room`, with a settings file that names them and
/// the samples file `samples` of `room`, and gives the words of a run of `word` over that
/// settings file.
fn worded(room: &Path, word: &str) -> [OsString; 2] {
    let path = |name: &str| room.join(name).display().to_string();
    let (plan, tape) = (path("plan"), path("tape"));
    let (settings, samples) = (path("settings"), path("samples"));
    fs::write(&plan, PLAN).expect("the plan's file");
    fs::write(&tape, TAPE).expect("the tape's file");
    let lines = LINES.map(|(name, value)| match name {
        "plan" => (name, &plan[..]),
        "tape" => (name, &tape[..]),
        "samples" => (name, &samples[..]),
        _ => (name, value),
    });
    fs::write(&settings, text(&lines)).expect("the settings file");
    [word, &settings].map(OsString::from)
}

/// A client that started, for the cases of a stop signal: the double, whose stop appends
/// one line to the file `marker`, so a case reads from outside the process how often the
/// client was stopped. Where `late` names a signal, the stop first sends the process that
/// signal and returns from the send behind the handler's record of it.
struct Marked {
    double: Double,
    marker: PathBuf,
    late: Option<String>,
}

impl Running for Marked {
    type Handle = Double;

    fn handle(&self) -> Double {
        self.double.clone()
    }

    fn stop(self) -> StopReport {
        if let Some(signal) = &self.late {
            signalled(signal);
            recorded();
        }
        let mut marker = OpenOptions::new();
        let marked = marker.append(true).create(true).open(&self.marker);
        let marked = marked.and_then(|mut marker| marker.write_all(b"stopped\n"));
        marked.expect("premise: the marker takes its line");
        self.double.stop()
    }
}

/// The soft limit of a file's size that the capped row of the stop signal's case sets: under
/// the first line of a samples file, its header, and over the one line of the client's
/// marker.
const CAP: libc::rlim_t = 64;

/// Sets this process's soft limit of a file's size to `bytes`, or to its hard limit for
/// `None`, and bounds its core file as the program's entry does, so a process that `SIGXFSZ`
/// ends leaves no core file of any size.
fn limited(bytes: Option<libc::rlim_t>) {
    kestrike::soak::core_bounded().expect("premise: the core limit is set");
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` through its pointer and `setrlimit` reads one
    // through its own, and `limit` outlives both calls.
    let set = unsafe {
        let read = libc::getrlimit(libc::RLIMIT_FSIZE, &raw mut limit);
        limit.rlim_cur = bytes.unwrap_or(limit.rlim_max);
        (read, libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit))
    };
    assert_eq!(
        set,
        (0, 0),
        "premise: the soft limit of a file's size is set"
    );
}

/// The child of the stop signal's case: the program's body over the double in `room`, under
/// the library's guard of the stop signals, as the three words of `row` say: the place the
/// signal is sent from, the signal and the run's word. The child sends itself the signal
/// once. For `ahead` it is sent behind the guard's install, ahead of the body's read of the
/// record, and for `late` inside the client's stop. For the other places it is sent inside
/// an answer of the double: a read of the peer rows that shows no session for `wait` and
/// `ignored`, the first take of the load's first fill for `load` and `capped`, and the first
/// take of the read-back of key 8, the tape's first new key, for `read_back`. At `wait`,
/// `load`, `capped` and `read_back` that answer then stays as it is and the clock stands: no
/// wait passes, no deadline comes and the request stays pending, so the run ends at the
/// signal or not at all. For `capped` the child sets its soft limit of a file's size to
/// [`CAP`] ahead of the send, so the samples file takes no byte past it, and lifts the limit
/// behind the body's return. The child writes the body's lines and its sentence to the files
/// `out` and `err` and ends at the body's status, as `main` does, and at status 3 where the
/// body stays.
fn stopped(row: &str, room: &Path) -> ! {
    let [place, signal, word] = row.split(' ').collect::<Vec<&str>>()[..] else {
        panic!("a row of three words: {row}");
    };
    let words = worded(room, word);
    let double = match place {
        "wait" => serving(&[Some(false)]),
        "ignored" => serving(&[Some(false), Some(true)]),
        _ => serving(&[Some(true)]),
    };
    let sent = Rc::new(Cell::new(false));
    {
        let mut table = double.0.borrow_mut();
        match place {
            "load" | "capped" => {
                let pends = [Step::Pend(Outcome::Unknown)];
                table.script.insert(tape().load()[0].key, pends.into());
            }
            "read_back" => {
                let pends = [Step::Store, Step::Store, Step::Pend(Outcome::Missing)];
                table.script.insert(8, pends.into());
            }
            _ => {}
        }
        let (once, name) = (Rc::clone(&sent), signal.to_owned());
        let capped = place == "capped";
        table.waits = Some(Box::new(move || {
            if !once.replace(true) {
                if capped {
                    limited(Some(CAP));
                }
                signalled(&name);
            }
        }));
        if place != "ignored" {
            table.held = Some(Box::new(move |_| sent.get()));
        }
    }
    let client = Marked {
        double,
        marker: room.join("marker"),
        late: (place == "late").then(|| signal.to_owned()),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let ended = run(
        &words,
        |_, _, _| panic!("the words hold no version word"),
        || Ok(true),
        || {
            let held = StopRequest::install()?;
            if place == "ahead" {
                signalled(signal);
                recorded();
            }
            Ok(held)
        },
        kestrike::native::ignore_write_signals,
        |_| Ok(client),
        &mut out,
        &mut err,
    );
    if place == "capped" {
        limited(None);
    }
    fs::write(room.join("out"), out).expect("the lines' file");
    fs::write(room.join("err"), err).expect("the sentence's file");
    match ended {
        Behind::Ends(status) => std::process::exit(i32::from(status)),
        Behind::Stays(_) => std::process::exit(3),
    }
}

/// A STOP SIGNAL REACHES THE CLIENT'S STOP: a signal that asks the program to stop ends the
/// run at status 1, behind one stop of its client where one was started, with the signal's
/// name in its sentence. Each row is a child, this executable started again on this case
/// alone, which runs the program's body over the double and sends itself the row's signal,
/// as [`stopped`] states. `SIGTERM`, `SIGINT` and `SIGHUP` come in the wait for a session: no
/// samples file is created and no line is printed. `SIGTERM` comes in a turn of the load
/// under `measure` and in a turn of the read-back under `load`: the samples file ends with
/// neither last line, and the program prints the `statuses` lines of the phases it began and
/// no digest. The load's file holds the load's opening line as its one phase line and,
/// behind it, the row of the tape's second fill, which ended in the turn of the signal, and
/// no row of the first, which was in flight at the stop: the fixture's plan holds two
/// requests in flight. The read-back's file ends with the read-back's opening line, since a
/// read-back writes no row. The capped row is the load's row in a child that was started
/// with `SIGXFSZ` at its default action as well and that sets its limit of a file's size,
/// at the signal, under the bytes the driver flushes at its stop: the flush fails, so the
/// run ends at status 1 behind one stop of its client all the same, with the sentence of a
/// samples file that is not written whole and the system's word for a file too large, and
/// the file holds no byte past the limit. `SIGTERM` ahead of the starts starts no client, so
/// nothing is
/// stopped. `SIGTERM` inside the client's stop, behind the driver's return, changes nothing:
/// the run ends at status 0 with its file closed and its digest printed. The last row is a
/// control: a child that was started with `SIGINT` ignored runs on past a `SIGINT` to status
/// 0 the same way.
///
/// A program that takes no signal ends at the signal's own action, with no stop of its
/// client. One that failed the requests in flight at the signal ends the read-back's row at
/// status 0 under `load`, where a read-back that is no hit is the exercise's own end. One
/// whose driver left the rows that had ended out of the file behind such a stop leaves the
/// load's file with no row of the second fill. One that left `SIGXFSZ` at the action it was
/// started with ends the capped row at that signal, in the driver's flush, with no stop of
/// its client. One
/// that gave its guard back ahead of its client's stop ends the late row at the signal, and
/// one that took a `SIGINT` it was started to ignore stops the last row at status 1.
#[test]
fn a_stop_signal_ends_the_run_at_status_1_behind_one_stop_of_its_client() {
    const CASE: &str = "a_stop_signal_ends_the_run_at_status_1_behind_one_stop_of_its_client";
    if let (Some(row), Some(room)) = (std::env::var_os(ROW), std::env::var_os(ROOM)) {
        stopped(row.to_str().expect("a row is text"), Path::new(&room));
    }
    // A child takes each of the three signals by its default action, whatever this process
    // was started with, but for the control's `SIGINT`.
    const TAKEN: &str = "--default-signal=TERM,INT,HUP";
    // The capped row's child takes `SIGXFSZ` by its default action as well.
    const CAPPED: &str = "--default-signal=TERM,INT,HUP,XFSZ";
    const START: &str =
        "kestrike-end-to-end: the run was asked to stop ahead of the client's start: SIGTERM\n";
    const WAIT: &str = "kestrike-end-to-end: the run was asked to stop ahead of its first request";
    const TURN: &str = "kestrike-end-to-end: the run was asked to stop: SIGTERM\n";
    let once = "stopped\n";
    // The system's word for a write at the limit of a file's size.
    let unwritten = format!(
        "kestrike-end-to-end: the samples file is not written whole: {}\n",
        io::Error::from_raw_os_error(libc::EFBIG)
    );
    let rows = [
        (
            "wait TERM measure",
            TAKEN,
            1,
            once,
            format!("{WAIT}: SIGTERM\n"),
        ),
        (
            "wait INT measure",
            TAKEN,
            1,
            once,
            format!("{WAIT}: SIGINT\n"),
        ),
        (
            "wait HUP measure",
            TAKEN,
            1,
            once,
            format!("{WAIT}: SIGHUP\n"),
        ),
        ("load TERM measure", TAKEN, 1, once, TURN.to_owned()),
        ("capped TERM measure", CAPPED, 1, once, unwritten),
        ("read_back TERM load", TAKEN, 1, once, TURN.to_owned()),
        ("ahead TERM measure", TAKEN, 1, "", START.to_owned()),
        ("late TERM measure", TAKEN, 0, once, String::new()),
        (
            "ignored INT measure",
            "--ignore-signal=INT",
            0,
            once,
            String::new(),
        ),
    ];
    let rooms = rows.each_ref().map(|_| scratch("signal"));
    let read = |room: &CaseDirectory, name: &str| {
        fs::read_to_string(room.0.join(name)).unwrap_or_default()
    };
    // How each child ended and what it left: its exit status, the signal that ended it, the
    // lines of its marker and its sentence.
    let mut left = Vec::new();
    for ((row, options, ..), room) in rows.iter().zip(&rooms) {
        let (status, signal) = again(CASE, &[options], row, &room.0);
        left.push((
            *row,
            status,
            signal,
            read(room, "marker"),
            read(room, "err"),
        ));
    }
    let stated = rows.each_ref().map(|(row, _, status, marker, said)| {
        (
            *row,
            Some(*status),
            None,
            (*marker).to_owned(),
            said.clone(),
        )
    });
    assert_eq!(left, stated);

    for ((row, ..), room) in rows.iter().zip(&rooms) {
        let (out, file) = (read(room, "out"), read(room, "samples"));
        let bounds = file.lines().filter(|line| line.starts_with("{\"phase\":"));
        let last = file.lines().last().unwrap_or_default();
        let ends = |opening: &str| last.starts_with(opening);
        match row.split(' ').next() {
            Some("wait" | "ahead") => {
                assert!(out.is_empty() && !room.0.join("samples").exists(), "{row}");
            }
            Some("load") => {
                assert_eq!(out, "statuses load {}\n", "{row}");
                let unclosed = !ends("{\"closed\":") && !ends("{\"failed\":");
                assert!(bounds.count() == 1 && unclosed, "{row}: {file}");
                // A row states its key fifth. The second fill ended and has its row; the
                // first was in flight at the stop and has none.
                let fills = self::rows(&file, "load");
                let keys: Vec<&str> = (fills.iter())
                    .filter_map(|fill| fill.split(',').nth(4))
                    .collect();
                let key = |at: usize| tape().load()[at].key.to_string();
                let (first, second) = (key(0), key(1));
                assert!(
                    keys.contains(&&second[..]) && !keys.contains(&&first[..]),
                    "{row}: {file}"
                );
            }
            Some("capped") => {
                assert_eq!(out, "statuses load {}\n", "{row}");
                let held = libc::rlim_t::try_from(file.len());
                assert!(held.is_ok_and(|held| held <= CAP), "{row}: {file}");
            }
            Some("read_back") => {
                assert_eq!(out, "statuses load {}\nstatuses steady {}\n", "{row}");
                assert!(
                    ends("{\"phase\":\"read_back\",\"begin_us\":"),
                    "{row}: {last}"
                );
            }
            _ => {
                let digest = Sha256::digest(&file);
                let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
                let printed = format!("\nsamples_sha256 {digest}\n");
                assert!(
                    out.ends_with(&printed) && ends("{\"closed\":"),
                    "{row}: {out}"
                );
            }
        }
    }
}

/// A STOP SIGNAL REACHES THE CLIENT'S STOP, the guard: a run whose guard of the stop signals
/// is refused ends at status 2 with the system's word behind `the stop signals: `, ahead of
/// every start: with `page_command` set no child was made and the command never ran, and
/// the client's start is not called. A body that went on with no guard, to end at a signal
/// with its client unstopped, or that made its children first, fails.
#[test]
fn a_run_whose_guard_of_the_stop_signals_is_refused_starts_nothing_and_ends_at_status_2() {
    let dir = scratch("unguarded");
    let command = command(&dir.0, &answers(&OPEN), &answers(&CLOSE));
    let path = |name: &str| dir.0.join(name).display().to_string();
    let (plan, tape, settings) = (path("plan"), path("tape"), path("settings"));
    fs::write(&plan, PLAN).expect("the plan's file");
    fs::write(&tape, TAPE).expect("the tape's file");
    let lines = LINES.map(|(name, value)| match name {
        "plan" => (name, &plan[..]),
        "tape" => (name, &tape[..]),
        _ => (name, value),
    });
    let named = format!("{}page_command {}\n", text(&lines), command.display());
    fs::write(&settings, named).expect("the settings file");
    let words = ["measure", &settings].map(OsString::from);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let ended = run(
        &words,
        |_, _, _| panic!("the words hold no version word"),
        || Ok(true),
        || -> io::Result<()> { Err(io::Error::other("refused")) },
        || -> io::Result<()> { panic!("no signal is set ignored") },
        |_| -> Result<Double, StartError> { panic!("no client is started") },
        &mut out,
        &mut err,
    );
    assert_eq!(ended, Behind::Ends(2));
    let said = "kestrike-end-to-end: the stop signals: refused\n";
    assert_eq!(String::from_utf8(err).as_deref(), Ok(said));
    assert!(out.is_empty() && living(&dir.0).is_empty() && runs(&command).is_empty());
}

/// How the stop of a case's client ends, behind the double's own stop.
#[derive(Clone, Copy)]
enum Stops {
    /// With the double's report of a release that ran whole.
    Released,
    /// With a report that holds no release, as a stop gives on a containment's notice.
    Unreleased,
    /// By a panic that unwinds.
    Unwinds,
}

/// A client that started, for the case of the report's place: the double, whose stop marks it
/// stopped and then ends as `stops` says.
struct Ending {
    double: Double,
    stops: Stops,
}

impl Running for Ending {
    type Handle = Double;

    fn handle(&self) -> Double {
        self.double.clone()
    }

    fn stop(self) -> StopReport {
        let released = self.double.stop();
        match self.stops {
            Stops::Released => released,
            Stops::Unreleased => StopReport {
                outcome: Outcome::Contained,
                release: None,
            },
            Stops::Unwinds => panic!("the stop unwinds"),
        }
    }
}

/// A stream that keeps each byte it is given and records, at its first write, whether the
/// double reads stopped and whether the process ignores `SIGXFSZ`, the signal of a write at
/// the file size limit, as the system's status of the writing thread lists it.
struct Watched {
    double: Double,
    first: Option<(bool, bool)>,
    bytes: Vec<u8>,
}

impl Watched {
    fn over(double: &Double) -> Watched {
        Watched {
            double: double.clone(),
            first: None,
            bytes: Vec::new(),
        }
    }

    /// The bytes the stream took, as text.
    fn text(&self) -> String {
        String::from_utf8(self.bytes.clone()).expect("the stream's bytes are text")
    }
}

impl io::Write for Watched {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.first.is_none() {
            let status = fs::read_to_string("/proc/thread-self/status");
            let status = status.expect("premise: the thread's status reads");
            let ignored = status.lines().find_map(|line| line.strip_prefix("SigIgn:"));
            let ignored = ignored.expect("premise: the status lists the ignored signals");
            let ignored = u64::from_str_radix(ignored.trim(), 16);
            let ignored = ignored.expect("premise: a mask of hexadecimal digits");
            let ignores = ignored & (1 << (libc::SIGXFSZ - 1)) != 0;
            self.first = Some((self.double.0.borrow().stopped, ignores));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A double that serves the fixture's tape and whose read-back of key 8, the tape's first new
/// key, misses: under `load` the run over it ends at status 0 with the driver's sentence,
/// behind the `statuses` lines of the load and of the steady phase.
fn missing_a_read_back() -> Double {
    let double = serving(&[Some(true)]);
    let missing = Step::End((Outcome::Missing, None, Some(0), None));
    (double.0.borrow_mut().script).insert(8, [Step::Store, Step::Store, missing].into());
    double
}

/// The program's body over `double` in `room`, for a run of `word` whose client's stop ends
/// as `stops` says, with `out` and `err` as its two streams and `writes` as its call of the
/// signals of a refused write: what the body returned, and `None` where it unwound.
fn bodied(
    room: &Path,
    double: Double,
    word: &str,
    stops: Stops,
    writes: fn() -> io::Result<()>,
    out: &mut dyn io::Write,
    err: &mut dyn io::Write,
) -> Option<Behind> {
    let words = worded(room, word);
    let client = Ending { double, stops };
    let body = || {
        run(
            &words,
            |_, _, _| panic!("the words hold no version word"),
            || Ok(true),
            || Ok(()),
            writes,
            |_| Ok(client),
            out,
            err,
        )
    };
    catch_unwind(AssertUnwindSafe(body)).ok()
}

/// The program's body as [`bodied`] runs it, over two streams that record their first write:
/// what the body returned, and the two streams.
fn reported(
    room: &Path,
    double: Double,
    word: &str,
    stops: Stops,
    writes: fn() -> io::Result<()>,
) -> (Option<Behind>, Watched, Watched) {
    let (mut out, mut err) = (Watched::over(&double), Watched::over(&double));
    let ended = bodied(room, double, word, stops, writes, &mut out, &mut err);
    (ended, out, err)
}

/// The sentence of a `load` run over [`missing_a_read_back`] and the lines it prints.
const MISSED: &str =
    "kestrike-end-to-end: the run stopped in read_back at the GET of key 8: miss\n";
const BEGAN: &str = "statuses load {}\nstatuses steady {}\n";

/// The sentence of a run whose wait finds a peer row and no active session.
const UNSEEN: &str = "kestrike-end-to-end: no peer row of the handle's counters shows an active \
                      session inside start_wait_us, so no request was submitted\n";

/// The child of the case below, for a stop that leaves the process no exit status: the
/// program's body under `load` over [`missing_a_read_back`] in `room`, with the library's
/// call of the signals of a refused write as `main` hands it in, whose client's stop
/// ends as `row` names it, `unwinding` by a panic and `unreleased` with a report that holds
/// no release. It leaves the bytes of the body's two streams in the files `out` and `err` and
/// what each stream recorded at its first write in the file `first`. It ends at status 5
/// where the body unwound behind the first, at status 3 where the body stays behind the
/// second, with the sentence of a stop that returned on a containment's notice, and at
/// status 4 otherwise.
fn unstatused(row: &str, room: &Path) -> ! {
    let stops = match row {
        "unwinding" => Stops::Unwinds,
        "unreleased" => Stops::Unreleased,
        _ => panic!("a row of the case: {row}"),
    };
    let writes = kestrike::native::ignore_write_signals;
    let (ended, out, err) = reported(room, missing_a_read_back(), "load", stops, writes);
    fs::write(room.join("out"), &out.bytes).expect("the lines' file");
    fs::write(room.join("err"), &err.bytes).expect("the sentence's file");
    let first = format!("{:?} {:?}", out.first, err.first);
    fs::write(room.join("first"), first).expect("the first writes' file");
    let notice = "the hosted client's stop returned on a containment's notice: ";
    match (stops, ended) {
        (Stops::Unwinds, None) => std::process::exit(5),
        (Stops::Unreleased, Some(Behind::Stays(why))) if why.starts_with(notice) => {
            std::process::exit(3)
        }
        _ => std::process::exit(4),
    }
}

/// THE STOP STANDS AHEAD OF THE REPORT: behind a client that started, the body stops the
/// client ahead of every byte of the run's lines and of its sentence. Each stream of a row
/// records at its first write whether the double reads stopped, and each stream that takes a
/// byte reads that it does. A wait that finds no session ends at status 2 with its sentence
/// and no line; a run that closes ends at status 0 with its three `statuses` lines and its
/// digest and no sentence. A stop that unwinds and a stop whose report holds no release
/// leave the process no exit status, and each is a child, this executable started again on
/// this case alone with `SIGXFSZ` at its default action. Behind the first the lines and the
/// sentence of the run stand on the streams and the unwind goes on through the body; behind
/// the second the body stays, behind the run's lines and its sentence. In both, each stream
/// reads at its first write that the process ignores `SIGXFSZ`, which the library's call of
/// the three signals of a refused write set ahead of the client's start.
///
/// A body that wrote the run's report ahead of its client's stop reads the double as not
/// stopped at each first write. One that dropped the report behind a stop that unwound or
/// that reported no release leaves a stream empty, and one that made no call of the library
/// ahead of the report of either reads `SIGXFSZ` at its default action.
#[test]
fn the_client_is_stopped_ahead_of_every_byte_of_the_run_s_lines_and_of_its_sentence() {
    const CASE: &str =
        "the_client_is_stopped_ahead_of_every_byte_of_the_run_s_lines_and_of_its_sentence";
    if let (Some(row), Some(room)) = (std::env::var_os(ROW), std::env::var_os(ROOM)) {
        unstatused(row.to_str().expect("a row is text"), Path::new(&room));
    }
    // What a stream took: what it recorded of the double's stop at its first write, and its
    // text.
    let took = |stream: &Watched| (stream.first.map(|(stopped, _)| stopped), stream.text());
    let rows = [
        (
            "unseen",
            serving(&[Some(false)]),
            "measure",
            Stops::Released,
        ),
        (
            "closing",
            serving(&[Some(true)]),
            "measure",
            Stops::Released,
        ),
    ];
    // What each row's body returned and its two streams took, and the row's samples file.
    let (mut left, mut files) = (Vec::new(), Vec::new());
    for (row, double, word, stops) in rows {
        let dir = scratch(row);
        let (ended, out, err) = reported(&dir.0, double, word, stops, || Ok(()));
        left.push((row, ended, took(&out), took(&err)));
        files.push(fs::read(dir.0.join("samples")).unwrap_or_default());
    }
    let digest: String = (Sha256::digest(&files[1]).iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let closed = format!("{BEGAN}statuses saturation {{}}\nsamples_sha256 {digest}\n");
    let (stopped, untouched) = (Some(true), (None, String::new()));
    let (ends, said) = (Behind::Ends, |text: &str| (stopped, text.to_owned()));
    let stated = [
        ("unseen", Some(ends(2)), untouched.clone(), said(UNSEEN)),
        ("closing", Some(ends(0)), said(&closed), untouched),
    ];
    assert_eq!(left, stated);

    // What each stream of a child recorded at its first write: the double stopped, and
    // `SIGXFSZ` ignored.
    let first = "Some((true, true)) Some((true, true))";
    for (row, status) in [("unwinding", 5), ("unreleased", 3)] {
        let dir = scratch(row);
        let ended = again(CASE, &["--default-signal=XFSZ"], row, &dir.0);
        let left = |name: &str| fs::read_to_string(dir.0.join(name)).unwrap_or_default();
        assert_eq!(ended, (Some(status), None), "{row}: {}", left("stdout"));
        let streams = [left("out"), left("err"), left("first")];
        assert_eq!(streams, [BEGAN, MISSED, first], "{row}");
    }
}

/// The child of the case below: the program's body under `load` over [`missing_a_read_back`]
/// in `room`, with [`Shut`] as its output, whose client's stop ends as `row` names it,
/// `unreleased` with a report that holds no release and `unwinding` by a panic. It leaves
/// the bytes of the body's error stream in the file `err`. It ends at status 3 where the
/// body stays behind the first, with the sentence of a stop that returned on a containment's
/// notice, at status 5 where the body unwound behind the second, and at status 4 otherwise.
fn refused(row: &str, room: &Path) -> ! {
    let stops = match row {
        "unreleased" => Stops::Unreleased,
        "unwinding" => Stops::Unwinds,
        _ => panic!("a row of the case: {row}"),
    };
    let (double, mut err) = (missing_a_read_back(), Vec::new());
    let writes = kestrike::native::ignore_write_signals;
    let ended = bodied(room, double, "load", stops, writes, &mut Shut, &mut err);
    fs::write(room.join("err"), &err).expect("the sentence's file");
    let notice = "the hosted client's stop returned on a containment's notice: ";
    match (stops, ended) {
        (Stops::Unreleased, Some(Behind::Stays(why))) if why.starts_with(notice) => {
            std::process::exit(3)
        }
        (Stops::Unwinds, None) => std::process::exit(5),
        _ => std::process::exit(4),
    }
}

/// A CONTAINED CLIENT KEEPS ITS PROCESS and THE STOP STANDS AHEAD OF THE REPORT, the report
/// behind a stop that leaves the process no
/// exit status: an output that refuses the run's lines changes nothing of what comes behind
/// them. Each row is a child, started as the children of the case above are: the body of a
/// `load` run whose read-back of key 8 misses, over an output that takes no byte and a
/// client whose stop reports no release in the one row and unwinds in the other. In both the
/// error stream holds the run's own sentence and no other byte. Behind the first the body
/// returns the stay behind the sentence of a containment's notice, and behind the second
/// the unwind goes on through the body.
///
/// A body that gave such a run the end of a line that is not written whole leaves
/// `a line is not written whole: shut` on the error stream in the place of the run's
/// sentence, in the one row or in both. One that stopped at the refused write leaves the
/// error stream empty.
#[test]
fn behind_a_stop_with_no_release_an_output_that_refuses_the_lines_keeps_the_run_s_sentence() {
    const CASE: &str =
        "behind_a_stop_with_no_release_an_output_that_refuses_the_lines_keeps_the_run_s_sentence";
    if let (Some(row), Some(room)) = (std::env::var_os(ROW), std::env::var_os(ROOM)) {
        refused(row.to_str().expect("a row is text"), Path::new(&room));
    }
    for (row, status) in [("unreleased", 3), ("unwinding", 5)] {
        let dir = scratch("refused");
        let ended = again(CASE, &["--default-signal=XFSZ"], row, &dir.0);
        let left = |name: &str| fs::read_to_string(dir.0.join(name)).unwrap_or_default();
        assert_eq!(ended, (Some(status), None), "{row}: {}", left("stdout"));
        assert_eq!(left("err"), MISSED, "{row}");
    }
}

/// The child of the case below: the program's body in `room` under the library's guard of
/// the stop signals and over the library's call of the signals of a refused write, for the
/// stay that `row` names: `start`, a start that the runtime returns as contained, or `stop`,
/// a run whose wait finds no session and whose client's stop reports no release. Behind the
/// body's return the child sends itself `SIGTERM`, waits for the guard's record of it and
/// ends at status 3. It ends at status 4 where the body does not stay.
fn parked(row: &str, room: &Path) -> ! {
    let words = worded(room, "measure");
    let double = serving(&[Some(false)]);
    let start = |_| match row {
        "start" => Err(StartError::Contained { held: Vec::new() }),
        _ => Ok(Ending {
            double,
            stops: Stops::Unreleased,
        }),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let ended = run(
        &words,
        |_, _, _| panic!("the words hold no version word"),
        || Ok(true),
        StopRequest::install,
        kestrike::native::ignore_write_signals,
        start,
        &mut out,
        &mut err,
    );
    if !matches!(ended, Behind::Stays(_)) {
        std::process::exit(4);
    }
    signalled("TERM");
    recorded();
    std::process::exit(3)
}

/// A CONTAINED CLIENT KEEPS ITS PROCESS, the guard: behind a start that was contained and
/// behind a stop whose report holds no release, the body returns the stay and does not give
/// the guard of the stop signals back, so a `SIGTERM` behind its return sets the guard's
/// record and ends no process. Each row is a child, this executable started again on this
/// case alone with `SIGTERM` at its default action, which runs the body under the library's
/// guard, sends itself `SIGTERM` behind the body's return and ends by itself behind the
/// guard's record of the signal, as [`parked`] states.
///
/// A body that gave the guard back as it returned leaves `SIGTERM` at the action the child
/// was started with, which ends the child at the signal, in the one row or in both.
#[test]
fn a_program_that_stays_keeps_its_guard_of_the_stop_signals() {
    const CASE: &str = "a_program_that_stays_keeps_its_guard_of_the_stop_signals";
    if let (Some(row), Some(room)) = (std::env::var_os(ROW), std::env::var_os(ROOM)) {
        parked(row.to_str().expect("a row is text"), Path::new(&room));
    }
    let left = ["start", "stop"].map(|row| {
        let dir = scratch("parked");
        (row, again(CASE, &["--default-signal=TERM"], row, &dir.0))
    });
    let stands = (Some(3), None);
    assert_eq!(left, [("start", stands), ("stop", stands)]);
}

/// An output that counts the calls made of it and refuses each.
struct Refusing(usize);

impl io::Write for Refusing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        self.0 += 1;
        Err(io::Error::other("refused"))
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0 += 1;
        Err(io::Error::other("refused"))
    }
}

/// A run with no line makes no call of its output, so a refusal keeps its status and its
/// sentence whatever the output does. The body of a run whose wait finds no session goes
/// over an output that counts the calls made of it and refuses each: the run ends at status
/// 2 with the wait's sentence on the error stream, and the output counts no call.
///
/// A body that flushed its output behind a run with no line ends this run at status 1, with
/// `a line is not written whole: refused` in the place of the wait's sentence.
#[test]
fn a_run_with_no_line_makes_no_call_of_its_output() {
    let dir = scratch("lineless");
    let (mut out, mut err) = (Refusing(0), Vec::new());
    let double = serving(&[Some(false)]);
    let ended = bodied(
        &dir.0,
        double,
        "measure",
        Stops::Released,
        || Ok(()),
        &mut out,
        &mut err,
    );
    let said = String::from_utf8(err).expect("the sentence is text");
    assert_eq!(
        (ended, &said[..], out.0),
        (Some(Behind::Ends(2)), UNSEEN, 0)
    );
}

/// The ignored arm of the case below, in a process that was started with `SIGCHLD` ignored,
/// where the system reaps each child by itself: with no `page_command` the program's starts
/// call the client's start once, and with one they refuse at status 2 with the setting's
/// name and the reason, call no start and make no child. The command's file stands in
/// `room`, where the plain arm wrote it: this arm waits for no child, since a wait answers
/// here that no child stands. A second refusal names a path longer than one word of a
/// command line holds, which no start of a child takes: it gives the same reason, so the
/// read of the disposition stands ahead of the first child. Starts that made their children
/// ahead of that read, and dropped them at the refusal, give the system's word for a list
/// of words that is too long there.
fn reaping(room: &Path) {
    let mut order = ordered(false, &room.join("samples"));
    let mut starts = 0;
    let unasked = started(
        &order,
        || Ok(()),
        |_| {
            starts += 1;
            Ok(())
        },
    );
    assert!(matches!(unasked, Ok(((), None))) && starts == 1);
    // One word of a command line holds at most 32 pages, and a page at most 64 KiB.
    let long = format!("{}/{}", room.display(), "k".repeat(4 << 20));
    for command in [room.join("command"), PathBuf::from(long)] {
        order.settings.page_command = Some(command);
        let mut starts = 0;
        let refused = started(
            &order,
            || -> io::Result<()> { panic!("no signal is set ignored") },
            |_| -> Result<(), StartError> {
                starts += 1;
                Ok(())
            },
        );
        let said = match refused {
            Err(Unstarted::Children((2, said))) => said,
            _ => None,
        };
        let reaped = "page_command did not start: SIGCHLD is ignored or set with \
                      SA_NOCLDWAIT, so a child's end cannot be read";
        assert_eq!((starts, said.as_deref()), (0, Some(reaped)));
        assert!(living(room).is_empty());
    }
}

/// A CHILD'S END IS READ, OR NO CHILD IS MADE: with `page_command` set, the program's starts
/// make their two children and call the client's start once in a process whose `SIGCHLD`
/// has its default action, the plain arm, which runs here. The ignored arm is this
/// executable started again on this case alone under `/usr/bin/env --ignore-signal=CHLD`,
/// and its assertions are those of [`reaping`]. A program that made its children under such
/// a disposition calls the start once there: each ask of it then reads an ended command as
/// ended with another status than 0, and the drop of a child can signal a number that the
/// system gave to another process.
#[test]
fn page_command_starts_no_child_where_sigchld_reaps_by_itself() {
    const CASE: &str = "page_command_starts_no_child_where_sigchld_reaps_by_itself";
    if let Some(room) = std::env::var_os(ROOM) {
        return reaping(Path::new(&room));
    }
    let dir = scratch("reaping");
    let command = command(&dir.0, "exit 0", "exit 0");
    let mut order = ordered(false, &dir.0.join("samples"));
    order.settings.page_command = Some(command);
    let mut starts = 0;
    let both = started(
        &order,
        || Ok(()),
        |_| {
            starts += 1;
            Ok(living(&dir.0).len())
        },
    );
    assert!(matches!(both, Ok((2, Some(_)))) && starts == 1);
    drop(both);
    let ended = again(CASE, &["--ignore-signal=CHLD"], "", &dir.0);
    let printed = fs::read_to_string(dir.0.join("stdout")).unwrap_or_default();
    let passed = printed.contains("test result: ok. 1 passed");
    assert!(ended == (Some(0), None) && passed, "{ended:?}: {printed}");
}
