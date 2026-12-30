use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Write;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Stdio};

use serde_json::Value;

use super::super::super::super::gated::authority::based;
use super::super::super::super::gated::commands::{Cased, crash_alone, worded};
use super::super::super::super::gated::crash::{Signals, kill_by};
use super::super::super::super::gated::instants::{Given, line};
use super::super::super::commands::{Owner, Var};
use super::super::super::exercise::{record_name, start_record};
use super::super::super::inputs::{Base, Reader};
use super::super::super::measure::{Steps, clock_us};
use super::super::super::owner::FORM;
use super::super::super::owner_tests::Scratch;
use super::super::super::state;
use super::super::super::units::{Elsewhere, Live, Policy, Stopped, Units, system_tool, unit_name};
use super::super::{Binder, Host, spawn_quiet};
use super::gated::{
    ByRecord, Lined, Mained, Noted, OTHER_CAUSE, OWNER_CASE, PROCESS, Process, UNREAD_STATUS,
    Unkilled, by_kill, counted, exit_of, kind_stated, main_of, on_disk, owner_with, prepare_by,
    prepare_each, recording, started, started_at, wait_status,
};
use super::{KIND, Local, SERIAL, VOLUME};
use crate::failover::records::Reach;

const BOOT: &str = "01234567-89ab-cdef-0123-456789abcdef";
const OTHER_BOOT: &str = "fedcba98-7654-3210-fedc-ba9876543210";

fn base(dir: &Path) -> Base {
    Base {
        run: "run-1".to_owned(),
        cycle: 7,
        ..based(dir.to_path_buf())
    }
}

struct Sleeper(Child);

impl Sleeper {
    fn started() -> Self {
        let mut command = system_tool("sleep").expect("the sleep tool");
        command
            .arg("600")
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        let mut quiet = spawn_quiet();
        let child = super::super::spawned(&mut quiet, command.stdout(Stdio::null()));
        let child = child.expect("a sleeping child");
        Self(child)
    }

    fn process(&self, base: &Base, ordinal: u64) -> Process {
        let pid = self.0.id();
        Process {
            form: FORM,
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal,
            boot: BOOT.to_owned(),
            pid,
            started: started_at(Path::new("/proc"), pid).expect("the child's start time"),
        }
    }

    fn runs(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct NoUnits(Option<u32>);

impl Mained for NoUnits {
    fn main_pid(&mut self, unit: &str, _: u64) -> Result<u32, String> {
        self.0.ok_or_else(|| format!("{unit} has no main process"))
    }
}

impl Units for NoUnits {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        Ok(Vec::new())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        panic!("the kill stops {unit} through no unit command");
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<Policy, Elsewhere> {
        Ok(Policy::Unkilled)
    }
}

fn killed(
    base: &Base,
    (unit, main): (&str, Option<u32>),
    noted: &RefCell<Noted>,
) -> Result<(), String> {
    let mut units = ByRecord {
        units: NoUnits(main),
        base: base.clone(),
        boot: Some(BOOT.to_owned()),
        proc: Path::new("/proc"),
        noted,
    };
    let limit = clock_us().expect("the clock") + 10_000_000;
    units.kill(unit, limit)
}

#[test]
fn kill_ends_the_one_recorded_process_and_reads_the_signal_that_ended_it() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let mut owner = Sleeper::started();
    let mut bystander = Sleeper::started();
    let process = owner.process(&base, 3);
    assert_eq!(process.lodged(&base.state), Ok(()));
    let noted = RefCell::new(Noted::default());
    let unit = (unit_name(&base, 3), Some(owner.0.id()));
    assert_eq!(killed(&base, (&unit.0, unit.1), &noted), Ok(()));
    let status = owner.0.wait().expect("the owner's exit");
    assert_eq!(status.signal(), Some(libc::SIGKILL));
    assert!(
        bystander.runs(),
        "the signal went to the recorded process alone"
    );
    let noted = noted.into_inner();
    assert!(!noted.unsignalled);
    let text = String::from_utf8(noted.lines).expect("the line");
    let stated = text
        .strip_prefix("\nPROCESS ")
        .and_then(|line| line.strip_suffix('\n'));
    let stated: Value = serde_json::from_str(stated.expect("one PROCESS line")).unwrap();
    assert_eq!(stated["unit"], "run-1-7-3");
    assert_eq!(stated["pid"], owner.0.id());
    assert_eq!(stated["signal"], "SIGKILL");
    assert_eq!(stated["wait_status"], libc::SIGKILL);
}

#[test]
fn a_process_record_that_is_missing_foreign_malformed_or_of_another_start_takes_no_signal() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let mut owner = Sleeper::started();
    let gone = {
        let mut ended = Sleeper::started();
        let process = ended.process(&base, 0);
        let _ = ended.0.kill();
        let _ = ended.0.wait();
        process
    };
    let own = |ordinal: u64| owner.process(&base, ordinal);
    let padded = |ordinal: u64| format!(" {}", line(&own(ordinal)));
    let widened = |ordinal: u64| {
        let mut value = serde_json::to_value(own(ordinal)).unwrap();
        value["group"] = Value::from(1);
        format!("{value}\n")
    };
    let rows: [(u64, Option<String>, &str, &str); 9] = [
        (10, None, "is missing", "no record"),
        (
            11,
            Some(line(&Process {
                run: "run-2".to_owned(),
                ..own(11)
            })),
            "another form, run, cycle or ordinal",
            "another run",
        ),
        (
            12,
            Some(line(&Process {
                cycle: 8,
                ..own(12)
            })),
            "another form, run, cycle or ordinal",
            "another cycle",
        ),
        (
            13,
            Some(line(&own(14))),
            "another form, run, cycle or ordinal",
            "another ordinal",
        ),
        (15, Some("process\n".to_owned()), "is no record", "no JSON"),
        (16, Some(padded(16)), "is no record", "a padded line"),
        (17, Some(widened(17)), "other members", "a member more"),
        (
            18,
            Some(line(&Process {
                started: own(18).started + 1,
                ..own(18)
            })),
            "started at another time",
            "another start time",
        ),
        (
            19,
            Some(line(&Process {
                boot: OTHER_BOOT.to_owned(),
                ..own(19)
            })),
            "another boot",
            "another boot",
        ),
    ];
    for (ordinal, text, refusal, arm) in rows {
        if let Some(text) = text {
            let name = record_name(PROCESS, ordinal);
            state::lodged_first(&base.state, &name, text.as_bytes()).expect(arm);
        }
        let noted = RefCell::new(Noted::default());
        let unit = (unit_name(&base, ordinal), Some(owner.0.id()));
        let refused = killed(&base, (&unit.0, unit.1), &noted).expect_err(arm);
        assert!(refused.contains(refusal), "{arm}: {refused}");
        let noted = noted.into_inner();
        assert!(noted.unsignalled && noted.lines.is_empty(), "{arm}");
    }
    let ended = Process {
        ordinal: 20,
        ..gone
    };
    assert_eq!(ended.lodged(&base.state), Ok(()));
    let noted = RefCell::new(Noted::default());
    let unit = (unit_name(&base, 20), Some(ended.pid));
    let refused = killed(&base, (&unit.0, unit.1), &noted).expect_err("a process that ended");
    assert!(
        refused.contains(&format!("the process {}", ended.pid)),
        "{refused}"
    );
    assert!(noted.into_inner().unsignalled);
    assert!(
        owner.runs(),
        "no refusal signalled the process the records name"
    );
    let mut other = Sleeper::started();
    let foreign = other.process(&base, 21);
    assert_eq!(foreign.lodged(&base.state), Ok(()));
    let noted = RefCell::new(Noted::default());
    let unit = (unit_name(&base, 21), Some(owner.0.id()));
    let refused = killed(&base, (&unit.0, unit.1), &noted).expect_err("another live child");
    assert!(refused.contains("the unit's main process"), "{refused}");
    assert!(noted.into_inner().unsignalled);
    assert!(other.runs(), "the child the record names still runs");
    let noted = RefCell::new(Noted::default());
    let none = killed(&base, (&unit.0, None), &noted).expect_err("a unit with no main process");
    assert!(none.contains("has no main process"), "{none}");
    assert!(noted.into_inner().unsignalled && other.runs());
    assert_eq!(
        [main_of("4711\n"), main_of("0\n"), main_of("4711")],
        [Some(4711), None, None]
    );
    assert_eq!(
        [main_of("+7\n"), main_of("07\n"), main_of("7\n8\n")],
        [None, None, None]
    );
}

