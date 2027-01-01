//! `Inputs::read` stores the value it validated for each variable.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::binding::without_eni;
use super::inputs::{Inputs, Reader, Workload};
use super::measure::handed_closed;
use super::measure_tests::{WORKLOAD, cell_checked, on_low_cpus, variables, with_shell};
use super::owner_tests::Scratch;
use super::phases::{Plan, five_phases};
use super::phases_tests::{TAPE, held_on};
use super::sim::Sim;
use super::tape::Tape;
use crate::storage::test_platform::TestPlatform;

pub(crate) fn fifo(path: &Path) {
    let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
}

pub(crate) fn admitted(scratch: &Scratch) -> HashMap<String, String> {
    let mut whole = with_shell(variables(&scratch.path().join("state")), scratch);
    let workload = scratch.path().join("workload.json");
    std::fs::write(&workload, WORKLOAD).unwrap();
    let workload = workload.to_str().unwrap().to_owned();
    whole.insert("KESTRIKE_CELL_WORKLOAD".to_owned(), workload);
    whole
}

pub(crate) fn given(
    whole: &HashMap<String, String>,
    changes: &[(&str, &str)],
) -> HashMap<String, String> {
    let mut changed = whole.clone();
    for (name, value) in changes {
        changed.insert(format!("KESTRIKE_CELL_{name}"), (*value).to_owned());
    }
    changed
}

pub(crate) fn refusal(whole: &HashMap<String, String>, changes: &[(&str, &str)]) -> Option<String> {
    let changed = given(whole, changes);
    on_low_cpus(|| cell_checked(&|name| changed.get(name).cloned().map(Into::into)).err())
}

pub(crate) fn unread(short: &str, path: &str, kind: &str) -> Option<String> {
    let rule = "a regular file of at most 1048576 bytes, its last name no symbolic link";
    Some(format!(
        "KESTRIKE_CELL_{short}: {path}: {rule}: the read gave {kind}"
    ))
}

pub(crate) fn kept(short: &str, path: &str) -> Option<String> {
    let rule = "a path at or below no name this command keeps in the state directory";
    Some(format!("KESTRIKE_CELL_{short}: {path}: {rule}"))
}

pub(crate) fn overlapped(state: &Path) -> String {
    let rule = "a directory apart from the device directory /var/lib/kestrike-cell: none at, inside or holding it";
    format!("KESTRIKE_CELL_STATE: {}: {rule}", state.display())
}

pub(crate) fn unresolved(state: &Path, kind: &str) -> String {
    let state = state.display();
    format!("KESTRIKE_CELL_STATE: {state}: a path that resolves: the read gave {kind}")
}

/// On timeout or channel disconnect, `probed` attempts a nonblocking writer open on `fifo` to unblock a waiting reader before panicking.
fn probed(
    whole: &HashMap<String, String>,
    changes: &[(&str, &str)],
    fifo: &Path,
) -> Option<String> {
    let changed = given(whole, changes);
    let (sent, received) = std::sync::mpsc::channel();
    let probe = std::thread::spawn(move || {
        let _ = sent.send(refusal(&changed, &[]));
    });
    match received.recv_timeout(std::time::Duration::from_secs(10)) {
        Ok(refused) => {
            probe.join().unwrap();
            refused
        }
        Err(_) => {
            let writer = (std::fs::OpenOptions::new().write(true))
                .custom_flags(libc::O_NONBLOCK)
                .open(fifo);
            drop(writer);
            panic!("`cell_checked` returned no result within ten seconds of {changes:?}");
        }
    }
}

