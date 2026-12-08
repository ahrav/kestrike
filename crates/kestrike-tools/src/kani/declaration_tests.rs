use std::fs;
use std::path::{Path, PathBuf};

use super::{
    BANDS_HEADER, band_sources, batch_files, batches, declaration, evidence_files, gap_assumptions,
    profile_cases,
};
use crate::genmc::refusal::{Code, Error};
use crate::json::{self, Integer, Object, Text, Value};
use crate::kani::{EXPECTED, INVENTORY, VERUS};
use crate::paths::tests::Scratch;

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn committed(path: &str) -> Value {
    let text = fs::read_to_string(checkout().join(path)).expect("the committed file reads");
    json::parse(&text).expect("the committed file is JSON")
}

/// `planted` writes the committed declaration, Verus declaration and inventory under a fresh
/// scratch top, with `change` applied to the declaration's members first.
fn planted(change: impl FnOnce(&mut Object)) -> Scratch {
    let scratch = Scratch::new("kani-declaration");
    let Value::Object(mut declared) = committed(EXPECTED) else {
        panic!("the declaration is an object");
    };
    change(&mut declared);
    for (path, value) in [
        (EXPECTED, Value::Object(declared)),
        (VERUS, committed(VERUS)),
        (INVENTORY, committed(INVENTORY)),
    ] {
        let file = scratch.0.join(path);
        fs::create_dir_all(file.parent().expect("a parent")).expect("the directory is made");
        fs::write(&file, json::line(&value)).expect("the file is written");
    }
    scratch
}

fn refused(change: impl FnOnce(&mut Object)) -> String {
    let scratch = planted(change);
    match declaration(&scratch.0, true) {
        Err(Error::Refusal(refusal)) => {
            assert_eq!(refusal.code(), Code::ToolFailure, "{}", refusal.reason());
            refusal.reason().to_owned()
        }
        Err(other) => panic!("the declaration fails with {other}"),
        Ok(_) => panic!("the declaration is accepted"),
    }
}

fn object(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(object) => object,
        _ => panic!("an object"),
    }
}

fn member<'v>(object: &'v mut Object, key: &str) -> &'v mut Object {
    object
        .get_mut(key)
        .map(object_of)
        .expect("the member stands")
}

fn object_of(value: &mut Value) -> &mut Object {
    object(value)
}

fn first_key(object: &Object) -> String {
    object.iter().next().expect("a member").0.to_string()
}