#[test]
fn an_owner_that_ended_by_itself_takes_no_signal_and_no_kill_is_printed() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let mut command = system_tool("sh").expect("the shell");
    let command = command.args(["-c", "kill -ABRT $$"]).stdin(Stdio::null());
    let mut quiet = spawn_quiet();
    let child = super::super::spawned(&mut quiet, command.stdout(Stdio::null()));
    let child = child.expect("an aborting child");
    drop(quiet);
    let mut owner = Sleeper(child);
    let pid = owner.0.id();
    let begun = std::time::Instant::now();
    let ended = || {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        stat.rsplit_once(") ")
            .is_some_and(|(_, rest)| rest.starts_with('Z'))
    };
    while !ended() {
        assert!(begun.elapsed().as_secs() < 10, "the child did not end");
        std::thread::yield_now();
    }
    assert_eq!(owner.process(&base, 3).lodged(&base.state), Ok(()));
    let noted = RefCell::new(Noted::default());
    let unit = (unit_name(&base, 3), Some(pid));
    let refused = killed(&base, (&unit.0, unit.1), &noted).expect_err("an owner that aborted");
    assert!(refused.contains("ended by itself"), "{refused}");
    let noted = noted.into_inner();
    assert!(
        noted.unsignalled && noted.lines.is_empty(),
        "no PROCESS line"
    );
    let status = owner.0.wait().expect("the child's exit");
    assert_eq!(
        status.signal(),
        Some(libc::SIGABRT),
        "the child's own signal"
    );
}

#[test]
fn a_unit_of_another_name_than_the_cycle_s_takes_no_signal() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let mut owner = Sleeper::started();
    assert_eq!(owner.process(&base, 3).lodged(&base.state), Ok(()));
    for unit in [
        "run-2-7-3",
        "run-1-8-3",
        "run-1-7-+3",
        "run-1-7-03",
        "run-1-7-",
    ] {
        let noted = RefCell::new(Noted::default());
        let refused = killed(&base, (unit, None), &noted).expect_err(unit);
        assert!(
            refused.contains("is no unit of this cycle"),
            "{unit}: {refused}"
        );
        assert!(noted.into_inner().unsignalled, "{unit}");
    }
    assert!(owner.runs());
}