/// Before state directory creation, `cell_checked` reports which variable points to a FIFO or a file larger than 1 MiB.
#[test]
fn a_special_or_oversized_input_file_is_refused_before_any_effect() {
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    assert_eq!(refusal(&whole, &[]), None);
    let at = |name: &str| scratch.path().join(name).to_str().unwrap().to_owned();
    fifo(Path::new(&at("fifo")));
    let padded = |bytes: usize| format!("{WORKLOAD}{}", " ".repeat(bytes - WORKLOAD.len()));
    std::fs::write(at("long"), padded((1 << 20) + 1)).unwrap();
    std::fs::write(at("full"), padded(1 << 20)).unwrap();
    assert_eq!(refusal(&whole, &[("WORKLOAD", &at("full"))]), None);
    for (name, special, long) in [
        (
            "WORKLOAD",
            vec![("WORKLOAD", at("fifo"))],
            vec![("WORKLOAD", at("long"))],
        ),
        (
            "TARGETS",
            vec![("CLASS", "candidate".to_owned()), ("TARGETS", at("fifo"))],
            vec![("CLASS", "candidate".to_owned()), ("TARGETS", at("long"))],
        ),
    ] {
        let changes = |pairs: &[(&'static str, String)]| {
            let pairs: Vec<(&str, &str)> = pairs
                .iter()
                .map(|(name, value)| (*name, value.as_str()))
                .collect();
            refusal(&whole, &pairs)
        };
        let waited = |pairs: &[(&'static str, String)]| {
            let pairs: Vec<(&str, &str)> = pairs
                .iter()
                .map(|(name, value)| (*name, value.as_str()))
                .collect();
            probed(&whole, &pairs, Path::new(&at("fifo")))
        };
        assert_eq!(waited(&special), unread(name, &at("fifo"), "InvalidData"));
        assert_eq!(changes(&long), unread(name, &at("long"), "InvalidData"));
    }
    let targets = [("CLASS", "candidate"), ("TARGETS", &at("workload.json"))];
    assert_eq!(refusal(&whole, &targets), None);
    assert!(!scratch.path().join("state").exists());
}

/// `Inputs::read` looks each variable up once. If the provider returns a malformed `KESTRIKE_CELL_DEVICE` or `KESTRIKE_CELL_TARGETS` value on the first lookup, `Inputs::read` returns `Err` with that variable's name.
#[test]
fn each_variable_is_read_once() {
    let scratch = Scratch::new();
    let mut whole = variables(scratch.path());
    whole.insert("KESTRIKE_CELL_CLASS".to_owned(), "candidate".to_owned());
    whole.insert("KESTRIKE_CELL_TARGETS".to_owned(), "/t.json".to_owned());
    whole.insert("KESTRIKE_CELL_SHAPE".to_owned(), "/s.json".to_owned());
    whole.insert("KESTRIKE_CELL_STEP".to_owned(), "3,4".to_owned());
    whole.insert("KESTRIKE_CELL_HUGEPAGES".to_owned(), "9".to_owned());
    whole.insert(
        "KESTRIKE_CELL_ADMITTED_SERIAL".to_owned(),
        "vol0a".to_owned(),
    );
    for (name, rate) in [
        ("VOLUME_IOPS", "256000"),
        ("VOLUME_BYTES_PER_SEC", "4194304000"),
    ] {
        whole.insert(format!("KESTRIKE_CELL_{name}"), rate.to_owned());
    }
    let lookups = RefCell::new(HashMap::<String, u32>::new());
    let counted = |name: &str| {
        *lookups.borrow_mut().entry(name.to_owned()).or_default() += 1;
        whole.get(name).cloned().map(OsString::from)
    };
    let read = Inputs::read(&counted).unwrap();
    assert_eq!(read.device.to_str(), Some("/dev/nvme1n1"));
    assert_eq!(read.targets, Some("/t.json".into()));
    assert_eq!(read.shape, Some("/s.json".into()));
    assert_eq!((read.step, read.hugepages), (Some((3, 4)), Some(9)));
    assert_eq!(read.admitted_serial.as_deref(), Some("vol0a"));
    assert_eq!(read.volume_rates, Some((256_000, 4_194_304_000)));
    let lookups = lookups.into_inner();
    assert_eq!(lookups.len(), whole.len());
    assert!(lookups.values().all(|&count| count == 1), "{lookups:?}");

    let node = "/dev/<name> with a name of letters and digits";
    for (name, first, rule) in [
        ("KESTRIKE_CELL_DEVICE", "/dev/../etc/passwd", node),
        ("KESTRIKE_CELL_TARGETS", "relative.json", "an absolute path"),
        ("KESTRIKE_CELL_SHAPE", "relative.json", "an absolute path"),
    ] {
        let asked = RefCell::new(0);
        let changing = |asked_name: &str| {
            if asked_name != name {
                return whole.get(asked_name).cloned().map(OsString::from);
            }
            *asked.borrow_mut() += 1;
            match *asked.borrow() {
                1 => Some(OsString::from(first)),
                _ => whole.get(asked_name).cloned().map(OsString::from),
            }
        };
        let refused = format!("{name}: {first}: {rule}");
        assert_eq!(Inputs::read(&changing), Err(refused));
    }
}

#[test]
fn a_variable_that_is_present_and_undecodable_is_refused_by_its_name() {
    let scratch = Scratch::new();
    let whole = variables(scratch.path());
    let torn = || OsString::from_vec(vec![b'/', b't', 0xff]);
    let read = |undecodable: &[&str]| {
        Inputs::read(&|name| match undecodable.contains(&name) {
            true => Some(torn()),
            false => whole.get(name).cloned().map(OsString::from),
        })
    };
    let (run, targets) = ("KESTRIKE_CELL_RUN", "KESTRIKE_CELL_TARGETS");
    let lossy = |name: &str| Err(format!("{name}: /t\u{fffd}: a value in UTF-8"));
    assert_eq!(whole.get("KESTRIKE_CELL_CLASS").unwrap(), "baseline");
    assert_eq!(read(&[]).map(|read| read.targets), Ok(None));
    assert_eq!(
        read(&[targets]),
        lossy(targets),
        "an optional variable of a class that takes none"
    );
    assert_eq!(read(&[run]), lossy(run), "a required variable");
    assert_eq!(
        read(&[targets, run]),
        lossy(run),
        "the first variable in the usage text's order"
    );
    assert_eq!(without_eni(&|_| None), Ok(()));
    let refused = without_eni(&|_| Some(torn())).unwrap_err();
    assert!(refused.starts_with("KESTRIKE_CELL_ENI: "), "{refused}");

    assert!(
        std::path::Path::new(torn().to_string_lossy().as_ref()).is_absolute(),
        "a lossy decoding of the value is an absolute path"
    );
    for name in ["KESTRIKE_CELL_STATE", "KESTRIKE_CELL_TOP"] {
        assert_eq!(read(&[name]), lossy(name), "a path's variable");
    }
    let mut candidate = whole.clone();
    candidate.insert("KESTRIKE_CELL_CLASS".to_owned(), "candidate".to_owned());
    let asked = Inputs::read(&|name| match name == targets {
        true => Some(torn()),
        false => candidate.get(name).cloned().map(OsString::from),
    });
    assert_eq!(
        asked,
        lossy(targets),
        "the targets of a class that takes them"
    );
    let clause = "(a value that is not UTF-8 is refused by its variable's name, the value's lossy decoding and that rule, for this and each other KESTRIKE_CELL variable)";
    assert_eq!(usage_words().matches(clause).count(), 1);
    let source = include_str!("measure.rs");
    assert!(
        source.contains("command(&|name| std::env::var_os(name), &ebs)")
            && !source.contains("std::env::var("),
        "the measure command reads the process environment through `var_os` alone"
    );
}

#[test]
fn the_reader_admits_a_run_where_the_ledger_s_form_holds_it_and_refuses_every_other() {
    let (longest, past) = ("r".repeat(64), "r".repeat(65));
    let inside = [
        "made-run-1",
        "A.z_0-9",
        "r",
        longest.as_str(),
        ".made-run",
        "_made-run",
        "-made-run",
        ".",
        "_",
        "-",
    ];
    let outside = [
        "",
        past.as_str(),
        "made run",
        "made/run",
        "m\u{e4}de",
        "made:run",
        "made@run",
        "made[run",
        "made\\run",
        "made^run",
        "made`run",
        "made{run",
    ];
    let rule = "1 to 64 of A-Z a-z 0-9 . _ -";
    for run in inside.into_iter().chain(outside) {
        let var = |name: &str| (name == "KESTRIKE_CELL_RUN").then(|| OsString::from(run));
        let named = super::ledger::named(run);
        assert_eq!(named, inside.contains(&run), "the ledger's form: {run:?}");
        let read = named.then(|| run.to_owned());
        let refused = format!("KESTRIKE_CELL_RUN: {run}: {rule}");
        assert_eq!(Reader(&var).run(), read.ok_or(refused), "{run:?}");
    }
    // A refusal includes up to 200 bytes of the input, ending at a UTF-8 character boundary. If truncated, the refusal reports the included and total byte counts.
    let (whole, cut) = ("r".repeat(200), "r".repeat(199));
    let long = [
        (whole.clone(), whole.clone()),
        (
            format!("{whole}r"),
            format!("{whole} (the first 200 of 201 bytes)"),
        ),
        (
            format!("{cut}\u{e4}r"),
            format!("{cut} (the first 199 of 202 bytes)"),
        ),
    ];
    for (run, shown) in long {
        let var = |name: &str| (name == "KESTRIKE_CELL_RUN").then(|| OsString::from(&run));
        let refused = format!("KESTRIKE_CELL_RUN: {shown}: {rule}");
        assert_eq!(Reader(&var).run(), Err(refused), "{} bytes", run.len());
    }
    let mut admitted = Vec::new();
    for byte in 0..=127_u8 {
        let word = matches!(byte, b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'.' | b'_' | b'-');
        let character = char::from(byte);
        let shown = match byte {
            b'\t' => "\\t".to_owned(),
            b'\n' => "\\n".to_owned(),
            b'\r' => "\\r".to_owned(),
            0..=31 | 127 => format!("\\u{{{byte:x}}}"),
            _ => character.to_string(),
        };
        let runs = [
            (character.to_string(), shown.clone()),
            (format!("made{character}run"), format!("made{shown}run")),
        ];
        for (run, shown) in runs {
            let named = super::ledger::named(&run);
            assert_eq!(named, word, "the ledger's form: byte {byte} in {run:?}");
            let var = |name: &str| (name == "KESTRIKE_CELL_RUN").then(|| OsString::from(&run));
            let read = named.then(|| run.clone());
            let refused = format!("KESTRIKE_CELL_RUN: {shown}: {rule}");
            assert_eq!(Reader(&var).run(), read.ok_or(refused), "byte {byte}");
        }
        if word {
            admitted.push(byte);
        }
    }
    assert_eq!(
        admitted.len(),
        65,
        "the ten digits, the two cases of 26 letters and the three marks"
    );
}

fn changed(from: &str, to: &str) -> String {
    assert_eq!(WORKLOAD.matches(from).count(), 1, "{from}");
    WORKLOAD.replacen(from, to, 1)
}

fn refused(from: &str, to: &str) -> String {
    Workload::parse(changed(from, to).as_bytes()).unwrap_err()
}

const ZEROS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn taped(load: &[usize], rate: u64, open: &[(u64, usize)], saturation: &[(u64, usize)]) -> Tape {
    let mut text =
        format!("{{\"form\":1,\"kind\":\"made\",\"seed\":6,\"workload_sha256\":\"{ZEROS}\"}}\n");
    text += &format!("{{\"section\":\"load\",\"rows\":{}}}\n", load.len());
    for (key, class) in load.iter().enumerate() {
        text += &format!("[null,\"fill\",{key},{class},1]\n");
    }
    let rows = open.len();
    text += &format!("{{\"section\":\"open\",\"rows\":{rows},\"rate\":{rate}}}\n");
    for (at, (key, class)) in open.iter().enumerate() {
        let offset = at as u128 * 1_000_000 / u128::from(rate);
        text += &format!("[{offset},\"get\",{key},{class},1]\n");
    }
    let rows = saturation.len();
    text += &format!("{{\"section\":\"saturation\",\"rows\":{rows}}}\n");
    for (key, class) in saturation {
        text += &format!("[null,\"get\",{key},{class},1]\n");
    }
    Tape::parse(&text).unwrap()
}

#[test]
fn the_plan_holds_a_key_for_the_population_and_for_each_new_key_of_the_tape() {
    let workload = Workload::parse(WORKLOAD.as_bytes()).unwrap();
    let plan = workload.plan("made-run-1", 1 << 30, u64::MAX);
    assert_eq!(plan.shape.keys, 8);
    let golden = workload.sized(&plan, &Tape::parse(TAPE).unwrap()).unwrap();
    assert_eq!(golden.shape.keys, 8 + 2);
    let mut budget = golden.clone();
    budget.shape.keys = 8;
    assert_eq!(budget, plan);

    let (load, saturation) = ([1; 8], [(7, 1); 8]);
    let hits: Vec<(u64, usize)> = (0..9).map(|at| (at % 8, 1)).collect();
    let none = workload
        .sized(&plan, &taped(&load, 3, &hits, &saturation))
        .unwrap();
    assert_eq!(none, plan);
    let mut one = hits.clone();
    one[4] = (8, 1);
    let sized = workload
        .sized(&plan, &taped(&load, 3, &one, &saturation))
        .unwrap();
    assert_eq!(sized.shape.keys, 9);
    let mut two = one.clone();
    two[8] = (9, 1);
    let sized = workload
        .sized(&plan, &taped(&load, 3, &two, &saturation))
        .unwrap();
    assert_eq!(sized.shape.keys, 10);

    let busy = changed("\"requests_per_second\":3", "\"requests_per_second\":2000");
    let busy = busy.replacen("\"steady_s\":2", "\"steady_s\":300", 1);
    let busy = busy.replacen("\"miss_share\":0.25", "\"miss_share\":0", 1);
    let workload = Workload::parse(busy.as_bytes()).unwrap();
    let plan = workload.plan("made-run-1", 1 << 30, u64::MAX);
    assert_eq!(plan.shape.keys, 8);
    let hits: Vec<(u64, usize)> = (0..600_000).map(|at| (at % 8, 1)).collect();
    let sized = workload
        .sized(&plan, &taped(&load, 2000, &hits, &saturation))
        .unwrap();
    assert_eq!(sized, plan);
    assert_eq!(sized.shape.layout(), plan.shape.layout());
}

#[test]
fn a_workload_whose_rows_of_one_measure_pass_the_judges_cap_is_refused_before_any_effect() {
    let rate = |rate: u64, key: &str, span: u64| {
        let text = changed(
            "\"requests_per_second\":3",
            &format!("\"requests_per_second\":{rate}"),
        );
        let from = format!("\"{key}\":{}", if key == "steady_s" { 2 } else { 3 });
        assert_eq!(text.matches(&from).count(), 1);
        text.replacen(&from, &format!("\"{key}\":{span}"), 1)
    };
    let population = |count: u64| {
        changed(
            "\"population_objects\":8",
            &format!("\"population_objects\":{count}"),
        )
    };
    let closed = changed("\"saturation_s\":1", "\"saturation_s\":86400");
    let closed = closed.replacen(
        "\"requests_per_second\":3",
        "\"requests_per_second\":1000000",
        1,
    );
    for held in [
        population(1 << 25),
        rate(524_288, "steady_s", 64),
        rate(524_288, "restart_span_s", 64),
        closed,
    ] {
        let read = Workload::parse(held.as_bytes());
        assert!(read.is_ok(), "{read:?}");
    }
    let limit = "rows of one measure, above the judge's limit of 33554432";
    let cases = [
        (
            population((1 << 25) + 1),
            format!("sizes.population_objects: 33554433 {limit}"),
        ),
        (
            rate(524_288, "steady_s", 65),
            format!("rates.requests_per_second * durations.steady_s: 34078720 {limit}"),
        ),
        (
            rate(524_288, "restart_span_s", 65),
            format!("rates.requests_per_second * durations.restart_span_s: 34078720 {limit}"),
        ),
        (
            rate(1_000_000, "steady_s", 86_400),
            format!("rates.requests_per_second * durations.steady_s: 86400000000 {limit}"),
        ),
    ];
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    let path = scratch.path().join("workload.json");
    for (text, refused) in cases {
        assert_eq!(Workload::parse(text.as_bytes()).unwrap_err(), refused);
        std::fs::write(&path, text).unwrap();
        let named = format!("KESTRIKE_CELL_WORKLOAD: {refused}");
        assert_eq!(refusal(&whole, &[]), Some(named));
    }
    assert!(!scratch.path().join("state").exists());
}

/// The preflight holds the load, steady and restart rows to the judge's limit of one measure and admits the longest saturation at the highest rate, so the usage text states that the saturation's hits meet that limit at the judge.
#[test]
fn the_usage_text_states_that_the_saturation_s_hits_meet_the_row_limit_at_the_judge() {
    let sentence = "The saturation's count of hits depends on the measured throughput and is not checked ahead of the run. A run
that counts more than 2^25 hits in its saturation, the judge's limit of rows of one measure, ends at the judge
with exit 1 behind all five phases, unless the samples file of all phases would first pass 8 GiB: that run is
cut at the line that would pass it, with exit 1 and no judge.
";
    assert_eq!(super::inputs::USAGE.matches(sentence).count(), 1);
    let words = super::inputs::USAGE
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let unnamed = "outside /run, on a file system that gives an unnamed file (O_TMPFILE) with /proc mounted, since the identity record is linked from such a file";
    assert_eq!(words.matches(unnamed).count(), 1, "{unnamed}");
    let above = refused(
        "\"population_objects\":8",
        "\"population_objects\":33554433",
    );
    let limit = format!("above the judge's limit of {}", 1u64 << 25);
    assert!(above.ends_with(&limit), "{above}");
    let longest = changed("\"saturation_s\":1", "\"saturation_s\":86400");
    let longest = longest.replacen(
        "\"requests_per_second\":3",
        "\"requests_per_second\":1000000",
        1,
    );
    let longest = longest.replacen("\"steady_s\":2", "\"steady_s\":1", 1);
    let longest = longest.replacen("\"restart_span_s\":3", "\"restart_span_s\":1", 1);
    for held in ["\"saturation_s\":86400", "\"requests_per_second\":1000000"] {
        assert_eq!(longest.matches(held).count(), 1, "{held}");
    }
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    assert_eq!(refusal(&whole, &[]), None);
    std::fs::write(scratch.path().join("workload.json"), &longest).unwrap();
    assert_eq!(refusal(&whole, &[]), None);
    let over = longest.replacen("\"steady_s\":1", "\"steady_s\":64", 1);
    std::fs::write(scratch.path().join("workload.json"), over).unwrap();
    let refused = refusal(&whole, &[]).unwrap();
    assert!(refused.ends_with(&limit), "{refused}");
}

#[test]
fn a_workload_whose_fills_in_flight_pass_the_staged_bound_is_refused_before_any_effect() {
    let wide = |concurrency: u64| {
        changed(
            "\"concurrency\":2",
            &format!("\"concurrency\":{concurrency}"),
        )
    };
    assert_eq!(super::ops::STAGED_LIMIT, 1 << 30);
    assert!(Workload::parse(wide(1023).as_bytes()).is_ok());
    let over = "rates.concurrency: 1024 fills in flight of 1048832 bytes stage 1074003968 bytes, above the owner's bound of 1073741824";
    assert_eq!(Workload::parse(wide(1024).as_bytes()).unwrap_err(), over);
    let both = wide(1024).replacen("\"weights\":[0,1]", "\"weights\":[1,1]", 1);
    assert_eq!(Workload::parse(both.as_bytes()).unwrap_err(), over);
    let unweighted = wide(1024).replacen("[4096,1048576]", "[1048576,4096]", 1);
    let unweighted = unweighted.replacen(
        "\"large_object_bytes\":1048576",
        "\"large_object_bytes\":4096",
        1,
    );
    let unselected = "rates.concurrency: 1024 fills in flight of 1048640 bytes stage 1073807360 bytes, above the owner's bound of 1073741824";
    assert_eq!(
        Workload::parse(unweighted.as_bytes()).unwrap_err(),
        unselected
    );

    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    std::fs::write(scratch.path().join("workload.json"), wide(1024)).unwrap();
    let refused = refusal(&whole, &[]).unwrap();
    assert_eq!(refused, format!("KESTRIKE_CELL_WORKLOAD: {over}"));
    assert!(!scratch.path().join("state").exists());

    let edge = Workload::parse(wide(1023).as_bytes()).unwrap();
    let other = Plan {
        population: 9,
        ..edge.plan("made-run-1", 1 << 30, u64::MAX)
    };
    let small = super::phases_tests::plan().shape;
    let arena = small.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, small.bytes);
    let tape = Tape::parse(TAPE).unwrap();
    let ran = five_phases(&mut rig, scratch.path(), &other, &tape, || Some(1));
    assert_eq!(ran.cut.map(|cut| cut.what).as_deref(), Some("tape"));
}

#[test]
fn a_workload_whose_load_charges_more_units_than_a_tenure_offers_is_refused() {
    let sized = |population: u64, weights: &str| {
        let text = changed(
            "\"population_objects\":8",
            &format!("\"population_objects\":{population}"),
        );
        text.replacen("\"weights\":[0,1]", &format!("\"weights\":{weights}"), 1)
    };
    let read = |population: u64, weights: &str| {
        let workload = Workload::parse(sized(population, weights).as_bytes()).unwrap();
        let plan = workload.plan("made-run-1", 1 << 26, u64::MAX);
        let offered = ((1 << 26) - plan.shape.prefix().unwrap()) / 4096 - 1;
        (workload.held(&plan.shape), offered)
    };
    let over = |population: u64, least: u64, offered: u64| {
        Err(format!(
            "KESTRIKE_CELL_WORKLOAD: sizes.population_objects: its {population} objects charge at least {} units, {least} each in the smallest class with a weight, and a tenure's payload offers {offered}",
            population * least
        ))
    };
    let (fitting, offered) = read(62, "[0,1]");
    assert_eq!((fitting, offered, 62 * 261), (Ok(()), 16307, 16182));
    let (most, offered) = read(63, "[0,1]");
    assert_eq!((offered, 63 * 261), (16307, 16443));
    assert_eq!(most, over(63, 261, offered));
    let (mixed, offered) = read(700, "[1,1]");
    assert_eq!((mixed, offered), (Ok(()), 16027));
    let (small, offered) = read(6697, "[1,0]");
    assert_eq!((small, offered, 6697 * 2), (Ok(()), 13395, 13394));
    let (small, offered) = read(6698, "[1,0]");
    assert_eq!((offered, 6698 * 2), (13395, 13396));
    assert_eq!(small, over(6698, 2, offered));

    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    let path = scratch.path().join("workload.json");
    std::fs::write(&path, sized(1002, "[0,1]")).unwrap();
    assert_eq!(refusal(&whole, &[]), None);
    std::fs::write(&path, sized(1003, "[0,1]")).unwrap();
    assert_eq!(Err(refusal(&whole, &[]).unwrap()), over(1003, 261, 261655));
    std::fs::write(&path, sized(4000, "[0,1]")).unwrap();
    assert_eq!(Err(refusal(&whole, &[]).unwrap()), over(4000, 261, 260339));
    assert!(!scratch.path().join("state").exists());
}

#[test]
fn a_tape_whose_load_rows_charge_more_units_than_a_tenure_offers_is_refused() {
    let mixed = changed("\"population_objects\":8", "\"population_objects\":100");
    let mixed = mixed.replacen("\"weights\":[0,1]", "\"weights\":[1,1]", 1);
    let workload = Workload::parse(mixed.as_bytes()).unwrap();
    let plan = workload.plan("made-run-1", 1 << 26, u64::MAX);
    assert_eq!(workload.held(&plan.shape), Ok(()));
    let offered = ((1 << 26) - plan.shape.prefix().unwrap()) / 4096 - 1;
    assert_eq!(offered, 16291);
    let loaded = |large: usize| {
        let load: Vec<usize> = (0..100).map(|key| usize::from(key < large)).collect();
        let hits: Vec<(u64, usize)> = (0..9).map(|key| (key, load[key as usize])).collect();
        let saturation: Vec<(u64, usize)> = (0..100).map(|key| (key, load[key as usize])).collect();
        workload.sized(&plan, &taped(&load, 3, &hits, &saturation))
    };
    assert_eq!(62 * 261 + 38 * 2, 16258);
    assert_eq!(loaded(62), Ok(plan.clone()));
    assert_eq!(63 * 261 + 37 * 2, 16517);
    let refused = "the tape: its load rows charge 16517 units and the new keys of its open rows 0, and a tenure's payload offers 16291";
    assert_eq!(loaded(63), Err(refused.to_owned()));
    assert_eq!(loaded(0), Ok(plan.clone()));
}

#[test]
fn a_full_volume_s_plan_holds_a_key_for_each_object_it_lays_and_none_for_the_tape_s_new_keys() {
    let workload = Workload::parse(WORKLOAD.as_bytes()).unwrap();
    let fresh = workload.plan("made-run-1", 1 << 30, u64::MAX);
    let full = Plan {
        full: true,
        ..fresh.clone()
    };
    let new: Vec<(u64, usize)> = (0..9).map(|at| (8 + at, 1)).collect();
    let tape = taped(&[1; 8], 3, &new, &[(7, 1); 8]);
    let keys = [&fresh, &full].map(|plan| workload.sized(plan, &tape).unwrap().shape.keys);
    assert_eq!(keys, [8 + 9, 8]);
}

#[test]
fn a_tape_of_other_rows_than_the_workloads_is_refused() {
    let mixed = changed("\"weights\":[0,1]", "\"weights\":[1,1]");
    let workload = Workload::parse(mixed.as_bytes()).unwrap();
    let plan = workload.plan("made-run-1", 1 << 30, u64::MAX);
    let (load, saturation) = ([1, 0, 1, 1, 1, 1, 1, 1], [(7, 1); 8]);
    let hits: Vec<(u64, usize)> = (0..9)
        .map(|at| (at % 8, 1 - usize::from(at % 8 == 1)))
        .collect();
    let whole = taped(&load, 3, &hits, &saturation);
    assert_eq!(workload.sized(&plan, &whole), Ok(plan.clone()));
    type Rows<'r> = &'r [(u64, usize)];
    let refused = |load: &[usize], rate: u64, open: Rows<'_>, saturation: Rows<'_>| {
        let tape = taped(load, rate, open, saturation);
        workload.sized(&plan, &tape).unwrap_err()
    };
    let dimensions = "the tape: sections of";
    assert!(refused(&load[..7], 3, &hits, &[(6, 1); 7]).starts_with(dimensions));
    assert!(refused(&load, 3, &hits[..8], &saturation).starts_with(dimensions));
    let longer = [&hits[..], &hits[..1]].concat();
    assert!(refused(&load, 3, &longer, &saturation).starts_with(dimensions));
    assert!(refused(&load, 4, &hits, &saturation).starts_with(dimensions));
    let mut unweighted = load;
    unweighted[2] = 2;
    let row = "the tape: load row 2 ";
    assert!(refused(&unweighted, 3, &hits, &saturation).starts_with(row));
    let opened = |changes: &[(usize, (u64, usize))]| {
        let mut open = hits.clone();
        for (at, row) in changes {
            open[*at] = *row;
        }
        refused(&load, 3, &open, &saturation)
    };
    let row = "the tape: open row 4 ";
    assert_eq!(hits[4], (4, 1));
    for other in [(9, 1), (4, 0), (4, 2), (8, 2)] {
        assert!(opened(&[(4, other)]).starts_with(row), "{other:?}");
    }
    assert!(opened(&[(2, (8, 0)), (4, (8, 0))]).starts_with(row));
    let mut unfilled = saturation;
    unfilled[5] = (7, 0);
    let row = "the tape: saturation row 5 ";
    assert!(refused(&load, 3, &hits, &unfilled).starts_with(row));
}

#[test]
fn a_tape_row_of_a_class_with_no_weight_or_a_new_key_under_no_miss_share_is_refused() {
    let workload = Workload::parse(WORKLOAD.as_bytes()).unwrap();
    let plan = workload.plan("made-run-1", 1 << 30, u64::MAX);
    let (load, saturation) = ([1; 8], [(7, 1); 8]);
    let hits: Vec<(u64, usize)> = (0..9).map(|at| (at % 8, 1)).collect();
    let mut missing = hits.clone();
    missing[4] = (8, 1);
    let whole = taped(&load, 3, &missing, &saturation);
    assert_eq!(workload.sized(&plan, &whole).unwrap().shape.keys, 9);

    let mut unweighted = load;
    unweighted[2] = 0;
    let reads: Vec<(u64, usize)> = (0..9)
        .map(|at| (at % 8, usize::from(at % 8 != 2)))
        .collect();
    let loaded = workload.sized(&plan, &taped(&unweighted, 3, &reads, &saturation));
    let named = "the tape: load row 2 is not the fill of key 2 in a class with a weight";
    assert_eq!(loaded, Err(named.to_owned()));
    let mut drawn = hits.clone();
    drawn[4] = (8, 0);
    let opened = workload.sized(&plan, &taped(&load, 3, &drawn, &saturation));
    let open = "the tape: open row 4 reads key 8 in class 0, ";
    assert!(opened.unwrap_err().starts_with(open));

    for (share, keys) in [
        ("0", None),
        ("0.0", None),
        ("0.000000000", None),
        ("0.000000001", Some(9)),
        ("0.5", Some(9)),
    ] {
        let text = changed("\"miss_share\":0.25", &format!("\"miss_share\":{share}"));
        let workload = Workload::parse(text.as_bytes()).unwrap();
        let sized = workload.sized(&plan, &whole);
        match keys {
            Some(keys) => assert_eq!(sized.unwrap().shape.keys, keys, "{share}"),
            None => {
                let open = "the tape: open row 4 reads key 8 in class 1, ";
                assert!(sized.unwrap_err().starts_with(open), "{share}");
            }
        }
        let filled = workload.sized(&plan, &taped(&load, 3, &hits, &saturation));
        assert_eq!(filled, Ok(plan.clone()), "{share}");
    }
}

#[test]
fn a_workload_file_reads_in_each_form_the_tape_generator_reads() {
    let row = format!("{{\"path\":\"a.rs\",\"sha256\":\"{ZEROS}\"}}");
    let other = format!(
        "{{\"sha256\":\"{}\",\"path\":\"b\"}}",
        "0123456789abcdef".repeat(4)
    );
    let long_kind = format!("\"kind\":\"{}\"", "a-0".repeat(10) + "zz");
    for (from, to) in [
        ("\"kind\":\"made\"", "\"kind\":\"ebs-gp3-1\""),
        ("\"kind\":\"made\"", long_kind.as_str()),
        ("\"kind\":\"made\"", "\"kind\":\"m\\u0061de\""),
        ("\"kind\":", " \"kind\"\t:\r\n"),
        ("\"inputs\":[]", &format!("\"inputs\":[{row},{other}]")),
        ("\"weights\":[0,1]", "\"weights\":[4294967295,1]"),
        (
            "\"large_object_bytes\":1048576",
            "\"large_object_bytes\":4096",
        ),
        (
            "\"population_objects\":8",
            "\"population_objects\":33554432",
        ),
        ("\"concurrency\":2", "\"concurrency\":1023"),
        (
            "\"requests_per_second\":3",
            "\"requests_per_second\":1000000",
        ),
        ("\"miss_share\":0.25", "\"miss_share\":0"),
        ("\"miss_share\":0.25", "\"miss_share\":0.0"),
        ("\"miss_share\":0.25", "\"miss_share\":0.250"),
        ("\"miss_share\":0.25", "\"miss_share\":0.999999999"),
        ("\"raw_flush\":false", "\"raw_flush\":true"),
        ("\"refill_cap_s\":60", "\"refill_cap_s\":86400"),
        ("\"seeds\":[6,5]", "\"seeds\":[0,16777215]"),
    ] {
        let read = Workload::parse(changed(from, to).as_bytes());
        assert!(read.is_ok(), "{to}: {read:?}");
    }
    let read = Workload::parse(changed("\"kind\":\"made\"", "\"kind\":\"m\\u0061de\"").as_bytes());
    assert_eq!(read.unwrap().kind, "made");
}

#[test]
fn a_workload_file_past_a_bound_of_this_harness_is_refused_by_its_key() {
    let kind = |kind: &str| format!("\"kind\":{kind}");
    let cases: Vec<(&str, String, &str)> = vec![
        (
            "\"kind\":\"made\"",
            kind("\"Made\""),
            "kind: is not 1 to 32 bytes",
        ),
        (
            "\"kind\":\"made\"",
            kind("\"made up\""),
            "kind: is not 1 to 32 bytes",
        ),
        (
            "\"kind\":\"made\"",
            kind("\"made\\\"\""),
            "kind: is not 1 to 32 bytes",
        ),
        (
            "\"kind\":\"made\"",
            kind(&format!("\"{}\"", "a".repeat(33))),
            "kind: is not 1 to 32 bytes",
        ),
        (
            "\"volume_gib\":1",
            "\"volume_gib\":1048576".to_owned(),
            "sizes.volume_gib: is not an integer from 1 to 1048575",
        ),
        (
            "\"metadata_bytes\":[64,256]",
            "\"metadata_bytes\":[64,1072693249]".to_owned(),
            "sizes.metadata_bytes: with its class's object_bytes",
        ),
    ];
    for (from, to, refusal) in cases {
        let read = refused(from, &to);
        assert!(read.starts_with(refusal), "{to}: {read}");
    }
    let held = changed(
        "\"metadata_bytes\":[64,256]",
        "\"metadata_bytes\":[64,1072693248]",
    );
    let held = held.replacen("\"concurrency\":2", "\"concurrency\":1", 1);
    assert!(Workload::parse(held.as_bytes()).is_ok());
}

#[test]
fn a_workload_file_the_tape_generator_refuses_is_refused_by_its_key() {
    let row = |path: &str, digest: &str| format!("{{\"path\":\"{path}\",\"sha256\":\"{digest}\"}}");
    let rows = |rows: &[String]| format!("\"inputs\":[{}]", rows.join(","));
    let upper = ZEROS.replacen('0', "A", 1);
    let many = format!("\"object_bytes\":[{}]", vec!["4096"; 65].join(","));
    let kind = |kind: &str| format!("\"kind\":{kind}");
    let cases: Vec<(&str, String, &str)> = vec![
        (
            "\"kind\":\"made\"",
            kind("\"\""),
            "kind: is not 1 to 32 bytes",
        ),
        ("\"kind\":\"made\"", kind("7"), "kind: is not a string"),
        (
            "\"inputs\":[]",
            "\"inputs\":{}".to_owned(),
            "inputs: is not an array",
        ),
        (
            "\"inputs\":[]",
            "\"inputs\":[1]".to_owned(),
            "inputs[0]: is not an object",
        ),
        (
            "\"inputs\":[]",
            "\"inputs\":[{\"path\":\"a\"}]".to_owned(),
            "inputs[0].sha256: the key is missing",
        ),
        (
            "\"inputs\":[]",
            rows(&[row("", ZEROS)]),
            "inputs[0].path: is empty",
        ),
        (
            "\"inputs\":[]",
            rows(&[row("a", ZEROS), row("a", ZEROS)]),
            "inputs[1].path: repeats",
        ),
        (
            "\"inputs\":[]",
            rows(&[row("a", &upper)]),
            "inputs[0].sha256: is not 64 lowercase",
        ),
        (
            "\"inputs\":[]",
            rows(&[row("a", &ZEROS[1..])]),
            "inputs[0].sha256: is not 64 lowercase",
        ),
        (
            "\"inputs\":[]",
            "\"inputs\":[{\"path\":\"a\",\"sha256\":7}]".to_owned(),
            "inputs[0].sha256: is not a string",
        ),
        (
            "\"inputs\":[]",
            "\"inputs\":[{\"path\":\"a\",\"size\":7}]".to_owned(),
            "inputs[0].size: the key is unknown",
        ),
        (
            "\"object_bytes\":[4096,1048576]",
            "\"object_bytes\":[]".to_owned(),
            "sizes.object_bytes: is not 1 to 64 items",
        ),
        (
            "\"object_bytes\":[4096,1048576]",
            many,
            "sizes.object_bytes: is not 1 to 64 items",
        ),
        (
            "\"object_bytes\":[4096,1048576]",
            "\"object_bytes\":[0,1048576]".to_owned(),
            "sizes.object_bytes[0]: is not an integer from 1",
        ),
        (
            "\"metadata_bytes\":[64,256]",
            "\"metadata_bytes\":[64]".to_owned(),
            "sizes.metadata_bytes: differs in length",
        ),
        (
            "\"weights\":[0,1]",
            "\"weights\":[1]".to_owned(),
            "sizes.weights: differs in length",
        ),
        (
            "\"weights\":[0,1]",
            "\"weights\":[0,0]".to_owned(),
            "sizes.weights: do not sum",
        ),
        (
            "\"weights\":[0,1]",
            "\"weights\":[4294967296,1]".to_owned(),
            "sizes.weights: do not sum",
        ),
        (
            "\"weights\":[0,1]",
            "\"weights\":[18446744073709551615,18446744073709551615]".to_owned(),
            "sizes.weights: do not sum",
        ),
        (
            "\"large_object_bytes\":1048576",
            "\"large_object_bytes\":8192".to_owned(),
            "sizes.large_object_bytes: is none of sizes.object_bytes",
        ),
        (
            "\"large_object_bytes\":1048576",
            "\"large_object_bytes\":0".to_owned(),
            "sizes.large_object_bytes: is not an integer from 1",
        ),
        (
            "\"volume_gib\":1",
            "\"volume_gib\":0".to_owned(),
            "sizes.volume_gib: is not an integer from 1",
        ),
        (
            "\"population_objects\":8",
            "\"population_objects\":0".to_owned(),
            "sizes.population_objects: is not an integer",
        ),
        (
            "\"population_objects\":8",
            "\"population_objects\":4294967297".to_owned(),
            "sizes.population_objects: is not an integer",
        ),
        (
            "\"population_objects\":8",
            "\"population_objects\":8.0".to_owned(),
            "sizes.population_objects: is not an integer",
        ),
        (
            "\"population_objects\":8",
            "\"population_objects\":8e0".to_owned(),
            "sizes.population_objects: is not an integer",
        ),
        (
            "\"population_objects\":8",
            "\"population_objects\":-0".to_owned(),
            "sizes.population_objects: is not an integer",
        ),
        (
            "\"keys\":\"uniform\"",
            "\"keys\":\"zipf\"".to_owned(),
            "sizes.keys: names a distribution other than uniform",
        ),
        (
            "\"keys\":\"uniform\"",
            "\"keys\":1".to_owned(),
            "sizes.keys: is not a string",
        ),
        (
            "\"concurrency\":2",
            "\"concurrency\":0".to_owned(),
            "rates.concurrency: is not an integer from 1 to 1024",
        ),
        (
            "\"concurrency\":2",
            "\"concurrency\":1025".to_owned(),
            "rates.concurrency: is not an integer from 1 to 1024",
        ),
        (
            "\"requests_per_second\":3",
            "\"requests_per_second\":1000001".to_owned(),
            "rates.requests_per_second: is not an integer",
        ),
        (
            "\"raw_flush\":false",
            "\"raw_flush\":0".to_owned(),
            "rates.raw_flush: is not a boolean",
        ),
        (
            "\"steady_s\":2",
            "\"steady_s\":0".to_owned(),
            "durations.steady_s: is not an integer from 1 to 86400",
        ),
        (
            "\"saturation_s\":1",
            "\"saturation_s\":86401".to_owned(),
            "durations.saturation_s: is not an integer",
        ),
        (
            "\"restart_span_s\":3",
            "\"restart_span_s\":0".to_owned(),
            "durations.restart_span_s: is not an integer",
        ),
        (
            "\"refill_cap_s\":60",
            "\"refill_cap_s\":86401".to_owned(),
            "durations.refill_cap_s: is not an integer",
        ),
        (
            "\"seeds\":[6,5]",
            "\"seeds\":[]".to_owned(),
            "seeds: is empty",
        ),
        (
            "\"seeds\":[6,5]",
            "\"seeds\":[6,6]".to_owned(),
            "seeds[1]: repeats an earlier item",
        ),
        (
            "\"seeds\":[6,5]",
            "\"seeds\":[16777216]".to_owned(),
            "seeds[0]: is not an integer from 0 to 16777215",
        ),
        (
            "\"seeds\":[6,5]",
            "\"seeds\":6".to_owned(),
            "seeds: is not an array",
        ),
        (
            "\"kind\":\"made\",",
            "\"kind\":\"made\",\"extra\":1,".to_owned(),
            "extra: the key is unknown",
        ),
        (
            "\"kind\":\"made\",",
            "\"kind\":\"made\",\"kind\":\"made\",".to_owned(),
            "byte 15: the key \"kind\" repeats",
        ),
        (
            ",\"seeds\":[6,5]",
            String::new(),
            "seeds: the key is missing",
        ),
        ("\"seeds\":[6,5]}", "\"seeds\":[6,5]} x".to_owned(), "byte "),
        (
            "\"seeds\":[6,5]}",
            "\"seeds\":[[[[[[[[6]]]]]]]]}".to_owned(),
            "byte ",
        ),
        ("\"seeds\":[6,5]", "\"seeds\":[06]".to_owned(), "byte "),
        (
            "\"seeds\":[6,5]",
            "\"seeds\":[18446744073709551616]".to_owned(),
            "byte ",
        ),
    ];
    for (from, to, refusal) in cases {
        let read = refused(from, &to);
        assert!(read.starts_with(refusal), "{to}: {read}");
    }
    let control = "a control character inside a string";
    for (path, fault) in [
        ("a\u{1}b", control),
        ("a\tb", control),
        ("a\u{1f}", control),
        ("\\ud83d", "invalid escape"),
        ("\\ud83d\\u0041", "invalid escape"),
        ("\\ud83d\\ud83d", "invalid escape"),
        ("\\ude00", "invalid escape"),
        ("\\u12", "invalid escape"),
        ("\\x41", "invalid escape"),
    ] {
        let read = refused("\"inputs\":[]", &rows(&[row(path, ZEROS)]));
        assert!(
            read.starts_with("byte ") && read.ends_with(fault),
            "{path:?}: {read}"
        );
    }
    for path in ["\\ud83d\\ude00", "a\\tb", "a\u{7f}b", "a b"] {
        let read = changed("\"inputs\":[]", &rows(&[row(path, ZEROS)]));
        assert!(Workload::parse(read.as_bytes()).is_ok(), "{path:?}");
    }
    for share in [
        "1",
        "1.0",
        "0.5e0",
        "2.5e-1",
        "-0.5",
        "-0",
        "0.1234567890",
        "\"0.25\"",
        "0.25000000000000000001",
        "true",
    ] {
        let read = refused("\"miss_share\":0.25", &format!("\"miss_share\":{share}"));
        assert!(
            read.starts_with("rates.miss_share: is not a decimal"),
            "{share}: {read}"
        );
    }
    assert!(
        Workload::parse(b"\xff")
            .unwrap_err()
            .starts_with("byte 0: invalid UTF-8")
    );
    assert!(
        Workload::parse(b"[]")
            .unwrap_err()
            .starts_with("is not an object")
    );
}

#[test]
fn a_workload_the_tape_generator_refuses_ends_the_preflight_by_its_variable() {
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    let path = scratch.path().join("workload.json");
    for (from, to, key) in [
        ("\"weights\":[0,1]", "\"weights\":[0,0]", "sizes.weights"),
        ("\"keys\":\"uniform\"", "\"keys\":\"zipf\"", "sizes.keys"),
        (
            "\"inputs\":[]",
            "\"inputs\":[{\"path\":\"a\",\"sha256\":\"0\"}]",
            "inputs[0].sha256",
        ),
        ("\"inputs\":[]", "\"inputs\":[1]", "inputs[0]"),
        ("\"kind\":\"made\"", "\"kind\":\"\"", "kind"),
        ("\"seeds\":[6,5]", "\"seeds\":[6,5,6]", "seeds[2]"),
        (
            "\"miss_share\":0.25",
            "\"miss_share\":2.5e-1",
            "rates.miss_share",
        ),
        (
            "\"large_object_bytes\":1048576",
            "\"large_object_bytes\":8192",
            "sizes.large_object_bytes",
        ),
    ] {
        std::fs::write(&path, changed(from, to)).unwrap();
        let refused = refusal(&whole, &[]).unwrap();
        let named = format!("KESTRIKE_CELL_WORKLOAD: {key}: ");
        assert!(refused.starts_with(&named), "{refused}");
    }
    assert!(!scratch.path().join("state").exists());
}

#[test]
fn a_workload_of_many_seeds_reads_and_a_repeated_one_is_refused_at_its_place() {
    let seeds: Vec<String> = (0..150_000u64).map(|seed| seed.to_string()).collect();
    let listed = format!("\"seeds\":[{}]", seeds.join(","));
    let many = changed("\"seeds\":[6,5]", &listed);
    assert!(many.len() < 1 << 20);
    let read = Workload::parse(many.as_bytes()).unwrap();
    assert_eq!(read.seeds.len(), 150_000);
    let again = many.replacen("149999]", "149999,7]", 1);
    let refused = Workload::parse(again.as_bytes()).unwrap_err();
    assert_eq!(refused, "seeds[150000]: repeats an earlier item");
}

/// The 2 MiB volume fits every class's record. With 100 new keys, `sized` counts 108 keys (8 existing and 100 new); with 1,200 new keys, `sized` rejects the tape because the metadata prefix fills the volume.
#[test]
fn a_tape_whose_new_keys_fill_the_volume_with_metadata_is_refused() {
    let busy = changed("\"requests_per_second\":3", "\"requests_per_second\":400");
    let busy = busy.replacen("\"weights\":[0,1]", "\"weights\":[1,0]", 1);
    let workload = Workload::parse(busy.as_bytes()).unwrap();
    let plan = workload.plan("made-run-1", 2 << 20, u64::MAX);
    assert_eq!(workload.held(&plan.shape), Ok(()));
    let (load, saturation) = ([0; 8], [(7, 0); 8]);
    let opened = |new: u64| -> Vec<(u64, usize)> {
        let hits = (0..1200 - new).map(|at| (at % 8, 0));
        hits.chain((0..new).map(|at| (8 + at, 0))).collect()
    };
    let fitting = workload.sized(&plan, &taped(&load, 400, &opened(100), &saturation));
    assert_eq!(fitting.map(|plan| plan.shape.keys), Ok(108));
    let filling = workload.sized(&plan, &taped(&load, 400, &opened(1200), &saturation));
    let refused = "KESTRIKE_CELL_WORKLOAD: bytes: the metadata prefix fills the volume";
    assert_eq!(filling, Err(refused.to_owned()));
}

#[test]
fn a_volume_below_the_record_of_a_class_is_refused_at_the_plan_and_at_every_tape() {
    let busy = changed("\"requests_per_second\":3", "\"requests_per_second\":200");
    let busy = busy.replacen("\"weights\":[0,1]", "\"weights\":[1,0]", 1);
    let workload = Workload::parse(busy.as_bytes()).unwrap();
    let plan = workload.plan("made-run-1", 1 << 20, u64::MAX);
    let named = "KESTRIKE_CELL_WORKLOAD: storage config: RecordExceedsPayload";
    let unplaced = workload.held(&plan.shape).unwrap_err();
    assert!(unplaced.starts_with(named), "{unplaced}");
    let (load, saturation) = ([0; 8], [(7, 0); 8]);
    for new in [0, 100] {
        let hits = (0..600 - new).map(|at| (at % 8, 0));
        let opened: Vec<(u64, usize)> = hits.chain((0..new).map(|at| (8 + at, 0))).collect();
        let unsized_plan = workload.sized(&plan, &taped(&load, 200, &opened, &saturation));
        let refused = unsized_plan.unwrap_err();
        assert!(refused.starts_with(named), "{new}: {refused}");
    }
}

pub(crate) fn single_extent(new: u64) -> (Workload, Plan, Tape) {
    let small = changed(
        "\"object_bytes\":[4096,1048576]",
        "\"object_bytes\":[4096,200000]",
    );
    let small = small.replacen(
        "\"large_object_bytes\":1048576",
        "\"large_object_bytes\":200000",
        1,
    );
    let small = small.replacen(
        "\"requests_per_second\":3",
        "\"requests_per_second\":500",
        1,
    );
    let small = small.replacen("\"weights\":[0,1]", "\"weights\":[1,0]", 1);
    let workload = Workload::parse(small.as_bytes()).unwrap();
    let plan = workload.plan("made-run-1", 1 << 20, u64::MAX);
    let hits = (0..1500 - new).map(|at| (at % 8, 0));
    let opened: Vec<(u64, usize)> = hits.chain((0..new).map(|at| (8 + at, 0))).collect();
    let tape = taped(&[0; 8], 500, &opened, &[(7, 0); 8]);
    (workload, plan, tape)
}

#[test]
fn a_tape_of_single_extent_classes_whose_new_keys_fill_the_volume_is_refused() {
    let (workload, plan, fitting) = single_extent(89);
    assert_eq!(plan.shape.large_objects(), Ok(0));
    assert_eq!(workload.held(&plan.shape), Ok(()));
    let heavy = changed(
        "\"object_bytes\":[4096,1048576]",
        "\"object_bytes\":[4096,200000]",
    );
    let heavy = heavy.replacen(
        "\"large_object_bytes\":1048576",
        "\"large_object_bytes\":200000",
        1,
    );
    let heavy = Workload::parse(heavy.as_bytes()).unwrap();
    let unheld = "KESTRIKE_CELL_WORKLOAD: sizes.population_objects: its 8 objects charge at least 392 units, 49 each in the smallest class with a weight, and a tenure's payload offers 207";
    assert_eq!(heavy.held(&plan.shape), Err(unheld.to_owned()));
    assert_eq!(workload.sized(&plan, &fitting).unwrap().shape.keys, 97);
    let (workload, plan, charged) = single_extent(90);
    let over = "the tape: its load rows charge 16 units and the new keys of its open rows 180, and a tenure's payload offers 195";
    assert_eq!(workload.sized(&plan, &charged), Err(over.to_owned()));
    let (workload, plan, filling) = single_extent(1450);
    let refused = "KESTRIKE_CELL_WORKLOAD: bytes: the metadata prefix fills the volume";
    assert_eq!(workload.sized(&plan, &filling), Err(refused.to_owned()));
}

#[test]
fn the_reader_refuses_an_overlap_or_an_unread_state_path_and_returns_the_kind_of_an_unread_device_directory()
 {
    use super::owner::Overlap;
    use std::io::ErrorKind;
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    let state = scratch.path().join("state");
    let stepped = scratch.path().join("missing/../state");
    let read = |state: &Path, overlap: Overlap| {
        let changed = given(&whole, &[("STATE", state.to_str().unwrap())]);
        let reader = Reader(&|name| changed.get(name).cloned().map(Into::into));
        let placed = |asked: &Path| {
            assert_eq!(asked, state);
            overlap
        };
        let read = reader.base_by(&placed);
        read.map(|(base, unread)| (base.state, unread))
    };
    let (apart, denied) = (overlapped(&state), unresolved(&state, "PermissionDenied"));
    let link = scratch.path().join("looping");
    std::os::unix::fs::symlink(&link, &link).unwrap();
    let looping = std::fs::metadata(&link).unwrap_err().kind();
    assert_eq!(format!("{looping:?}"), "FilesystemLoop");
    let unread = super::owner::overlap(&state, &link);
    assert_eq!(unread, Overlap::DeviceUnread(looping));
    let rows = [
        (&state, Overlap::Apart, Ok((state.clone(), None))),
        (&state, Overlap::Overlapping, Err(apart)),
        (
            &state,
            Overlap::StateUnread(ErrorKind::PermissionDenied),
            Err(denied),
        ),
        (
            &state,
            Overlap::StateUnread(ErrorKind::InvalidInput),
            Err(unresolved(&state, "InvalidInput")),
        ),
        (
            &state,
            Overlap::DeviceUnread(looping),
            Ok((state.clone(), Some(looping))),
        ),
        (
            &stepped,
            Overlap::StateUnread(ErrorKind::InvalidInput),
            Ok((stepped.clone(), None)),
        ),
        (&stepped, Overlap::Overlapping, Err(overlapped(&stepped))),
        (
            &stepped,
            Overlap::StateUnread(ErrorKind::PermissionDenied),
            Err(unresolved(&stepped, "PermissionDenied")),
        ),
        (
            &stepped,
            Overlap::StateUnread(looping),
            Err(unresolved(&stepped, "FilesystemLoop")),
        ),
        (
            &stepped,
            Overlap::DeviceUnread(looping),
            Ok((stepped.clone(), Some(looping))),
        ),
    ];
    for (row, (state, overlap, expected)) in rows.into_iter().enumerate() {
        assert_eq!(read(state, overlap), expected, "row {row}");
    }
    let device = scratch.path().join("device");
    let read = |state: &Path| {
        let changed = given(&whole, &[("STATE", state.to_str().unwrap())]);
        let reader = Reader(&|name| changed.get(name).cloned().map(Into::into));
        let read = reader.base_by(&|state| super::owner::overlap(state, &device));
        read.map(|(base, unread)| (base.state, unread))
    };
    let turned = link.join("../state");
    let unread = super::owner::overlap(&turned, &device);
    assert_eq!(unread, Overlap::StateUnread(looping));
    let looped = unresolved(&turned, "FilesystemLoop");
    assert_eq!(
        read(&turned),
        Err(looped.clone()),
        "a parent step behind a looping link"
    );
    let unread = super::owner::overlap(&stepped, &device);
    assert_eq!(unread, Overlap::StateUnread(ErrorKind::InvalidInput));
    assert_eq!(read(&stepped), Ok((stepped.clone(), None)));
    let upward = format!(
        "KESTRIKE_CELL_STATE: {}: the state directory is a path with no .. component",
        stepped.display()
    );
    let rows = [(&stepped, upward.as_str()), (&turned, looped.as_str())];
    for (state, named) in rows {
        let refused = refusal(&whole, &[("STATE", state.to_str().unwrap())]);
        assert_eq!(refused.as_deref(), Some(named), "{state:?}");
    }
    assert!(!scratch.path().join("missing").exists());
    let source = include_str!("inputs.rs");
    let refusing = "(_, Some(kind)) => Err(format!(\"device-directory view {kind:?}\")),";
    let stopping = "self.base_by(placed).map(|(base, _)| base)";
    for wired in [refusing, stopping, "self.stop_base_by(&placed)"] {
        assert_eq!(source.matches(wired).count(), 1, "{wired}");
    }
    let stop = "pub(crate) fn stop_of(var: Var<'_>, kind: Kind<'_>) -> i32 {\n    let caller = (0, (own_euid(), &Host::system()));\n    let units = |base: &Base| Systemd::new(base.limit_s);\n    stop_as(\n        var,\n        &super::inputs::placed,\n        caller,\n        kind,\n        units,\n        &mut clock_us,\n    )\n}";
    assert_eq!(include_str!("commands.rs").matches(stop).count(), 1);
    let binders = include_str!("binding/kinds.rs");
    let reread = "    let base = Reader(var).stop_base()?;\n";
    let from = &binders[binders.find("\nfn stopping(").expect("stopping")..];
    let body = &from[..from.find("\n}\n").expect("stopping's end")];
    assert_eq!(body.matches(reread).count(), 1, "{body}");
    assert_eq!(binders.matches(reread).count(), 1);
    assert_eq!(binders.matches("Reader(var).base()").count(), 0);
}

/// `Inputs::read` checks state overlap by path component through symlinks: the device directory, its ancestors and descendants, and its staging trees conflict; `/var/lib/kestrike-cells` remains valid.
#[test]
fn the_input_reader_refuses_a_state_path_at_inside_or_above_the_fixed_device_directory() {
    let scratch = Scratch::new();
    let whole = variables(scratch.path());
    let read = |state: &Path| {
        let changed = given(&whole, &[("STATE", state.to_str().unwrap())]);
        let read = Inputs::read(&|name| changed.get(name).cloned().map(Into::into));
        read.map(|inputs| inputs.state)
    };
    let device = Path::new(super::device::DEVICE_DIR);
    assert_eq!(device, Path::new("/var/lib/kestrike-cell"));
    let holding = device.parent().unwrap();
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(holding, &link).unwrap();
    let apart = [
        scratch.path().join("state"),
        holding.join("kestrike-cells"),
        link.join("kestrike-cells"),
    ];
    for state in &apart {
        assert_eq!(read(state).as_ref(), Ok(state), "{state:?}");
    }
    let overlapping = [
        device.to_owned(),
        device.join("state"),
        holding.to_owned(),
        Path::new("/").to_owned(),
        holding.join(".kestrike-cell.staging.7"),
        holding.join(".kestrike-cell.staging.7/state"),
        link.clone(),
        link.join("kestrike-cell"),
        link.join("kestrike-cell/state"),
        link.join(".kestrike-cell.staging.7/state"),
    ];
    for state in &overlapping {
        assert_eq!(read(state), Err(overlapped(state)), "{state:?}");
    }
}

#[test]
fn a_malformed_step_or_a_descriptor_that_is_no_pipe_end_of_its_side_is_refused_before_any_effect() {
    use std::io::{Read, Write};
    use std::os::fd::{AsRawFd, IntoRawFd};
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    let rule = "<go>,<ready>: two different descriptor numbers, each 3 to 2147483647 in digits alone with no leading zero";
    let forms = [
        "",
        "3",
        "3,3",
        "2,4",
        "4,1",
        "x,4",
        "03,4",
        "+3,4",
        "3,4,5",
        " 3,4",
        "3,2147483648",
    ];
    for pair in forms {
        let form = Some(format!("KESTRIKE_CELL_STEP: {pair}: {rule}"));
        assert_eq!(refusal(&whole, &[("STEP", pair)]), form, "{pair:?}");
    }
    let quiet;
    let (go, release) = std::io::pipe().unwrap();
    let (word, ready) = std::io::pipe().unwrap();
    let file = std::fs::File::open(scratch.path().join("workload.json")).unwrap();
    let fd = |end: &dyn AsRawFd| end.as_raw_fd().to_string();
    let (go_fd, ready_fd, file_fd) = (fd(&go), fd(&ready), fd(&file));
    let side =
        Some("KESTRIKE_CELL_STEP: a descriptor that is no open pipe end of its side".to_owned());
    let swapped = format!("{},{}", fd(&release), fd(&word));
    let unopened = format!("{go_fd},1000000");
    let named = scratch.path().join("named");
    fifo(&named);
    let mut by_path = std::fs::OpenOptions::new();
    let by_path = by_path.read(true).custom_flags(libc::O_PATH).open(&named);
    let by_path = by_path.unwrap();
    let plain = [
        format!("{file_fd},{ready_fd}"),
        format!("{go_fd},{file_fd}"),
        format!("{go_fd},{}", fd(&word)),
        format!("{},{ready_fd}", fd(&release)),
        format!("{},{ready_fd}", fd(&by_path)),
    ];
    for pair in [swapped, unopened].iter().chain(&plain) {
        assert_eq!(refusal(&whole, &[("STEP", pair)]), side, "{pair}");
    }
    let one = Some("KESTRIKE_CELL_STEP: go and ready are ends of one pipe".to_owned());
    let pair = format!("{go_fd},{}", fd(&release));
    // SAFETY: `F_GETFL` and `F_GETFD` take only the descriptor and command arguments, and `go` and `release` hold both open.
    let status = || {
        [go.as_raw_fd(), release.as_raw_fd()].map(|fd| unsafe {
            [
                libc::fcntl(fd, libc::F_GETFL),
                libc::fcntl(fd, libc::F_GETFD),
            ]
        })
    };
    // `quiet` is declared ahead of the pipe ends, so an unwinding assertion closes each end whose close-on-exec flag is clear before the spawn guard unlocks.
    quiet = super::binding::spawn_quiet();
    for number in [go.as_raw_fd(), release.as_raw_fd()] {
        // SAFETY: `F_SETFD` takes only the descriptor, command and flag arguments.
        assert_eq!(unsafe { libc::fcntl(number, libc::F_SETFD, 0) }, 0);
    }
    let before = status();
    assert!(before.iter().all(|[flags, fd_flags]| {
        *flags >= 0 && flags & libc::O_NONBLOCK == 0 && *fd_flags == 0
    }));
    assert_eq!(refusal(&whole, &[("STEP", &pair)]), one);
    assert_eq!(status(), before);
    for number in [go.as_raw_fd(), release.as_raw_fd()] {
        // SAFETY: `F_SETFD` takes only the descriptor, command and flag arguments.
        let closing = unsafe { libc::fcntl(number, libc::F_SETFD, libc::FD_CLOEXEC) };
        assert_eq!(closing, 0);
    }
    assert!(!scratch.path().join("state").exists());

    let mut changed = whole.clone();
    for _ in 0..2 {
        let ends = (go.try_clone().unwrap(), ready.try_clone().unwrap());
        let numbers = [ends.0.as_raw_fd(), ends.1.as_raw_fd()];
        let handed = format!("{},{}", numbers[0], numbers[1]);
        changed.insert("KESTRIKE_CELL_STEP".to_owned(), handed);
        for number in numbers {
            // SAFETY: `F_SETFD` takes only the descriptor, command and flag arguments.
            assert_eq!(unsafe { libc::fcntl(number, libc::F_SETFD, 0) }, 0);
        }
        let checked =
            on_low_cpus(|| cell_checked(&|name| changed.get(name).cloned().map(Into::into)));
        let checked = checked.unwrap_or_else(|why| panic!("{why}"));
        assert!(checked.step.is_some());
        for (number, on_pipe) in numbers.into_iter().zip([held_on(&go), held_on(&ready)]) {
            assert!(
                on_pipe.len() == 4 && on_pipe.contains(&number),
                "{on_pipe:?}"
            );
        }
        // SAFETY: `into_raw_fd` gives up the sole ownership of each open descriptor.
        unsafe { handed_closed((ends.0.into_raw_fd(), ends.1.into_raw_fd())) };
        for (number, on_pipe) in numbers.into_iter().zip([held_on(&go), held_on(&ready)]) {
            assert_eq!(on_pipe.len(), 3, "{on_pipe:?}");
            assert!(!on_pipe.contains(&number), "{number} {on_pipe:?}");
            for fd in on_pipe {
                // SAFETY: `F_GETFD` takes only the descriptor and command arguments.
                let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
                assert!(flags >= 0, "{fd}");
                assert_eq!(flags & libc::FD_CLOEXEC, libc::FD_CLOEXEC, "{fd}");
            }
        }
    }
    let pair = format!("{go_fd},{ready_fd}");
    // No host holds this many free pages of 2 MiB.
    let most = u64::MAX.to_string();
    let refused = refusal(&whole, &[("STEP", &pair), ("HUGEPAGES", &most)]);
    let refused = refused.unwrap_or_default();
    assert!(refused.starts_with("hugepages: "), "{refused}");
    assert_eq!([held_on(&go).len(), held_on(&ready).len()], [2, 2]);
    drop(quiet);
    let (mut release, mut word, mut heard) = (release, word, [0u8; 1]);
    release.write_all(b"g").unwrap();
    (&go).read_exact(&mut heard).unwrap();
    (&ready).write_all(b"r").unwrap();
    word.read_exact(&mut heard).unwrap();
    drop((go, ready));
    assert_eq!(held_on(&release), [release.as_raw_fd()]);
    assert_eq!(held_on(&word), [word.as_raw_fd()]);
    assert!(!scratch.path().join("state").exists());
}

#[test]
fn a_hugepage_share_of_another_form_is_refused_by_its_name() {
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    for count in ["", "0", "x", "-1", "+1", " 1", "18446744073709551616"] {
        let rule = "a whole number of digits alone, 1 to 18446744073709551615";
        let named = Some(format!("KESTRIKE_CELL_HUGEPAGES: {count}: {rule}"));
        assert_eq!(refusal(&whole, &[("HUGEPAGES", count)]), named, "{count:?}");
    }
    assert!(!scratch.path().join("state").exists());
}

#[test]
fn an_admitted_serial_of_another_form_is_refused_by_its_name() {
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    let read = |serial: &str| {
        let changed = given(&whole, &[("ADMITTED_SERIAL", serial)]);
        Inputs::read(&|name| changed.get(name).cloned().map(Into::into))
    };
    let twenty = "vol0123456789abcdef0";
    for serial in [
        "",
        " vol0a",
        "vol0a ",
        "vol 0a",
        "vol0a\n",
        "vol=0a",
        "vol0123456789abcdef01",
    ] {
        let shown = serial.replace('\n', "\\n");
        let rule = "1 to 20 printable ASCII characters with no space and no =";
        let named = Err(format!("KESTRIKE_CELL_ADMITTED_SERIAL: {shown}: {rule}"));
        assert_eq!(read(serial).map(drop), named, "{serial:?}");
    }
    assert_eq!(
        read(twenty).unwrap().admitted_serial.as_deref(),
        Some(twenty)
    );
    let unset = Inputs::read(&|name| whole.get(name).cloned().map(Into::into)).unwrap();
    assert_eq!(unset.admitted_serial, None);
    assert!(!scratch.path().join("state").exists());
}

/// If either rate fails the digits-only check of 1 to 18446744073709551615 or is no UTF-8, or exactly one rate is set, validation names both rate variables before state-directory creation. If both are unset, `Inputs::read` returns no rate.
#[test]
fn a_rate_of_another_form_or_one_without_the_other_is_refused_by_name_and_neither_reads_as_no_rate()
{
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    let names = ["VOLUME_IOPS", "VOLUME_BYTES_PER_SEC"];
    for (name, other) in [(names[0], names[1]), (names[1], names[0])] {
        for rate in [
            "",
            "0",
            "x",
            "-1",
            "+1",
            " 1",
            "1.5",
            "18446744073709551616",
        ] {
            let rule = "a whole number of digits alone, 1 to 18446744073709551615: \
                        KESTRIKE_CELL_VOLUME_IOPS and KESTRIKE_CELL_VOLUME_BYTES_PER_SEC are the two \
                        rates a volume is provisioned for";
            let named = Some(format!("KESTRIKE_CELL_{name}: {rate}: {rule}"));
            let refused = refusal(&whole, &[(name, rate), (other, "4096")]);
            assert_eq!(refused, named, "{name} {rate:?}");
        }
        let beside = given(&whole, &[(other, "4096")]);
        let torn = on_low_cpus(|| {
            let read = cell_checked(
                &|word| match word.strip_prefix("KESTRIKE_CELL_") == Some(name) {
                    true => Some(OsString::from_vec(vec![b'1', 0xff])),
                    false => beside.get(word).cloned().map(Into::into),
                },
            );
            read.err()
        });
        let named = format!(
            "KESTRIKE_CELL_{name}: 1\u{fffd}: a value in UTF-8: KESTRIKE_CELL_VOLUME_IOPS and \
             KESTRIKE_CELL_VOLUME_BYTES_PER_SEC are the two rates a volume is provisioned for"
        );
        assert_eq!(torn, Some(named), "{name}: no UTF-8");
        let lone = format!(
            "KESTRIKE_CELL_VOLUME_IOPS and KESTRIKE_CELL_VOLUME_BYTES_PER_SEC are set together or not at all, and KESTRIKE_CELL_{name} alone is set: they are the two rates a volume is provisioned for"
        );
        assert_eq!(refusal(&whole, &[(name, "4096")]), Some(lone), "{name}");
    }
    let read = |changes: &[(&str, &str)]| {
        let changed = given(&whole, changes);
        Inputs::read(&|name| changed.get(name).cloned().map(Into::into)).unwrap()
    };
    assert_eq!(read(&[]).volume_rates, None);
    let both = [(names[0], "256000"), (names[1], "4194304000")];
    assert_eq!(read(&both).volume_rates, Some((256_000, 4_194_304_000)));
    assert!(!scratch.path().join("state").exists());
}

const NUMBER: Option<&str> = Some("a whole number of digits alone, at most 18446744073709551615");
const ABSOLUTE: Option<&str> = Some("an absolute path");
const COUNT: Option<&str> = Some("a whole number of digits alone, 1 to 18446744073709551615");
const RATE: Option<&str> = Some(
    "a whole number of digits alone, 1 to 18446744073709551615: KESTRIKE_CELL_VOLUME_IOPS and KESTRIKE_CELL_VOLUME_BYTES_PER_SEC are the two rates a volume is provisioned for",
);
pub(crate) const EMPTIED: [(&str, Option<&str>); 20] = [
    ("RUN", Some("1 to 64 of A-Z a-z 0-9 . _ -")),
    ("CYCLE", NUMBER),
    (
        "DEVICE",
        Some("/dev/<name> with a name of letters and digits"),
    ),
    ("BYTES", NUMBER),
    ("STATE", ABSOLUTE),
    ("LIMIT_S", NUMBER),
    ("WC_MANIFEST", ABSOLUTE),
    ("WORKLOAD", ABSOLUTE),
    ("SEED", NUMBER),
    ("COMMIT", Some("40 lowercase hexadecimal digits")),
    ("TOOLS", ABSOLUTE),
    ("TOP", ABSOLUTE),
    (
        "CLASS",
        Some("baseline, noise, characterization or candidate"),
    ),
    (
        "TARGETS",
        Some(
            "a targets file beside the class candidate alone, and KESTRIKE_CELL_CLASS reads baseline",
        ),
    ),
    ("SHAPE", ABSOLUTE),
    (
        "STEP",
        Some(
            "<go>,<ready>: two different descriptor numbers, each 3 to 2147483647 in digits alone with no leading zero",
        ),
    ),
    ("HUGEPAGES", COUNT),
    (
        "ADMITTED_SERIAL",
        Some("1 to 20 printable ASCII characters with no space and no ="),
    ),
    ("VOLUME_IOPS", RATE),
    ("VOLUME_BYTES_PER_SEC", RATE),
];

const BEHIND: [(&str, &str); 8] = [
    ("OWNER", "the one word is product"),
    ("COMPARE", "whole or edges"),
    ("ENDS", "saturation"),
    ("CLOCK", super::binding::CLOCK_WORDS),
    (super::measure::FILLS, super::measure::FILLS_RULE),
    (super::measure::GETS, super::measure::FILLS_RULE),
    ("JOURNAL", super::journal::WORDS),
    (super::arrival::Word::VARIABLE, super::arrival::Word::RULE),
];

/// `Inputs::read` reports the first empty variable in `USAGE` order.
#[test]
fn the_reader_s_first_refusal_follows_the_usage_s_order_of_the_variables() {
    let listed: Vec<&str> = (super::inputs::USAGE.lines())
        .filter_map(|line| {
            let named = line.strip_prefix("  KESTRIKE_CELL_");
            let named = named.or_else(|| line.strip_prefix("Optional: KESTRIKE_CELL_"))?;
            let end = named.find(|letter: char| !(letter.is_ascii_uppercase() || letter == '_'));
            Some(&named[..end.unwrap_or(named.len())])
        })
        .collect();
    let read: Vec<&str> = EMPTIED.iter().map(|(name, _)| *name).collect();
    let behind: Vec<&str> = BEHIND.iter().map(|(name, _)| *name).collect();
    assert_eq!(listed, [read, behind].concat());
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    for (at, (first, rule)) in BEHIND.into_iter().enumerate() {
        let emptied: Vec<(&str, &str)> = (listed[EMPTIED.len() + at..].iter())
            .map(|name| (*name, ""))
            .collect();
        let refused = format!("KESTRIKE_CELL_{first}: : {rule}");
        assert_eq!(refusal(&whole, &emptied), Some(refused), "{first}");
    }
    for (at, (first, rule)) in EMPTIED.into_iter().enumerate() {
        let emptied: Vec<(&str, &str)> = listed[at..].iter().map(|name| (*name, "")).collect();
        let changed = given(&whole, &emptied);
        let read = Inputs::read(&|name| changed.get(name).cloned().map(Into::into));
        let refused = match rule {
            Some(rule) => format!("KESTRIKE_CELL_{first}: : {rule}"),
            None => format!("KESTRIKE_CELL_{first}"),
        };
        assert_eq!(read.err(), Some(refused), "{first}");
    }
    assert!(!scratch.path().join("state").exists());
}

/// A reader that takes a word by its first letters, by another case or by its trimmed form, or a pace with a sign, takes one of the refused values.
#[test]
fn the_word_and_the_pace_are_read_by_their_whole_text_and_fragments_stands_beside_the_edges_pool_and_a_planned_turn()
 {
    use super::arrival::{FRAGMENT, Turn, Word, paced};
    const WIDE: Turn = Turn {
        fragments: 32,
        copy_bytes: 33 * FRAGMENT,
        jobs: 64,
        threaded: false,
        edged: [true, true],
    };
    fn var<'v>(set: &'v [(&'v str, &'v str)]) -> impl Fn(&str) -> Option<std::ffi::OsString> + 'v {
        |name| {
            let stated = (set.iter()).find(|(short, _)| name == format!("KESTRIKE_CELL_{short}"));
            stated.map(|(_, value)| std::ffi::OsString::from(value))
        }
    }
    let word = |value: &'static str| Word::named(&var(&[("BODIES", value)]));
    assert_eq!(Word::named(&var(&[])), Ok(Word::Whole));
    assert_eq!(word("whole"), Ok(Word::Whole));
    assert_eq!(word("fragments"), Ok(Word::Fragments));
    for refused in [
        "",
        "fragment",
        "Fragments",
        " fragments",
        "whole\n",
        "edges",
    ] {
        let why = word(refused).expect_err(refused);
        assert!(why.starts_with("KESTRIKE_CELL_BODIES: "), "{why}");
    }
    let pace = |value: &'static str| paced(&var(&[("ARRIVAL_US", value)]));
    assert_eq!(paced(&var(&[])), Ok(None));
    assert_eq!(pace("0"), Ok(Some(0)));
    assert_eq!(pace("1000000"), Ok(Some(1_000_000)));
    for refused in [
        "",
        "1000001",
        "+5",
        "5 ",
        "1e3",
        "0x10",
        "18446744073709551616",
    ] {
        let why = pace(refused).expect_err(refused);
        assert!(why.starts_with("KESTRIKE_CELL_ARRIVAL_US: "), "{why}");
    }
    let planned = Some((32, 33 * FRAGMENT));
    let asked = |set: &[(&str, &str)], word, edges, turn| {
        super::arrival::asked(&var(set), word, edges, (turn, Some((64, false))))
    };
    assert_eq!(asked(&[], Word::Whole, true, planned), Ok(None));
    assert_eq!(asked(&[], Word::Whole, false, None), Ok(None));
    let owner_s = Turn {
        edged: super::arrival::EDGED,
        ..WIDE
    };
    assert_eq!(
        asked(&[], Word::Fragments, true, planned),
        Ok(Some((owner_s, 0)))
    );
    let stated = [("ARRIVAL_US", "10")];
    let paced = asked(&stated, Word::Fragments, true, planned);
    assert_eq!(paced, Ok(Some((owner_s, 10))));
    let whole = asked(&stated, Word::Whole, true, planned).unwrap_err();
    assert!(
        whole.starts_with("KESTRIKE_CELL_ARRIVAL_US: 10: "),
        "{whole}"
    );
    let unpooled = asked(&[], Word::Fragments, false, planned).unwrap_err();
    assert!(
        unpooled.contains("KESTRIKE_CELL_COMPARE=edges"),
        "{unpooled}"
    );
    let unplanned = asked(&[], Word::Fragments, true, None).unwrap_err();
    let named = unplanned.starts_with("KESTRIKE_CELL_BODIES: fragments: ");
    assert!(named && unpooled != unplanned, "{unplanned}");
}

