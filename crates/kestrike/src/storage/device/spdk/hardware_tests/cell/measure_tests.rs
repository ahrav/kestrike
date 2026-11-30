//! `measure`'s steps that need no device: its variables, the workload's plan, the two tool steps and the run's end.

use std::collections::HashMap;
use std::path::Path;

use super::inputs::{Inputs, Workload};
use super::measure::{checked, sealed};
use super::owner_tests::Scratch;
use super::phases::Ran;
use super::phases_tests::{SAMPLES, TAPE, plan, ran};
use super::record::{Binding, Provenance, Released, binding, ended, identity};
use super::state;
use super::tape::Tape;
use super::tools::{judged, taped};

pub(crate) fn variables(state: &Path) -> HashMap<String, String> {
    let state = state.to_str().unwrap();
    let pairs = [
        ("RUN", "made-run-1".to_owned()),
        ("CYCLE", "0".to_owned()),
        ("DEVICE", "/dev/nvme1n1".to_owned()),
        ("BYTES", "1073741824".to_owned()),
        ("STATE", state.to_owned()),
        ("LIMIT_S", "600".to_owned()),
        ("WC_MANIFEST", "/etc/kestrike/wc.json".to_owned()),
        ("WORKLOAD", format!("{state}/workload.json")),
        ("SEED", "6".to_owned()),
        (
            "COMMIT",
            "0123456789abcdef0123456789abcdef01234567".to_owned(),
        ),
        ("TOOLS", "/bin/sh".to_owned()),
        ("TOP", format!("{state}/script")),
        ("CLASS", "baseline".to_owned()),
    ];
    (pairs.into_iter())
        .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), value))
        .collect()
}

fn read(variables: &HashMap<String, String>) -> Result<Inputs, String> {
    Inputs::read(&|name| variables.get(name).cloned())
}

pub(crate) fn inputs(state: &Path) -> Inputs {
    read(&variables(state)).unwrap()
}

/// Writes a shell script at the tools binary's path that appends its words to the state directory's file `words` and then runs `body`.
pub(crate) fn stand_in(inputs: &Inputs, body: &str) {
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> {}/words\n{body}\n",
        inputs.state.display()
    );
    std::fs::write(&inputs.top, script).unwrap();
}

pub(crate) fn clock() -> impl FnMut() -> Option<u64> {
    let mut now = 0;
    move || {
        now += 1;
        Some(now)
    }
}

fn digest() -> String {
    Tape::parse(TAPE).unwrap().header.workload_sha256
}

/// Each missing or malformed variable, a class outside the four, a targets file beside another class than `candidate` and a `candidate` with none are refused by the variable's name.
#[test]
fn a_missing_or_malformed_variable_is_refused_by_name() {
    let scratch = Scratch::new();
    let whole = variables(scratch.path());
    assert_eq!(read(&whole).unwrap().targets, None);
    for name in whole.keys() {
        let mut missing = whole.clone();
        missing.remove(name);
        assert_eq!(read(&missing), Err(name.clone()));
    }
    for (name, value) in [
        ("RUN", "a run"),
        ("RUN", ""),
        ("CYCLE", "+1"),
        ("DEVICE", "/dev/../etc/passwd"),
        ("DEVICE", "nvme1n1"),
        ("DEVICE", "/dev/nvme1n1/"),
        ("DEVICE", "/dev/nvme1n1/."),
        ("DEVICE", "/dev/"),
        ("BYTES", "4097"),
        ("BYTES", "0"),
        ("BYTES", "18446744073709551616"),
        ("STATE", "relative"),
        ("LIMIT_S", "0"),
        ("SEED", "six"),
        ("COMMIT", "0123456789ABCDEF0123456789abcdef01234567"),
        ("COMMIT", "0123"),
        ("CLASS", "pilot"),
        ("TARGETS", "/etc/kestrike/targets.json"),
    ] {
        let name = format!("KESTRIKE_CELL_{name}");
        let mut malformed = whole.clone();
        malformed.insert(name.clone(), value.to_owned());
        assert_eq!(read(&malformed), Err(name), "{value}");
    }
    let mut candidate = whole.clone();
    candidate.insert("KESTRIKE_CELL_CLASS".to_owned(), "candidate".to_owned());
    assert_eq!(read(&candidate), Err("KESTRIKE_CELL_TARGETS".to_owned()));
    candidate.insert("KESTRIKE_CELL_TARGETS".to_owned(), "/t.json".to_owned());
    assert_eq!(read(&candidate).unwrap().targets, Some("/t.json".into()));
}

