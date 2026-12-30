use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use regex::Regex;

use super::super::DISPATCH;
use super::super::case_tests::{array, object, text};
use super::super::recorded_tests;
use super::*;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::text::newlines;
use crate::{classes, python};

const RECORDING: &str = include_str!("loss_recorded.json");

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

fn cases() -> Vec<Case> {
    generate(&roots(), &checkpoints()).unwrap()
}

fn named() -> BTreeMap<String, Case> {
    cases()
        .into_iter()
        .map(|case| (case.fields().name.clone(), case))
        .collect()
}

fn command(case: &Case) -> Vec<OsString> {
    DISPATCH
        .command(
            case,
            OsStr::new("quint"),
            Path::new("/evidence"),
            Some(1),
            None,
        )
        .unwrap()
}

fn rendered(case: &Case) -> BTreeMap<String, String> {
    DISPATCH
        .inputs(case, &source())
        .unwrap()
        .into_iter()
        .collect()
}

static REFUSALS: LazyLock<Vec<Value>> =
    LazyLock::new(|| recorded_tests::rows(RECORDING, "refusals").unwrap());

#[test]
fn the_recording_holds_each_case_s_fields_argv_and_input_texts_and_each_control_fails() {
    let generated = cases();
    assert_eq!(generated.len(), 170);
    recorded_tests::control(RECORDING, "loss", 159);
    let typecheck = forms::typecheck("loss").unwrap();
    let family = [
        generated,
        unfenced::cases().unwrap(),
        succession::cases().unwrap(),
        overtaken::cases().unwrap(),
    ]
    .concat();
    assert_eq!(DISPATCH.family_cases(&typecheck, None).unwrap(), family);
    assert_eq!(
        (LOSS.module.cases)(Some("any witness text")).unwrap(),
        family
    );
}

