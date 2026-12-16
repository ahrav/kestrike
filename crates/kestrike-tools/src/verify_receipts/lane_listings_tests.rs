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
use crate::selector::other_crate_tests::{TOOL_TEST, WORD_CHECK, checkout_with_tools_lists};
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

/// With a required list on the tools crate's library and on its test executable `tools`, the
/// lane's reader compiles each target's listing from the checkout's sources on both lane
/// architectures, the registry's ignores of both targets among them, and the judge credits it.
/// The cited tests are controls of their own targets: the kernel library's list holds neither,
/// and a listing of `tools` without the word check is refused. The root the judge reads for
/// `tools` holds the cases of the build's own list.
#[test]
fn each_lane_architecture_lists_the_controls_of_a_required_list_on_each_tools_target() {
    let top = top();
    let (inventory, registry) = checkout_with_tools_lists();
    let judge = LaneJudge::new(&inventory, &registry, day());
    let targets: Vec<(String, String)> = libtest_roots(&top, &inventory)
        .unwrap()
        .into_iter()
        .map(|(krate, target, _)| (krate, target))
        .filter(|(krate, _)| krate == "kestrike-tools")
        .collect();
    let names: Vec<&str> = targets.iter().map(|(_, target)| target.as_str()).collect();
    assert_eq!(names, ["kestrike_tools", "tools"]);
    for arch in Arch::LANE {
        for target in &names {
            let problem = judge.compiled_listing(&top, "kestrike-tools", target, arch);
            assert_eq!(problem.unwrap(), None, "{target} on {}", arch.name());
        }
    }
    let kernel = strings(at(
        &inventory,
        &["ordinary", "kestrike", "required", "kestrike", "tests"],
    ));
    assert!(!kernel.contains(&TOOL_TEST) && !kernel.contains(&WORD_CHECK));
    let entry = at(&inventory, &["ordinary", "kestrike-tools"]);
    let ignores = strings(at(entry, &["ignored", "tools"]));
    assert!(!ignores.is_empty());
    let root = libtest_root(&top, "kestrike-tools", "tools").unwrap();
    // The root reads with the cases the build script declared for this build in its include's
    // place. Each path is the checkout's as this case names it, so the lists compare by the
    // modules they declare.
    let declared = |text: &str| -> Vec<String> {
        let modules = text.lines().filter(|line| line.starts_with("mod "));
        modules.map(str::to_owned).collect()
    };
    let cases = declared(include_str!(concat!(env!("OUT_DIR"), "/cases.rs")));
    assert!(cases.len() >= 4);
    assert_eq!(declared(root.text()), cases);
    let lane = root.lane();
    let modules = ["readiness_words"];
    let listing = lane.lane_listing(&[WORD_CHECK], &modules, &[], Arch::Aarch64);
    let listing = listing.unwrap();
    assert!(listing.contains(&WORD_CHECK.to_owned()), "{listing:?}");
    let ignored = lane.lane_ignores(&ignores, Arch::Aarch64).unwrap();
    let judged = |names: &[String]| {
        let arch = Some(Arch::Aarch64);
        let reason = judge.lane_judgment("kestrike-tools", &root, names, &ignored, arch);
        reason.unwrap().map(|reason| reason.to_string())
    };
    assert_eq!(judged(&listing), None);
    let renamed: Vec<String> = listing
        .iter()
        .map(|name| match name.as_str() {
            WORD_CHECK => format!("{name}_renamed"),
            name => name.to_owned(),
        })
        .collect();
    assert_eq!(
        judged(&renamed),
        Some(format!("tools omits required controls ['{WORD_CHECK}']"))
    );
}

/// A tools package below a directory whose name holds a quote, a backslash, a combining mark
/// and the word `target_arch`: the lane's reader lists a tool's test of the library and a case's
/// test of `tools` on both lane architectures. The roots it reads declare each module from the
/// including file's directory, so no part of the checkout's place reaches a path attribute.
#[test]
fn a_tools_package_lists_its_tests_on_both_architectures_wherever_its_checkout_stands() {
    let scratch = Scratch::new("lane-listing-placed");
    let top = scratch.0.join("a\"b\\c\u{301} target_arch");
    let include = |file: &str| format!("include!(concat!(env!(\"OUT_DIR\"), \"/{file}\"));\n");
    let (tools, cases) = (include("tools.rs"), include("cases.rs"));
    written(
        &top,
        &[
            ("crates/kestrike-tools/Cargo.toml", "[package]\n"),
            ("crates/kestrike-tools/src/lib.rs", "pub mod tools;\n"),
            ("crates/kestrike-tools/src/tools/mod.rs", &tools),
            (
                "crates/kestrike-tools/src/tools/beta/mod.rs",
                "#[cfg(test)]\nmod tests;\n",
            ),
            (
                "crates/kestrike-tools/src/tools/beta/tests.rs",
                "#[test]\nfn holds() {}\n",
            ),
            ("crates/kestrike-tools/tests/tools.rs", &cases),
            ("crates/kestrike-tools/tests/grouped/mod.rs", "mod inner;\n"),
            (
                "crates/kestrike-tools/tests/grouped/inner.rs",
                "#[test]\nfn holds() {}\n",
            ),
        ],
    );
    for arch in Arch::LANE {
        for (target, test, module) in [
            ("kestrike_tools", "tools::beta::tests::holds", "tools::beta"),
            ("tools", "grouped::inner::holds", "grouped"),
        ] {
            let root = libtest_root(&top, "kestrike-tools", target).unwrap();
            let listing = root.lane().lane_listing(&[test], &[module], &[], arch);
            let listing = listing.unwrap();
            assert_eq!(listing, [test], "{target} on {}", arch.name());
        }
    }
}
