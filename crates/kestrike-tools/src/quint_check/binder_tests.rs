use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use super::super::recorded_tests::{DIFFERS, held};
use super::super::{Case, DISPATCH, Expected};
use super::*;

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

fn named(name: &str) -> Case {
    cases()
        .unwrap()
        .into_iter()
        .find(|case| case.fields().name == name)
        .unwrap_or_else(|| panic!("{name} is declared"))
}

fn argv(case: &Case, port: Option<u16>) -> Vec<OsString> {
    DISPATCH
        .command(case, OsStr::new("quint"), Path::new("/e"), port, None)
        .unwrap()
}

#[test]
fn each_invariant_stated_beside_the_model_has_a_mutant_that_must_violate_it() {
    let all = cases().unwrap();
    let stated: Vec<_> = all
        .iter()
        .map(Case::fields)
        .filter(|f| !f.extra.is_empty() && f.recipe.is_empty())
        .collect();
    let held: Vec<_> = stated
        .iter()
        .filter(|f| f.expected == Expected::Ok)
        .map(|f| (f.invariant.as_deref().unwrap(), f.extra.as_str()))
        .collect();
    assert_eq!(
        held.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        [
            "RollbackOnlyMoved",
            "UnlinkOnlyAfterRestores",
            "ReleaseWritesNothingWhereADeviceLeft"
        ]
    );
    for (invariant, extra) in held {
        let broken = stated.iter().filter(|f| {
            f.expected == Expected::Violation
                && !f.mutations.is_empty()
                && f.invariant.as_deref() == Some(invariant)
                && f.extra == extra
        });
        assert!(broken.count() > 0, "{invariant} has a violating mutant");
    }
}

#[test]
fn the_release_scope_mutant_widens_the_restored_devices_and_keeps_the_decoded_names() {
    let case = named("binder-mutant-release-ignores-record");
    let texts = DISPATCH.inputs(&case, &source()).unwrap();
    let (file, model) = &texts[0];
    assert_eq!(file, "binder.qnt");
    assert!(
        model.contains(
            "releasedNames: st.releasedNames.replaceAt(a, rawNames(st.rawRecords.nth(a)))"
        )
    );
    assert!(model.contains("requests: st.requests.replaceAt(a, DEVICES)"));
    assert!(!model.contains("requests: st.requests.replaceAt(a, st.records.nth(a))"));
}

#[test]
fn a_recipe_reaches_the_instance_and_the_argv_and_a_setting_keeps_its_constant_s_place() {
    let campaign = named("binder-campaign");
    assert_eq!(campaign.fields().recipe.len(), 225);
    let texts = DISPATCH.inputs(&campaign, &source()).unwrap();
    let (file, instance) = &texts[1];
    assert_eq!(file, "case.qnt");
    assert!(instance.starts_with(concat!(
        "module binderCase {\n",
        "  import binder(LOCK_GAP = false, COOPERATING = Set((0, 1), (1, 0))).* from \"./binder\"\n",
        "  action recipe = all {\n    turn' = turn + 1,\n    any {\n",
        "      all { Set(0, 130, 166).contains(turn), bindOwner(0, Set(0)) },\n",
    )));
    assert!(instance.ends_with("    }\n  }\n}\n"));
    let tail: Vec<OsString> = ["--invariant", "safety", "--step", "recipe"]
        .map(OsString::from)
        .to_vec();
    assert!(argv(&campaign, Some(7)).ends_with(&tail));
    let safety = named("binder-safety");
    let texts = DISPATCH.inputs(&safety, &source()).unwrap();
    assert!(!texts[1].1.contains("action recipe"));
    assert!(argv(&safety, Some(7)).ends_with(&tail[..2]));
    let broken = named("binder-mutant-one-way");
    let texts = DISPATCH.inputs(&broken, &source()).unwrap();
    assert!(
        texts[1]
            .1
            .contains("binder(LOCK_GAP = false, COOPERATING = Set((0, 1))).*")
    );
    let gap = named("binder-mutant-lock-gap");
    let texts = DISPATCH.inputs(&gap, &source()).unwrap();
    assert!(
        texts[1]
            .1
            .contains("binder(LOCK_GAP = true, COOPERATING = Set((0, 1), (1, 0))).*")
    );
}

#[test]
fn a_mutation_target_must_occur_once() {
    let model = crate::quint_check::sweep_tests::source_text(&source(), "binder.qnt");
    let mut f = named("binder-mutant-lock-gap").fields().clone();
    for (target, count) in [("no such text", 0), ("rawNames(", 2), ("\"bound\"", 1)] {
        assert_eq!(model.matches(target).count(), count, "{target}");
        f.mutations = vec![(target.into(), "x".into())];
        let found = DISPATCH.inputs(&Case::try_from(f.clone()).unwrap(), &source());
        if count == 1 {
            assert_eq!(found.unwrap()[0].1.matches(target).count(), 0, "{target}");
        } else {
            assert_eq!(
                found.unwrap_err().to_string(),
                "binder-mutant-lock-gap: mutation target is not unique"
            );
        }
    }
}