pub(crate) const WORKLOAD: &str = r#"{"kind":"made","inputs":[],
"sizes":{"object_bytes":[4096,1048576],"metadata_bytes":[64,256],"weights":[0,1],"large_object_bytes":1048576,
"volume_gib":1,"population_objects":8,"keys":"uniform"},
"rates":{"concurrency":2,"requests_per_second":3,"miss_share":0.25,"raw_flush":false},
"durations":{"steady_s":2,"saturation_s":1,"restart_span_s":3,"refill_cap_s":60},"seeds":[6,5]}"#;

/// A workload file of the golden figures gives the plan the five-phase tests run; an unknown key, a repeated key, a missing key and a figure out of its range are each refused.
#[test]
fn a_workload_file_gives_its_plan_and_a_malformed_one_is_refused() {
    let workload = Workload::parse(WORKLOAD.as_bytes()).unwrap();
    assert_eq!(
        (workload.kind.as_str(), workload.volume_bytes()),
        ("made", 1073741824)
    );
    let made = workload.plan("made-run-1", 67108864, u64::MAX).unwrap();
    assert_eq!(made, plan());
    for (from, to) in [
        ("\"kind\":\"made\",", "\"kind\":\"made\",\"extra\":1,"),
        ("\"kind\":\"made\",", "\"kind\":\"made\",\"kind\":\"made\","),
        ("\"seeds\":[6,5]", "\"seeds\":[]"),
        (",\"seeds\":[6,5]", ""),
        ("\"concurrency\":2", "\"concurrency\":0"),
        ("\"steady_s\":2", "\"steady_s\":86401"),
        ("\"weights\":[0,1]", "\"weights\":[1]"),
        ("\"volume_gib\":1", "\"volume_gib\":-1"),
        (
            "\"metadata_bytes\":[64,256]",
            "\"metadata_bytes\":[64,18446744073709551615]",
        ),
        (
            "\"object_bytes\":[4096,1048576]",
            "\"object_bytes\":[4096,1073741825]",
        ),
    ] {
        let changed = WORKLOAD.replace(from, to);
        assert_ne!(changed, WORKLOAD);
        assert!(Workload::parse(changed.as_bytes()).is_err(), "{to}");
    }
}

