//! A start's watched deadlines at zero: the words `--recovery-ms 0` and `--teardown-ms 0`.
//!
//! The bring-up's watchdogs read a deadline of zero as one already passed: the teardown watchdog is expired at
//! the release's first check behind its arming, and a recovery's episode begins with its time spent. The hosted
//! runtime's configuration refuses both values ahead of any native step for that reason. The first case holds
//! the program's words to the same rule. The cases behind it show what the bring-up does with a zero deadline
//! it is given, with every stage running as it should: the release holds at the undo and the supervisor is
//! asked to contain, and under a supervisor that parks its asking thread, as the program's own does, the
//! start publishes no end record and does not return; a recovery's episode is contained at its arm.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use super::super::bringup_tests::Process;
use super::super::hosted::{Given, Kind, Record, Step, parse, served_run};
use super::super::recovery::RecoveryWatch;
use super::super::registration_tests::Recorder;
use super::super::watchdog::Supervisor;
use super::{
    Free, ROUTED, RUN, free, held, no_share, record, scratch, start_of, trusted, value, words,
};

/// The words of a `serve` with `value` as the value of the word `name`.
fn with(name: &str, value: &str) -> Result<Step, String> {
    let state = Path::new("/var/lib/kestrike/client/state");
    let mut words = words("serve", state, ROUTED);
    let at = words.iter().position(|word| word == name).unwrap();
    words[at + 1] = value.into();
    parse(words)
}

/// The program refuses a watched deadline of zero as a word outside its grammar, by the word's name, as it
/// refuses every other malformed word: the bring-up's watchdogs read zero as a deadline already passed, and
/// the hosted runtime's configuration refuses the same two values for that reason. A parser that takes
/// `--teardown-ms 0` or `--recovery-ms 0` as a start's deadline fails here.
#[test]
fn a_start_s_words_refuse_a_watched_deadline_of_zero() {
    let mut taken = Vec::new();
    for name in ["--recovery-ms", "--teardown-ms"] {
        // The premise: the word's smallest positive value names a start.
        assert!(matches!(with(name, "1"), Ok(Step::Start(..))), "{name} 1");
        match with(name, "0") {
            Err(refused) => assert!(refused.starts_with(name), "{name} 0: {refused}"),
            Ok(Step::Start(_, start)) => {
                taken.push(format!(
                    "{name} 0 names a start of recovery {:?} and teardown {:?}",
                    start.recovery, start.teardown
                ));
            }
            Ok(step) => panic!("{name} 0 names another step: {step:?}"),
        }
    }
    assert!(taken.is_empty(), "{taken:#?}");
}

/// The ready step of a case's start, which reports ready.
fn ready(_: &Record) -> Result<(), String> {
    Ok(())
}

/// One scripted `serve` in `state` whose every stage runs as it should and whose counts return, given
/// `teardown` as the release's watched deadline, under `supervisor` or the process's recording one. Returns
/// whether the start ended by its rule for 0, the lines it returned for the error stream and the times the
/// recording supervisor was asked to contain.
fn served_under(
    state: &Path,
    teardown: Duration,
    supervisor: Option<Arc<dyn Supervisor>>,
) -> (bool, Vec<String>, u32) {
    let (kind, mut start) = start_of("serve", state, ROUTED);
    assert_eq!(kind, Kind::Serve);
    start.teardown = teardown;
    let mut process = Process::new();
    process.script.teardown.set(Some(teardown));
    let counts = no_share(free(10), free(6), free(10));
    let mut counts: VecDeque<Option<Free>> = VecDeque::from(counts.to_vec());
    let mut read = || counts.pop_front().expect("a count the case scripted");
    let directory = held(state);
    let given = Given {
        kind,
        words: &start,
        run: RUN,
        state: &directory,
        mappings: &super::mappings(false),
    };
    let (_, ok, said) = match supervisor {
        Some(supervisor) => process.started_under(supervisor, given, &mut read, ready),
        None => process.started(given, &mut read, ready),
    };
    (ok, said, process.supervisor.requests())
}

