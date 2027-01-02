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

const MANIFEST: &str = "[package]\nname = \"demo\"\nedition = \"2024\"\n\n\
                        [[test]]\nname = \"bench\"\nharness = false\n";

/// The root of the target `bench` that [`MANIFEST`] writes with no `path`.
const BENCH: &str = "crates/demo/tests/bench.rs";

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
    let scratch = planted_with(name, MANIFEST, library);
    written(&scratch.0, &[(BENCH, "fn main() {}\n")]);
    scratch
}

fn planted_with(name: &str, manifest: &str, library: &str) -> Scratch {
    let scratch = Scratch::new(name);
    written(
        &scratch.0,
        &[
            ("crates/demo/Cargo.toml", manifest),
            ("crates/demo/src/lib.rs", library),
            ("crates/demo/tests/service.rs", "#[test]\nfn runs() {}\n"),
            ("crates/bare/Cargo.toml", "[package]\nname = \"bare\"\n"),
        ],
    );
    scratch
}

#[test]
fn a_required_target_is_skipped_for_a_test_table_with_harness_false_and_for_no_line_of_a_string() {
    let inventory = json::parse(DECLARED).unwrap();
    let targets = |manifest: &str| {
        let checkout = planted_with("listings-harness", manifest, LIBRARY);
        written(&checkout.0, &[(BENCH, "fn main() {}\n")]);
        libtest_roots(&checkout.0, &inventory).map(|roots| {
            let named = roots.into_iter();
            named.map(|(_, target, _)| target).collect::<Vec<String>>()
        })
    };
    let quoted = "[package]\nname = \"demo\"\nedition = \"2024\"\n\
                  description = \"\"\"\n[[test]]\nname = \"service\"\n\
                  harness = false\n\"\"\"\n\n[[test]]\nname = \"bench\"\nharness = false\n";
    assert_eq!(
        targets(quoted),
        Ok(vec!["demo".to_owned(), "service".to_owned()])
    );
    assert_eq!(targets(MANIFEST), targets(quoted));
    let commented = MANIFEST.replace("harness = false", "harness = false # its own");
    assert_ne!(commented, MANIFEST);
    assert_eq!(targets(&commented), targets(MANIFEST));
    let fault = targets("[package]\nname = \"demo\"\n\n[[test]\nname = \"bench\"\n").unwrap_err();
    assert_eq!(fault.class(), "Refusal", "{fault}");
    let reason = fault.reason().to_str().unwrap();
    let named = reason.split_once("crates/demo/Cargo.toml: ");
    assert!(
        named.is_some_and(|(start, _)| start.starts_with("unreadable input ")),
        "{reason}"
    );
}

#[test]
fn a_hyphenated_custom_harness_is_skipped_under_either_spelling_of_its_target() {
    let manifest = "[package]\nname = \"demo\"\nedition = \"2024\"\n\n[[test]]\nname = \"pro-be\"\n\
                    path = \"tests/pro_be.rs\"\nharness = false\n";
    let targets = |spelled: &str, manifest: &str| {
        let declared = DECLARED.replace("\"bench\": {", &format!("\"{spelled}\": {{"));
        assert_ne!(declared, DECLARED);
        let inventory = json::parse(&declared).unwrap();
        let checkout = planted_with("listings-hyphenated", manifest, LIBRARY);
        written(
            &checkout.0,
            &[("crates/demo/tests/pro_be.rs", "fn main() {}\n")],
        );
        let roots = libtest_roots(&checkout.0, &inventory).unwrap();
        let named = roots.into_iter();
        named.map(|(_, target, _)| target).collect::<Vec<String>>()
    };
    for spelled in ["pro_be", "pro-be"] {
        assert_eq!(targets(spelled, manifest), ["demo", "service"], "{spelled}");
    }
    let libtest = manifest.replace("harness = false\n", "");
    assert_eq!(targets("pro_be", &libtest), ["demo", "pro_be", "service"]);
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
    assert_eq!(fault.class(), "ValueError", "{fault}");
    let words = "the manifest of bare leaves bare to src/lib.rs or src/main.rs, where no regular \
                 file stands";
    assert_eq!(fault.reason().to_str(), Some(words));
}