/// The tape step passes the generator its words, publishes its output in the state directory, and refuses a tape of another digest, kind or seed, an exit other than 0 and a generator still running at the limit, leaving no staged file.
#[test]
fn a_tape_of_another_workload_kind_or_seed_is_refused() {
    let scratch = Scratch::new();
    let mut inputs = inputs(scratch.path());
    std::fs::write(scratch.path().join("golden"), TAPE).unwrap();
    stand_in(&inputs, &format!("cat {}/golden", scratch.path().display()));
    let digest = digest();
    let tape = taped(&inputs, ("made", &digest), (&mut clock(), u64::MAX)).unwrap();
    assert_eq!(tape, Tape::parse(TAPE).unwrap());
    let words = std::fs::read_to_string(scratch.path().join("words")).unwrap();
    let expected = format!(
        "measure-tape tape --workload {} --seed 6\n",
        inputs.workload.display()
    );
    assert_eq!(words, expected);
    assert_eq!(
        state::read(scratch.path(), "cell-tape").unwrap().as_deref(),
        Some(TAPE)
    );

    let other = "0".repeat(64);
    assert!(taped(&inputs, ("made", &other), (&mut clock(), u64::MAX)).is_err());
    assert!(taped(&inputs, ("ebs", &digest), (&mut clock(), u64::MAX)).is_err());
    inputs.seed = 5;
    assert!(taped(&inputs, ("made", &digest), (&mut clock(), u64::MAX)).is_err());
    inputs.seed = 6;
    stand_in(
        &inputs,
        &format!("cat {}/golden; exit 1", scratch.path().display()),
    );
    let refused = taped(&inputs, ("made", &digest), (&mut clock(), u64::MAX));
    assert_eq!(refused, Err("measure-tape exited 1".to_owned()));
    stand_in(&inputs, "exec sleep 600");
    let unfinished = taped(&inputs, ("made", &digest), (&mut clock(), 20)).unwrap_err();
    assert!(
        unfinished.contains("unfinished at the limit"),
        "{unfinished}"
    );
    let left: Vec<_> = std::fs::read_dir(scratch.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with('.'))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

pub(crate) fn provenance() -> Provenance {
    Provenance {
        executable_sha256: Some("e".repeat(64)),
        tools_sha256: Some("f".repeat(64)),
        workload_sha256: digest(),
        samples_sha256: Some("a".repeat(64)),
        load_start: Some("0.10 0.20 0.30".to_owned()),
        load_end: Some("0.40 0.50 0.60".to_owned()),
        limit_reached: false,
        teardown: None,
        unstopped: false,
    }
}

pub(crate) fn released() -> Released {
    Released {
        release: Ok(()),
        kernel_read: Some("ok".to_owned()),
    }
}

pub(crate) fn whole(scratch: &Scratch) -> Ran {
    ran(&plan(), scratch).0
}

/// A whole run whose judge exits 0 ends with exit 0, the judge's line and a record holding the commit it was given, both digests, the compiler's version, the load figures with their source and the composition's words; a candidate run whose judge prints no line ends with exit 0 and the verdict `none`.
#[test]
fn a_whole_run_relays_the_judges_lines_and_records_its_provenance() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = whole(&scratch);
    std::fs::write(scratch.path().join("samples"), SAMPLES).unwrap();
    let line =
        "MEASURE {\"target\": \"made.fill-throughput\", \"value\": 1, \"low\": 1, \"high\": 1}";
    stand_in(&inputs, &format!("echo '{line}'"));
    let samples = scratch.path().join("samples");
    let judge = || judged(&inputs, &samples, (&mut clock(), u64::MAX));
    let end = ended((&inputs, "made"), Ok(&ran), released(), judge, provenance());
    assert_eq!(
        (end.exit, end.measures.as_slice()),
        (0, [line.to_owned()].as_slice())
    );
    let record = &end.record;
    for (key, value) in [
        ("commit", inputs.commit.as_str()),
        ("executable_sha256", &"e".repeat(64)),
        ("tools_sha256", &"f".repeat(64)),
        ("rustc", env!("KESTRIKE_RUSTC_VERSION")),
        ("load_source", "/proc/loadavg"),
        ("load_start", "0.10 0.20 0.30"),
        ("load_end", "0.40 0.50 0.60"),
        ("workload_sha256", &digest()),
        ("kernel_read", "ok"),
        ("run", "made-run-1"),
        ("kind", "made"),
        ("class", "baseline"),
        ("authority", "fixture"),
        ("coverage", "harness"),
    ] {
        assert_eq!(record[key], value, "{key}");
    }
    assert_eq!(
        (&record["seed"], &record["measures"], &record["exit"]),
        (&6.into(), &1.into(), &0.into())
    );
    assert!(record["verdict"].is_null() && record["cut"].is_null() && record["limit"].is_null());
    assert_eq!(record["opens"].as_array().unwrap().len(), 3);
    let words = std::fs::read_to_string(scratch.path().join("words")).unwrap();
    assert!(words.contains("measure-judge samples --workload") && !words.contains("--targets"));

    let mut candidate = inputs.clone();
    candidate.class = "candidate".to_owned();
    candidate.targets = Some(scratch.path().join("targets.json"));
    stand_in(&candidate, "exit 0");
    let judge = || judged(&candidate, &samples, (&mut clock(), u64::MAX));
    let end = ended(
        (&candidate, "made"),
        Ok(&ran),
        released(),
        judge,
        provenance(),
    );
    assert_eq!((end.exit, end.measures.len()), (0, 0));
    assert_eq!(end.record["verdict"], "none");
    let words = std::fs::read_to_string(scratch.path().join("words")).unwrap();
    let targets = format!("--targets {}/targets.json", scratch.path().display());
    assert!(words.trim_end().ends_with(&targets));
}