/// With a missing workload, a `SHAPE` of `state/cell-tape/below` triggers `KESTRIKE_CELL_SHAPE` during the collision check; `workload.json/below` reaches the workload read, which reports `KESTRIKE_CELL_WORKLOAD`.
#[test]
fn a_path_below_a_regular_file_is_refused_as_the_input_check_reads_it() {
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    let workload = scratch.path().join("workload.json");
    let below = workload.join("below");
    let absent = scratch.path().join("absent");
    let absent = absent.to_str().unwrap();
    let state = std::fs::canonicalize(scratch.path()).unwrap().join("state");
    assert!(!super::measure::collides(&state, &below).unwrap());
    let shape = ("SHAPE", below.to_str().unwrap());
    let read = unread("SHAPE", shape.1, "NotADirectory");
    assert_eq!(refusal(&whole, &[shape]), read);
    let read = unread("WORKLOAD", absent, "NotFound");
    assert_eq!(refusal(&whole, &[shape, ("WORKLOAD", absent)]), read);
    assert!(!state.exists());

    let other = Scratch::new();
    let whole = admitted(&other);
    let state = std::fs::canonicalize(other.path()).unwrap().join("state");
    std::fs::create_dir(&state).unwrap();
    let reserved = state.join("cell-tape");
    std::fs::write(&reserved, b"x").unwrap();
    let below = reserved.join("below");
    assert!(super::measure::collides(&state, &below).unwrap());
    let shape = ("SHAPE", below.to_str().unwrap());
    let named = kept("SHAPE", shape.1);
    assert_eq!(refusal(&whole, &[shape]), named);
    assert_eq!(refusal(&whole, &[shape, ("WORKLOAD", absent)]), named);
    let walk = "The check walks the longest leading part of the path whose entries it reads, with each symbolic link that part crosses, and joins the rest of the path by its spelling to that part's resolved path; it refuses a path where an entry that walk visits, or the joined path, stands at or below such a name, and a path where that walk or that resolution fails.";
    assert_eq!(usage_words().matches(walk).count(), 1);
}