#[test]
fn the_replay_binds_the_committed_traces_of_its_declaration() {
    let replay = named("binder-replay");
    let declared = DISPATCH.replay_traces(&replay).unwrap().unwrap();
    assert_eq!(
        (declared.directory(), declared.key()),
        ("crates/kestrike/src/bind/replay_fixtures", "binder")
    );
    let steps = DISPATCH.replay_steps(&replay).unwrap().unwrap();
    assert_eq!(steps, [225u64, 7].map(crate::json::Integer::from));
    let texts = DISPATCH.inputs(&replay, &source()).unwrap();
    assert_eq!(texts[0].0, "binder.qnt");
    assert_eq!(
        argv(&replay, None),
        forms::replay_argv("bind::replay_tests::generated_traces_replay")
    );
}

#[test]
fn a_check_with_no_invariant_named_and_a_simulation_are_refused() {
    let base = named("binder-safety").fields().clone();
    for invariant in [None, Some(String::new())] {
        let mut f = base.clone();
        f.invariant = invariant.clone();
        f.temporal = Some("live".into());
        let case = Case::try_from(f).unwrap();
        let refused = DISPATCH.command(&case, OsStr::new("quint"), Path::new("/e"), Some(7), None);
        assert_eq!(
            refused.unwrap_err().to_string(),
            "binder-safety: a binder check names an invariant",
            "{invariant:?}"
        );
    }
    let mut f = base;
    f.command = Command::Simulate;
    let case = Case::try_from(f).unwrap();
    for port in [None, Some(7)] {
        let refused = DISPATCH.command(&case, OsStr::new("quint"), Path::new("/e"), port, None);
        assert_eq!(
            refused.unwrap_err().to_string(),
            "binder-safety: a binder case runs no simulation",
            "{port:?}"
        );
    }
}

#[test]
fn the_model_reads_as_utf_8_with_line_feeds_and_a_failed_read_names_its_path() {
    let scratch = crate::paths::tests::Scratch::new("binder-model");
    let case = named("binder-safety");
    let model = scratch.0.join(MODEL);
    let prefix = format!("{}: ", model.display());
    let missing = DISPATCH.inputs(&case, &scratch.0).unwrap_err().to_string();
    assert!(missing.starts_with(&prefix), "{missing}");
    std::fs::write(&model, b"module binder {\xff}\n").unwrap();
    let invalid = DISPATCH.inputs(&case, &scratch.0).unwrap_err().to_string();
    assert!(invalid.starts_with(&prefix), "{invalid}");
    std::fs::write(&model, "a\r\nb\rc\n").unwrap();
    let texts = DISPATCH.inputs(&case, &scratch.0).unwrap();
    assert_eq!(texts[0], (MODEL.to_owned(), "a\nb\nc\n".to_owned()));
}

#[test]
fn every_case_builds_its_inputs_and_argv_and_each_declared_edit_changes_the_model() {
    let model = crate::quint_check::sweep_tests::source_text(&source(), MODEL);
    let model = crate::text::newlines(model);
    let mut edited = 0;
    for case in cases().unwrap() {
        let f = case.fields();
        for (target, replacement) in &f.mutations {
            assert_ne!(target, replacement, "{}", f.name);
            assert_eq!(
                model.matches(target.as_str()).count(),
                1,
                "{}: {target}",
                f.name
            );
        }
        let texts = DISPATCH.inputs(&case, &source()).unwrap();
        assert_eq!(texts[0].0, MODEL, "{}", f.name);
        assert_eq!(texts[0].1 != model, !f.mutations.is_empty(), "{}", f.name);
        edited += usize::from(!f.mutations.is_empty());
        argv(&case, (f.command == Command::Tlc).then_some(7));
    }
    assert_eq!(edited, 18);
}

/// The cases of [`LEFT`] in the runner's order, each stated here a second time: its name, the invariant it
/// checks, its expected outcome and, for a mutant, its one edit of the model as the text it replaces and the
/// text it puts there.
const LEFT_ROWS: [(&str, &str, Expected, Option<Edit>); 5] = [
    (
        "binder-release-writes-nothing-where-a-device-left",
        "ReleaseWritesNothingWhereADeviceLeft",
        Expected::Ok,
        None,
    ),
    (
        "binder-reach-unlink-past-a-left-device",
        "neverUnlinksPastALeftDevice",
        Expected::Violation,
        None,
    ),
    (
        "binder-mutant-release-walks-where-a-device-left",
        "ReleaseWritesNothingWhereADeviceLeft",
        Expected::Violation,
        Some((
            "val stood = read.requests.nth(a).filter(d => st.earlier.nth(a) or not(left(a, d)))\n",
            "val stood = read.requests.nth(a).filter(d => st.earlier.nth(a) or d == 0 or not(left(a, d)))\n",
        )),
    ),
    (
        "binder-mutant-release-runs-network-where-the-eni-left",
        "ReleaseWritesNothingWhereADeviceLeft",
        Expected::Violation,
        Some((
            "        else if (st.requests.nth(a).contains(1)) 34 else 35),\n",
            "        else if (st.releasedNames.nth(a).contains(1)) 34 else 35),\n",
        )),
    ),
    (
        "binder-mutant-release-runs-network-behind-its-unlink",
        "ReleaseWritesNothingWhereADeviceLeft",
        Expected::Violation,
        Some((
            "commit({ ...at(a, st.pc.nth(a) + 1), present: st.present.replaceAt(a, false),\n",
            concat!(
                "commit({ ...at(a, if (st.pc.nth(a) == 35 and st.requests.nth(a).contains(1)) 34 ",
                "else st.pc.nth(a) + 1), present: st.present.replaceAt(a, false),\n",
            ),
        )),
    ),
];