#[test]
fn the_kernel_s_report_of_an_ended_process_is_read_for_the_recorded_start_alone() {
    let scratch = Scratch::new();
    let stat = |state: &str, started: u64, status: i32| {
        let zeros = |count: usize| vec!["0"; count].join(" ");
        let text = format!(
            "41 (a) b) {state} {} {started} {} {status}\n",
            zeros(18),
            zeros(29)
        );
        let dir = scratch.path().join("41");
        let _ = std::fs::create_dir(&dir);
        std::fs::write(dir.join("stat"), text).expect("the stat file");
    };
    stat("Z", 77, 9);
    assert_eq!(started_at(scratch.path(), 41), Some(77));
    assert_eq!(wait_status(scratch.path(), 41, 77), Some(9));
    assert_eq!(wait_status(scratch.path(), 41, 78), None, "another start");
    assert_eq!(wait_status(scratch.path(), 42, 77), None, "no such process");
    stat("S", 77, 9);
    assert_eq!(
        wait_status(scratch.path(), 41, 77),
        None,
        "a process that runs"
    );
    let killed = [9, 137].map(by_kill);
    assert_eq!(killed, [true; 2], "SIGKILL, with the core flag or without");
    let other = [0, 6, 134, 256, 15].map(by_kill);
    assert_eq!(
        other, [false; 5],
        "an exit, SIGABRT with a core or without, SIGTERM"
    );
}

#[test]
fn the_process_s_line_stands_ahead_of_what_kill_prints() {
    let noted = RefCell::new(Noted::default());
    noted.borrow_mut().lines.extend(b"\nPROCESS {}\n");
    let mut out = Lined(&noted, Vec::new());
    out.write_all(b"\nKILL {}\n").unwrap();
    out.write_all(b"\nRELEASE {}\n").unwrap();
    assert_eq!(out.1, b"\nPROCESS {}\n\nKILL {}\n\nRELEASE {}\n");
}

#[test]
fn the_process_s_line_is_written_at_the_flush_of_a_kill_that_prints_no_line() {
    let noted = RefCell::new(Noted::default());
    noted.borrow_mut().lines.extend(b"\nPROCESS {}\n");
    let mut out = Lined(&noted, Vec::new());
    out.write_all(b"").and_then(|()| out.flush()).unwrap();
    assert_eq!(out.1, b"\nPROCESS {}\n");
    out.flush().unwrap();
    assert_eq!(out.1, b"\nPROCESS {}\n", "the line is written once");
}

#[test]
fn a_refused_unit_beside_one_that_took_the_signal_leaves_the_kill_its_own_exit() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let (owner, mut other) = (Sleeper::started(), Sleeper::started());
    assert_eq!(owner.process(&base, 3).lodged(&base.state), Ok(()));
    let noted = RefCell::new(Noted::default());
    let recorded = (unit_name(&base, 3), Some(owner.0.id()));
    assert_eq!(killed(&base, (&recorded.0, recorded.1), &noted), Ok(()));
    let unrecorded = (unit_name(&base, 4), Some(other.0.id()));
    let refused = killed(&base, (&unrecorded.0, unrecorded.1), &noted);
    let refused = refused.expect_err("a unit with no process record");
    assert!(refused.contains("is missing"), "{refused}");
    assert!(other.runs(), "the unit with no record took no signal");
    let noted = noted.into_inner();
    let text = String::from_utf8(noted.lines.clone()).expect("the line");
    let lines = text.matches("\nPROCESS ").count();
    assert!(lines == 1 && text.contains(&recorded.0), "{text}");
    assert_eq!(exit_of(&noted, 1), 1, "a signal went out");
}

#[test]
fn a_wait_status_of_another_cause_than_the_kill_s_signal_counts_no_kill() {
    let line = r#"{"pid":41}"#.to_owned();
    for status in [6, 134, 0] {
        let ended = counted(41, Some(status), line.clone());
        let other = matches!(&ended, Err(Unkilled::Other(stated, _)) if *stated == line);
        assert!(other, "{status}: {ended:?}");
        let mut noted = Noted::default();
        assert!(noted.took(ended).is_err(), "{status}: no kill is counted");
        assert_eq!(noted.lines, b"\nPROCESS {\"pid\":41}\n", "{status}");
        assert!(noted.other && noted.signalled, "{status}");
        assert_eq!(exit_of(&noted, 0), OTHER_CAUSE, "{status}");
    }
    for status in [9, 137] {
        let killed = counted(41, Some(status), line.clone());
        assert_eq!(killed, Ok(line.clone()), "{status}");
    }
    let unread = counted(41, None, line.clone());
    assert!(matches!(unread, Err(Unkilled::Collected(stated, _)) if stated == line));
}

fn var(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
    let named: HashMap<String, String> = (pairs.iter())
        .map(|(short, value)| (Reader::name(short), (*value).to_owned()))
        .collect();
    move |name| named.get(name).map(OsString::from)
}

const NVME: [(&str, &str); 2] = [
    (VOLUME, "vol-0a1b2c3d4e5f60718"),
    (SERIAL, "AWS1F2E3D4C5B6A7980"),
];

fn local(state: &Path) -> Local {
    let binder = Binder::new(Host::system(), state.to_owned());
    Local::worded(&var(&NVME), binder, "nvme").expect("the kind's owner")
}

#[test]
fn the_start_s_owner_hands_its_unit_the_crash_s_word_behind_the_kind_s_and_names_this_owner_case() {
    let scratch = Scratch::new();
    let plain = Owner::passed(&local(scratch.path()));
    let names = Owner::read_names(&local(scratch.path()));
    let rows = [
        ("INSTANT", "payload-write-outstanding"),
        ("POINT", "segment-write"),
    ];
    for (short, word) in rows {
        let words = [(short, word), ("RUN", "run-1"), ("CYCLE", "7")];
        let crash = Given::read(&var(&words)).expect("a crash's word");
        let cased = Cased(local(scratch.path()), crash);
        let owner = worded(&var(&words), cased).expect("the start's owner");
        let passed = owner.passed();
        assert_eq!(passed[..plain.len()], plain[..], "the kind's words first");
        let handed = (Reader::name(short), word.to_owned());
        assert_eq!(passed[plain.len()..], [handed], "{short}");
        let read = owner.read_names();
        assert_eq!(read[..names.len()], names[..]);
        for name in ["KESTRIKE_CELL_INSTANT", "KESTRIKE_CELL_POINT"] {
            assert!(read[names.len()..].contains(&name.to_owned()), "{name}");
        }
        assert_eq!(
            owner.case(),
            "storage::device::spdk::hardware_tests::cell::binding::kinds::gated_owner"
        );
        assert_eq!(owner.case(), OWNER_CASE);
        assert_eq!(owner.state_dir(), scratch.path());
        let stated = Some("vol-0a1b2c3d4e5f60718".to_owned());
        assert_eq!(owner.stated_volume(), stated, "the kind's stated volume");
    }
}