/// The bring-up given a teardown deadline of zero: a `serve` that reported ready, whose every stage runs as it
/// should and whose counts return, holds its release at the undo, the first stage behind the watchdog's
/// arming, with the port stopped and its pools released, asks the supervisor to contain once, and ends at 1
/// with an end record that reads so. The control is the same start under a deadline of one minute, which ends
/// at 0 by STATUS with no containment asked for.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_serve_given_a_teardown_deadline_of_zero_holds_its_release_at_the_undo_and_asks_for_containment()
 {
    let ended = |name: &str, teardown: Duration| {
        let state = scratch(name);
        let (ok, said, contained) = served_under(&state, teardown, None);
        let ready = served_run(&held(&state), trusted());
        let end = record(&state, "end");
        let facts = ["ready", "failed", "held", "ok"].map(|key| value(&end, key));
        let _ = std::fs::remove_dir_all(&state);
        (ok, ready, facts, contained, said)
    };
    let run = Some(RUN.to_owned());
    let (ok, ready, facts, contained, said) = ended("zero-control", Duration::from_secs(60));
    assert!(ok, "{said:?}");
    assert_eq!((ready, contained), (run.clone(), 0));
    assert_eq!(facts, ["true", "none", "none", "true"]);

    let (ok, ready, facts, contained, said) = ended("zero-teardown", Duration::ZERO);
    assert!(!ok);
    assert_eq!((ready, contained), (run, 1), "the start came up");
    assert_eq!(facts, ["true", "none", "Undo", "false"]);
    let held = said
        .iter()
        .find(|line| line.starts_with("the release held"));
    let held = held.expect("the start says where its release held");
    let ran = "ran: [PortBack, CallerStop, PortStop, ReceivePool, HeaderPool, PayloadPool]";
    assert!(held.contains("stage: Undo") && held.contains(ran), "{held}");
}

/// A supervisor that parks the thread that asks it to contain for good, as the program's own does, and counts
/// the requests.
struct Parks(AtomicU32);

impl Supervisor for Parks {
    fn contain(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
        loop {
            std::thread::park();
        }
    }
}

/// Runs one scripted `serve` of `teardown` in `state` on a thread of its own under a parking supervisor, and
/// returns that supervisor and whether the start returned within `bound`. A start that did not return leaves
/// its thread parked for the life of the test process.
fn returned_within(state: PathBuf, teardown: Duration, bound: Duration) -> (Arc<Parks>, bool) {
    let parks = Arc::new(Parks(AtomicU32::new(0)));
    let (done, returned) = mpsc::channel();
    let supervisor: Arc<dyn Supervisor> = parks.clone();
    std::thread::spawn(move || {
        let ended = served_under(&state, teardown, Some(supervisor));
        let _ = done.send(ended.0);
    });
    (parks, returned.recv_timeout(bound).is_ok())
}

/// Under a supervisor that parks the thread that asks it to contain, as the program's own supervisor does, a
/// `serve` given a teardown deadline of zero comes up, publishes its ready record and takes its stop, and
/// then neither returns nor publishes an end record: the watchdog's worker is parked inside the containment
/// and the thread that holds the port waits for it in the watchdog's drop. The control is the same start
/// under a deadline of one minute, which returns with its end record published and asks for no containment.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn under_a_parking_supervisor_a_serve_given_a_teardown_deadline_of_zero_publishes_no_end_record() {
    let state = scratch("zero-parked-control");
    let (parks, returned) = returned_within(
        state.clone(),
        Duration::from_secs(60),
        Duration::from_secs(60),
    );
    assert!(returned, "the control returns");
    assert_eq!(parks.0.load(Ordering::SeqCst), 0);
    assert_eq!(value(&record(&state, "end"), "ok"), "true");
    let _ = std::fs::remove_dir_all(&state);

    let state = scratch("zero-parked");
    let (parks, returned) = returned_within(state.clone(), Duration::ZERO, Duration::from_secs(10));
    assert!(!returned, "the start is parked");
    assert_eq!(
        parks.0.load(Ordering::SeqCst),
        1,
        "containment was asked for once"
    );
    let run = served_run(&held(&state), trusted());
    assert_eq!(
        run.as_deref(),
        Some(RUN),
        "the start came up and published ready"
    );
    assert!(!state.join("end").exists(), "no end record stands");
    let _ = std::fs::remove_dir_all(&state);
}

/// The bring-up's recovery watch given a deadline of zero: an episode begins with its time spent, so the
/// supervisor is asked to contain behind the arm, whatever the recovery then does, and the episode's disarm
/// reads the expiry. The control is an episode of one minute, which a disarm at once ends with no containment.
#[test]
fn a_recovery_episode_given_a_deadline_of_zero_is_contained_at_its_arm() {
    let recorder = Arc::new(Recorder::new());
    let supervisor: Arc<dyn Supervisor> = recorder.clone();
    let mut control = RecoveryWatch::new(Duration::from_secs(60), Arc::clone(&supervisor));
    assert!(control.arm());
    assert!(!control.disarm(), "an episode inside its deadline");
    assert_eq!(recorder.requests(), 0);

    let mut zero = RecoveryWatch::new(Duration::ZERO, supervisor);
    assert!(zero.arm());
    let asked = Instant::now();
    while recorder.requests() == 0 && asked.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(recorder.requests(), 1, "the episode was contained");
    assert!(zero.disarm(), "the episode's disarm reads the expiry");
}