#[test]
fn a_fault_of_a_target_that_shares_another_target_s_text_names_its_own_root() {
    let committed = json::parse(&fs::read_to_string(top().join(INVENTORY)).unwrap()).unwrap();
    let registry = registry(at(&committed, &["baseline"]));
    let declared = r#"{"ordinary": {"demo": {"targets": ["demo", "twin"], "ignored": {},
        "required": {"demo": {"tests": ["good::one"], "modules": []},
                     "twin": {"tests": ["wide::t"], "modules": []}}}}}"#;
    let inventory = json::parse(declared).unwrap();
    let judge = LaneJudge::new(&inventory, &registry, day());
    let manifest = "[package]\nname = \"demo\"\nedition = \"2024\"\n\n\
                    [[test]]\nname = \"twin\"\npath = \"src/twin.rs\"\n";
    let text = "mod good {\n    #[test]\n    fn one() {}\n}\nmod wide {\n    \
                #![cfg(feature = \"wide\")]\n    #[test]\n    fn t() {}\n}\n";
    let checkout = planted_with("listings-twin-roots", manifest, text);
    written(&checkout.0, &[("crates/demo/src/twin.rs", text)]);
    let roots = libtest_roots(&checkout.0, &inventory).unwrap();
    assert_eq!(roots[0].2.text(), roots[1].2.text());
    assert_eq!(roots[0].2.directory(), roots[1].2.directory());
    let fault = judge.lane_listings(&checkout.0).unwrap_err();
    let reason = fault.reason().to_str().unwrap();
    let named = "/crates/demo/src/twin.rs: cfg(feature = \"wide\") names feature";
    assert!(reason.contains(named), "{reason}");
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

fn tools_package(top: &Path, files: &[(&str, &str)]) {
    let package = top.join("crates/kestrike-tools");
    let list = "include!(concat!(env!(\"OUT_DIR\"), \"/tools.rs\"));\n";
    let cases = "::core::include!(::core::concat!(::core::env!(\"OUT_DIR\"), \"/cases.rs\"));\n";
    written(
        &package,
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"kestrike-tools\"\nedition = \"2024\"\n",
            ),
            ("build.rs", "fn main() {}\n"),
            ("src/lib.rs", "pub mod tools;\n"),
            ("src/tools/mod.rs", list),
            ("tests/tools.rs", cases),
        ],
    );
    written(&package, files);
}

/// A required id of a generated module is listed where the declaration that holds in the
/// build carries `#[test]`: handing the lane's reader an id as required lists nothing on its
/// own. Of three required ids of one tool's module, the reader lists the marked function
/// alone: a plain function is no test, and neither is a name whose marked declaration is
/// out of every build while the declaration that holds carries no marker.
#[test]
fn a_required_id_of_a_generated_module_is_listed_by_the_marker_of_the_declaration_that_holds() {
    let scratch = Scratch::new("lane-listing-marked");
    let top = &scratch.0;
    let module = concat!(
        "#[test]\nfn marked() {}\n\nfn plain() {}\n\n",
        "#[cfg(any())]\n#[test]\nfn swapped() {}\n\n",
        "#[cfg(not(any()))]\nfn swapped() {}\n",
    );
    tools_package(top, &[("src/tools/gamma.rs", module)]);
    let required = ["marked", "plain", "swapped"].map(|name| format!("tools::gamma::{name}"));
    let required: Vec<&str> = required.iter().map(String::as_str).collect();
    let root = libtest_root(top, "kestrike-tools", "kestrike_tools").unwrap();
    for arch in Arch::LANE {
        let listing = root
            .lane()
            .lane_listing(&required, &["tools::gamma"], &[], arch);
        assert_eq!(
            listing.unwrap(),
            ["tools::gamma::marked"],
            "{}",
            arch.name()
        );
    }
}