#[test]
fn a_word_of_a_state_of_the_write_path_is_refused_and_a_crash_s_word_passes() {
    let refused = crash_alone(&var(&[("INSTANT", "segment-write")])).unwrap_err();
    assert!(refused.starts_with("KESTRIKE_CELL_INSTANT: "), "{refused}");
    assert!(refused.contains("the network-disk kind alone"), "{refused}");
    let control = [("ARM", "control"), ("INSTANT", "segment-write")];
    assert_eq!(
        crash_alone(&var(&control)),
        Ok(()),
        "the control arm reads no state"
    );
    for word in [
        "payload-write-outstanding",
        "suffix-write-outstanding",
        "streaming",
    ] {
        assert_eq!(crash_alone(&var(&[("INSTANT", word)])), Ok(()), "{word}");
    }
    assert_eq!(crash_alone(&var(&[])), Ok(()));
    assert!(crash_alone(&var(&[("INSTANT", "no-such-word")])).is_err());
}

#[test]
fn the_owner_records_its_own_process_once_ahead_of_its_tenure() {
    let scratch = Scratch::new();
    let owner = local(scratch.path());
    let words = [("RUN", "run-1"), ("CYCLE", "7"), ("ORDINAL", "3")];
    assert_eq!(recording(&var(&words), &owner, Some(BOOT)), Ok(()));
    let read = Process::read(scratch.path(), &base(scratch.path()), 3).expect("the record");
    let pid = std::process::id();
    assert_eq!((read.pid, read.boot.as_str()), (pid, BOOT));
    assert_eq!(Some(read.started), started_at(Path::new("/proc"), pid));
    let again = recording(&var(&words), &owner, Some(BOOT)).unwrap_err();
    assert!(again.starts_with("cell-process.3: "), "{again}");
    let unread = recording(&var(&words), &owner, None).unwrap_err();
    assert_eq!(unread, "the host's boot id is unreadable");
    let unnumbered = [("RUN", "run-1"), ("CYCLE", "7")];
    assert!(recording(&var(&unnumbered), &owner, Some(BOOT)).is_err());
}

#[test]
fn each_entry_runs_under_the_kind_s_label_and_the_shared_commands() {
    let source = include_str!("prepare.rs");
    let (_, run) = source.split_once("\npub(super) fn run(").unwrap();
    let (run, _) = run.split_once("\n}\n").unwrap();
    let steps = [
        "let _labelled = labelled(",
        "command(&|name| std::env::var_os(name))",
    ];
    let places = steps.map(|step| run.find(step).unwrap_or_else(|| panic!("{step}")));
    assert!(
        places.is_sorted(),
        "the label is held across the command: {places:?}"
    );
    let entries = include_str!("../kinds.rs");
    for entry in [
        "fn gated_prepare() {\n    gated::run(\"prepare\", gated::prepare_command);\n}",
        "fn gated_start() {\n    gated::run(\"start\", gated::start_command);\n}",
        "fn gated_owner() {\n    gated::run(\"owner\", gated::owner_command);\n}",
        "fn gated_fill() {\n    gated::run(\"fill\", gated::fill_command);\n}",
        "fn gated_kill() {\n    gated::run(\"kill\", gated::kill_command);\n}",
        "fn gated_reuse() {\n    gated::run(\"reuse\", gated::reuse_command);\n}",
        "fn gated_check() {\n    gated::run(\"check\", gated::check_command);\n}",
        "fn gated_loop() {\n    gated::run(\"loop\", gated::loop_command);\n}",
        "fn gated_blank() {\n    gated::run(\"blank\", gated::blank_command);\n}",
        "fn gated_return() {\n    gated::run(\"return\", gated::return_command);\n}",
    ] {
        assert_eq!(entries.matches(entry).count(), 1, "{entry}");
    }
    assert_eq!(
        entries.matches("gated::run(").count(),
        11,
        "ten cases and the subcommand"
    );
    assert_eq!(
        super::super::PARKS,
        OWNER_CASE,
        "the owner whose parked entry the loop reads"
    );
    let source = include_str!("gated.rs");
    for body in [
        "pub(super) fn fill_command(var: Var<'_>) -> i32 {\n    held_first(var, |exercise, state| crash::fill_in(var, exercise, state))\n}",
        "pub(super) fn reuse_command(var: Var<'_>) -> i32 {\n    held_first(var, crash::reuse_in)\n}",
        "pub(super) fn check_command(var: Var<'_>) -> i32 {\n    held_first(var, crash::check_in)\n}",
    ] {
        assert_eq!(source.matches(body).count(), 1, "{body}");
    }
    let (_, first) = source.split_once("\npub(super) fn held_by(").unwrap();
    let (first, _) = first.split_once("\n}\n").unwrap();
    let steps = [
        "commands::state_held(&exercise.base.state, owner)?;",
        "held_to_cycle(var, ",
        "Ok((exercise, held)) => command(exercise, StateDir::Held(held)),",
    ];
    let places = steps.map(|step| first.find(step).unwrap_or_else(|| panic!("{step}")));
    assert!(
        places.is_sorted(),
        "the words are held ahead of the command: {places:?}"
    );
    assert_eq!(source.matches("=> command(exercise").count(), 1);
    assert_eq!(source.matches("held_by(").count(), 2, "one caller");
    assert_eq!(
        source
            .matches("self.ran(\"systemctl\", &words, (true, limit_us))")
            .count(),
        1
    );
    assert_eq!(source.matches("shown_words(unit, \"MainPID\")").count(), 1);
    assert_eq!(source.matches("systemctl").count(), 2);
    assert_eq!(source.matches("SYS_pidfd_send_signal").count(), 1);
    assert_eq!(source.matches("SYS_pidfd_open").count(), 1);
    assert_eq!(source.matches("libc::kill").count(), 0);
    let (_, prepare) = include_str!("prepare.rs")
        .split_once("\npub(super) fn prepare_by(")
        .unwrap();
    let (prepare, _) = prepare.split_once("\n}\n").unwrap();
    let first = "    let var: Var<'_> = &once_each(var, vec![Reader::name(KIND)]);\n    let stated = match kind_stated(var).and_then(|()| Stated::read(var, host)) {";
    assert_eq!(prepare.matches(first).count(), 1, "{prepare}");
    let (_, start) = source.split_once("\npub(super) fn started(").unwrap();
    let (start, _) = start.split_once("\n}\n").unwrap();
    let first = ") -> Result<Box<dyn Owner>, String> {\n    let var: Var<'_> = &once(var, Reader::name(KIND));\n    kind_stated(var)?;\n";
    assert_eq!(start.matches(first).count(), 1, "{start}");
    let command =
        "pub(super) fn start_command(var: Var<'_>) -> i32 {\n    start_with(var, &started)\n}";
    assert_eq!(source.matches(command).count(), 1);
}