fn integer(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

#[test]
fn the_committed_declaration_names_each_harness_once_in_one_profile() {
    let expected = declaration(&checkout(), true).expect("the committed declaration loads");
    let (pr, scheduled) = (&expected.profiles["pr"], &expected.profiles["scheduled"]);
    let mut both: Vec<&String> = pr.iter().chain(scheduled).collect();
    both.sort();
    assert_eq!(both, expected.harnesses.keys().collect::<Vec<_>>());
    assert!(pr.iter().all(|name| !scheduled.contains(name)));
    assert_eq!(expected.kani, "0.68.0");
    for source in &expected.sources {
        let text =
            fs::read_to_string(checkout().join(source.to_string())).expect("the source reads");
        assert!(text.contains("#[cfg(kani)]"), "{source}");
    }
}

#[test]
fn each_broken_member_of_the_declaration_is_refused_by_name() {
    let scratch = planted(|_| {});
    declaration(&scratch.0, true).expect("the unchanged declaration loads");
    let declared = match committed(EXPECTED) {
        Value::Object(declared) => declared,
        _ => panic!("an object"),
    };
    let single = first_key(match declared.get("singles") {
        Some(Value::Object(singles)) => singles,
        _ => panic!("singles"),
    });
    let family = first_key(match declared.get("families") {
        Some(Value::Object(families)) => families,
        _ => panic!("families"),
    });
    let one = single.clone();
    assert_eq!(
        refused(|d| member(d, "singles").insert(one.as_str(), integer(0))),
        format!("{single} declares 0 covers; every harness needs at least 1")
    );
    let one = single.clone();
    assert_eq!(
        refused(|d| member(d, "singles").insert(one.as_str(), Value::Bool(true))),
        format!("{single} declares True covers; every harness needs at least 1")
    );
    let named = family.clone();
    let reason = refused(|d| member(member(d, "families"), &named).insert("covers", integer(0)));
    assert!(
        reason.ends_with("declares 0 covers; every harness needs at least 1"),
        "{reason}"
    );
    assert_eq!(
        refused(|d| member(d, "unreachable").insert("net::absent::verification::proof", integer(1))),
        "the unreachable pin net::absent::verification::proof names no declared harness"
    );
    let one = single.clone();
    assert_eq!(
        refused(|d| member(d, "unreachable").insert(one.as_str(), integer(0))),
        format!("the unreachable pin {single} is 0; a pin is a positive count")
    );
    assert_eq!(
        refused(|d| d.insert("unreachable", Value::Array(Vec::new()))),
        "the unreachable pins must map harness names to counts"
    );
    assert_eq!(
        refused(|d| d.insert("kani", text("0.67.0"))),
        "the declaration's cbmc arguments were compared with and without under Kani 0.68.0, not \
         '0.67.0'; an upgrade repeats that comparison before it keeps them"
    );
    assert_eq!(
        refused(|d| d.insert(
            "cbmc",
            Value::Array(vec![text("--max-field-sensitivity-array-size"), text("64")])
        )),
        "the declaration's cbmc arguments must be --max-field-sensitivity-array-size 128, the list \
         compared with and without under Kani 0.68.0; another size repeats that comparison before \
         the declaration names it"
    );
    assert_eq!(
        refused(|d| d.insert("sources", text("crates"))),
        "the declaration's sources must be a list of repository paths"
    );
}

#[test]
fn each_broken_comparison_list_budget_weight_or_closure_is_refused_by_name() {
    let harness = {
        let expected = declaration(&checkout(), true).expect("the committed declaration loads");
        expected.profiles["pr"][0].clone()
    };
    assert_eq!(
        refused(|d| d.insert("compared", text("x"))),
        "the declaration's compared list must hold harness names, each once"
    );
    let named = harness.clone();
    assert_eq!(
        refused(|d| match d.get_mut("compared") {
            Some(Value::Array(names)) => names.push(text(&named)),
            _ => panic!("compared"),
        }),
        "the declaration's compared list must hold harness names, each once"
    );
    assert_eq!(
        refused(|d| member(d, "argument_only").insert("x", text(" "))),
        "the declaration's argument_only map must give each harness the figures of its run \
         without the cbmc arguments"
    );
    assert_eq!(
        refused(|d| member(d, "argument_only")
            .insert("net::absent::verification::proof", text("ran out"))),
        "net::absent::verification::proof is listed in compared or argument_only and names no \
         declared harness"
    );
    let named = harness.clone();
    let reason = refused(|d| {
        let compared = match d.get("compared") {
            Some(Value::Array(names)) => names.clone(),
            _ => panic!("compared"),
        };
        let only = member(d, "argument_only");
        for name in &compared {
            if let Value::String(name) = name
                && *name == named.as_str()
            {
                only.insert(named.as_str(), text("ran out of memory"));
            }
        }
    });
    assert!(
        reason
            .ends_with("is listed in both compared and argument_only; a harness is in exactly one"),
        "{reason}"
    );
    let named = harness.clone();
    let reason = refused(|d| match d.get_mut("compared") {
        Some(Value::Array(names)) => {
            names.retain(|name| !matches!(name, Value::String(text) if *text == named.as_str()))
        }
        _ => panic!("compared"),
    });
    assert!(
        reason.starts_with(&format!("{harness} is in neither compared nor argument_only: run `bash scripts/rust-lane.sh kani-compare {harness}`")),
        "{reason}"
    );
    assert_eq!(
        refused(|d| {
            member(d, "batch_budget").remove("scheduled");
        }),
        "the declaration's batch_budget must map each profile, pr, scheduled, to its batch budget"
    );
    assert_eq!(
        refused(|d| member(d, "batch_budget").insert("pr", integer(0))),
        "the pr profile's batch budget is 0; a batch budget is a positive count"
    );
    assert_eq!(
        refused(|d| d.insert("weights", Value::Array(Vec::new()))),
        "the declaration's weights must map harness names to weights"
    );
    assert_eq!(
        refused(|d| member(d, "weights").insert("net::absent::verification::proof", integer(1))),
        "the weight of net::absent::verification::proof names no declared harness"
    );
    let named = harness.clone();
    assert_eq!(
        refused(|d| member(d, "weights").insert(named.as_str(), Value::Bool(true))),
        format!("the weight of {harness} is True; a weight is a positive count")
    );
    let named = harness.clone();
    assert_eq!(
        refused(|d| member(d, "weights").insert(named.as_str(), integer(1000))),
        format!("the weight 1000 of {harness} passes the pr profile's batch budget of 39")
    );
}

#[test]
fn a_gap_rests_on_a_verified_item_or_is_stated_unproved() {
    let expected = declaration(&checkout(), true).expect("the committed declaration loads");
    let stated = gap_assumptions(&expected);
    assert_eq!(stated.len(), expected.gaps.len());
    assert!(
        stated.iter().all(|line| line.starts_with("closed: ")),
        "{stated:?}"
    );
    let (family, _) = expected
        .gaps
        .first()
        .expect("a family declares gaps")
        .clone();
    let named = family.clone();
    let reason = refused(|d| {
        member(member(d, "families"), &named)
            .insert("closed_by", Value::Array(vec![text("verified::absent")]));
    });
    assert_eq!(
        reason,
        format!(
            "{family}'s gaps rest on verified::absent, which neither the Verus declaration verifies nor a gapless family proves"
        )
    );
    let named = family.clone();
    let reason = refused(|d| {
        member(member(d, "families"), &named)
            .insert("trusts", Value::Array(vec![text("absent row")]));
    });
    assert_eq!(
        reason,
        format!("{family}'s gaps trust absent row, which no trusted inventory row names")
    );
    let named = family.clone();
    let scratch = planted(|d| {
        member(member(d, "families"), &named).insert("closed_by", Value::Array(Vec::new()));
    });
    let open = declaration(&scratch.0, true).expect("a family with no closing item loads");
    let line = gap_assumptions(&open)
        .into_iter()
        .find(|line| line.contains(&format!(" {family} ")))
        .expect("the family's line");
    assert!(
        line.starts_with(&format!("unproved: {family} at chunk lengths "))
            && line.ends_with(" units"),
        "{line}"
    );
}

fn band_files(root: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(root).expect("the directory lists") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            band_files(&path, found);
        } else if path.to_string_lossy().ends_with("_kani_bands.rs") {
            found.push(path);
        }
    }
}