/// `usage_words` joins the usage's words with one space each, so a sentence matches across the usage's line breaks and indents.
pub(crate) fn usage_words() -> String {
    let words: Vec<&str> = super::inputs::USAGE.split_whitespace().collect();
    words.join(" ")
}

/// The collision check reserves the `state/cell-tape` subtree by spelling before the state directory exists. With a missing workload, `state/cell-tape/below` therefore yields `KESTRIKE_CELL_SHAPE` first; `state/other/below` yields `KESTRIKE_CELL_WORKLOAD`.
#[test]
fn a_path_below_a_kept_name_that_no_entry_stands_at_collides_by_its_spelling() {
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    let absent = scratch.path().join("absent");
    let absent = absent.to_str().unwrap();
    let state = std::fs::canonicalize(scratch.path()).unwrap().join("state");
    let below = state.join("cell-tape").join("below");
    let beside = state.join("other").join("below");
    assert!(super::measure::collides(&state, &below).unwrap());
    assert!(!super::measure::collides(&state, &beside).unwrap());
    let shape = ("SHAPE", below.to_str().unwrap());
    let named = kept("SHAPE", shape.1);
    assert_eq!(refusal(&whole, &[shape, ("WORKLOAD", absent)]), named);
    let shape = ("SHAPE", beside.to_str().unwrap());
    let read = unread("WORKLOAD", absent, "NotFound");
    assert_eq!(refusal(&whole, &[shape, ("WORKLOAD", absent)]), read);
    assert!(!state.exists());
    let spelled = "The check compares each path's spelling with the state directory's resolved path; an input that reaches an entry at or below such a name through another mount of the state directory, of a directory above it or of an entry under it, or through a hard link to a file under it, is the operator's to keep out of a run.";
    assert_eq!(usage_words().matches(spelled).count(), 1);
}