/// `prepare` lays the cycle's record for a local NVMe disk and for an `st1` volume, under the volume the kind
/// states, and exits 2 with nothing laid for kind `hdd` with a stated serial. A `prepare` that hands every
/// kind on lays a record for the third. A volume of kind `ebs` takes the record of shared reach.
#[test]
fn prepare_lays_no_record_for_a_directly_attached_rotating_disk() {
    let host = Host::system();
    let cache = (VOLUME, "vol-0a1b2c3d4e5f60718");
    let serial = (SERIAL, "AWS1F2E3D4C5B6A7980");
    let direct = var(&[cache, serial, (KIND, "hdd")]);
    let unlaid =
        |_: Var<'_>, _: Reach| -> i32 { panic!("a record is laid for a directly attached disk") };
    assert_eq!(prepare_by(&direct, &host, unlaid), 2);
    let st1 = (VOLUME, "vol-0123456789abcdef0");
    for unstated in [&[cache, serial][..], &[st1][..]] {
        let unlaid =
            |_: Var<'_>, _: Reach| -> i32 { panic!("a record is laid with no stated kind") };
        assert_eq!(prepare_by(&var(unstated), &host, unlaid), 2, "{unstated:?}");
        let refused = kind_stated(&var(unstated)).unwrap_err();
        assert!(
            refused.starts_with("KESTRIKE_CELL_KIND: nvme or hdd"),
            "{refused}"
        );
    }
    let nvme: (&[(&str, &str)], _, _) =
        (&[cache, serial, (KIND, "nvme")], cache.1, Reach::Instance);
    let hdd: (&[(&str, &str)], _, _) = (&[st1, (KIND, "hdd")], st1.1, Reach::Attached);
    for (pairs, volume, reach) in [nvme, hdd] {
        let laid = |stated: Var<'_>, signed: Reach| {
            let named = stated(&Reader::name(VOLUME));
            assert_eq!(named, Some(OsString::from(volume)), "{pairs:?}");
            assert_eq!(signed, reach, "{pairs:?}");
            7
        };
        assert_eq!(prepare_by(&var(pairs), &host, laid), 7, "{pairs:?}");
        assert_eq!(prepare_each(&var(pairs), &host, laid), 7, "{pairs:?}");
    }
    let shared = |stated: Var<'_>, signed: Reach| {
        assert_eq!(stated(&Reader::name(VOLUME)), Some(st1.1.into()));
        assert_eq!(signed, Reach::Shared);
        7
    };
    let ebs = var(&[st1, (KIND, "ebs")]);
    assert_eq!(prepare_each(&ebs, &host, shared), 7);
    assert_eq!(prepare_each(&direct, &host, unlaid), 2);
}

#[test]
fn prepare_refuses_a_wrong_word_of_the_run_ahead_of_its_record() {
    let host = Host::system();
    let mut words = vec![
        (VOLUME, "vol-0a1b2c3d4e5f60718"),
        (SERIAL, "AWS1F2E3D4C5B6A7980"),
        (KIND, "nvme"),
        ("OWNER", "product"),
        ("SINCE_TRIM_BYTES", "0"),
    ];
    let laid = |_: Var<'_>, _: Reach| 7;
    assert_eq!(prepare_by(&var(&words), &host, laid), 7);
    words.push(("LOADS", "hits:closed"));
    let unlaid = |_: Var<'_>, _: Reach| -> i32 { panic!("a record is laid beside a wrong word") };
    assert_eq!(prepare_by(&var(&words), &host, unlaid), 2);
}

