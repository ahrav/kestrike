use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use super::super::case_tests::{array, object, text};
use super::super::dispatch::Dispatch;
use super::super::recorded_tests;
use super::*;
use crate::paths::tests::Scratch;
use crate::python;
use crate::quint_check::DISPATCH;

const RECORDED: &str = include_str!("traces_recorded.json");

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

fn case(name: &str) -> Case {
    DISPATCH
        .cases(&source())
        .unwrap()
        .into_iter()
        .find(|c| c.fields().name == name)
        .unwrap()
}

fn argv(case: &Case) -> Result<Vec<OsString>, Refusal> {
    DISPATCH.command(
        case,
        OsStr::new("quint"),
        Path::new("/evidence"),
        Some(9999),
        None,
    )
}

fn recorded(member: &str) -> Vec<Value> {
    recorded_tests::rows(RECORDED, member).unwrap()
}

fn get<'a>(row: &'a Value, key: &str) -> &'a Value {
    object(row).get(key).unwrap()
}

fn put(path: &Path, bytes: &[u8]) {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    file.write_all(bytes).unwrap();
}

fn made_dirs(top: &Path, relative: &str) -> PathBuf {
    let mut at = top.to_path_buf();
    for part in Path::new(relative).components() {
        at.push(part);
        DirBuilder::new().mode(0o700).create(&at).unwrap();
    }
    at
}

/// The edited recipe mismatches the declared recipe while preserving its action count.
fn retracked(trace: &str) -> String {
    let open = r#""recipe":[""#;
    assert_eq!(trace.matches(open).count(), 1);
    let start = trace.find(open).unwrap() + open.len();
    let mut escaped = false;
    let (end, _) = trace[start..]
        .char_indices()
        .find(|&(_, c)| {
            let close = c == '"' && !escaped;
            escaped = c == '\\' && !escaped;
            close
        })
        .unwrap();
    let end = start + end;
    assert_ne!(&trace[start..end], "retrack");
    format!("{}retrack{}", &trace[..start], &trace[end..])
}

const REPLAYS: [(&str, &str, &str); 3] = [
    ("detect-replay", FIXTURES, "detect"),
    ("route-replay", FIXTURES, "route"),
    (WITNESS_REPLAY, WITNESS_FIXTURES, "detect"),
];

#[test]
fn each_replay_declares_the_recorded_traces_and_counts_its_own_model_s_steps() {
    let declarations = recorded("declarations");
    let replays = recorded("replays");
    for (name, directory, _) in REPLAYS {
        let replay = case(name);
        let row = replays
            .iter()
            .find(|row| text(get(get(row, "fields"), "name")) == name)
            .unwrap();
        let label = text(get(row, "label"));
        let raw = declarations
            .iter()
            .find(|raw| text(get(raw, "label")) == label)
            .unwrap();
        let declared = DISPATCH.replay_traces(&replay).unwrap().unwrap();
        assert_eq!(
            (declared.directory(), declared.key()),
            (text(get(raw, "directory")), text(get(raw, "key")))
        );
        assert_eq!(declared.directory(), directory);
        let entries = array(get(raw, "declared"));
        assert_eq!(declared.traces().len(), entries.len(), "{name}");
        for (trace, entry) in declared.traces().iter().zip(entries) {
            let [trace_name, model, metadata] = array(entry) else {
                panic!("{entry:?}")
            };
            assert_eq!(
                (trace.name(), trace.model(), trace.metadata()),
                (text(trace_name), text(model), object(metadata)),
                "{name}"
            );
        }
        let steps = DISPATCH.replay_steps(&replay).unwrap().unwrap();
        let steps = Value::Array(steps.into_iter().map(Value::Integer).collect());
        assert_eq!(&steps, get(row, "steps"), "{name}");
    }
}