#[test]
fn a_kept_name_under_any_spelling_of_the_staging_suffix_collides() {
    use super::measure::owned;
    let state = Path::new("/state");
    let at = |name: &str| owned(state, &state.join(name).join("workload.json"));
    let start_form = include_str!("binding.rs") == include_str!("binding_start.rs");
    for staged in [
        "mappings.tmp",
        "mappings.TMP",
        "mappings.Tmp",
        "mappings.t\u{ad}mp",
        "mappings.tmp\u{ad}",
        "mappings.tmp.",
        "cell-record.TMP",
        "soak-store.TMP",
    ] {
        let either = staged.ends_with(".tmp") || staged.starts_with("soak-store.");
        assert_eq!(at(staged), either || !start_form, "{staged:?}");
    }
    for apart in [
        "mappings.tm",
        "mappings.tmpx",
        "mappings.displaced",
        "other.TMP",
    ] {
        assert!(!at(apart), "{apart:?}");
    }
    let bytes: &std::ffi::OsStr = std::os::unix::ffi::OsStrExt::from_bytes(b"mappings.\xfftmp");
    assert_eq!(
        owned(state, &state.join(bytes)),
        !start_form,
        "a name outside UTF-8"
    );
}

#[test]
fn a_hard_link_outside_the_state_directory_to_a_kept_file_passes_the_collision_check() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    let absent = scratch.path().join("absent");
    let absent = absent.to_str().unwrap();
    let root = std::fs::canonicalize(scratch.path()).unwrap();
    let state = root.join("state");
    std::fs::create_dir(&state).unwrap();
    let kept = state.join("cell-tape");
    std::fs::write(&kept, b"x").unwrap();
    let link = root.join("link");
    std::fs::hard_link(&kept, &link).unwrap();
    let identity = |path: &Path| {
        let meta = std::fs::symlink_metadata(path).unwrap();
        (meta.dev(), meta.ino())
    };
    assert_eq!(identity(&link), identity(&kept));
    assert!(super::measure::collides(&state, &kept).unwrap());
    assert!(!super::measure::collides(&state, &link).unwrap());
    let shape = ("SHAPE", kept.to_str().unwrap());
    let named = self::kept("SHAPE", shape.1);
    assert_eq!(refusal(&whole, &[shape, ("WORKLOAD", absent)]), named);
    let read = unread("WORKLOAD", absent, "NotFound");
    let shape = ("SHAPE", link.to_str().unwrap());
    assert_eq!(refusal(&whole, &[shape, ("WORKLOAD", absent)]), read);
}