/// A process whose wait status was collected ahead of the kill's read ends the kill with `PROCESS`, no
/// counted kill and an exit of its own, so that a cell runs the cycle again. A kill that takes an absent
/// status for its own signal's returns `Ok` here and exits 0.
#[test]
fn a_wait_status_collected_ahead_of_the_read_counts_no_kill_and_exits_with_its_own_code() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let mut owner = Sleeper::started();
    let process = owner.process(&base, 3);
    assert_eq!(process.lodged(&base.state), Ok(()));
    // The `stat` file this kill reads states a running process of the record's start time, ahead of the
    // signal and behind the process's end: the read behind the end finds no ended process to report.
    let proc = scratch.path().join("proc");
    let pid = owner.0.id();
    let entry = proc.join(pid.to_string());
    std::fs::create_dir_all(&entry).expect("the process's directory");
    let zeros = |count: usize| vec!["0"; count].join(" ");
    let running = format!(
        "{pid} (sleep) S {} {} {} 0\n",
        zeros(18),
        process.started,
        zeros(29)
    );
    std::fs::write(entry.join("stat"), running).expect("the stat file");
    let noted = RefCell::new(Noted::default());
    let mut units = ByRecord {
        units: NoUnits(Some(pid)),
        base: base.clone(),
        boot: Some(BOOT.to_owned()),
        proc: &proc,
        noted: &noted,
    };
    let limit = clock_us().expect("the clock") + 10_000_000;
    let uncounted = units.kill(&unit_name(&base, 3), limit);
    let uncounted = uncounted.expect_err("a status that was collected");
    assert!(
        uncounted.contains("collected ahead of the read"),
        "{uncounted}"
    );
    let status = owner.0.wait().expect("the owner's exit");
    assert_eq!(status.signal(), Some(libc::SIGKILL), "the signal was sent");
    let noted = noted.into_inner();
    assert_eq!(
        (noted.unsignalled, noted.other, noted.collected),
        (false, false, true)
    );
    let text = String::from_utf8(noted.lines.clone()).expect("the line");
    let stated = text
        .strip_prefix("\nPROCESS ")
        .and_then(|line| line.strip_suffix('\n'));
    let stated: Value = serde_json::from_str(stated.expect("one PROCESS line")).unwrap();
    assert_eq!(stated["pid"], pid);
    assert_eq!(stated["wait_status"], Value::Null);
    assert_eq!([exit_of(&noted, 0), exit_of(&noted, 1)], [UNREAD_STATUS; 2]);
    assert_eq!(UNREAD_STATUS, 4);
    let exits = [
        (Noted::default(), 0, 0),
        (Noted::default(), 1, 1),
        (
            Noted {
                unsignalled: true,
                collected: true,
                ..Noted::default()
            },
            0,
            2,
        ),
        (
            Noted {
                other: true,
                collected: true,
                ..Noted::default()
            },
            0,
            OTHER_CAUSE,
        ),
        (
            Noted {
                unsignalled: true,
                signalled: true,
                ..Noted::default()
            },
            1,
            1,
        ),
        (
            Noted {
                unsignalled: true,
                signalled: true,
                collected: true,
                ..Noted::default()
            },
            0,
            UNREAD_STATUS,
        ),
    ];
    for (noted, exit, read) in exits {
        assert_eq!(exit_of(&noted, exit), read);
    }
    let line = r#"{"pid":41}"#.to_owned();
    for (sent, read) in [
        (Unkilled::Unended("outlived its limit".to_owned()), 1),
        (
            Unkilled::Collected(line, "no status".to_owned()),
            UNREAD_STATUS,
        ),
    ] {
        let mut noted = Noted::default();
        let refused = noted.took(Err(Unkilled::Unsignalled("no record".to_owned())));
        assert_eq!(refused, Err("no record".to_owned()));
        assert!(noted.took(Err(sent)).is_err());
        assert!(
            noted.unsignalled && noted.signalled,
            "a unit that was refused, then one whose signal went out"
        );
        assert_eq!(exit_of(&noted, 1), read);
    }
}

/// `start` builds its owner for a cycle that states its kind, and refuses one that states none with the
/// variable's name. A `start` that takes the kind's default builds an owner for the second row.
#[test]
fn a_start_builds_its_owner_for_a_stated_kind_alone() {
    let scratch = Scratch::new();
    let binder = || Binder::new(Host::system(), scratch.path().to_owned());
    let crash = ("INSTANT", "payload-write-outstanding");
    let stated = [
        NVME[0],
        NVME[1],
        (KIND, "nvme"),
        crash,
        ("RUN", "run-1"),
        ("CYCLE", "7"),
    ];
    let given = |words: &[(&str, &str)]| Given::read(&var(words)).expect("a crash's word");
    let owner = started(&var(&stated), binder(), Some("nvme"), given(&stated));
    assert_eq!(owner.map(|owner| owner.case()), Ok(OWNER_CASE));
    let mut state = stated;
    state[3] = ("INSTANT", "segment-write");
    let refused = started(&var(&state), binder(), Some("nvme"), Given::default());
    let refused = refused.map(|owner| owner.case()).unwrap_err();
    assert!(refused.contains("the network-disk kind alone"), "{refused}");
    let unstated = [NVME[0], NVME[1], crash, ("RUN", "run-1"), ("CYCLE", "7")];
    let refused = started(&var(&unstated), binder(), Some("nvme"), given(&unstated));
    let Err(refused) = refused else {
        panic!("a start with no stated kind built an owner");
    };
    assert!(
        refused.starts_with("KESTRIKE_CELL_KIND: nvme or hdd"),
        "{refused}"
    );
}