#[test]
fn the_restart_replay_binds_its_own_directory_and_runs_its_own_test() {
    let replay = case("detect-restart-replay");
    let declared = DISPATCH.replay_traces(&replay).unwrap().unwrap();
    assert_eq!(
        (declared.directory(), declared.key()),
        (
            "crates/kestrike/src/failover/detect_restart_fixtures",
            "cores"
        )
    );
    let traces: Vec<_> = declared
        .traces()
        .iter()
        .map(|trace| (trace.name(), trace.model()))
        .collect();
    assert_eq!(
        traces,
        [
            ("Reattempted", "detect.qnt"),
            ("DeclaredAfterReattempt", "detect.qnt"),
            ("NominateAfterReattempt", "detect.qnt"),
        ]
    );
    let steps = DISPATCH.replay_steps(&replay).unwrap().unwrap();
    assert_eq!(steps, [5u64, 9, 12].map(Integer::from));
    let test = "failover::detect_route_replay_tests::generated_detect_restart_traces_replay";
    assert_eq!(argv(&replay).unwrap(), forms::replay_argv(test));
}

#[test]
fn each_replay_binds_the_committed_traces_and_gives_its_model_whole() {
    let tests = [
        "failover::detect_route_replay_tests::generated_detect_traces_replay",
        "failover::detect_route_replay_tests::generated_route_traces_replay",
        "failover::detect_route_replay_tests::witness::generated_detect_witness_traces_replay",
    ];
    for ((name, _, family), test) in REPLAYS.into_iter().zip(tests) {
        let replay = case(name);
        let model = format!("{family}.qnt");
        let texts = DISPATCH.inputs(&replay, &source()).unwrap();
        let whole = crate::quint_check::sweep_tests::source_text(&source(), &model);
        assert_eq!(
            (texts[0].0.as_str(), texts[0].1.as_str()),
            (model.as_str(), whole.as_str())
        );
        assert_eq!(texts[1].0, "case.qnt");
        assert_eq!(argv(&replay).unwrap(), forms::replay_argv(test));
    }
}

#[test]
fn a_drifted_committed_trace_refuses_the_replay() {
    let edits = ["conflict_ab", "incident", "ExhaustedThenSilent"];
    for ((name, directory, family), edited) in REPLAYS.into_iter().zip(edits) {
        let replay = case(name);
        let declared = DISPATCH.replay_traces(&replay).unwrap().unwrap();
        let top = Scratch::new("detect-route-drift");
        let copy = made_dirs(&top.0, directory);
        let quint = made_dirs(&top.0, "quint");
        let committed = source().join("..").join(directory);
        staged_traces(&committed, &copy, declared.traces().iter().map(Trace::name)).unwrap();
        for trace in declared.traces() {
            if !quint.join(trace.model()).exists() {
                crate::quint_check::sweep_tests::staged(&source(), trace.model(), &quint).unwrap();
            }
        }
        assert!(DISPATCH.inputs(&replay, &quint).is_ok(), "{name}");
        let target = declared.traces().iter().find(|t| t.name() == edited);
        let own = format!("{family}.qnt");
        assert_eq!(
            target.map(|t| t.model() == own),
            Some(name == WITNESS_REPLAY),
            "{name}"
        );
        let path = copy.join(format!("{edited}.itf.json"));
        let staged = copy.join(format!("{edited}.edit"));
        put(
            &staged,
            retracked(&fs::read_to_string(&path).unwrap()).as_bytes(),
        );
        fs::rename(&staged, &path).unwrap();
        assert_eq!(
            DISPATCH.inputs(&replay, &quint).unwrap_err().to_string(),
            format!("{edited}: fixture model, recipe or bounds drifted")
        );
    }
}