/// A tools package below a directory whose name holds a quote, a backslash, a combining mark
/// and the word `target_arch`: the lane's reader lists a tool's test of the library and a case's
/// test of `tools` on both lane architectures. The roots it reads declare each module from the
/// including file's directory, so no part of the checkout's place reaches a path attribute.
#[test]
fn a_tools_package_lists_its_tests_on_both_architectures_wherever_its_checkout_stands() {
    let scratch = Scratch::new("lane-listing-placed");
    let top = scratch.0.join("a\"b\\c\u{301} target_arch");
    tools_package(
        &top,
        &[
            ("src/tools/beta/mod.rs", "#[cfg(test)]\nmod tests;\n"),
            ("src/tools/beta/tests.rs", "#[test]\nfn holds() {}\n"),
            ("tests/grouped/mod.rs", "mod inner;\n"),
            ("tests/grouped/inner.rs", "#[test]\nfn holds() {}\n"),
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

#[test]
fn a_tools_module_whose_file_name_holds_target_arch_lists_its_test_on_both_architectures() {
    let scratch = Scratch::new("lane-listing-named");
    let top = &scratch.0;
    tools_package(
        top,
        &[
            ("src/tools/target_arch_probe.rs", "#[test]\nfn holds() {}\n"),
            (
                "src/tools/target_arch_kit/mod.rs",
                "#[test]\nfn holds() {}\n",
            ),
            (
                "src/tools/gated.rs",
                "#[cfg(target_arch = \"x86_64\")]\n#[test]\nfn only_x86() {}\n",
            ),
            ("tests/target_arch_cases.rs", "#[test]\nfn holds() {}\n"),
            ("tests/target_arch_group/mod.rs", "#[test]\nfn holds() {}\n"),
        ],
    );
    let cases = libtest_root(top, "kestrike-tools", "tools").unwrap();
    let declared = "#[path = \"target_arch_cases.rs\"]\nmod target_arch_cases;";
    assert!(cases.text().contains(declared), "{}", cases.text());
    let declared = "#[path = \"target_arch_group/mod.rs\"]\nmod target_arch_group;";
    assert!(cases.text().contains(declared), "{}", cases.text());
    for arch in Arch::LANE {
        for (target, test, module) in [
            (
                "kestrike_tools",
                "tools::target_arch_probe::holds",
                "tools::target_arch_probe",
            ),
            (
                "kestrike_tools",
                "tools::target_arch_kit::holds",
                "tools::target_arch_kit",
            ),
            ("tools", "target_arch_cases::holds", "target_arch_cases"),
            ("tools", "target_arch_group::holds", "target_arch_group"),
        ] {
            let root = libtest_root(top, "kestrike-tools", target).unwrap();
            let listing = root.lane().lane_listing(&[test], &[module], &[], arch);
            let listing = listing.unwrap();
            assert_eq!(listing, [test], "{target} on {}", arch.name());
        }
    }
    let library = libtest_root(top, "kestrike-tools", "kestrike_tools").unwrap();
    let gated = |arch| {
        let listing = library
            .lane()
            .lane_listing(&[], &["tools::gated"], &[], arch);
        listing.unwrap()
    };
    assert_eq!(gated(Arch::X86_64), ["tools::gated::only_x86"]);
    assert_eq!(gated(Arch::Aarch64), Vec::<String>::new());
}

/// Rust reads on through a lone carriage return inside a line comment, so `hidden` is comment
/// text in the tool's file and in the case's file.
#[test]
fn a_tools_module_file_with_a_lone_carriage_return_is_refused_beside_a_clean_one_that_lists() {
    let scratch = Scratch::new("lane-listing-lone-return");
    let commented = "// note\r#[test]\rfn hidden() {}\n";
    tools_package(
        &scratch.0,
        &[
            ("src/tools/noted.rs", commented),
            ("src/tools/clean.rs", "#[test]\nfn holds() {}\n"),
            ("tests/noted_case.rs", commented),
            ("tests/clean_case.rs", "#[test]\nfn holds() {}\n"),
        ],
    );
    for (target, noted, file, clean) in [
        (
            "kestrike_tools",
            "tools::noted",
            "src/tools/noted.rs",
            "tools::clean",
        ),
        ("tools", "noted_case", "tests/noted_case.rs", "clean_case"),
    ] {
        let root = libtest_root(&scratch.0, "kestrike-tools", target).unwrap();
        let lane = root.lane();
        for arch in Arch::LANE {
            let fault = lane.lane_witness(noted, arch).unwrap_err();
            assert_eq!(fault.class(), "OSError", "{fault}");
            let reason = fault.reason().to_str().unwrap();
            let words = "line 1: a carriage return with no line feed behind it";
            assert!(reason.starts_with(words), "{fault}");
            assert!(reason.contains(file), "{fault}");
            let listing = lane.lane_listing(&[], &[clean], &[], arch);
            let listing = listing.unwrap();
            assert_eq!(listing, [format!("{clean}::holds")], "{target}");
        }
    }
}

/// A `[[test]]` table that sets `harness = false` answers for the target it roots and for
/// no other target of its key. Where the table's tests are off, a command that names no
/// kind builds the library alone under the key: the bulk listing roots the library and
/// lists it, and sets aside the custom target alone. Where both are built the key has no
/// one test executable, and the listing sets the key aside as before.
#[test]
fn a_library_beside_a_custom_harness_of_its_key_that_is_not_built_is_rooted_and_listed() {
    let keyed = |member: &str| {
        format!(
            "[package]\nname = \"demo\"\nedition = \"2024\"\n\n\
             [[test]]\nname = \"demo\"\npath = \"tests/custom.rs\"\nharness = false\n{member}\n\
             [[test]]\nname = \"bench\"\nharness = false\n"
        )
    };
    let inventory = json::parse(DECLARED).unwrap();
    let targets = |manifest: &str| {
        let checkout = planted_with("listings-key", manifest, LIBRARY);
        written(
            &checkout.0,
            &[
                (BENCH, "fn main() {}\n"),
                ("crates/demo/tests/custom.rs", "fn main() {}\n"),
            ],
        );
        let roots = libtest_roots(&checkout.0, &inventory).unwrap();
        let texts = roots.into_iter();
        texts
            .map(|(_, target, root)| (target, root.text() == LIBRARY))
            .collect::<Vec<(String, bool)>>()
    };
    let library = ("demo".to_owned(), true);
    let service = ("service".to_owned(), false);
    assert_eq!(
        targets(&keyed("test = false\n")),
        [library, service.clone()]
    );
    assert_eq!(targets(&keyed("")), [service]);
}
