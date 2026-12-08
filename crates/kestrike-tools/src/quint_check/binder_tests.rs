use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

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
        ["RollbackOnlyMoved", "UnlinkOnlyAfterRestores"]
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
}

#[test]
fn a_mutation_target_must_occur_once() {
    let model = std::fs::read_to_string(source().join("binder.qnt")).unwrap();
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