/// A cut run, a refused release, a run that never began and a judge that exits other than 0 or prints another line each end with exit 1 and no `MEASURE` line; the judge starts only behind a whole run and a release.
#[test]
fn a_cut_run_a_refused_release_and_a_failed_judge_end_with_exit_1_and_no_line() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let capped = super::phases::Plan {
        refill_cap_s: 0,
        ..plan()
    };
    let cut = ran(&capped, &scratch).0;
    let unstarted = || -> Result<Vec<String>, String> { panic!("the judge started") };
    let end = ended(
        (&inputs, "made"),
        Ok(&cut),
        released(),
        unstarted,
        provenance(),
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(end.record["cut"], "refill-cap");

    let ran = whole(&scratch);
    let refused = Released {
        release: Err("release: VfioInUse".to_owned()),
        kernel_read: None,
    };
    let limit = Provenance {
        limit_reached: true,
        ..provenance()
    };
    let end = ended(
        (&inputs, "made"),
        Ok(&ran),
        released(),
        unstarted,
        limit.clone(),
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    let end = ended(
        (&inputs, "made"),
        Ok(&ran),
        refused.clone(),
        unstarted,
        provenance(),
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    let unstopped = Provenance {
        teardown: Some("a driver stayed attached".to_owned()),
        ..provenance()
    };
    let end = ended(
        (&inputs, "made"),
        Ok(&ran),
        released(),
        unstarted,
        unstopped,
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(end.record["teardown"], "a driver stayed attached");
    let end = ended((&inputs, "made"), Ok(&ran), refused, unstarted, limit);
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(end.record["release"], "release: VfioInUse");
    assert!(end.record["kernel_read"].is_null());
    let note = end.record["limit"].as_str().unwrap();
    assert!(note.contains("rebooted before the next bind"));

    let unbound = Err("bind: Posture".to_owned());
    let end = ended(
        (&inputs, "made"),
        unbound,
        released(),
        unstarted,
        provenance(),
    );
    assert_eq!((end.exit, &end.record["cut"]), (1, &"bind: Posture".into()));

    let samples = scratch.path().join("samples");
    for body in [
        "echo 'MEASURE {}'; exit 1",
        "echo 'MEASURE {}'; echo other",
        "echo 'MEASURE {}'; echo 'MEASURE {'",
        "echo 'MEASURE {} x'",
    ] {
        stand_in(&inputs, body);
        let judge = || judged(&inputs, &samples, (&mut clock(), u64::MAX));
        let end = ended((&inputs, "made"), Ok(&ran), released(), judge, provenance());
        assert_eq!((end.exit, end.measures.len()), (1, 0), "{body}");
        assert!(end.record["judge"].is_string());
    }
}

/// The mappings file's states give their four steps, and the identity line differs in each of run, cycle, byte count, serial and namespace.
#[test]
fn the_mappings_file_and_the_identity_record_decide_the_bind() {
    assert_eq!(binding(None, true), Binding::Bind);
    assert_eq!(binding(None, false), Binding::Bind);
    assert_eq!(binding(Some(true), false), Binding::Reuse);
    assert_eq!(binding(Some(false), true), Binding::RemoveThenBind);
    assert_eq!(binding(Some(false), false), Binding::Refuse);

    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let line = identity(&inputs, "vol0abc", "nvme1n1");
    assert_eq!(
        line,
        "{\"bytes\":1073741824,\"cycle\":0,\"form\":1,\"namespace\":\"nvme1n1\",\"run\":\"made-run-1\",\"serial\":\"vol0abc\"}\n"
    );
    let mut other = inputs.clone();
    other.run = "made-run-2".to_owned();
    assert_ne!(identity(&other, "vol0abc", "nvme1n1"), line);
    other = inputs.clone();
    other.cycle = 1;
    assert_ne!(identity(&other, "vol0abc", "nvme1n1"), line);
    other = inputs.clone();
    other.bytes = 4096;
    assert_ne!(identity(&other, "vol0abc", "nvme1n1"), line);
    assert_ne!(identity(&inputs, "vol0abd", "nvme1n1"), line);
    assert_ne!(identity(&inputs, "vol0abc", "nvme2n1"), line);
}

/// The whole set of variables reads; another class, a seed outside the workload's seeds, a byte count that differs from `sizes.volume_gib * 2^30`, an unreadable or malformed workload file, a tools path that is absent or has no execute bit and an absent targets file are each refused by name, with the state directory still absent.
#[test]
fn a_refused_input_is_named_before_any_effect() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    let mut whole = variables(&state);
    let workload = scratch.path().join("workload.json");
    std::fs::write(&workload, WORKLOAD).unwrap();
    whole.insert(
        "KESTRIKE_CELL_WORKLOAD".to_owned(),
        workload.to_str().unwrap().to_owned(),
    );
    let refusal = |name: &str, value: &str| {
        let mut changed = whole.clone();
        changed.insert(format!("KESTRIKE_CELL_{name}"), value.to_owned());
        checked(&|name| changed.get(name).cloned()).err()
    };
    let read = checked(&|name| whole.get(name).cloned()).ok().unwrap();
    assert_eq!(read.plan.shape.bytes, 1073741824);
    assert_eq!(read.workload.kind, "made");
    let named = |name: &str| Some(format!("KESTRIKE_CELL_{name}"));
    assert_eq!(refusal("CLASS", "pilot"), named("CLASS"));
    assert_eq!(refusal("SEED", "9"), named("SEED"));
    assert_eq!(refusal("BYTES", "2147483648"), named("BYTES"));
    assert_eq!(
        refusal("WORKLOAD", "/nonexistent/w.json"),
        named("WORKLOAD")
    );
    assert_eq!(refusal("TOOLS", workload.to_str().unwrap()), named("TOOLS"));
    assert_eq!(refusal("TOOLS", "/nonexistent/tools"), named("TOOLS"));
    let mut candidate = whole.clone();
    candidate.insert("KESTRIKE_CELL_CLASS".to_owned(), "candidate".to_owned());
    candidate.insert(
        "KESTRIKE_CELL_TARGETS".to_owned(),
        "/nonexistent/t".to_owned(),
    );
    let refused = checked(&|name| candidate.get(name).cloned()).err();
    assert_eq!(refused, named("TARGETS"));
    std::fs::write(&workload, "{").unwrap();
    let malformed = checked(&|name| whole.get(name).cloned()).err().unwrap();
    assert!(
        malformed.starts_with("KESTRIKE_CELL_WORKLOAD: "),
        "{malformed}"
    );
    assert!(!state.exists());
}

/// The fixture tape's header holds the digest of the fixture workload file, its kind and one of its seeds, and the file's plan is the one the warm five-phase test runs.
#[test]
fn the_single_extent_fixture_gives_its_tape_and_its_plan() {
    let bytes = include_bytes!("fixtures/workload.json");
    let workload = Workload::parse(bytes).unwrap();
    let tape = Tape::parse(super::phases_tests::WARM_TAPE).unwrap();
    assert_eq!(tape.header.workload_sha256, super::tools::sha256_of(bytes));
    assert_eq!(
        (tape.header.kind.as_str(), tape.header.seed),
        ("made-warm", 34)
    );
    assert!(workload.seeds.contains(&34));
    let plan = workload.plan("made-run-1", 67108864, u64::MAX).unwrap();
    assert_eq!(plan, super::phases_tests::planned(200_000));
}

/// A record that syncs is the state directory's `cell-record` line and leaves the end as it was; a record that fails to sync ends with exit 1, no `MEASURE` line and a record that says so.
#[test]
fn an_unsynced_record_ends_with_exit_1_and_no_line() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = whole(&scratch);
    let line = "MEASURE {}".to_owned();
    let judge = || Ok(vec![line.clone()]);
    let end = ended((&inputs, "made"), Ok(&ran), released(), judge, provenance());
    assert_eq!((end.exit, end.measures.len()), (0, 1));
    let kept = sealed(&inputs, end.clone());
    assert_eq!(kept, end);
    let synced = state::read(scratch.path(), "cell-record").unwrap().unwrap();
    assert_eq!(synced, format!("{}\n", end.record));

    state::remove(scratch.path(), "cell-record").unwrap();
    std::fs::create_dir(scratch.path().join("cell-record")).unwrap();
    let unsynced = sealed(&inputs, end);
    assert_eq!((unsynced.exit, unsynced.measures.len()), (1, 0));
    assert_eq!(
        (&unsynced.record["exit"], &unsynced.record["measures"]),
        (&1.into(), &0.into())
    );
    assert!(unsynced.record["unsynced"].is_string());
}
