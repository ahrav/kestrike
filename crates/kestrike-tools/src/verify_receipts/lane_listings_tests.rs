//! The tests check that `LaneJudge` credits the checkout's declared inventory listings for both
//! lane architectures and that each required witness names a source test. A declaration the
//! sources contradict and a renamed control each trigger a refusal from `LaneJudge` that states
//! the reason.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use super::lane::{Arch, no_scope};
use super::lane_listings::{LaneJudge, libtest_roots};
use super::witnesses::{libtest_root, witness_sources};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::selector::{CATALOG, Day, INVENTORY, REGISTRY, Registry, load_inventory, load_registry};

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn day() -> Day {
    Day::parse("2026-12-08").unwrap()
}

fn at<'v>(value: &'v Value, path: &[&str]) -> &'v Value {
    path.iter().fold(value, |value, name| match value {
        Value::Object(members) => members.get(name).unwrap_or_else(|| panic!("no {name}")),
        _ => panic!("{name} is asked of no object"),
    })
}

fn strings(value: &Value) -> Vec<&str> {
    let Value::Array(items) = value else {
        panic!("no list");
    };
    items
        .iter()
        .map(|item| match item {
            Value::String(text) => text.to_str().unwrap(),
            _ => panic!("no string"),
        })
        .collect()
}

fn registry(baseline: &Value) -> Registry {
    let Value::String(baseline) = baseline else {
        panic!("no baseline");
    };
    load_registry(&top().join(REGISTRY), baseline.to_str().unwrap()).unwrap()
}

#[test]
fn each_lane_architecture_lists_every_required_control_of_the_checkout() {
    let top = top();
    let inventory = load_inventory(
        &top.join(INVENTORY),
        &top.join(REGISTRY),
        &top.join(CATALOG),
    )
    .unwrap();
    let registry = registry(at(&inventory, &["baseline"]));
    let judge = LaneJudge::new(&inventory, &registry, day());
    assert_eq!(judge.lane_listings(&top).unwrap(), Vec::<String>::new());
    let required = at(
        &inventory,
        &["ordinary", "kestrike", "required", "kestrike"],
    );
    let (modules, tests) = (
        strings(at(required, &["modules"])),
        strings(at(required, &["tests"])),
    );
    let problems = witness_sources(&top, "kestrike", "kestrike", &modules, &tests).unwrap();
    assert_eq!(problems, Vec::<String>::new());
    let root = libtest_root(&top, "kestrike", "kestrike").unwrap();
    let lane = root.lane();
    let listing = lane
        .lane_listing(&tests, &modules, &[], Arch::Aarch64)
        .unwrap();
    let ignores = strings(at(
        &inventory,
        &["ordinary", "kestrike", "ignored", "kestrike"],
    ));
    let ignored = lane.lane_ignores(&ignores, Arch::Aarch64).unwrap();
    let control = tests[0];
    let renamed: Vec<String> = listing
        .iter()
        .map(|name| match name.as_str() {
            name if name == control => format!("{name}_renamed"),
            name => name.to_owned(),
        })
        .collect();
    let reason = judge
        .lane_judgment("kestrike", &root, &renamed, &ignored, Some(Arch::Aarch64))
        .unwrap()
        .unwrap();
    assert_eq!(
        reason.to_str().unwrap(),
        format!("kestrike omits required controls ['{control}']")
    );
}

fn written(top: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = top.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        File::create_new(path)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }
}

const MANIFEST: &str =
    "[package]\nname = \"demo\"\n\n[[test]]\nname = \"bench\"\nharness = false\n";

const LIBRARY: &str = "\
mod a {
    #[test]
    fn one() {}
    #[test]
    fn two() {}
}
#[cfg(target_arch = \"x86_64\")]
mod gated {
    #[test]
    fn only() {}
}
";

const DECLARED: &str = r#"{
    "ordinary": {
        "demo": {
            "targets": ["demo", "bench", "service"],
            "ignored": {},
            "required": {
                "demo": {"tests": ["a::one"], "modules": ["gated"], "unbuilt": {"aarch64": ["gated"]}},
                "bench": {"tests": [], "modules": []},
                "service": {"tests": ["runs"], "modules": []}
            }
        },
        "bare": {"targets": [], "ignored": {}}
    }
}"#;

fn planted(name: &str, library: &str) -> Scratch {
    let scratch = Scratch::new(name);
    written(
        &scratch.0,
        &[
            ("crates/demo/Cargo.toml", MANIFEST),
            ("crates/demo/src/lib.rs", library),
            ("crates/demo/tests/service.rs", "#[test]\nfn runs() {}\n"),
            ("crates/bare/Cargo.toml", "[package]\n"),
        ],
    );
    scratch
}

#[test]
fn a_declaration_the_sources_contradict_is_refused_by_the_listing_they_compile() {
    let committed = json::parse(&fs::read_to_string(top().join(INVENTORY)).unwrap()).unwrap();
    let registry = registry(at(&committed, &["baseline"]));
    let inventory = json::parse(DECLARED).unwrap();
    let judge = LaneJudge::new(&inventory, &registry, day());
    let agreed = planted("listings-agreed", LIBRARY);
    let roots = libtest_roots(&agreed.0, &inventory).unwrap();
    let targets: Vec<(&str, &str)> = roots
        .iter()
        .map(|(krate, target, _)| (krate.as_str(), target.as_str()))
        .collect();
    assert_eq!(targets, [("demo", "demo"), ("demo", "service")]);
    assert_eq!(
        judge.lane_listings(&agreed.0).unwrap(),
        Vec::<String>::new()
    );
    let ungated = LIBRARY.replace("#[cfg(target_arch = \"x86_64\")]\n", "");
    let contradicted = planted("listings-contradicted", &ungated);
    let problems = judge.lane_listings(&contradicted.0).unwrap();
    assert_eq!(
        problems,
        ["demo/demo on aarch64: demo lists tests of modules unbuilt for aarch64 ['gated::only']"]
    );
    let problem = judge
        .compiled_listing(&contradicted.0, "demo", "demo", Arch::Aarch64)
        .unwrap();
    assert_eq!(problem.as_deref(), Some(problems[0].as_str()));
    let credited = judge
        .compiled_listing(&contradicted.0, "demo", "demo", Arch::X86_64)
        .unwrap();
    assert_eq!(credited, None);
    let absent = planted(
        "listings-absent",
        &LIBRARY.replace("fn one()", "fn other()"),
    );
    let fault = judge.lane_listings(&absent.0).unwrap_err();
    assert!(no_scope(&fault), "{fault}");
    let fault = judge
        .compiled_listing(&agreed.0, "demo", "undeclared", Arch::X86_64)
        .unwrap_err();
    assert_eq!(fault.class(), "FileNotFoundError", "{fault}");
    let fault = judge
        .compiled_listing(&agreed.0, "bare", "bare", Arch::X86_64)
        .unwrap_err();
    assert_eq!(fault.class(), "IndexError", "{fault}");
}