/// `stale` names each band file under `top` whose committed text differs from the rendering of
/// `declared`, and each committed band file the declaration renders no more.
fn stale(top: &Path, declared: &Value) -> Vec<String> {
    let rendered = band_sources(declared).expect("the declaration renders");
    let mut committed = Vec::new();
    band_files(&top.join("crates/kestrike/src"), &mut committed);
    let mut paths: Vec<PathBuf> = committed
        .iter()
        .map(|path| path.strip_prefix(top).expect("under the top").to_owned())
        .chain(rendered.iter().map(|(path, _)| path.clone()))
        .collect();
    paths.sort();
    paths.dedup();
    paths
        .into_iter()
        .filter(|path| {
            let text = fs::read_to_string(top.join(path)).ok();
            rendered
                .iter()
                .find(|(held, _)| held == path)
                .map(|(_, rendering)| rendering)
                != text.as_ref()
        })
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn each_band_file_is_the_declarations_rendering_and_its_module_includes_it() {
    let top = checkout();
    let declared = committed(EXPECTED);
    assert_eq!(stale(&top, &declared), Vec::<String>::new());
    let rendered = band_sources(&declared).expect("the declaration renders");
    for (path, text) in &rendered {
        assert!(text.starts_with(BANDS_HEADER), "{}", path.display());
        let name = path
            .file_name()
            .expect("a name")
            .to_string_lossy()
            .into_owned();
        let source = path.to_string_lossy().replace("_kani_bands.rs", ".rs");
        let module = fs::read_to_string(top.join(&source)).expect("the module source reads");
        assert!(
            module.contains(&format!("    include!(\"{name}\");\n")),
            "{source}"
        );
    }
    let mut shortened = declared.clone();
    let families = member(object(&mut shortened), "families");
    let first = first_key(families);
    let spec = member(families, &first);
    let module = match spec.get("module") {
        Some(Value::String(module)) => module.to_string(),
        _ => panic!("a module"),
    };
    match spec.get_mut("bands") {
        Some(Value::Array(bands)) => {
            bands.pop();
        }
        _ => panic!("bands"),
    }
    let file = super::band_file(&module).to_string_lossy().into_owned();
    assert_eq!(stale(&top, &shortened), vec![file]);
}

#[test]
fn each_profile_runs_in_the_batches_its_weights_cut_from_its_sorted_harnesses() {
    let expected = declaration(&checkout(), true).expect("the committed declaration loads");
    let one = Integer::from(1u64);
    let weight = |name: &String| expected.weights.get(name).unwrap_or(&one).clone();
    for name in ["pr", "scheduled"] {
        let planned = batches(&expected, Some(name)).expect("the profile cuts");
        let flat: Vec<String> = planned.iter().flatten().cloned().collect();
        assert_eq!(
            flat,
            profile_cases(&expected, Some(name)).expect("the profile lists")
        );
        let budget = &expected.budgets[name];
        let loads: Vec<Integer> = planned
            .iter()
            .map(|batch| {
                Integer::sum(&batch.iter().map(weight).collect::<Vec<_>>()).expect("a sum")
            })
            .collect();
        assert!(loads.iter().all(|load| load <= budget), "{loads:?}");
        for (at, load) in loads.iter().enumerate().skip(1) {
            let before = Integer::sum([&loads[at - 1], &weight(&planned[at][0])]).expect("a sum");
            assert!(before > *budget, "batch {at} closed early ({load})");
        }
        assert!(planned.len() >= 2, "{name} runs in one batch");
    }
    let pr = profile_cases(&expected, Some("pr")).expect("the profile lists");
    let heaviest = pr.iter().map(weight).max().expect("a harness");
    assert_eq!(heaviest, expected.budgets["scheduled"]);
    let heavy: Vec<&String> = pr.iter().filter(|name| weight(name) == heaviest).collect();
    let cut = batches(&expected, Some("pr")).expect("the profile cuts");
    let holding: Vec<usize> = cut
        .iter()
        .map(|batch| batch.iter().filter(|name| heavy.contains(name)).count())
        .collect();
    assert!(
        holding.iter().filter(|count| **count > 0).count() >= 2,
        "{holding:?}"
    );
    assert!(holding.iter().all(|count| *count <= 2), "{holding:?}");
    let last: Vec<&String> = cut
        .last()
        .expect("a batch")
        .iter()
        .filter(|name| heavy.contains(name))
        .collect();
    assert!(
        last.len() == 1 && last[0].contains("::ownership_fields_round_trip_"),
        "{last:?}"
    );
    assert_eq!(
        batch_files(1)[0].names(),
        ["kani.argv", "kani.txt", "kani.exit"]
    );
    assert_eq!(
        batch_files(2)[1].names(),
        ["kani-2.argv", "kani-2.txt", "kani-2.exit"]
    );
    let files = evidence_files(&expected, Some("pr")).expect("the files list");
    assert_eq!(files.len(), 1 + 3 * cut.len());
    assert_eq!(files[0], "kani-run.json");
}

#[test]
fn a_budget_that_holds_the_summed_weight_runs_the_profile_as_one_batch_and_an_undeclared_profile_is_refused()
 {
    let scratch = planted(|d| member(d, "batch_budget").insert("pr", integer(10_000)));
    let expected = declaration(&scratch.0, true).expect("the declaration loads");
    assert_eq!(
        batches(&expected, Some("pr"))
            .expect("the profile cuts")
            .len(),
        1
    );
    assert_eq!(
        evidence_files(&expected, Some("pr")).expect("the files list")[1..],
        ["kani.argv", "kani.txt", "kani.exit"]
    );
    for (profile, shown) in [(Some("nightly"), "'nightly'"), (None, "None")] {
        match profile_cases(&expected, profile) {
            Err(Error::Refusal(refusal)) => {
                assert_eq!(refusal.reason(), format!("profile {shown} is not declared"))
            }
            other => panic!("{shown}: {:?}", other.map_err(|error| error.to_string())),
        }
    }
}