#[test]
fn a_changed_text_list_a_dropped_row_or_the_bound_replay_without_its_traces_fails_the_family() {
    let row = RECORDING
        .lines()
        .find(|line| line.starts_with(r#"{"name": "loss-safety-issued", "argv""#))
        .unwrap();
    let parsed = json::parse_unique(row.trim_end_matches(',')).unwrap();
    let pair = |at: usize| {
        let [file, digest] = array(&array(object(&parsed).get("texts").unwrap())[at]) else {
            panic!("a text row is a name and a digest")
        };
        format!(r#"["{}", "{}"]"#, text(file), text(digest))
    };
    let (model, instance) = (pair(0), pair(1));
    let listed = |list: &[&str]| format!(r#""texts": [{}]"#, list.join(", "));
    let whole = listed(&[&model, &instance]);
    assert!(row.contains(&whole), "{row}");
    let (alone, swapped) = (listed(&[&instance]), listed(&[&instance, &model]));
    let doubled = listed(&[&model, &instance, &model]);
    let names = ": the input texts differ in name";
    let differ = "the cases differ from the recorded rows";
    let first = |prefix: &str| {
        let line = RECORDING.lines().find(|line| line.starts_with(prefix));
        format!("{}\n", line.unwrap())
    };
    let case_row = first(r#"{"name": "loss-typecheck", "command""#);
    let input_row = first(r#"{"name": "loss-typecheck", "argv""#);
    let lose = r#"all { turn == 0, lose(1) }"#;
    let planted = [
        [whole.as_str(), &alone, names],
        [&whole, &swapped, names],
        [&whole, &doubled, names],
        [
            lose,
            r#"all { turn == 0, lose(2) }"#,
            recorded_tests::DIFFERS,
        ],
        [&case_row, "", differ],
        [&input_row, "", "the recording holds one input row a case"],
    ];
    recorded_tests::held(RECORDING, "loss", 159, &planted);
    let bare = Scratch::new("loss-bare-top");
    recorded_tests::modelled(&bare.0, &["loss.qnt".to_owned()]);
    let error = recorded_tests::compare(RECORDING, "loss", &bare.0).unwrap_err();
    assert!(
        error.starts_with("loss-replay: the dispatch refuses the bound replay: ")
            && error.ends_with(": fixture names differ from the declaration"),
        "{error}"
    );
}

#[test]
fn a_model_text_other_than_the_bound_traces_record_fails_the_family_at_its_first_trace() {
    let stale = Scratch::new("loss-stale-top");
    let quint = recorded_tests::modelled(&stale.0, &["loss.qnt".to_owned()]);
    recorded_tests::traced("loss", &stale.0);
    let compared = recorded_tests::compare(RECORDING, "loss", &stale.0);
    assert!(compared.is_ok(), "{compared:?}");
    let pairs = recorded_tests::blobs(RECORDING).unwrap();
    let (_, recorded) = pairs
        .iter()
        .find(|(path, _)| path == "quint/loss.qnt")
        .unwrap();
    let tree = crate::quint_check::sweep_tests::source_text(&stale.0, "quint/loss.qnt");
    let changed = recorded_tests::changed_copy(&tree, recorded);
    std::fs::write(quint.join("loss.qnt"), changed).unwrap();
    let case = named().remove("loss-replay").unwrap();
    let declaration = DISPATCH.replay_traces(&case).unwrap().unwrap();
    assert_eq!(
        recorded_tests::compare(RECORDING, "loss", &stale.0).unwrap_err(),
        format!(
            "loss-replay: the dispatch refuses the bound replay: {}: fixture model, recipe or \
             bounds drifted",
            declaration.traces()[0].name()
        )
    );
}

fn count(v: &Value) -> i64 {
    let Value::Integer(n) = v else {
        panic!("expected an integer: {v:?}")
    };
    n.to_string().parse().unwrap()
}

#[test]
fn a_free_count_below_one_and_a_checkpoint_outside_its_run_or_recipe_refuse_with_the_recorded_sentence()
 {
    assert_eq!(REFUSALS.len(), 8);
    for row in REFUSALS.iter() {
        let r = object(row);
        let change = object(r.get("change").unwrap());
        let result = match text(r.get("label").unwrap()) {
            "free" => {
                let mut made = roots();
                let root = text(change.get("root").unwrap());
                let free = count(change.get("free").unwrap());
                let changed = made.iter_mut().find(|r| r.name == root).unwrap();
                changed.free = free;
                let bound = i64::try_from(changed.prefix.len()).unwrap() + free;
                let result = generate(&made, &checkpoints());
                if let Ok(cases) = &result {
                    let safety = cases
                        .iter()
                        .find(|c| c.fields().name == format!("loss-safety-{root}"))
                        .unwrap();
                    assert_eq!(
                        safety.fields().settings.entries(),
                        [("BOUND".to_owned(), bound.to_string())]
                    );
                    assert_eq!(depth(safety), Some((bound + 1).to_string().as_str()));
                }
                result
            }
            "checkpoints" => {
                let points: Vec<(&str, Vec<(i64, &str)>)> = change
                    .iter()
                    .map(|(name, points)| {
                        let points = array(points)
                            .iter()
                            .map(|point| {
                                let [at, state] = array(point) else {
                                    panic!("{point:?}")
                                };
                                (count(at), text(state))
                            })
                            .collect();
                        (name.to_str().unwrap(), points)
                    })
                    .collect();
                generate(&roots(), &points)
            }
            label => panic!("unknown label {label}"),
        };
        let recorded = |cases: Vec<Case>| {
            let kept = |case: &&Case| !super::super::names_tests::added(&case.fields().name);
            format!("ok {}", cases.iter().filter(kept).count())
        };
        let found = result.map_or_else(|e| e.to_string(), recorded);
        assert_eq!(found, text(r.get("result").unwrap()), "{row:?}");
    }
}

#[test]
fn a_table_row_that_names_an_absent_root_or_stand_refuses_the_family() {
    let without: Vec<Root> = roots().into_iter().filter(|r| r.name != "opened").collect();
    assert_eq!(
        generate(&without, &checkpoints()).unwrap_err().to_string(),
        "loss: no root is named opened"
    );
    let mut extra = roots();
    extra.push(Root {
        name: "nowhere",
        prefix: acts(&["lose(1)"]),
        free: 1,
        moves: FREE,
    });
    assert_eq!(
        generate(&extra, &checkpoints()).unwrap_err().to_string(),
        "loss: root nowhere has no stand"
    );
    extra.last_mut().unwrap().prefix.clear();
    let cases = generate(&extra, &checkpoints()).unwrap();
    assert_eq!(cases.len(), 171);
    let safety = cases
        .iter()
        .find(|c| c.fields().name == "loss-safety-nowhere")
        .unwrap();
    assert_eq!(
        safety.fields().extra,
        "  action rooted = any {\n    all { turn >= 0, step },\n  }\n  val rootSafety = safety\n"
    );
    assert_eq!(safety.fields().depth.as_ref().map(Depth::as_str), Some("2"));
}

#[test]
fn a_rooted_action_pins_each_prefix_action_and_gates_its_first_free_step_on_a_stand() {
    let prefix = acts(&["a(1)", "b"]);
    assert_eq!(
        rooted(&prefix, None),
        "  action rooted = any {\n    all { turn == 0, a(1) },\n    all { turn == 1, b },\n    all { turn >= 2, step },\n  }\n"
    );
    assert_eq!(rooted(&prefix, Some("")), rooted(&prefix, None));
    assert_eq!(
        rooted(&prefix, Some("x == 1")),
        "  action rooted = any {\n    all { turn == 0, a(1) },\n    all { turn == 1, b },\n    all { turn == 2, x == 1, step },\n    all { turn > 2, step },\n  }\n"
    );
    assert_eq!(
        rooted(&[], Some("x")),
        "  action rooted = any {\n    all { turn == 0, x, step },\n    all { turn > 0, step },\n  }\n"
    );
}

fn made(f: CaseFields) -> Case {
    Case::try_from(CaseFields {
        family: "loss".into(),
        ..f
    })
    .unwrap()
}

#[test]
fn a_verify_argv_needs_an_invariant_and_steps_under_the_recipe_or_the_cases_step() {
    let quint = OsStr::new("q");
    let call = |case: &Case| DISPATCH.command(case, quint, Path::new("/e"), None, None);
    for f in [
        CaseFields {
            command: Command::Simulate,
            ..CaseFields::new("bare")
        },
        CaseFields {
            temporal: Some("live".into()),
            ..CaseFields::new("bare")
        },
        CaseFields {
            command: Command::Simulate,
            invariant: Some(String::new()),
            ..CaseFields::new("bare")
        },
        CaseFields {
            invariant: Some(String::new()),
            temporal: Some("live".into()),
            ..CaseFields::new("bare")
        },
    ] {
        assert_eq!(
            call(&made(f)).unwrap_err().to_string(),
            "bare: the loss command names no invariant"
        );
    }
    let verify = |invariant: &str, step: &[&str]| {
        let mut argv: Vec<OsString> = [
            "q",
            "verify",
            "case.qnt",
            "--main",
            "lossCase",
            "--server-endpoint",
            "127.0.0.1:None",
            "--backend",
            "tlc",
            "--tlc-config",
            "/e/tlc.json",
            "--invariant",
        ]
        .map(OsString::from)
        .into();
        argv.push(invariant.into());
        argv.extend(step.iter().map(OsString::from));
        argv
    };
    let simulate = made(CaseFields {
        command: Command::Simulate,
        invariant: Some("safety".into()),
        ..CaseFields::new("s")
    });
    assert_eq!(call(&simulate).unwrap(), verify("safety", &[]));
    let stepped = made(CaseFields {
        invariant: Some("safety".into()),
        step: Some("next".into()),
        ..CaseFields::new("s")
    });
    assert_eq!(
        call(&stepped).unwrap(),
        verify("safety", &["--step", "next"])
    );
    let unstepped = made(CaseFields {
        invariant: Some("safety".into()),
        step: Some(String::new()),
        ..CaseFields::new("s")
    });
    assert_eq!(call(&unstepped).unwrap(), verify("safety", &[]));
    let named = named();
    assert_eq!(
        call(&named["loss-typecheck"]).unwrap(),
        ["q", "typecheck", "loss.qnt"].map(OsString::from)
    );
    assert_eq!(
        call(&named["loss-replay"]).unwrap(),
        forms::replay_argv(REPLAY_TEST)
    );
}

#[test]
fn the_dispatch_refuses_a_setting_that_names_no_constant_and_any_setting_on_a_typecheck_or_replay()
{
    let named = named();
    let with = |name: &str, key: &str| {
        let mut f = named[name].fields().clone();
        f.settings.insert(key.into(), "1".into());
        DISPATCH
            .inputs(&Case::try_from(f).unwrap(), &source())
            .unwrap_err()
            .to_string()
    };
    assert_eq!(
        with("loss-safety-init", "X"),
        "loss-safety-init: settings ['X'] name no loss constant"
    );
    assert_eq!(
        with("loss-typecheck", "BOUND"),
        "loss-typecheck: a typecheck applies no settings"
    );
    assert_eq!(
        with("loss-replay", "BOUND"),
        "loss-replay: a replay applies no settings"
    );
    assert_eq!(
        DISPATCH
            .constants(&named["loss-safety-init"])
            .unwrap()
            .entries(),
        [("BOUND".to_owned(), "13".to_owned())]
    );
}

#[test]
fn a_loss_source_behind_a_link_and_a_parent_step_reads_the_model_the_kernel_resolves() {
    let top = Scratch::new("loss-linked");
    for directory in ["quint", "deep", "deep/quint", "deep/inner"] {
        std::fs::create_dir(top.0.join(directory)).unwrap();
    }
    std::os::unix::fs::symlink(top.0.join("deep/inner"), top.0.join("link")).unwrap();
    std::fs::write(top.0.join("quint/loss.qnt"), "module lexical {}\n").unwrap();
    std::fs::write(top.0.join("deep/quint/loss.qnt"), "module physical {}\n").unwrap();
    let case = forms::typecheck("loss").unwrap();
    let texts = inputs(&case, &top.0.join("link/../quint")).unwrap();
    assert_eq!(texts[0], ("loss.qnt".into(), "module physical {}\n".into()));
}

#[test]
fn the_loss_model_read_requires_a_bounded_regular_file() {
    let scratch = Scratch::new("loss-model-file");
    let model = scratch.0.join("loss.qnt");
    let target = scratch.0.join("target");
    let case = forms::typecheck("loss").unwrap();
    std::fs::write(&target, "module loss {}\n").unwrap();
    std::os::unix::fs::symlink(&target, &model).unwrap();
    let refusal = inputs(&case, &scratch.0).unwrap_err();
    assert!(
        refusal
            .to_string()
            .starts_with(&format!("{}: ", model.display()))
    );
    std::fs::remove_file(&model).unwrap();
    std::fs::create_dir(&model).unwrap();
    let refusal = inputs(&case, &scratch.0).unwrap_err();
    assert_eq!(
        refusal.to_string(),
        format!("{} is no regular file", model.display())
    );
    std::fs::remove_dir(&model).unwrap();
    std::fs::File::create_new(&model)
        .unwrap()
        .set_len((64 << 20) + 1)
        .unwrap();
    let refusal = inputs(&case, &scratch.0).unwrap_err();
    assert_eq!(
        refusal.to_string(),
        format!("{} holds more than 67108864 bytes", model.display())
    );
    std::fs::write(&model, "module loss {}\r\n").unwrap();
    assert_eq!(inputs(&case, &scratch.0).unwrap()[0].1, "module loss {}\n");
}

/// The size is read from the opened file and the read takes exactly that many bytes, so a model
/// that another writer shortens or lengthens between the two is refused by its path.
#[test]
fn a_loss_model_resized_behind_the_read_of_its_size_is_refused() {
    let scratch = Scratch::new("loss-model-resized");
    let model = scratch.0.join("loss.qnt");
    let text = "module loss {}\r\n";
    let resized = |to: fn(u64) -> u64| {
        std::fs::write(&model, text).unwrap();
        model_text(&model, |file, path| {
            let size = super::super::traces::bounded(file, path)?;
            let writer = std::fs::OpenOptions::new().write(true).open(path).unwrap();
            writer.set_len(to(size)).unwrap();
            Ok(size)
        })
    };
    assert_eq!(resized(|size| size).unwrap(), "module loss {}\n");
    for to in [|size| size - 1, |_| 0] {
        assert_eq!(
            resized(to).unwrap_err().to_string(),
            format!("{}: the file ended short of its size", model.display())
        );
    }
    assert_eq!(
        resized(|size| size + 1).unwrap_err().to_string(),
        format!(
            "{}: the file holds more bytes than its bound",
            model.display()
        )
    );
    std::fs::write(&model, text).unwrap();
    let case = forms::typecheck("loss").unwrap();
    assert_eq!(inputs(&case, &scratch.0).unwrap()[0].1, "module loss {}\n");
}

#[test]
fn the_instance_imports_the_cases_bound_or_nine_and_each_mutation_needs_one_target() {
    let root = Scratch::new("loss-inputs");
    let missing = made(CaseFields {
        invariant: Some("safety".into()),
        ..CaseFields::new("s")
    });
    let path = root.0.join("loss.qnt");
    assert!(
        inputs(&missing, &root.0)
            .unwrap_err()
            .to_string()
            .starts_with(&format!("{}: ", path.display()))
    );
    std::fs::write(&path, [0xff]).unwrap();
    assert!(inputs(&missing, &root.0).is_err());
    std::fs::write(&path, "module loss {\r\n  val x = 1\r}\n").unwrap();
    let texts = inputs(&missing, &root.0).unwrap();
    assert_eq!(
        texts,
        [
            ("loss.qnt".into(), "module loss {\n  val x = 1\n}\n".into()),
            (
                "case.qnt".into(),
                "module lossCase {\n  import loss(BOUND = 9).* from \"./loss\"\n}\n".into()
            ),
        ]
    );
    let named = named();
    let two = &named["loss-mutant-isolated-observation-clears-hold"];
    for model in [String::new(), format!("{LATCH}{LATCH_WRITE}{LATCH}")] {
        std::fs::write(&path, model).unwrap();
        assert_eq!(
            inputs(two, &root.0).unwrap_err().to_string(),
            "loss-mutant-isolated-observation-clears-hold: mutation target is not unique"
        );
    }
    std::fs::write(&path, format!("{LATCH}\n{LATCH_WRITE}")).unwrap();
    let texts = inputs(two, &root.0).unwrap();
    let [(_, new_latch), (_, new_write)] = &two.fields().mutations[..] else {
        panic!("two mutations")
    };
    assert_eq!(texts[0].1, format!("{new_latch}\n{new_write}"));
    let typecheck = &named["loss-typecheck"];
    let short = DISPATCH.inputs(typecheck, &source()).unwrap();
    let mut spelled = source().into_os_string();
    for _ in 0..2100 {
        spelled.push("/.");
    }
    assert!(spelled.len() > 4096);
    assert_eq!(
        DISPATCH.inputs(typecheck, Path::new(&spelled)).unwrap(),
        short
    );
    let run = &named["loss-run-host-loss"];
    let instance = &inputs(run, &root.0).unwrap()[1].1;
    assert!(
        instance.starts_with("module lossCase {\n  import loss(BOUND = 7).* from \"./loss\"\n")
    );
    assert!(instance.ends_with("    all { turn == 6, request(1) },\n  }\n}\n"));
}

fn model() -> String {
    newlines(crate::quint_check::sweep_tests::source_text(
        &source(),
        "loss.qnt",
    ))
}

static PINNED: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(&format!(
        r"all \{{ turn == ({}+), (.*?) \}},",
        *python::DIGIT
    ))
});

fn pinned(instance: &str) -> Vec<(String, String)> {
    PINNED
        .captures_iter(instance)
        .map(|c| (c[1].to_owned(), c[2].to_owned()))
        .collect()
}

fn enumerated(actions: &[String]) -> Vec<(String, String)> {
    actions
        .iter()
        .enumerate()
        .map(|(at, action)| (at.to_string(), action.clone()))
        .collect()
}

fn value<'a>(argv: &'a [OsString], flag: &str) -> &'a OsStr {
    let at = argv.iter().position(|a| a == flag).unwrap();
    &argv[at + 1]
}

fn replaced(model: &str, mutations: &[(String, String)]) -> String {
    mutations
        .iter()
        .fold(model.to_owned(), |text, (old, new)| text.replace(old, new))
}

fn free_bound(root: &Root) -> (usize, i64) {
    let len = root.prefix.len();
    (len, i64::try_from(len).unwrap() + root.free)
}

fn depth(case: &Case) -> Option<&str> {
    case.fields().depth.as_ref().map(Depth::as_str)
}

#[test]
fn safety_conjoins_the_invariants_and_each_invariant_its_statements() {
    let model = model();
    let found = classes::compiled(r"(?ms)^  val safety = (.*?)\n\n")
        .captures(&model)
        .expect("the model defines safety");
    let words: Vec<&str> = classes::compiled(classes::SPACE)
        .split(&found[1])
        .filter(|word| !word.is_empty())
        .collect();
    assert_eq!(
        words.join(" "),
        invariants().collect::<Vec<_>>().join(" and ")
    );
    for &(invariant, clauses) in CLAUSES {
        if !clauses.is_empty() {
            let definition = format!("\n  val {invariant} = {}\n", clauses.join(" and "));
            assert!(model.contains(&definition), "{invariant}");
        }
        for clause in clauses {
            let defined = classes::compiled(&format!("(?m)^  val {} =", regex::escape(clause)));
            assert_eq!(defined.find_iter(&model).count(), 1, "{clause}");
        }
    }
    let statements = statements();
    let distinct: std::collections::BTreeSet<_> = statements.iter().collect();
    assert_eq!(distinct.len(), statements.len());
}

#[test]
fn every_statement_has_a_mutant_that_must_violate_it_and_a_witness_the_runner_reaches() {
    let statements = statements();
    let mut named_statements: Vec<&str> = mutants().iter().map(|m| m.1).collect();
    named_statements.extend(run_mutants().iter().map(|m| m.1));
    let set = |items: &[&'static str]| {
        items
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(set(&named_statements), set(&statements));
    let rooted_names: Vec<_> = mutants().iter().map(|m| m.0).collect();
    assert!(run_mutants().iter().all(|m| !rooted_names.contains(&m.0)));
    assert_eq!(
        REACHED_BY.iter().map(|r| r.0).collect::<Vec<_>>(),
        statements
    );
    let cases = named();
    for statement in &statements {
        assert!(
            cases.values().any(|c| {
                let f = c.fields();
                f.family == "loss"
                    && f.expected == Expected::Violation
                    && !f.mutations.is_empty()
                    && f.invariant.as_deref() == Some(statement)
            }),
            "{statement}"
        );
        let (_, witnesses) = REACHED_BY.iter().find(|r| r.0 == *statement).unwrap();
        assert!(!witnesses.is_empty(), "{statement}");
        for witness in *witnesses {
            assert!(
                cases.contains_key(&format!("loss-reach-{witness}")),
                "{witness}"
            );
        }
    }
}

#[test]
fn the_model_defines_exactly_the_declared_witnesses() {
    let pattern = classes::compiled(&format!(r"(?m)^  val (witness{}+) =", *python::WORD));
    let model = model();
    let mut defined: Vec<&str> = pattern
        .captures_iter(&model)
        .map(|c| c.get(1).unwrap().as_str())
        .collect();
    defined.sort_unstable();
    let mut declared: Vec<&str> = WITNESSES.iter().map(|w| w.0).collect();
    declared.sort_unstable();
    assert_eq!(defined, declared);
}

#[test]
fn every_mutation_target_occurs_once_in_the_model() {
    let mut declared: BTreeMap<String, Mutations> = BTreeMap::new();
    for (name, _, _, mutations) in mutants() {
        declared.insert(name.into(), mutations);
    }
    for (name, _, _, mutations) in run_mutants() {
        declared.insert(name.into(), mutations);
    }
    for &(name, _, _, mutations, _) in GUARDS {
        declared.insert(format!("guard {name}"), pairs(mutations));
    }
    for (name, _, _, mutations, _) in guard_runs() {
        declared.insert(format!("guard {name}"), mutations);
    }
    for &(name, _, _, mutations) in BLOCKS {
        declared.insert(format!("block {name}"), pairs(mutations));
    }
    assert_eq!(
        declared.len(),
        mutants().len() + run_mutants().len() + GUARDS.len() + guard_runs().len() + BLOCKS.len()
    );
    let model = model();
    for (name, mutations) in &declared {
        assert!(!mutations.is_empty(), "{name}");
        for (old, _) in mutations {
            assert_eq!(model.matches(old.as_str()).count(), 1, "{name}: {old}");
        }
    }
}

fn proper_subset(small: &[(String, String)], large: &[(String, String)]) -> bool {
    let small: std::collections::BTreeSet<_> = small.iter().collect();
    let large: std::collections::BTreeSet<_> = large.iter().collect();
    small.len() < large.len() && small.is_subset(&large)
}

#[test]
fn each_guarded_case_keeps_its_statement_under_mutations_a_violating_mutant_extends() {
    let cases = named();
    let model = model();
    let roots = roots();
    let statements = statements();
    let guards: Vec<_> = GUARDS.iter().map(|g| g.0).collect();
    assert!(guard_runs().iter().all(|g| !guards.contains(&g.0)));
    for &(name, statement, root, mutations, refusals) in GUARDS {
        let mutations = pairs(mutations);
        let (len, bound) = free_bound(find(&roots, root).unwrap());
        let kept = &cases[&format!("loss-guard-{name}")];
        assert!(statements.contains(&statement));
        let k = kept.fields();
        assert_eq!(
            (
                k.expected,
                depth(kept),
                &k.mutations,
                k.invariant.as_deref()
            ),
            (
                Expected::Ok,
                Some((bound + 1).to_string().as_str()),
                &mutations,
                Some("guarded")
            )
        );
        let texts = rendered(kept);
        let stand = stand(root).unwrap();
        assert!(texts["case.qnt"].contains(&format!(
            "\n  val guarded = {statement} and (turn == {len} implies ({stand}))\n"
        )));
        assert!(texts["case.qnt"].contains(&format!("all {{ turn >= {len}, step }}")));
        assert_ne!(texts["loss.qnt"], model);
        assert!(refusals.iter().any(|r| r.0 == format!("{name}-reached")));
        let distinct: std::collections::BTreeSet<_> = refusals.iter().map(|r| r.1).collect();
        assert_eq!(
            distinct.len(),
            refusals.len(),
            "{name}: two cases reach one refusal"
        );
        for &(reached, refusal) in refusals {
            let reached = &cases[&format!("loss-guard-{reached}")];
            let r = reached.fields();
            assert_eq!(
                (r.expected, r.after.clone(), &r.mutations),
                (Expected::Violation, Some((len + 1).into()), &mutations)
            );
            let texts = rendered(reached);
            assert!(texts["case.qnt"].contains(&format!("\n  val unreached = not({refusal})\n")));
            assert!(texts["case.qnt"].contains(&format!("all {{ turn == {len}, {stand}, step }}")));
            assert_eq!(texts["loss.qnt"], rendered(kept)["loss.qnt"]);
        }
        assert!(mutants().iter().any(|(_, kind, at, more)| {
            *kind == statement && *at == root && proper_subset(&mutations, more)
        }));
    }
    for (name, statement, recipe, mutations, outcome) in guard_runs() {
        let kept = &cases[&format!("loss-guard-{name}")];
        let reached = &cases[&format!("loss-guard-{name}-reached")];
        assert!(statements.contains(&statement));
        let (k, r) = (kept.fields(), reached.fields());
        assert_eq!(
            (k.expected, &k.recipe, &k.mutations),
            (Expected::Ok, &recipe, &mutations)
        );
        assert_eq!(
            (r.expected, &r.recipe, &r.mutations),
            (Expected::Violation, &recipe, &mutations)
        );
        let len = recipe.len();
        let texts = rendered(kept);
        assert!(texts["case.qnt"].contains(&format!(
            "\n  val guarded = {statement} and (turn == {len} implies ({outcome}))\n"
        )));
        assert_ne!(texts["loss.qnt"], model);
        assert!(rendered(reached)["case.qnt"].contains(&format!(
            "\n  val unreached = not(turn == {len} and ({outcome}))\n"
        )));
        assert!(run_mutants().iter().any(|(_, kind, steps, more)| {
            *kind == statement && *steps == recipe && proper_subset(&mutations, more)
        }));
    }
}

#[test]
fn each_blocked_case_leaves_unreached_a_witness_the_unchanged_model_reaches_from_the_same_root() {
    let cases = named();
    let model = model();
    let roots = roots();
    for &(name, witness, root, mutations) in BLOCKS {
        let (len, bound) = free_bound(find(&roots, root).unwrap());
        let case = &cases[&format!("loss-block-{name}")];
        assert_eq!(
            WITNESSES.iter().find(|w| w.0 == witness).map(|w| w.1),
            Some(root)
        );
        let f = case.fields();
        assert_eq!(
            (
                f.expected,
                depth(case),
                &f.mutations,
                f.invariant.as_deref()
            ),
            (
                Expected::Ok,
                Some((bound + 1).to_string().as_str()),
                &pairs(mutations),
                Some("blocked")
            )
        );
        let texts = rendered(case);
        let stand = stand(root).unwrap();
        assert!(texts["case.qnt"].contains(&format!(
            "\n  val blocked = not({witness}) and (turn == {len} implies ({stand}))\n"
        )));
        assert!(texts["case.qnt"].contains(&format!("all {{ turn >= {len}, step }}")));
        assert_ne!(texts["loss.qnt"], model);
    }
}

#[test]
fn every_rooted_case_pins_its_root_prefix_and_steps_under_the_rooted_scheduler() {
    let cases = named();
    let model = model();
    let roots = roots();
    let mut expected: Vec<(String, &str, &str, &str)> = Vec::new();
    for root in &roots {
        expected.push((
            format!("loss-safety-{}", root.name),
            root.name,
            "safety",
            "rootSafety",
        ));
    }
    for &(witness, root) in WITNESSES {
        expected.push((format!("loss-reach-{witness}"), root, "reach", "unreached"));
    }
    let rooted_mutants = mutants();
    for (name, statement, root, _) in &rooted_mutants {
        expected.push((format!("loss-mutant-{name}"), root, "mutant", statement));
    }
    for (name, root, kind, invariant) in expected {
        let case = &cases[&name];
        let root = find(&roots, root).unwrap();
        let (len, bound) = free_bound(root);
        let texts = rendered(case);
        let instance = &texts["case.qnt"];
        assert!(
            instance.contains(&format!("import loss(BOUND = {bound}).*")),
            "{name}"
        );
        let pins = pinned(instance);
        let stand = stand_of(root.name);
        let gated = kind == "mutant" && stand.is_some();
        let fixed = if gated {
            &pins[..pins.len() - 1]
        } else {
            &pins[..]
        };
        assert_eq!(fixed, enumerated(&root.prefix), "{name}");
        let moves = root.moves;
        if let Some(stand) = stand.filter(|_| gated) {
            assert_eq!(
                pins.last().unwrap(),
                &(len.to_string(), format!("{stand}, {moves}"))
            );
            assert!(instance.contains(&format!("all {{ turn > {len}, {moves} }}")));
        } else {
            assert!(
                instance.contains(&format!("all {{ turn >= {len}, {moves} }}")),
                "{name}"
            );
        }
        let argv = command(case);
        assert_eq!(value(&argv, "--step"), "rooted");
        assert_eq!(value(&argv, "--invariant"), invariant);
        let f = case.fields();
        if kind == "safety" {
            let pass = (Some((bound + 1).to_string()), None, Expected::Ok);
            assert_eq!(
                (depth(case).map(str::to_owned), f.after.clone(), f.expected),
                pass
            );
            let conjunct = stand
                .filter(|_| len > 0)
                .map(|stand| format!(" and (turn == {len} implies ({stand}))"))
                .unwrap_or_default();
            let holds = root.holds();
            assert!(instance.contains(&format!("\n  val rootSafety = {holds}{conjunct}\n")));
        } else {
            let violation = (None, Some((len + 1).into()), Expected::Violation);
            assert_eq!((depth(case), f.after.clone(), f.expected), violation);
        }
        if kind == "mutant" {
            let short = name.strip_prefix("loss-mutant-").unwrap();
            let (_, _, _, mutations) = rooted_mutants.iter().find(|m| m.0 == short).unwrap();
            assert_eq!(texts["loss.qnt"], replaced(&model, mutations));
            assert_ne!(texts["loss.qnt"], model);
        } else {
            assert_eq!(texts["loss.qnt"], model);
        }
    }
}

#[test]
fn a_root_with_no_free_action_after_its_prefix_is_refused() {
    for free in [0, -1] {
        let mut made = roots();
        made.iter_mut().find(|r| r.name == "opened").unwrap().free = free;
        assert_eq!(
            generate(&made, &checkpoints()).unwrap_err().to_string(),
            "root opened: the search must take at least one free action after its prefix"
        );
    }
}

#[test]
fn a_checkpoint_outside_its_run_or_its_recipe_is_refused() {
    let name = "loss-run-host-loss";
    let length = i64::try_from(runs().iter().find(|r| r.0 == name).unwrap().1.len()).unwrap();
    for points in [
        vec![("loss-run-nowhere", vec![(1, "true")])],
        vec![(name, vec![(0, "true")])],
        vec![(name, vec![(-1, "true")])],
        vec![(name, vec![(length + 1, "true")])],
    ] {
        let at = points[0].1[0].0;
        let sentence = if points[0].0 == name {
            format!("{name}: checkpoint turn {at} lies outside its recipe")
        } else {
            "checkpoints name loss-run-nowhere, which is no directed run".into()
        };
        assert_eq!(
            generate(&roots(), &points).unwrap_err().to_string(),
            sentence
        );
    }
    let cases = generate(&roots(), &[(name, vec![(1, "true"), (length, "true")])]).unwrap();
    let run = cases.iter().find(|c| c.fields().name == name).unwrap();
    assert!(
        run.fields()
            .extra
            .starts_with("  val runSafety = safety and (turn == 1 implies (true)) and (turn == 7 implies (true)) and (turn == 7 implies (")
    );
}

#[test]
fn each_directed_run_pins_its_recipe_and_checks_its_checkpoints_and_final_state() {
    let cases = named();
    let checkpoints = checkpoints();
    for (name, recipe, outcome) in runs() {
        let len = recipe.len();
        let checks: String = checkpoints
            .iter()
            .filter(|(run, _)| *run == name)
            .flat_map(|(_, points)| points)
            .map(|(at, state)| format!(" and (turn == {at} implies ({state}))"))
            .collect();
        let definitions = [
            (
                name.to_owned(),
                "runSafety",
                format!(
                    "\n  val runSafety = safety{checks} and (turn == {len} implies ({outcome}))\n"
                ),
            ),
            (
                format!("{name}-reached"),
                "runWitness",
                format!("\n  val runWitness = not(turn == {len} and ({outcome}))\n"),
            ),
        ];
        for (case_name, invariant, definition) in definitions {
            let case = &cases[&case_name];
            let instance = &rendered(case)["case.qnt"];
            assert!(
                instance.contains(&format!("import loss(BOUND = {len}).*")),
                "{case_name}"
            );
            assert_eq!(pinned(instance), enumerated(&recipe), "{case_name}");
            assert!(instance.contains(&definition), "{case_name}");
            let argv = command(case);
            assert_eq!(value(&argv, "--step"), "recipe");
            assert_eq!(value(&argv, "--invariant"), invariant);
        }
    }
}

#[test]
fn each_recipe_mutant_pins_its_recipe_and_must_violate_its_statement_at_the_last_action() {
    let cases = named();
    let model = model();
    for (name, statement, recipe, mutations) in run_mutants() {
        let case = &cases[&format!("loss-mutant-{name}")];
        let texts = rendered(case);
        let len = recipe.len();
        assert!(texts["case.qnt"].contains(&format!("import loss(BOUND = {len}).*")));
        assert_eq!(pinned(&texts["case.qnt"]), enumerated(&recipe));
        assert_eq!(texts["loss.qnt"], replaced(&model, &mutations));
        assert_ne!(texts["loss.qnt"], model);
        let argv = command(case);
        assert_eq!(value(&argv, "--step"), "recipe");
        assert_eq!(value(&argv, "--invariant"), statement);
        let f = case.fields();
        assert_eq!(
            (f.expected, &f.trace, &f.after, &f.recipe),
            (Expected::Violation, &None, &None, &recipe)
        );
    }
}

#[test]
fn loss_replay_binds_each_committed_trace_in_the_recorded_order() {
    let document = json::parse_unique(include_str!("loss_writer_recorded.json")).unwrap();
    let jobs = array(object(&document).get("jobs").unwrap());
    let case = named().remove("loss-replay").unwrap();
    let declaration = DISPATCH.replay_traces(&case).unwrap().unwrap();
    assert_eq!(declaration.key(), "loss");
    assert_eq!(jobs.len(), 118);
    assert_eq!(declaration.traces().len(), jobs.len());
    for (trace, job) in declaration.traces().iter().zip(jobs.iter().map(object)) {
        assert_eq!(trace.name(), text(job.get("name").unwrap()));
        assert_eq!(trace.model(), "loss.qnt");
        let metadata = object(job.get("fields").unwrap());
        assert_eq!(trace.metadata(), metadata, "{}", trace.name());
    }
    assert_eq!(
        DISPATCH.inputs(&case, &source()).unwrap(),
        inputs(&case, &source()).unwrap()
    );
}

#[test]
fn a_changed_loss_recipe_refuses_dispatch_binding() {
    use std::fs;
    let case = named().remove("loss-replay").unwrap();
    let declaration = DISPATCH.replay_traces(&case).unwrap().unwrap();
    let root = Scratch::new("loss-replay-drift");
    let quint = root.0.join("quint");
    fs::create_dir(&quint).unwrap();
    crate::quint_check::sweep_tests::staged(&source(), "loss.qnt", &quint).unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(declaration.directory());
    let copied = root.0.join(declaration.directory());
    fs::create_dir_all(&copied).unwrap();
    for trace in declaration.traces() {
        let file = format!("{}.itf.json", trace.name());
        crate::quint_check::sweep_tests::staged(&fixtures, &file, &copied).unwrap();
    }
    DISPATCH.inputs(&case, &quint).unwrap();
    let target = copied.join("run_host_loss.itf.json");
    let before = fs::read_to_string(&target).unwrap();
    let changed = before.replacen(
        "\"recipe\":[\"hostLoss(1)\"",
        "\"recipe\":[\"hostLoss(2)\"",
        1,
    );
    assert_ne!(before, changed);
    let stage = copied.join("drifted");
    fs::write(&stage, changed).unwrap();
    fs::rename(stage, target).unwrap();
    assert_eq!(
        DISPATCH.inputs(&case, &quint).unwrap_err().to_string(),
        "run_host_loss: fixture model, recipe or bounds drifted"
    );
}
