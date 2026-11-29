//! The real start of the lane's case over a stand-in named by its whole path: `/bin/sh` with a script
//! the case writes, which records its words, the five variables, its `PATH` and the paths of its open
//! descriptors, writes to both streams, which go to the start's log, and waits for a signal for at
//! most a minute, so a case that fails leaves no stand-in behind for long. The shell reads the
//! script, so no start waits on another thread's child that still holds the script open for writing.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::fis_controller::{Case, LaneCase, LaneStart, Launch};
use kestrike_tools::hardware_host::{Reservation, reserve_host};
use kestrike_tools::host_stop::{Delivered, Record};

use crate::fis_support::Scratch;

const VARIABLES: [&str; 5] = [
    "KESTRIKE_FIS_TIMEOUT_US",
    "KESTRIKE_FIS_STARTED",
    "KESTRIKE_FIS_ENDED",
    "KESTRIKE_FIS_ABANDONED",
    "KESTRIKE_FIS_DEADLINE_SECONDS",
];

/// The stand-in: `$1` is its state directory and `$2` says whether it ends at SIGTERM.
const STAND_IN: &str = r#"#!/bin/sh
state="$1"
printf '%s\n' "$@" > "$state/words"
for name in KESTRIKE_FIS_TIMEOUT_US KESTRIKE_FIS_STARTED KESTRIKE_FIS_ENDED KESTRIKE_FIS_ABANDONED KESTRIKE_FIS_DEADLINE_SECONDS; do
    eval "printf '%s=%s\n' \"\$name\" \"\${$name}\""
done > "$state/variables"
printf '%s\n' "$PATH" > "$state/path"
for fd in /proc/$$/fd/*; do /usr/bin/readlink "$fd"; done > "$state/descriptors"
if [ "$2" = ends ]; then
    trap '/usr/bin/touch "$state/terminated"; exit 4' TERM
else
    trap '' TERM
fi
echo "to standard output"
echo "to standard error" >&2
/usr/bin/touch "$state/standing"
turns=0
while [ "$turns" -lt 3000 ]; do /bin/sleep 0.02; turns=$((turns + 1)); done
"#;

fn stand_in(scratch: &Scratch) -> PathBuf {
    let path = scratch.file("lane", STAND_IN.as_bytes());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).expect("the stand-in runs");
    path
}

/// Waits up to 20 s for `path` to stand.
fn stands(path: &Path) -> bool {
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_secs(20) {
        if path.exists() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

struct Started {
    scratch: Scratch,
    state: PathBuf,
    log: PathBuf,
    case: LaneCase,
}

fn started(
    label: &str,
    mode: &str,
    reservation: Option<&Reservation>,
    scratch: Scratch,
) -> Started {
    let program = stand_in(&scratch);
    let state = scratch.path().join("state");
    fs::create_dir(&state).expect("the state directory is made");
    let log = scratch.path().join("case.log");
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&log)
        .expect("the log opens");
    let words: Vec<OsString> = [
        "/bin/sh".as_ref(),
        program.as_os_str(),
        state.as_os_str(),
        mode.as_ref(),
        label.as_ref(),
    ]
    .iter()
    .map(|word| word.to_os_string())
    .collect();
    let environment: Vec<(OsString, OsString)> = VARIABLES
        .iter()
        .enumerate()
        .map(|(at, name)| (OsString::from(name), OsString::from(format!("value {at}"))))
        .collect();
    let launch = Launch {
        words: &words,
        environment: &environment,
        log: &file,
        reservation,
    };
    let case = LaneStart.start(&launch).expect("the case starts");
    drop(file);
    assert!(stands(&state.join("standing")), "the stand-in stands");
    Started {
        scratch,
        state,
        log,
        case,
    }
}

/// The case starts with the launch's words, its five variables added to the environment and both
/// streams in the log; SIGTERM reaches it, and the wait reads its exit code.
#[test]
fn the_real_case_starts_with_its_words_variables_and_log_and_ends_at_sigterm() {
    let scratch = Scratch::new("lane-case");
    let mut run = started("e1", "ends", None, scratch);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    assert_eq!(
        run.case.ended().expect("the look reads"),
        None,
        "the case runs"
    );
    let words = fs::read_to_string(run.state.join("words")).expect("the words read");
    assert_eq!(words, format!("{}\nends\ne1\n", run.state.display()));
    let variables = fs::read_to_string(run.state.join("variables")).expect("the variables read");
    let expected: String = VARIABLES
        .iter()
        .enumerate()
        .map(|(at, name)| format!("{name}=value {at}\n"))
        .collect();
    assert_eq!(variables, expected);
    let path = fs::read_to_string(run.state.join("path")).expect("the path reads");
    assert_eq!(
        path.trim_end_matches('\n'),
        std::env::var("PATH").expect("the test process holds a PATH"),
        "the case takes the caller's environment beside the five variables"
    );
    run.case.terminate().expect("SIGTERM is sent");
    let code = run
        .case
        .wait(&mut record, Duration::from_secs(20))
        .expect("the wait reads");
    assert_eq!(code, Some(4), "the stand-in's TERM handler ended it");
    assert!(run.state.join("terminated").exists());
    assert_eq!(run.case.ended().expect("the look reads"), Some(4));
    run.case
        .terminate()
        .expect("a reaped case gets no signal and no error");
    let log = fs::read_to_string(&run.log).expect("the log reads");
    assert_eq!(log, "to standard output\nto standard error\n");
    drop(run.scratch);
}

/// A case that ignores SIGTERM outlives a bounded wait, which returns none, and SIGKILL ends it with
/// the code -9.
#[test]
fn the_real_case_outlives_a_bounded_wait_and_ends_at_sigkill() {
    let scratch = Scratch::new("lane-kill");
    let mut run = started("e1", "stays", None, scratch);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    run.case.terminate().expect("SIGTERM is sent");
    let code = run
        .case
        .wait(&mut record, Duration::from_millis(300))
        .expect("the wait reads");
    assert_eq!(code, None, "the bound passed with the case standing");
    assert_eq!(
        run.case.kill(&mut record).expect("SIGKILL ends the case"),
        -9
    );
    assert_eq!(run.case.ended().expect("the look reads"), Some(-9));
}

/// The case started with the reservation holds the reservation's lock file open; the same start
/// without one holds no such descriptor.
#[test]
fn the_real_case_holds_the_reservation_only_where_the_start_passes_it() {
    for reserved in [true, false] {
        let scratch = Scratch::new("lane-reserve");
        let custody = scratch.path().join("custody");
        fs::create_dir(&custody).expect("the custody directory is made");
        let reservation = reserve_host(&custody)
            .expect("the reservation opens")
            .expect("the host is free");
        let mut run = started("e1", "ends", reserved.then_some(&reservation), scratch);
        let descriptors = fs::read_to_string(run.state.join("descriptors")).expect("reads");
        let lock = custody.join("fis.lock").display().to_string();
        assert_eq!(
            descriptors.lines().any(|line| line == lock),
            reserved,
            "the case holds the lock exactly where the start passes it: {descriptors}"
        );
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        run.case.terminate().expect("SIGTERM is sent");
        assert_eq!(
            run.case
                .wait(&mut record, Duration::from_secs(20))
                .expect("the wait reads"),
            Some(4)
        );
        drop(reservation);
    }
}