#[test]
fn a_replay_named_for_the_detect_witnesses_binds_the_witness_traces_in_every_family() {
    let witness = DISPATCH.replay_traces(&case(WITNESS_REPLAY)).unwrap();
    assert_eq!(
        witness.as_ref().map(Declaration::directory),
        Some(WITNESS_FIXTURES)
    );
    for &(name, family) in DISPATCH.0 {
        let replay = Case::try_from(CaseFields {
            command: Command::Replay,
            ..fields(name, WITNESS_REPLAY.into())
        })
        .unwrap();
        assert_eq!(DISPATCH.replay_traces(&replay).unwrap(), witness, "{name}");
        let steps = DISPATCH.replay_steps(&replay).unwrap().unwrap();
        assert_eq!(steps.is_empty(), name != "detect", "{name}");
        let read = (family.inputs)(&replay, &source());
        assert_eq!(
            read.is_err(),
            name == "join",
            "{name}: the join family alone refuses a case name outside its projections"
        );
        assert_eq!(DISPATCH.inputs(&replay, &source()), read, "{name}");
        let top = Scratch::new("detect-witness-family");
        let quint = made_dirs(&top.0, "quint");
        assert_eq!(
            DISPATCH.inputs(&replay, &quint).unwrap_err().to_string(),
            "detect_witness_fixtures: fixture names differ from the declaration",
            "{name}"
        );
    }
}

thread_local! {
    static READS: Cell<usize> = const { Cell::new(0) };
}

const MADE_MODEL: &[u8] = b"module burst {}\n";
const MADE_ROWS: [(&str, usize); 2] = [("detect", 3), ("owner", 5)];

fn made_declaration(row: &str, steps: usize) -> Result<Declaration, Refusal> {
    let mut metadata = Object::new();
    metadata.insert("steps", Value::Integer(Integer::from(steps)));
    let trace = Trace::new(row, "burst.qnt", metadata)?;
    Declaration::new(format!("made/{row}"), "k", vec![trace])
}

const OWNER: Family = Family {
    constants: &[],
    module: &Module {
        witness_model: None,
        cases: |_| Ok(Vec::new()),
    },
    inputs: |case, _| {
        READS.set(READS.get() + 1);
        Ok(vec![("read".into(), case.fields().name.clone())])
    },
    argv: |_, _, _, _, _| Ok(Vec::new()),
    binds_traces: Traces::Bound(|_| made_declaration("owner", 5)),
};
const WITNESSES: Family = Family {
    binds_traces: Traces::Bound(|_| made_declaration("detect", 3)),
    ..OWNER
};

fn staged(top: &Path, rows: &[(&str, usize)]) -> PathBuf {
    let quint = made_dirs(top, "quint");
    put(&quint.join("burst.qnt"), MADE_MODEL);
    let digest = python::hexdigest(MADE_MODEL);
    let made = made_dirs(top, "made");
    for &(row, steps) in rows {
        let states = vec!["{}"; steps + 1].join(",");
        let trace = format!(
            r##"{{"#meta":{{"k":{{"model_sha256":"{digest}","steps":{steps}}}}},"states":[{states}]}}"##
        );
        let path = made_dirs(&made, row).join(format!("{row}.itf.json"));
        put(&path, trace.as_bytes());
    }
    quint
}