/// The SHA-256 digest of the `case.qnt` that each case of [`LEFT_ROWS`] takes: the model's import at the
/// family's constants and the text [`LEFT`].
const LEFT_INSTANCE: &str = "eeed2e3d95d848599d2acc75abf9f7daa85b50c325ecdf86e4d0b87a2eb4da57";

/// A case that took another row's edit, invariant or outcome, or a `--step`, fails its own row here: the
/// table states each of them apart from [`LEFT_STATED`].
#[test]
fn each_case_of_a_release_where_a_device_left_takes_its_own_row_s_invariant_argv_texts_and_edit() {
    let model = crate::quint_check::sweep_tests::source_text(&source(), MODEL);
    let model = crate::text::newlines(model);
    let all = cases().unwrap();
    let of_left: Vec<&str> = all
        .iter()
        .map(Case::fields)
        .filter(|f| f.extra.contains("ReleaseWritesNothingWhereADeviceLeft"))
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(of_left, LEFT_ROWS.map(|row| row.0));
    for (name, invariant, expected, edit) in LEFT_ROWS {
        let case = named(name);
        let f = case.fields();
        assert_eq!(f.command, Command::Tlc, "{name}");
        assert_eq!(f.invariant.as_deref(), Some(invariant), "{name}");
        assert_eq!(f.expected, expected, "{name}");
        assert_eq!(f.settings, Settings::default(), "{name}");
        assert!(f.recipe.is_empty() && f.step.is_none(), "{name}");
        let words = [
            "quint",
            "verify",
            "case.qnt",
            "--main",
            "binderCase",
            "--server-endpoint",
            "127.0.0.1:7",
            "--backend",
            "tlc",
            "--tlc-config",
            "/e/tlc.json",
            "--invariant",
            invariant,
        ];
        assert_eq!(argv(&case, Some(7)), words.map(OsString::from), "{name}");
        let edited = match edit {
            None => model.clone(),
            Some((old, new)) => {
                assert_eq!(model.matches(old).count(), 1, "{name}: {old}");
                model.replacen(old, new, 1)
            }
        };
        let texts = DISPATCH.inputs(&case, &source()).unwrap();
        assert_eq!(texts.len(), 2, "{name}");
        assert_eq!(texts[0].0, MODEL, "{name}");
        assert!(
            texts[0].1 == edited,
            "{name}: the model's copy takes its row's edit alone"
        );
        assert_eq!(texts[1].0, "case.qnt", "{name}");
        let stated = format!("  val {invariant} = ");
        assert_eq!(texts[1].1.matches(&stated).count(), 1, "{name}");
        let digest = crate::python::hexdigest(texts[1].1.as_bytes());
        assert_eq!(digest, LEFT_INSTANCE, "{name}");
    }
}

#[test]
fn the_reach_tables_and_the_campaign_name_every_action_and_outcome_of_the_model() {
    let model = crate::quint_check::sweep_tests::source_text(&source(), MODEL);
    let declared: Vec<&str> = model
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("action "))
        .filter_map(|rest| rest.split(['(', ' ', ':']).next())
        .filter(|name| !["init", "commit", "step"].contains(name))
        .collect();
    assert_eq!(declared, [&ACTIONS[..], &BOOT_ACTIONS[..]].concat());
    let literals: std::collections::BTreeSet<&str> = model
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(|line| line.split('"').skip(1).step_by(2))
        .filter(|text| !text.is_empty() && *text != "init" && !declared.contains(text))
        .collect();
    let outcomes = OUTCOMES.into_iter().chain(BOOT_OUTCOMES);
    assert_eq!(literals, outcomes.collect());
    let taken: std::collections::BTreeSet<String> = campaign()
        .iter()
        .filter_map(|action| action.split('(').next())
        .map(str::to_owned)
        .collect();
    assert_eq!(taken, ACTIONS.map(str::to_owned).into_iter().collect());
}

#[test]
fn the_cases_texts_and_argv_are_the_rows_recorded_from_the_script_and_a_changed_row_fails() {
    let differ = DIFFERS;
    let planted = [
        [
            "st.driver.nth(d) == 0 and st.overrides.nth(d) == 0",
            "st.driver.nth(d) == 0",
            differ,
        ],
        [
            r#""invariant": "RollbackOnlyMoved""#,
            r#""invariant": "safety""#,
            differ,
        ],
        [
            r#""--step", "recipe""#,
            r#""--step", "step""#,
            ": the argv differs from the recorded row",
        ],
    ];
    held(include_str!("binder_recorded.json"), "binder", 67, &planted);
}