/// `started` and `prepare_by` each use the same `KESTRIKE_CELL_KIND` reading to check its presence and bind
/// the device kind.
#[test]
fn a_start_and_a_prepare_take_one_reading_of_the_kind_s_word() {
    let scratch = Scratch::new();
    let binder = Binder::new(Host::system(), scratch.path().to_owned());
    let crash = ("INSTANT", "payload-write-outstanding");
    let given = var(&[NVME[0], NVME[1], crash, ("RUN", "run-1"), ("CYCLE", "7")]);
    let (kind, asked) = (Reader::name(KIND), std::cell::Cell::new(0_u32));
    let changing = |name: &str| match name == kind {
        true => {
            asked.set(asked.get() + 1);
            (asked.get() == 1).then(|| OsString::from("hdd"))
        }
        false => given(name),
    };
    let crash = Given::read(&given).expect("a crash's word");
    let owner = started(&changing, binder, Some("nvme"), crash);
    assert_eq!(
        owner.map(|owner| owner.case()),
        Err("kind nvme: KESTRIKE_CELL_KIND states hdd".to_owned()),
        "the start holds the workload's kind to the word it read"
    );
    assert_eq!(asked.get(), 1, "the start's lookups of the kind's word");
    asked.set(0);
    let unlaid = |_: Var<'_>, _: Reach| -> i32 { panic!("a record is laid for kind nvme") };
    assert_eq!(prepare_by(&changing, &Host::system(), unlaid), 2);
    assert_eq!(asked.get(), 1, "the prepare's lookups of the kind's word");
}

#[test]
fn a_loop_a_blank_and_a_return_take_one_reading_of_the_kind_s_word() {
    let st1 = var(&[(VOLUME, "vol-0123456789abcdef0")]);
    let (kind, asked) = (Reader::name(KIND), std::cell::Cell::new(0_u32));
    let changing = |name: &str| match name == kind {
        true => {
            asked.set(asked.get() + 1);
            (asked.get() == 1).then(|| OsString::from("nvme"))
        }
        false => st1(name),
    };
    let reached = std::cell::Cell::new(None);
    let exit = on_disk(&changing, |_, disks| {
        reached.set(Some(disks.reach));
        7
    });
    assert_eq!(
        (exit, reached.get()),
        (2, None),
        "kind nvme with an st1 volume ID and no serial is refused, and no disk is acted on"
    );
    assert_eq!(asked.get(), 1, "the lookups of the kind's word");
}

#[test]
fn the_owner_holds_the_instant_it_arms_from_to_the_words_of_a_disk_that_one_host_reaches() {
    let scratch = Scratch::new();
    let binder = Binder::new(Host::system(), scratch.path().to_owned());
    let stated = [("RUN", "run-1"), ("CYCLE", "7"), ("ORDINAL", "1")];
    let words = var(&[
        NVME[0],
        NVME[1],
        (KIND, "nvme"),
        stated[0],
        stated[1],
        stated[2],
    ]);
    let (instant, asked) = (Reader::name("INSTANT"), std::cell::Cell::new(0_u32));
    let changing = |name: &str| match name == instant {
        true => {
            asked.set(asked.get() + 1);
            let word = match asked.get() {
                1 => "segment-write",
                _ => "payload-write-outstanding",
            };
            Some(OsString::from(word))
        }
        false => words(name),
    };
    let exit = owner_with(&changing, |var, kind| {
        let armed = var(&instant);
        assert_eq!(armed, Some(OsString::from("segment-write")));
        let refused = kind(binder, Some("nvme")).map(|owner| owner.case());
        let refused = refused.expect_err("an owner armed with a state of the write path");
        assert!(refused.contains("the network-disk kind alone"), "{refused}");
        7
    });
    assert_eq!(
        (exit, asked.get()),
        (7, 1),
        "the lookups of the instant's word"
    );
}

/// The units of one owner under a `kill`: its unit stands in the next `rows` listings, and `main` is its main
/// process.
struct OneUnit {
    unit: String,
    main: u32,
    rows: u32,
}

impl Mained for OneUnit {
    fn main_pid(&mut self, _: &str, _: u64) -> Result<u32, String> {
        Ok(self.main)
    }
}

impl Units for OneUnit {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        let listed = self.rows > 0;
        self.rows = self.rows.saturating_sub(1);
        let live = Live {
            unit: self.unit.clone(),
            state: Some("active".to_owned()),
            named: true,
        };
        Ok(listed.then_some(live).into_iter().collect())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        panic!("the kill stops {unit} through no unit command");
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<Policy, Elsewhere> {
        Ok(Policy::Unkilled)
    }
}

/// One `kill` of the kinds `nvme` and `hdd` through `kill_by`, over an identified state directory whose one
/// start launched `owner`. The owner's unit stands in the next `rows` listings with `main` as its main process,
/// and the kill reads the owner's `stat` file under `proc`. The answer is the command's exit, what it printed
/// and the calls of the release.
fn killed_by_record(owner: &Sleeper, proc: &Path, (main, rows): (u32, u32)) -> (i32, String, u32) {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new();
    let mut base = base(scratch.path());
    base.limit_s = 1;
    let dir = base.state.as_path();
    assert_eq!(owner.process(&base, 1).lodged(dir), Ok(()));
    let identity = super::super::super::record::identity(&base, "AWS1F2E3D4C5B6A7980", "nvme1n1");
    state::publish(
        dir,
        super::super::super::record::IDENTITY,
        identity.as_bytes(),
    )
    .unwrap();
    let start = start_record(&base, 1, BOOT, (1, None, None), true);
    state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
    let held = std::fs::File::open(dir).unwrap();
    let meta = held.metadata().unwrap();
    let noted = RefCell::new(Noted::default());
    let units = ByRecord {
        units: OneUnit {
            unit: unit_name(&base, 1),
            main,
            rows,
        },
        base: base.clone(),
        boot: Some(BOOT.to_owned()),
        proc,
        noted: &noted,
    };
    let releases = Cell::new(0_u32);
    let release = |_: &str, _: u64, line: &mut Vec<u8>| {
        releases.set(releases.get() + 1);
        line.extend_from_slice(b"\nRELEASE {\"released\":true}\n");
        (Ok(()), Some((meta.dev(), meta.ino())))
    };
    let compared = |_: &Path, _: Option<&str>| Ok(());
    let mut printed = Vec::new();
    let exit = kill_by(
        &base,
        &held,
        units,
        &mut clock_us,
        (compared, || Ok(release)),
        (Some(BOOT), false),
        &mut Lined(&noted, &mut printed),
    );
    let exit = exit_of(&noted.into_inner(), exit);
    (exit, String::from_utf8(printed).unwrap(), releases.get())
}