#[test]
fn the_reserved_replay_takes_the_detect_row_s_declaration_and_is_refused_where_that_row_binds_none()
{
    const BOTH: Dispatch = Dispatch(&[("burst", &OWNER), ("detect", &WITNESSES)]);
    const UNBOUND: Family = Family {
        binds_traces: Traces::None,
        ..OWNER
    };
    const PENDING: Family = Family {
        binds_traces: Traces::Pending,
        ..OWNER
    };
    const WITHOUT: [Dispatch; 3] = [
        Dispatch(&[("burst", &OWNER)]),
        Dispatch(&[("burst", &OWNER), ("detect", &UNBOUND)]),
        Dispatch(&[("burst", &OWNER), ("detect", &PENDING)]),
    ];
    let replay = |name: &str| {
        Case::try_from(CaseFields {
            command: Command::Replay,
            ..fields("burst", name.into())
        })
        .unwrap()
    };
    // The reserved name selects the `detect` row's declaration; an ordinary replay keeps its owner's.
    let replays = [replay(WITNESS_REPLAY), replay("burst-replay")];
    for (case, (row, steps)) in replays.iter().zip(MADE_ROWS) {
        let declared = made_declaration(row, steps).unwrap();
        assert_eq!(BOTH.replay_traces(case).unwrap(), Some(declared), "{row}");
        let counted = Some(vec![Integer::from(steps)]);
        assert_eq!(BOTH.replay_steps(case).unwrap(), counted, "{row}");
    }
    for present in MADE_ROWS {
        let top = Scratch::new("detect-witness-owner");
        let quint = staged(&top.0, &[present]);
        for (case, (row, _)) in replays.iter().zip(MADE_ROWS) {
            let name = &case.fields().name;
            let before = READS.get();
            let found = BOTH.inputs(case, &quint);
            if row == present.0 {
                assert_eq!(found.unwrap(), [("read".to_owned(), name.clone())]);
            } else {
                assert_eq!(
                    found.unwrap_err().to_string(),
                    format!("{row}: fixture names differ from the declaration"),
                    "{name}"
                );
            }
            assert_eq!(
                READS.get(),
                before + usize::from(row == present.0),
                "{name}"
            );
        }
    }
    let top = Scratch::new("detect-witness-unbound");
    let quint = staged(&top.0, &MADE_ROWS);
    let [reserved, ordinary] = &replays;
    let refusal = format!("{WITNESS_REPLAY}: the burst replay requires committed traces");
    for (at, table) in WITHOUT.iter().enumerate() {
        let before = READS.get();
        let refused = [
            table.replay_traces(reserved).map(drop),
            table.replay_steps(reserved).map(drop),
            table.inputs(reserved, &quint).map(drop),
        ];
        for found in refused {
            assert_eq!(found.unwrap_err().to_string(), refusal, "table {at}");
        }
        assert_eq!(READS.get(), before, "table {at}");
        assert!(table.inputs(ordinary, &quint).is_ok(), "table {at}");
        assert_eq!(READS.get(), before + 1, "table {at}");
    }
}

#[test]
fn every_case_gives_its_texts_and_argv_on_the_tree() {
    let cases = DISPATCH.cases(&source()).unwrap();
    let mut counts = [0, 0];
    for c in &cases {
        let f = c.fields();
        let Some(at) = ["detect", "route"]
            .iter()
            .position(|&family| family == f.family)
        else {
            continue;
        };
        counts[at] += 1;
        let texts = DISPATCH.inputs(c, &source()).unwrap();
        let model = crate::quint_check::sweep_tests::source_text(&source(), &texts[0].0);
        assert_eq!(texts[0].1 == model, f.mutations.is_empty(), "{}", f.name);
        let bound = f
            .settings
            .entries()
            .first()
            .map_or(BOUND, |(_, v)| v.as_str());
        let head = format!(
            "module coreCase {{\n  import {0}(BOUND = {bound}).* from \"./{0}\"\n",
            f.family
        );
        assert!(texts[1].1.starts_with(&head), "{}", f.name);
        assert_eq!(
            texts[1].1.contains("  action recipe = any {\n"),
            !f.recipe.is_empty()
        );
        let argv = argv(c).unwrap();
        let step = argv
            .iter()
            .position(|a| a == "--step")
            .map(|at| argv[at + 1].to_str().unwrap());
        match f.command {
            Command::Tlc if !f.recipe.is_empty() => assert_eq!(step, Some("recipe")),
            Command::Tlc if f.temporal.is_some() => {
                assert_eq!(step, Some(f.step.as_deref().unwrap_or("fixedStep")));
                assert_eq!(argv[argv.len() - 4], "--temporal");
            }
            Command::Tlc => assert_eq!(step, f.step.as_deref()),
            _ => assert_eq!(step, None),
        }
    }
    assert_eq!(counts, [76, 36]);
}

#[test]
fn the_held_observer_s_witnesses_and_controls_give_their_fields_texts_and_argv() {
    let declared = [
        "beat(1, 1, false)",
        "closeWindow(true, false)",
        "beat(2, 1, false)",
        "closeWindow(true, false)",
        "beat(3, 1, false)",
        "closeWindow(true, false)",
        r#"probe("a")"#,
        r#"probe("b")"#,
    ];
    let silent = [
        "closeWindow(true, false)",
        "closeWindow(true, false)",
        "closeWindow(true, false)",
        r#"probe("a")"#,
        r#"probe("b")"#,
    ];
    let with = |prefix: &[&str], fields: &str| {
        let nominate = format!(r#"nominate("a", {{ ...ready, {fields} }})"#);
        let mut recipe: Vec<String> = prefix.iter().map(|&action| action.to_owned()).collect();
        recipe.push(nominate);
        recipe
    };
    let passed = |case: &Case| {
        let argv = argv(case).unwrap();
        let after = |flag: &str| {
            let at = argv.iter().position(|a| a == flag).unwrap();
            argv[at + 1].to_str().unwrap().to_owned()
        };
        (after("--invariant"), after("--step"))
    };
    let one_class = "held: true, declaredVotes: true, second: false";
    let braked = "declarations: 3, declaredVotes: true, second: false";
    let held_answer: Vec<String> = (silent[..4].iter())
        .chain(&[r#"answered("b", true)"#])
        .map(|&action| action.to_owned())
        .collect();
    let witnesses = [
        ("HeldDeclinesSilent", with(&silent, "held: true")),
        ("HeldDeclinesDeclared", with(&declared, one_class)),
        ("HeldAnswersUnknown", held_answer.clone()),
        ("BrakedDeclaration", with(&declared, braked)),
    ];
    for (witness, recipe) in witnesses {
        let reach = case(&format!("detect-reach-witness{witness}"));
        let f = reach.fields();
        assert_eq!(f.expected, Expected::Violation, "{witness}");
        assert_eq!(
            f.extra,
            format!("  val unreached = not(witness{witness})\n")
        );
        let bound = (recipe.len() + 1).to_string();
        assert_eq!(f.settings.entries(), [("BOUND".into(), bound)]);
        assert!(f.mutations.is_empty(), "{witness}");
        assert_eq!(f.recipe, recipe, "{witness}");
        let texts = DISPATCH.inputs(&reach, &source()).unwrap();
        let last = format!(
            "    all {{ Set({}).contains(turn), {} }},\n",
            recipe.len() - 1,
            recipe[recipe.len() - 1]
        );
        assert!(texts[1].1.contains(&last), "{witness}");
        assert_eq!(passed(&reach), ("unreached".into(), "recipe".into()));
    }

    let brake = "pure def braked(e: Evidence): bool = e.declarations >= 3";
    let hearing = r#"else if (not(e.healthy) or e.held) "ObserverUnhealthy""#;
    let controls = [
        (
            "suspecting-observer-nominates",
            "NominationNeedsHearing",
            with(&silent, "healthy: false"),
            hearing,
            r#"else if (e.held) "ObserverUnhealthy""#,
        ),
        (
            "held-observer-nominates",
            "OwnHealthBarsNominationAndDeadVote",
            with(&silent, "held: true"),
            hearing,
            r#"else if (not(e.healthy)) "ObserverUnhealthy""#,
        ),
        (
            "held-prober-votes-dead",
            "OwnHealthBarsNominationAndDeadVote",
            held_answer,
            r#"pure def answer(held: bool): str = if (held) "Unknown" else "Dead""#,
            r#"pure def answer(held: bool): str = "Dead""#,
        ),
        (
            "untrusted-clock-nominates",
            "NominationNeedsTrustedClock",
            with(&silent, "clock: false"),
            r#"else if (not(e.clock) or e.clockAge > 3 or e.clockAge < 0) "ClockUntrusted""#,
            r#"else if (false) "ClockUntrusted""#,
        ),
        (
            "one-vote-nominates",
            "NominationNeedsQuorum",
            with(&silent[..4], "dead: 1, answers: 1"),
            r#"else if (e.dead < 2 or not(e.distinct)) "Quorum""#,
            r#"else if (e.dead < 1) "Quorum""#,
        ),
        (
            "declarations-brake-nothing",
            "BrakedDeclarationNeedsSecondClass",
            with(&declared, braked),
            brake,
            "pure def braked(e: Evidence): bool = false",
        ),
    ];
    for (name, invariant, recipe, rule, planted) in controls {
        let control = case(&format!("detect-mutant-{name}"));
        let f = control.fields();
        assert_eq!(f.expected, Expected::Violation, "{name}");
        let bound = (recipe.len() + 1).to_string();
        assert_eq!(f.settings.entries(), [("BOUND".into(), bound)]);
        assert_eq!(f.recipe, recipe, "{name}");
        assert_eq!(f.mutations, [(rule.to_owned(), planted.to_owned())]);
        let texts = DISPATCH.inputs(&control, &source()).unwrap();
        let model = crate::quint_check::sweep_tests::source_text(&source(), &texts[0].0);
        assert_eq!(model.matches(rule).count(), 1, "{name}");
        assert_eq!(texts[0].1, model.replacen(rule, planted, 1), "{name}");
        assert_eq!(passed(&control), (invariant.into(), "recipe".into()));
    }
}

#[test]
fn a_source_spelled_with_dot_components_past_the_path_limit_gives_the_same_texts() {
    let mut spelled = source().into_os_string();
    for _ in 0..2100 {
        spelled.push("/.");
    }
    assert!(spelled.len() > 4096);
    let spelled = Path::new(&spelled);
    let witnessed = case(WITNESS_REPLAY);
    let short = DISPATCH.inputs(&witnessed, &source()).unwrap();
    assert_eq!(DISPATCH.inputs(&witnessed, spelled).unwrap(), short);
    for name in [
        "detect-typecheck",
        "route-replay",
        "binder-replay",
        "connect-replay",
        "simulation",
        "join-capture-suffix-safety",
    ] {
        let other = case(name);
        let plain = DISPATCH.inputs(&other, &source()).unwrap();
        assert_eq!(DISPATCH.inputs(&other, spelled).unwrap(), plain, "{name}");
    }
    let loaded = DISPATCH.load_cases(&source()).unwrap();
    let read = DISPATCH.load_cases(spelled).unwrap();
    assert_eq!(read.cases(), loaded.cases());
    for family in ["detect", "route"] {
        assert_eq!(read.model(family), loaded.model(family), "{family}");
    }
    let mut stepped = spelled.as_os_str().to_owned();
    stepped.push("/../quint");
    let stepped = Path::new(&stepped);
    assert_eq!(DISPATCH.inputs(&witnessed, stepped).unwrap(), short);
}

#[test]
fn a_source_behind_a_link_and_a_parent_step_reads_the_model_the_kernel_resolves() {
    let top = Scratch::new("detect-route-linked");
    let lexical = made_dirs(&top.0, "quint");
    let physical = made_dirs(&top.0, "deep/quint");
    DirBuilder::new()
        .mode(0o700)
        .create(top.0.join("deep/inner"))
        .unwrap();
    std::os::unix::fs::symlink(top.0.join("deep/inner"), top.0.join("link")).unwrap();
    put(&lexical.join("detect.qnt"), b"module lexical {}\n");
    put(&physical.join("detect.qnt"), b"module physical {}\n");
    let source = top.0.join("link/../quint");
    let texts = DISPATCH.inputs(&case("detect-typecheck"), &source).unwrap();
    assert_eq!(
        texts[0],
        ("detect.qnt".into(), "module physical {}\n".into())
    );
}

#[test]
fn the_witness_replay_refuses_inputs_where_a_witness_trace_is_missing() {
    let witnessed = case(WITNESS_REPLAY);
    let declared = DISPATCH.replay_traces(&witnessed).unwrap().unwrap();
    let top = Scratch::new("detect-witness-missing");
    let copy = made_dirs(&top.0, declared.directory());
    let quint = made_dirs(&top.0, "quint");
    let committed = source().join("..").join(declared.directory());
    let (kept, dropped) = declared.traces().split_at(declared.traces().len() - 1);
    staged_traces(&committed, &copy, kept.iter().map(Trace::name)).unwrap();
    for trace in declared.traces() {
        if !quint.join(trace.model()).exists() {
            crate::quint_check::sweep_tests::staged(&source(), trace.model(), &quint).unwrap();
        }
    }
    let refusal = DISPATCH.inputs(&witnessed, &quint).unwrap_err().to_string();
    assert_eq!(
        refusal,
        format!(
            "{}: fixture names differ from the declaration",
            crate::paths::name(&copy.to_string_lossy())
        ),
        "{} is missing",
        dropped[0].name()
    );
    staged_traces(&committed, &copy, dropped.iter().map(Trace::name)).unwrap();
    assert!(DISPATCH.inputs(&witnessed, &quint).is_ok());
}

fn staged_traces<'n>(
    committed: &Path,
    copy: &Path,
    names: impl Iterator<Item = &'n str>,
) -> Result<(), String> {
    for name in names {
        let file = format!("{name}.itf.json");
        crate::quint_check::sweep_tests::staged(committed, &file, copy)?;
    }
    Ok(())
}

#[test]
fn a_fifo_at_a_committed_witness_trace_is_refused_before_its_copy() {
    let top = Scratch::new("detect-witness-fifo");
    let committed = made_dirs(&top.0, "committed");
    let copy = made_dirs(&top.0, "copy");
    put(&committed.join("first.itf.json"), b"{}\n");
    let fifo = committed.join("second.itf.json");
    let made = std::process::Command::new("mkfifo").arg(&fifo).status();
    assert!(made.expect("mkfifo starts").success(), "the fifo is made");
    let (from, into) = (committed.clone(), copy.clone());
    let state = "a FIFO at a committed witness trace";
    let refusal = crate::quint_check::sweep_tests::answered_within(&fifo, state, move || {
        staged_traces(&from, &into, ["first", "second"].into_iter())
    });
    assert_eq!(
        refusal,
        Err("second.itf.json: not a regular file".to_owned())
    );
    let copied: Vec<_> = fs::read_dir(&copy)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(copied, ["first.itf.json"]);
}

#[test]
fn prefixed_schedules_each_action_at_its_turns_and_frees_the_step_from_the_prefix_s_end() {
    assert_eq!(
        prefixed(&[], "step").unwrap(),
        "  action prefixed = any {\n    all { turn >= 0, step },\n  }\n"
    );
    assert_eq!(
        prefixed(&["a", "b", "a"], "restartStep").unwrap(),
        "  action prefixed = any {\n    all { Set(0, 2).contains(turn), a },\n    all { Set(1).contains(turn), b },\n    all { turn >= 3, restartStep },\n  }\n"
    );
}

#[test]
fn a_setting_that_names_no_constant_of_either_family_refuses_and_bound_reaches_the_instance() {
    for family in ["detect", "route"] {
        let stray = |setting: Option<&str>| {
            let mut f = CaseFields {
                invariant: Some("safety".into()),
                ..fields(family, "stray".into())
            };
            if let Some(key) = setting {
                f.settings.insert(key.into(), "9".into());
            }
            Case::try_from(f).unwrap()
        };
        assert_eq!(
            DISPATCH
                .inputs(&stray(Some("BOUNDS")), &source())
                .unwrap_err()
                .to_string(),
            format!("stray: settings ['BOUNDS'] name no {family} constant")
        );
        for (setting, bound) in [(Some("BOUND"), "9"), (None, "7")] {
            let texts = DISPATCH.inputs(&stray(setting), &source()).unwrap();
            let import = format!("  import {family}(BOUND = {bound}).* from");
            assert!(texts[1].1.contains(&import), "{family} {setting:?}");
        }
    }
}

#[test]
fn a_case_with_no_property_a_repeated_target_or_an_unreadable_model_is_refused() {
    let made = |command, invariant: Option<&str>, mutations: &[(&str, &str)]| {
        Case::try_from(CaseFields {
            command,
            invariant: invariant.map(Into::into),
            mutations: pairs(mutations),
            ..fields("detect", "detect-stray".into())
        })
        .unwrap()
    };
    assert_eq!(
        argv(&made(Command::Simulate, None, &[]))
            .unwrap_err()
            .to_string(),
        "detect-stray: the detect command checks an invariant or a temporal property, and the case names neither"
    );
    let with = argv(&made(Command::Simulate, Some("safety"), &[])).unwrap();
    assert_eq!(with[with.len() - 2..], ["--invariant", "safety"]);
    let model = crate::quint_check::sweep_tests::source_text(&source(), "detect.qnt");
    for (old, count) in [
        ("val safety =", 1),
        ("turn", 2),
        ("absent from the model", 0),
    ] {
        assert_eq!(model.matches(old).count().min(2), count, "{old}");
        let got = DISPATCH.inputs(
            &made(Command::Tlc, Some("safety"), &[(old, "x")]),
            &source(),
        );
        match count {
            1 => assert_eq!(got.unwrap()[0].1, model.replacen(old, "x", 1)),
            _ => assert_eq!(
                got.unwrap_err().to_string(),
                "detect-stray: mutation target is not unique"
            ),
        }
    }
    let dir = Scratch::new("detect-route-model");
    let path = dir.0.join("detect.qnt");
    let safety = made(Command::Tlc, Some("safety"), &[]);
    let missing = DISPATCH.inputs(&safety, &dir.0).unwrap_err().to_string();
    assert!(
        missing.starts_with(&format!("{}: ", path.display())),
        "{missing}"
    );
    put(&path, &[b'a', 0xff]);
    let invalid = DISPATCH.inputs(&safety, &dir.0).unwrap_err().to_string();
    assert_eq!(
        invalid,
        format!("{}: stream did not contain valid UTF-8", path.display())
    );
    let crlf = Scratch::new("detect-route-newlines");
    put(
        &crlf.0.join("detect.qnt"),
        b"module detect {\r\n  val a = 1\r\n  val b = 2\r  val c = 3\n}\n",
    );
    let joined = made(
        Command::Tlc,
        Some("safety"),
        &[("1\n  val b", "4\n  val b")],
    );
    assert_eq!(
        DISPATCH.inputs(&joined, &crlf.0).unwrap()[0].1,
        "module detect {\n  val a = 4\n  val b = 2\n  val c = 3\n}\n"
    );
}

#[test]
fn the_cases_texts_and_argv_of_both_families_are_the_rows_recorded_from_the_script_and_a_changed_row_fails()
 {
    let differ = recorded_tests::DIFFERS;
    let argv = ": the argv differs from the recorded row";
    let detect = [
        [
            r#""temporal": "declaredProgress""#,
            r#""temporal": "progress""#,
            differ,
        ],
        [r#""BOUND": "100""#, r#""BOUND": "10""#, differ],
        [
            r#""--temporal", "declaredProgress""#,
            r#""--temporal", "progress""#,
            argv,
        ],
    ];
    recorded_tests::held(include_str!("detect_recorded.json"), "detect", 56, &detect);
    let route = [
        [r#""BOUND": "2""#, r#""BOUND": "3""#, differ],
        [r#""--step", "recipe""#, r#""--step", "step""#, argv],
    ];
    recorded_tests::held(include_str!("route_recorded.json"), "route", 36, &route);
}