/// The tags of the lines that a `kill` printed, in their order.
fn tags(printed: &str) -> Vec<&str> {
    let tagged = printed.lines().filter(|line| !line.is_empty());
    tagged
        .map(|line| line.split(' ').next().unwrap_or(line))
        .collect()
}

/// A `kill` whose owner ended behind the signal with a status that the service manager collected counts no
/// kill, and the owner has ended all the same. The kill lists again: where the unit's row is gone it releases
/// the device and prints `RELEASE` behind `PROCESS`, and where the row stays to the limit it releases nothing.
/// Its exit is the unread status's on both rows.
#[test]
fn a_kill_behind_a_collected_status_releases_once_its_unit_s_row_is_gone_and_not_while_it_stays() {
    // The `stat` file reads a running process of the record's start time ahead of the signal and behind the
    // process's end, so the read behind the end finds no status.
    let collected = |rows: u32| {
        let (owner, proc) = (Sleeper::started(), Scratch::new());
        let pid = owner.0.id();
        let started = started_at(Path::new("/proc"), pid).unwrap();
        let entry = proc.path().join(pid.to_string());
        std::fs::create_dir_all(&entry).unwrap();
        let zeros = |count: usize| vec!["0"; count].join(" ");
        let running = format!("{pid} (sleep) S {} {started} {} 0\n", zeros(18), zeros(29));
        std::fs::write(entry.join("stat"), running).unwrap();
        killed_by_record(&owner, proc.path(), (pid, rows))
    };
    let (exit, printed, releases) = collected(1);
    assert_eq!(
        releases, 1,
        "the release behind a row that is gone: {printed}"
    );
    assert_eq!(tags(&printed), ["PROCESS", "RELEASE"], "{printed}");
    assert!(printed.contains("\"wait_status\":null"), "{printed}");
    assert_eq!(exit, UNREAD_STATUS);
    let (exit, printed, releases) = collected(u32::MAX);
    assert_eq!(
        releases, 0,
        "the release behind a row that stays: {printed}"
    );
    assert_eq!(tags(&printed), ["PROCESS"], "{printed}");
    assert_eq!(exit, UNREAD_STATUS);
}

/// A `kill` whose first read shows the owner ended by itself sends no signal and prints no `PROCESS` line, and
/// the owner has ended all the same. The kill lists again as behind a signal: where the unit's row is gone it
/// releases the device and prints `RELEASE`, and where the row stays to the limit it releases nothing. It exits
/// 2 on both rows, since no unit took the signal.
#[test]
fn a_kill_of_an_owner_ended_by_itself_releases_once_its_unit_s_row_is_gone_and_not_while_it_stays()
{
    // The `stat` file reads a process of the record's start time that has ended and is not collected.
    let gone = |rows: u32| {
        let (mut owner, proc) = (Sleeper::started(), Scratch::new());
        let pid = owner.0.id();
        let started = started_at(Path::new("/proc"), pid).unwrap();
        let entry = proc.path().join(pid.to_string());
        std::fs::create_dir_all(&entry).unwrap();
        let zeros = |count: usize| vec!["0"; count].join(" ");
        let ended = format!("{pid} (sleep) Z {} {started} {} 0\n", zeros(18), zeros(29));
        std::fs::write(entry.join("stat"), ended).unwrap();
        let answer = killed_by_record(&owner, proc.path(), (pid, rows));
        assert!(owner.runs(), "the kill sent no signal");
        answer
    };
    let (exit, printed, releases) = gone(1);
    assert_eq!(
        releases, 1,
        "the release behind a row that is gone: {printed}"
    );
    assert_eq!(tags(&printed), ["RELEASE"], "{printed}");
    assert_eq!(exit, 2);
    let (exit, printed, releases) = gone(u32::MAX);
    assert_eq!(
        releases, 0,
        "the release behind a row that stays: {printed}"
    );
    assert_eq!(tags(&printed), Vec::<&str>::new(), "{printed}");
    assert_eq!(exit, 2);
}

/// A `kill` that refuses its unit, since the unit's main process is another than the record's, sends no signal.
/// The owner runs on and its unit's row stays to the limit, so the kill releases nothing. It exits 2, since no
/// unit took the signal.
#[test]
fn a_kill_that_refuses_its_unit_releases_nothing_while_the_unit_s_row_stays() {
    let mut owner = Sleeper::started();
    let other = (std::process::id(), u32::MAX);
    let (exit, printed, releases) = killed_by_record(&owner, Path::new("/proc"), other);
    assert!(owner.runs(), "the kill sent no signal");
    assert_eq!(
        releases, 0,
        "the release behind a row that stays: {printed}"
    );
    assert_eq!(tags(&printed), Vec::<&str>::new(), "{printed}");
    assert_eq!(exit, 2);
}
