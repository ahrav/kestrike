//! A `cfg` on the way to a test decides the architectures whose build compiles it. Each kind of
//! fault names its cause. Module traversal reports a fault when the path reaches depth 128 or the
//! scope count exceeds the supplied limit.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Write};
use std::process::Stdio;

use super::fault::Fault;
use super::lane::{
    Arch, LANE_FEATURES_OFF, LANE_OPTIONS, LANE_VALUES, LaneRoot, attributes_hold, cfg_holds,
    lane_values, no_scope, unweighed,
};
use crate::environ::Environ;
use crate::paths::tests::Scratch;
use crate::process::{Overlong, spawned};

fn written(scratch: &Scratch, files: &[(&str, &[u8])]) {
    for (name, bytes) in files {
        let mut file = File::create_new(scratch.0.join(name)).unwrap();
        file.write_all(bytes).unwrap();
    }
}

fn told(fault: &Fault) -> (&str, &str) {
    (fault.class(), fault.reason().to_str().unwrap())
}

fn both<T>(answer: impl Fn(Arch) -> Result<T, Fault>) -> (T, T) {
    let [x86_64, aarch64] = Arch::LANE.map(|arch| answer(arch).unwrap());
    (x86_64, aarch64)
}

#[test]
fn a_cfg_predicate_is_read_under_the_lane_s_tables_and_any_other_name_is_refused() {
    let held = [
        (
            "all(test, debug_assertions, not(miri), not(loom))",
            (true, true),
        ),
        ("target_os = \"macos\"", (false, false)),
        ("target_has_atomic = \"128\"", (false, true)),
        ("any(miri, target_arch = \"x86_64\")", (true, false)),
        ("all(target_pointer_width = \"64\", r#test,)", (true, true)),
        ("any(test, kani)", (true, true)),
        ("all(miri, feature = \"wide\")", (false, false)),
        (
            "all(target_arch = \"x86_64\", any(test, feature = \"wide\"))",
            (true, false),
        ),
    ];
    for (predicate, expected) in held {
        assert_eq!(
            both(|arch| cfg_holds(predicate, arch)),
            expected,
            "{predicate}"
        );
    }
    let refused = [
        (
            "all(test, kani)",
            "ValueError",
            "cfg(all(test, kani)) names kani, which the workspace lane's build declares no value for",
        ),
        (
            "any(miri, kani, feature = \"wide\")",
            "ValueError",
            "cfg(any(miri, kani, feature = \"wide\")) names kani, which the workspace lane's build declares no value for",
        ),
        (
            "feature  =  \"wide\"",
            "ValueError",
            "cfg(feature  =  \"wide\") names feature, which the workspace lane's build declares no value for",
        ),
        (
            "target_os",
            "ValueError",
            "cfg(target_os) names target_os, which the workspace lane's build declares no value for",
        ),
        (
            "all(test  miri)",
            "Unparsed",
            "cfg(all(test miri)) does not parse",
        ),
        ("", "Unparsed", "cfg() does not parse"),
    ];
    for (predicate, class, reason) in refused {
        let fault = cfg_holds(predicate, Arch::Aarch64).unwrap_err();
        assert_eq!(told(&fault), (class, reason));
        assert!(unweighed(&fault) && !no_scope(&fault));
    }
    let deep = format!("{}test{}", "not(".repeat(65), ")".repeat(65));
    let fault = cfg_holds(&deep, Arch::X86_64).unwrap_err();
    assert_eq!(fault.class(), "ValueError");
    let reason = fault.reason().to_str().unwrap();
    assert!(reason.ends_with(" nests deeper than 64 parentheses"));
}

#[test]
fn an_attribute_that_is_no_cfg_and_names_the_architecture_or_applies_a_cfg_is_refused() {
    let holds = |text: &str| both(|arch| attributes_hold(text, arch));
    assert_eq!(holds("#[test]\n#[allow(dead_code)]\n"), (true, true));
    assert_eq!(
        holds("#[cfg(test)]\n#[cfg(any(miri, target_arch = \"aarch64\"))]\n"),
        (false, true)
    );
    assert_eq!(holds("#![cfg( not ( test ) )]"), (false, false));
    let refused = [
        (
            "#[cfg_attr(test,\n  cfg(target_os = \"linux\"))]\n#[test]\n",
            "an attribute that is no cfg applies one: #[cfg_attr(test, cfg(target_os = \"linux\"))] #[test]",
        ),
        (
            "#[cfg(test)]\n#[doc = \"target_arch\"]\n",
            "an attribute that is no cfg names target_arch: #[cfg(test)] #[doc = \"target_arch\"]",
        ),
        (
            "#[cfg(kani)]\n#[cfg_attr(a, cfg(b))]",
            "cfg(kani) names kani, which the workspace lane's build declares no value for",
        ),
        ("#[cfg(all(test)", "cfg(all(test) does not parse"),
        ("#[cfg(", "cfg() does not parse"),
    ];
    for (text, reason) in refused {
        let fault = attributes_hold(text, Arch::X86_64).unwrap_err();
        assert_eq!(told(&fault).1, reason, "{text}");
        assert!(unweighed(&fault));
    }
    // The scanner skips the `cfg(` inside the quoted value and the `cfg(` inside `precfg()`:
    // the preceding `e` prevents a word boundary.
    assert_eq!(
        holds("#[cfg(any(test, target_os = \"#[cfg(test)\"))] precfg()"),
        (true, true)
    );
}

/// `attributes_hold` reads `target_arch` and `cfg(` in the literal of a direct `path` attribute
/// as a file's name and evaluates a `cfg` beside the attribute. It refuses the same text inside
/// another attribute's literal, a `cfg_attr` whose `path` literal holds `target_arch`, and a
/// `cfg_attr` whose condition tests `target_arch` when a `path` attribute appears beside it.
#[test]
fn a_direct_path_attribute_whose_file_name_holds_target_arch_weighs_nothing() {
    let holds = |text: &str| both(|arch| attributes_hold(text, arch));
    assert_eq!(holds("#[path = \"target_arch_cases.rs\"]\n"), (true, true));
    assert_eq!(
        holds("#[cfg(test)]\n#[path = \"target_arch_cases.rs\"]\n"),
        (true, true)
    );
    assert_eq!(
        holds("#[path = \"target_arch_cases.rs\"]\n#[cfg(target_arch = \"x86_64\")]\n"),
        (true, false)
    );
    assert_eq!(holds("#[ path\n = r#\"cfg(any()).rs\"# ]"), (true, true));
    let refused = [
        (
            "#[doc = \"#[path = \\\"target_arch.rs\\\"]\"]",
            "an attribute that is no cfg names target_arch: #[doc = \"#[path = \\\"target_arch.rs\\\"]\"]",
        ),
        (
            "#[cfg_attr(test, path = \"target_arch.rs\")]",
            "an attribute that is no cfg names target_arch: #[cfg_attr(test, path = \"target_arch.rs\")]",
        ),
        (
            "#[doc = \"#[path = \\\"cfg(test).rs\\\"]\"]",
            "an attribute that is no cfg applies one: #[doc = \"#[path = \\\"cfg(test).rs\\\"]\"]",
        ),
        (
            "#[path = \"target_arch_cases.rs\"]\n#[cfg_attr(target_arch = \"aarch64\", ignore)]",
            "an attribute that is no cfg names target_arch: #[path = \"target_arch_cases.rs\"] #[cfg_attr(target_arch = \"aarch64\", ignore)]",
        ),
    ];
    for (text, reason) in refused {
        for arch in Arch::LANE {
            let fault = attributes_hold(text, arch).unwrap_err();
            assert_eq!(told(&fault).1, reason, "{text}");
            assert!(unweighed(&fault));
        }
    }
}

/// `lane_compiles` answers true on each architecture for a module whose `path` attribute names
/// a file with `target_arch` in its name. A `cfg(target_arch = "aarch64")` beside such a `path`
/// attribute selects the `aarch64` lane alone.
#[test]
fn a_module_whose_file_name_holds_target_arch_compiles_on_each_architecture() {
    let scratch = Scratch::new("lane-path-name");
    written(
        &scratch,
        &[("target_arch_cases.rs", b"#[test]\nfn held() {}\n")],
    );
    let source = scratch.0.join("lib.rs");
    let text = "\
#[path = \"target_arch_cases.rs\"]
mod target_arch_cases;
#[cfg(target_arch = \"aarch64\")]
#[path = \"target_arch_cases.rs\"]
mod gated;
";
    let root = LaneRoot::new(text, &scratch.0, &source);
    let compiles = |test: &str, module| both(|arch| root.lane_compiles(test, arch, module));
    assert_eq!(compiles("target_arch_cases::held", false), (true, true));
    assert_eq!(compiles("target_arch_cases", true), (true, true));
    assert_eq!(compiles("gated::held", false), (false, true));
    let name = Some("target_arch_cases::held".to_owned());
    assert_eq!(
        both(|arch| root.lane_witness("target_arch_cases", arch)),
        (name.clone(), name)
    );
}

const ROOT: &str = "\
#[cfg(all(test, target_os = \"linux\", any(miri, not(target_arch = \"aarch64\"))))]
mod scripted;
mod inner;
#[cfg(all(test, target_arch = \"x86_64\"))]
mod twice;
#[cfg(all(test, target_arch = \"aarch64\"))]
mod twice;
mod ghost;
#[path = \"scripted.rs\"]
mod split;
#[path = \"inner.rs\"]
mod split;
#[cfg(test)]
mod tests {
    #[cfg(target_arch = \"aarch64\")]
    #[test]
    fn gated() {}
    #[test]
    fn free() {}
    impl Shape {
        fn method(&self) {
            #![cfg(target_arch = \"aarch64\")]
        }
        fn free(&self) {}
        fn method_alone(&self) {}
    }
    mod deeper {
        #![cfg(target_arch = \"x86_64\")]

        #[test]
        fn held() {}
    }
    #[cfg(feature = \"wide\")]
    #[test]
    fn wide() {}
    #[cfg_attr(test, cfg(target_arch = \"x86_64\"))]
    #[test]
    fn applied() {}
}
";

fn planted(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    written(
        &scratch,
        &[
            ("scripted.rs", b"#[test]\nfn held() {}\n"),
            (
                "inner.rs",
                b"#![cfg(not(target_arch = \"x86_64\"))]\n\n#[test]\nfn held() {}\n",
            ),
            ("twice.rs", b"#[test]\nfn held() {}\n"),
        ],
    );
    scratch
}

#[test]
fn a_cfg_on_the_way_to_a_test_keeps_it_from_the_architecture_it_excludes() {
    let scratch = planted("lane-way");
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new(ROOT, &scratch.0, &source);
    let compiled = [
        ("scripted::held", false, (true, false)),
        ("inner::held", false, (false, true)),
        ("twice::held", false, (true, true)),
        ("tests::gated", false, (false, true)),
        ("tests::free", false, (true, true)),
        ("tests::deeper::held", false, (true, false)),
        ("tests::deeper", true, (true, false)),
        ("inner", true, (false, true)),
        ("tests", true, (true, true)),
    ];
    for (test, module, expected) in compiled {
        let answer = both(|arch| root.lane_compiles(test, arch, module));
        assert_eq!(answer, expected, "{test}");
    }
}

#[test]
fn a_name_no_scope_declares_and_a_cfg_no_table_weighs_are_two_kinds_of_fault() {
    let scratch = planted("lane-kinds");
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new(ROOT, &scratch.0, &source);
    let scopeless = [
        (
            "ghost::held",
            false,
            "the module path 'ghost' resolves to 0 module scopes",
        ),
        (
            "split::held",
            false,
            "the module path 'split' resolves to 2 module scopes",
        ),
        (
            "tests::absent",
            false,
            "tests declares no fn absent for tests::absent",
        ),
        (
            "tests::method_alone",
            false,
            "tests declares no fn method_alone for tests::method_alone",
        ),
        (
            "nowhere::held",
            false,
            "the crate root declares no mod nowhere for nowhere::held",
        ),
        (
            "tests::free",
            true,
            "tests declares no mod free for tests::free",
        ),
        ("", false, "the crate root declares no fn  for "),
    ];
    for (test, module, reason) in scopeless {
        let fault = root.lane_compiles(test, Arch::Aarch64, module).unwrap_err();
        assert_eq!(told(&fault).1, reason, "{test}");
        assert!(no_scope(&fault) && !unweighed(&fault), "{test}");
    }
    let unweighable = [
        (
            "tests::wide",
            "cfg(feature = \"wide\") names feature, which the workspace lane's build declares no value for",
        ),
        (
            "tests::applied",
            "an attribute that is no cfg names target_arch: #[cfg_attr(test, cfg(target_arch = \"x86_64\"))] #[test]",
        ),
    ];
    for (test, reason) in unweighable {
        let fault = root.lane_compiles(test, Arch::X86_64, false).unwrap_err();
        assert_eq!(told(&fault).1, reason, "{test}");
        assert!(unweighed(&fault) && !no_scope(&fault), "{test}");
    }
}

const LISTED: &str = "\
mod alpha {
    mod empty {}
    #[cfg(any())]
    #[test]
    fn never() {}
    fn helper() {}
    #[cfg(feature = \"wide\")]
    #[test]
    fn wide() {}
    #[cfg(target_arch = \"aarch64\")]
    #[test]
    fn arm() {}
    mod nested;
    #[test]
    fn late() {}
}
#[cfg(target_arch = \"x86_64\")]
mod gated {
    #[test]
    fn only() {}
}
mod bare {
    macro_tests! { fn generated() {} }
}
mod below {
    mod nested;
}
";

#[test]
fn a_witness_is_the_first_test_the_build_compiles_and_a_listing_names_each_once() {
    let scratch = Scratch::new("lane-listing");
    std::fs::create_dir(scratch.0.join("alpha")).unwrap();
    std::fs::create_dir(scratch.0.join("below")).unwrap();
    written(
        &scratch,
        &[
            ("alpha/nested.rs", b"#[test]\nfn deep() {}\n"),
            ("below/nested.rs", b"#[test]\nfn deep() {}\n"),
        ],
    );
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new(LISTED, &scratch.0, &source);
    let name = |test: &str| Some(test.to_owned());
    let witness = |module: &str| both(|arch| root.lane_witness(module, arch));
    assert_eq!(witness("alpha"), (name("alpha::late"), name("alpha::arm")));
    assert_eq!(witness("gated"), (name("gated::only"), None));
    let deep = name("below::nested::deep");
    assert_eq!(witness("below"), (deep.clone(), deep));
    assert_eq!(witness("bare"), (None, None));
    assert_eq!(witness("absent"), (None, None));
    let tests = ["alpha::late", "gated::only", "alpha::arm"];
    let modules = ["alpha", "gated", "bare"];
    let listing = |tests: &[&str], modules: &[&str], unbuilt: &[&str], arch| {
        root.lane_listing(tests, modules, unbuilt, arch)
    };
    assert_eq!(
        listing(&tests, &modules, &[], Arch::X86_64).unwrap(),
        ["alpha::late", "gated::only"]
    );
    assert_eq!(
        listing(&tests, &modules, &["gated"], Arch::Aarch64).unwrap(),
        ["alpha::late", "alpha::arm"]
    );
    assert_eq!(
        listing(&[], &["below"], &["gated", "alpha"], Arch::X86_64).unwrap(),
        ["below::nested::deep", "gated::only", "alpha::late"]
    );
    let fault = listing(&tests, &modules, &["bare"], Arch::Aarch64).unwrap_err();
    assert!(unweighed(&fault));
    assert_eq!(
        told(&fault).1,
        "the build for aarch64 compiles the module bare, declared unbuilt for it, and the reader finds no test under it: gate the module, since a test a macro declares is not read"
    );
    let ignored = ["alpha::arm", "alpha::late", "gated::only"];
    assert_eq!(
        both(|arch| root.lane_ignores(&ignored, arch)),
        (
            vec!["alpha::late".to_owned(), "gated::only".to_owned()],
            vec!["alpha::arm".to_owned(), "alpha::late".to_owned()]
        )
    );
    let fault = root
        .lane_ignores(&["alpha::missing"], Arch::X86_64)
        .unwrap_err();
    assert!(no_scope(&fault));
    let fault = listing(&["alpha::wide"], &[], &[], Arch::X86_64).unwrap_err();
    assert!(unweighed(&fault));
}

#[test]
fn two_files_of_one_text_resolve_their_modules_under_their_own_directories() {
    let scratch = Scratch::new("lane-shared-text");
    for directory in ["left", "right"] {
        std::fs::create_dir(scratch.0.join(directory)).unwrap();
    }
    written(
        &scratch,
        &[
            ("left.rs", b"mod child;\n"),
            ("right.rs", b"mod child;\n"),
            ("left/child.rs", b"#[test]\nfn on_the_left() {}\n"),
            (
                "right/child.rs",
                b"#![cfg(target_arch = \"aarch64\")]\n#[test]\nfn on_the_right() {}\n",
            ),
        ],
    );
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new("mod left;\nmod right;\n", &scratch.0, &source);
    let compiles = |test: &str| both(|arch| root.lane_compiles(test, arch, false));
    assert_eq!(compiles("left::child::on_the_left"), (true, true));
    assert_eq!(compiles("right::child::on_the_right"), (false, true));
    let fault = root
        .lane_compiles("right::child::on_the_left", Arch::Aarch64, false)
        .unwrap_err();
    assert!(no_scope(&fault), "{fault}");
}

#[test]
fn a_module_file_the_walk_cannot_read_is_a_fault_of_neither_kind() {
    let scratch = Scratch::new("lane-faults");
    written(
        &scratch,
        &[
            ("broken.rs", b"#[test]\nfn held() {}\n\xff\xfe"),
            (
                "open.rs",
                b"fn early() {}\n/* never closes\n#[test]\nfn hidden() {}\n",
            ),
        ],
    );
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new("mod broken;\nmod open;\n", &scratch.0, &source);
    let neither = |fault: &Fault| !unweighed(fault) && !no_scope(fault);
    let fault = root
        .lane_compiles("broken::held", Arch::X86_64, false)
        .unwrap_err();
    assert!(neither(&fault), "{fault}");
    let reason = fault.reason().to_str().unwrap();
    assert!(reason.contains("broken.rs"), "{fault}");
    let fault = root.lane_witness("broken", Arch::X86_64).unwrap_err();
    assert!(neither(&fault), "{fault}");
    for read in [
        root.lane_compiles("open::hidden", Arch::Aarch64, false)
            .map(|_| ()),
        root.lane_witness("open", Arch::Aarch64).map(|_| ()),
        root.lane_listing(&[], &["open"], &[], Arch::Aarch64)
            .map(|_| ()),
    ] {
        let fault = read.unwrap_err();
        assert_eq!(
            told(&fault),
            ("Crash", "open:2 opens a block comment that never closes")
        );
    }
}

#[test]
fn a_module_tree_that_includes_itself_ends_at_a_bound() {
    let scratch = Scratch::new("lane-bounds");
    written(
        &scratch,
        &[
            ("chain.rs", b"#[path = \"chain.rs\"]\nmod chain;\n"),
            (
                "fork.rs",
                b"#[path = \"fork.rs\"]\nmod left;\n#[path = \"fork.rs\"]\nmod right;\n",
            ),
        ],
    );
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new("mod chain;\nmod fork;\n", &scratch.0, &source);
    let fault = root.lane_witness("chain", Arch::X86_64).unwrap_err();
    assert!(!unweighed(&fault) && !no_scope(&fault), "{fault}");
    let reason = fault.reason().to_str().unwrap();
    assert!(
        reason.contains("module path reaches the depth limit of 128"),
        "{reason}"
    );
    let fault = root.witness_within("fork", Arch::X86_64, 7).unwrap_err();
    assert_eq!(
        told(&fault),
        ("Crash", "the module fork holds more than 7 module scopes")
    );
    // Each scope of the fork declares two modules. A path is charged where it is enqueued, so
    // the search stops at the scope whose module would be the eighth path: it has read four
    // scopes and holds seven paths, where a charge at the dequeue reads seven and holds fifteen.
    let forked = LaneRoot::new("mod fork;\n", &scratch.0, &source);
    assert!(forked.witness_within("fork", Arch::X86_64, 7).is_err());
    assert_eq!(forked.lookups(), 4);
    let nested = LaneRoot::new("mod a {\nmod b {\nmod c {}\n}\n}\n", &scratch.0, &source);
    assert_eq!(nested.witness_within("a", Arch::X86_64, 4).unwrap(), None);
    assert!(nested.witness_within("a", Arch::X86_64, 3).is_err());
    // A chain whose paths number the bound is searched whole and in its order: the test of
    // its last scope is the witness, and one path fewer in the bound is the fault.
    let chain = "mod x {\nmod y {\n#[test]\nfn last() {}\n}\n}\n";
    let chained = LaneRoot::new(chain, &scratch.0, &source);
    let witness = chained.witness_within("x", Arch::X86_64, 2).unwrap();
    assert_eq!(witness.as_deref(), Some("x::y::last"));
    assert!(chained.witness_within("x", Arch::X86_64, 1).is_err());
}

/// The case prints one line and returns where `PATH` holds no `rustc`.
#[test]
fn the_lane_values_are_the_ones_rustc_prints_for_each_architecture() {
    let environ: Environ = std::env::vars_os().collect();
    for arch in Arch::LANE {
        let target = format!("{}-unknown-linux-gnu", arch.name());
        let started = spawned(
            OsStr::new("rustc"),
            &environ,
            Overlong::Refused,
            &mut |command| {
                command
                    .args(["--print", "cfg", "--target", &target])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                Ok(())
            },
        );
        let child = match started {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                println!("PATH holds no rustc: the lane values are not compared");
                return;
            }
            started => started.expect("rustc starts"),
        };
        let output = child.wait_with_output().expect("rustc ends");
        let printed = String::from_utf8(output.stdout).expect("rustc prints UTF-8");
        assert!(
            output.status.success(),
            "{target}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let values = |key: &str| -> BTreeSet<&str> {
            printed
                .lines()
                .filter_map(|line| line.split_once('='))
                .filter(|(name, _)| *name == key)
                .map(|(_, value)| value.trim_matches('"'))
                .collect()
        };
        assert_eq!(
            values("target_arch"),
            BTreeSet::from([arch.name()]),
            "{target}"
        );
        for (key, _) in LANE_VALUES {
            let held: BTreeSet<&str> = lane_values(key, arch).unwrap().into_iter().collect();
            assert_eq!(held, values(key), "{target}: {key}");
        }
        // The family's two options: rustc prints the one the target sets as a bare word.
        let bare: BTreeSet<&str> = printed.lines().filter(|line| !line.contains('=')).collect();
        for (option, held) in LANE_OPTIONS {
            if ["unix", "windows"].contains(&option) {
                assert_eq!(bare.contains(option), held, "{target}: {option}");
            }
        }
    }
    assert!(lane_values("target_arch", Arch::X86_64).is_none());
}

/// A build's options are derived from its target, its package and its mode. Every build of
/// the lanes is of the Unix family, the GNU environment and little-endian. `kani` is set by
/// the `kani` lane's build and unset by every other, and a package's sanitizer flag is set by
/// its build under address sanitizer and unset by its other builds, so the negation of an
/// inactive flag is compiled. An option no table holds, a feature or a flag of a command
/// line, stays undecided.
#[test]
fn a_build_decides_the_options_of_its_target_its_package_and_its_mode() {
    use super::lane::{Build, Mode};

    let compiles = |mode: Mode, attributes: &str| {
        let build = Build {
            arch: Arch::Aarch64,
            mode,
        };
        build.compiles("kestrike", attributes)
    };
    let modes = [Mode::Plain, Mode::Miri, Mode::Loom, Mode::Kani, Mode::Asan];
    for mode in modes {
        for (attributes, held) in [
            ("#![cfg(unix)]\n", true),
            ("#[cfg(windows)]\n", false),
            ("#[cfg(target_family = \"unix\")]\n", true),
            ("#[cfg(target_env = \"gnu\")]\n", true),
            ("#[cfg(target_env = \"musl\")]\n", false),
            ("#[cfg(target_endian = \"big\")]\n", false),
            ("#[cfg(target_vendor = \"unknown\")]\n", true),
        ] {
            assert_eq!(
                compiles(mode, attributes),
                Some(held),
                "{mode:?} {attributes}"
            );
        }
        let kani = mode == Mode::Kani;
        assert_eq!(
            compiles(mode, "#[cfg(not(kani))]\n"),
            Some(!kani),
            "{mode:?}"
        );
        let asan = mode == Mode::Asan;
        let flag = "#[cfg(not(kestrike_asan))]\n";
        assert_eq!(compiles(mode, flag), Some(!asan), "{mode:?}");
        for unknown in [
            "#[cfg(protocol_contract)]\n",
            "#[cfg(feature = \"wide\")]\n",
            "#[cfg(not(spdk_sys_asan))]\n",
            "#[cfg(target_feature = \"lse\")]\n",
        ] {
            assert_eq!(compiles(mode, unknown), None, "{mode:?} {unknown}");
        }
    }
}

/// Rust reads on through a lone carriage return inside a line comment, so `hidden` is comment
/// text.
#[test]
fn a_module_file_with_a_lone_carriage_return_is_refused_and_lists_no_test() {
    let scratch = Scratch::new("lane-lone-return");
    let commented: &[u8] = b"// note\r#[test]\rfn hidden() {}\n";
    written(
        &scratch,
        &[
            ("helper.rs", commented),
            ("moved.rs", commented),
            ("clean.rs", b"#[test]\r\nfn t() {}\r\n"),
        ],
    );
    let source = scratch.0.join("lib.rs");
    let text = "mod helper;\n#[path = \"moved.rs\"]\nmod placed;\nmod clean;\n";
    let root = LaneRoot::new(text, &scratch.0, &source);
    for (module, file) in [("helper", "helper.rs"), ("placed", "moved.rs")] {
        let Err(viewed) = root.scope_views(&[module], Arch::X86_64) else {
            panic!("{module} gives a scope");
        };
        let listed = root.lane_witness(module, Arch::X86_64).unwrap_err();
        for fault in [viewed, listed] {
            assert!(!unweighed(&fault) && !no_scope(&fault), "{fault}");
            let reason = fault.reason().to_str().unwrap();
            assert!(reason.contains(file), "{fault}");
            let words = "line 1: a carriage return with no line feed behind it";
            assert!(reason.starts_with(words), "{fault}");
        }
    }
    let clean = Some("clean::t".to_owned());
    assert_eq!(
        both(|arch| root.lane_witness("clean", arch)),
        (clean.clone(), clean)
    );
}

const LEAVES: &str = "\
mod tests {
    fn plain() {}
    #[cfg(target_arch = \"x86_64\")]
    fn twice() {}
    #[cfg(target_arch = \"aarch64\")]
    #[test]
    fn twice() {}
    #[doc = \"
    #[test]
    \"]
    fn quoted() {}
    #[allow(clippy::all, reason = \"[x]\")]
    #[test]
    fn marked() {}
}
";

/// libtest lists a function that carries `#[test]`. The function a test id names counts for an
/// architecture where one and the same declaration holds there and carries the attribute, whole
/// and direct: a function with no attribute, one whose only marker stands in a literal, and a
/// declaration that holds beside a marked one that does not are no test. A module's name counts
/// where a declaration holds, as before.
#[test]
fn a_function_leaf_counts_where_the_declaration_that_holds_carries_the_test_attribute() {
    let scratch = Scratch::new("lane-leaves");
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new(LEAVES, &scratch.0, &source);
    let compiled = [
        ("tests::plain", false, (false, false)),
        ("tests::twice", false, (false, true)),
        ("tests::quoted", false, (false, false)),
        ("tests::marked", false, (true, true)),
        ("tests", true, (true, true)),
    ];
    for (test, module, expected) in compiled {
        let answer = both(|arch| root.lane_compiles(test, arch, module));
        assert_eq!(answer, expected, "{test}");
    }
    let listed = both(|arch| root.lane_listing(&["tests::twice", "tests::marked"], &[], &[], arch));
    assert_eq!(listed.0, ["tests::marked"]);
    assert_eq!(listed.1, ["tests::twice", "tests::marked"]);
}

/// A file's name gates nothing. The text of a `cfg` attribute inside a direct `path` literal
/// opens no predicate, so the module stays in both builds, and a `cfg` beside the attribute is
/// weighed on its own text. A module whose file is so named compiles its test on each
/// architecture.
#[test]
fn a_path_literal_that_spells_a_cfg_attribute_opens_no_predicate() {
    let holds = |text: &str| both(|arch| attributes_hold(text, arch));
    assert_eq!(holds("#[path = \"#[cfg(any())].rs\"]\n"), (true, true));
    let raw = "#[path = r#\"#![cfg(target_arch = \"mips\")]\"#]\n";
    assert_eq!(holds(raw), (true, true));
    let beside = "#[path = \"#[cfg(any())].rs\"]\n#[cfg(target_arch = \"x86_64\")]\n";
    assert_eq!(holds(beside), (true, false));
    assert_eq!(
        holds("#[cfg(any())]\n#[path = \"plain.rs\"]\n"),
        (false, false)
    );
    let scratch = Scratch::new("lane-path-cfg");
    written(
        &scratch,
        &[("#[cfg(any())].rs", b"#[test]\nfn held() {}\n")],
    );
    let source = scratch.0.join("lib.rs");
    let text = "#[path = \"#[cfg(any())].rs\"]\nmod named;\n";
    let root = LaneRoot::new(text, &scratch.0, &source);
    let compiled = both(|arch| root.lane_compiles("named::held", arch, false));
    assert_eq!(compiled, (true, true));
}

const SPELLED: &str = "\
mod r#probe {
    #[test]
    fn r#runs() {}
    #[test]
    fn r#type() {}
    mod r#below {
        #[test]
        fn held() {}
    }
}
";

/// libtest lists `fn r#runs` below `mod r#probe` as `probe::runs`, and keeps `r#` ahead of a
/// keyword. The lane's reader finds a declaration under the one name libtest prints for it,
/// through a module and an inline module a raw identifier names, and under no second
/// spelling: the name as the source writes it leads to no scope.
#[test]
fn the_lane_s_reader_finds_a_declaration_under_the_name_libtest_lists_alone() {
    let scratch = Scratch::new("lane-spelled");
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new(SPELLED, &scratch.0, &source);
    for (test, module) in [
        ("probe::runs", false),
        ("probe::r#type", false),
        ("probe::below::held", false),
        ("probe::below", true),
    ] {
        let answer = both(|arch| root.lane_compiles(test, arch, module));
        assert_eq!(answer, (true, true), "{test}");
    }
    for test in [
        "r#probe::runs",
        "probe::r#runs",
        "probe::type",
        "probe::r#below::held",
    ] {
        let fault = root.lane_compiles(test, Arch::Aarch64, false).unwrap_err();
        assert!(no_scope(&fault), "{test}: {fault}");
    }
    let witness = both(|arch| root.lane_witness("probe", arch));
    let first = Some("probe::runs".to_owned());
    assert_eq!(witness, (first.clone(), first));
    let below = both(|arch| root.lane_witness("probe::below", arch));
    let held = Some("probe::below::held".to_owned());
    assert_eq!(below, (held.clone(), held));
}

const DIVIDED: &str = "\
#[cfg(target_arch = \"x86_64\")]
#[path = \"returned.rs\"]
mod twice;
#[cfg(target_arch = \"aarch64\")]
#[path = \"clean.rs\"]
mod twice;
#[cfg(target_arch = \"x86_64\")]
#[path = \"left.rs\"]
mod split;
#[cfg(target_arch = \"aarch64\")]
#[path = \"clean.rs\"]
mod split;
";

/// One build selects each module on the way. Two declarations of one name that the two
/// architectures divide lead to one scope each: the file that only the other build reads is
/// not opened, so its fault ends no listing of this build, and two files of two texts are one
/// scope for each architecture. The build whose own file holds a lone carriage return still
/// ends with that file's fault.
#[test]
fn a_module_edge_is_weighed_for_the_architecture_ahead_of_opening_its_file() {
    let scratch = Scratch::new("lane-divided");
    written(
        &scratch,
        &[
            ("returned.rs", b"// note\r#[test]\nfn held() {}\n"),
            ("clean.rs", b"#[test]\nfn held() {}\n"),
            ("left.rs", b"#[test]\nfn held() {}\n// left\n"),
        ],
    );
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new(DIVIDED, &scratch.0, &source);
    let compiled = root.lane_compiles("twice::held", Arch::Aarch64, false);
    assert_eq!(compiled, Ok(true));
    let fault = root.lane_compiles("twice::held", Arch::X86_64, false);
    let fault = fault.unwrap_err();
    assert!(!unweighed(&fault) && !no_scope(&fault), "{fault}");
    assert!(fault.reason().to_str().unwrap().contains("returned.rs"));
    let split = both(|arch| root.lane_compiles("split::held", arch, false));
    assert_eq!(split, (true, true));
    let witness = both(|arch| root.lane_witness("split", arch));
    let held = Some("split::held".to_owned());
    assert_eq!(witness, (held.clone(), held));
}

/// The `loom` lane builds its tests with `--release`, whose profile leaves debug assertions
/// off: a function under `cfg(not(debug_assertions))` stands in that lane's build and in no
/// build of the workspace lane, and a function under `cfg(debug_assertions)` the other way
/// round. The builds under Miri and under address sanitizer keep the option on, as the
/// workspace lane's does.
#[test]
fn the_loom_lane_s_build_holds_no_debug_assertions() {
    use super::lane::{Build, Mode};

    let compiles = |mode: Mode, attributes: &str| {
        Arch::LANE.map(|arch| Build { arch, mode }.compiles("kestrike", attributes))
    };
    let off = "#[cfg(not(debug_assertions))]\n";
    let on = "#[cfg(all(test, debug_assertions))]\n";
    assert_eq!(compiles(Mode::Loom, off), [Some(true); 2]);
    assert_eq!(compiles(Mode::Loom, on), [Some(false); 2]);
    for mode in [Mode::Plain, Mode::Miri, Mode::Asan] {
        assert_eq!(compiles(mode, off), [Some(false); 2], "{mode:?}");
        assert_eq!(compiles(mode, on), [Some(true); 2], "{mode:?}");
    }
}

/// A package's build script sets that package's sanitizer flag for a build under address
/// sanitizer, and the build of another package sets none of it. The `asan` lane's build of a
/// package holds the package's own flag; the other package's flag is a condition its tables
/// give no answer for, which is no answer of `true`. Each flag of the table is the one its
/// package's build script in this checkout writes.
#[test]
fn a_sanitizer_flag_is_held_by_the_build_of_the_package_that_sets_it() {
    use super::lane::{Build, Mode, SANITIZED};

    let asan = Build {
        arch: Arch::X86_64,
        mode: Mode::Asan,
    };
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (package, flag) in SANITIZED {
        let own = format!("#[cfg({flag})]\n");
        assert_eq!(asan.compiles(package, &own), Some(true), "{package}");
        for (other, foreign) in SANITIZED {
            if other != package {
                let gate = format!("#[cfg({foreign})]\n");
                assert_eq!(asan.compiles(package, &gate), None, "{package}: {foreign}");
            }
        }
        let script = top.join("crates").join(package).join("build.rs");
        let script = std::fs::read_to_string(script).expect(package);
        let written = format!("println!(\"cargo::rustc-cfg={flag}\")");
        assert!(script.contains(&written), "{package}: {written}");
    }
    assert_eq!(asan.compiles("another", "#[cfg(kestrike_asan)]\n"), None);
}

/// A module declared twice with one text, a module declared once, and a module that two
/// exclusive gates declare once for each architecture.
const INSTANCES: &str = concat!(
    "mod pair {\n    #[test]\n    fn t() {\n        same()\n    }\n}\n",
    "mod pair {\n    #[test]\n    fn t() {\n        same()\n    }\n}\n\n",
    "mod single {\n    #[test]\n    fn t() {\n        only()\n    }\n}\n\n",
    "#[cfg(target_arch = \"x86_64\")]\nmod either {\n    #[test]\n    fn t() {\n",
    "        same()\n    }\n}\n",
    "#[cfg(target_arch = \"aarch64\")]\nmod either {\n    #[test]\n    fn t() {\n",
    "        same()\n    }\n}\n",
);

/// One build holds one module of a name. Two declarations of a module that one build
/// compiles are two scopes, with one text as with two, and the path that reaches them names
/// no scope. A module declared once is read, and so is a module that two exclusive gates
/// declare once for each architecture, with one text.
#[test]
fn two_declarations_of_a_module_that_one_build_compiles_are_two_scopes_of_one_text() {
    let scratch = Scratch::new("lane-instances");
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new(INSTANCES, &scratch.0, &source);
    for arch in Arch::LANE {
        let fault = root.lane_compiles("pair::t", arch, false).unwrap_err();
        let twice = "the module path 'pair' resolves to 2 module scopes";
        assert_eq!(told(&fault), ("LookupError", twice));
        assert!(no_scope(&fault));
    }
    for test in ["single::t", "either::t"] {
        let compiled = both(|arch| root.lane_compiles(test, arch, false));
        assert_eq!(compiled, (true, true), "{test}");
    }
}

/// The answers of the listing's gate and of the admission's gate for one run of attributes
/// in the workspace lane's build on each architecture: the listing's fault and the
/// admission's undecided run both read `None`.
fn weighed_by_both(run: &str) -> [(Option<bool>, Option<bool>); 2] {
    use super::lane::{Build, Mode};

    Arch::LANE.map(|arch| {
        let listed = attributes_hold(run, arch);
        if let Err(fault) = &listed {
            assert!(unweighed(fault), "{run}: {fault}");
        }
        let mode = Mode::Plain;
        let admitted = Build { arch, mode }.compiles("kept-threads", run);
        (listed.ok(), admitted)
    })
}

/// The listing's gate and the admission's gate weigh one run of attributes alike. A direct
/// `cfg` is found on the tokens of the run, so the text of one inside a quoted value or a
/// comment opens no predicate and a parenthesis inside a value closes none. A predicate is
/// read with each comment blank and each value kept. A part that decides a predicate
/// decides it for both, whatever an option with no value would add, and a predicate such
/// an option leaves open is no answer of either. The gate of the `child` module in the
/// library of `kept-threads`, which names a feature behind `test`, holds for both, and the
/// listing reader compiles that module on each architecture.
#[test]
fn the_listing_and_the_admission_weigh_a_direct_cfg_alike() {
    let alike = |run: &str, x86_64: Option<bool>, aarch64: Option<bool>| {
        let expected = [(x86_64, x86_64), (aarch64, aarch64)];
        assert_eq!(weighed_by_both(run), expected, "{run}");
    };
    let held = Some(true);
    alike("#[cfg(any(test, feature = \"child\"))]\n", held, held);
    alike("#[cfg(all(test, /* a note ) */ unix))]\n", held, held);
    alike("#[cfg(all(test, // a note )\n    unix))]\n", held, held);
    let quoted = "#[cfg(any(test, target_os = \"#[cfg(any())]\"))]\n";
    alike(quoted, held, held);
    alike("#[cfg(not(target_os = \")\"))]\n#[test]\n", held, held);
    alike(
        "# [ cfg ( not ( test ) ) ]\n#[test]\n",
        Some(false),
        Some(false),
    );
    let open = "#[cfg(all(target_arch = \"x86_64\", feature = \"wide\"))]\n";
    alike(open, None, Some(false));
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let directory = top.join("crates/kept-threads/src");
    let source = directory.join("lib.rs");
    let library = std::fs::read_to_string(&source).expect("the library of kept-threads");
    let header = library.find("pub mod child;").expect("its child module");
    let gate = library[..header]
        .rfind("#[cfg(")
        .expect("the module's gate");
    assert!(library[gate..header].contains("feature = \"child\""));
    alike(&library[gate..header], held, held);
    let root = LaneRoot::new(&library, &directory, &source);
    let compiled = both(|arch| root.lane_compiles("child", arch, true));
    assert_eq!(compiled, (true, true));
}

/// U+200E and U+200F are white space to the Rust lexer and to no pattern of the two gates.
/// A run that names a `cfg` and holds one of them in its code is read by neither gate: the
/// listing's is a fault that names the marks and the admission's gives no answer, where a
/// mark between the tokens of a `cfg` would hide the gate from both. A mark inside a
/// literal or a comment of a run is no code, and the run is weighed as it is without it.
#[test]
fn a_run_with_a_lexer_s_mark_in_its_code_is_read_by_neither_gate() {
    for mark in ['\u{200e}', '\u{200f}'] {
        for run in [
            format!("#[cfg{mark}(any())]\n#[test]\n"),
            format!("#[cfg_attr{mark}(test, cfg{mark}(any()))]\n"),
            format!("#!{mark}[cfg(any())]\n"),
        ] {
            assert_eq!(weighed_by_both(&run), [(None, None); 2], "{run:?}");
            let fault = attributes_hold(&run, Arch::X86_64).unwrap_err();
            let marked = "an attribute holds U+200E or U+200F between its tokens: ";
            assert!(told(&fault).1.starts_with(marked), "{fault}");
        }
        let held = format!("#[doc = \"{mark}\"] // {mark}\n#[cfg(test)]\n");
        assert_eq!(weighed_by_both(&held), [(Some(true), Some(true)); 2]);
        let out = format!("#[doc = \"{mark}\"] /* {mark} */\n#[cfg(any())]\n");
        assert_eq!(weighed_by_both(&out), [(Some(false), Some(false)); 2]);
    }
}

/// Declarations in the forms the control-text reader refuses, and three it reads: a gate at
/// the end of the line of code ahead of a function's run, a gate written with a blank
/// behind its `#` above a function's run and above a module's header, two bodies that open
/// with an inner attribute, a module whose inner gate shares the line of its brace, an
/// attribute that spans lines, a run behind another item's packed attribute, and an outer
/// attribute on a later statement of a body.
const UNOWNED: &str = concat!(
    "struct Before; #[cfg(any())]\n#[test]\nfn trailing() {\n    gated()\n}\n\n",
    "# [cfg(any())]\n#[test]\nfn spaced() {\n    gated()\n}\n\n",
    "# [cfg(any())]\nmod apart {\n    #[test]\n    fn t() {}\n}\n\n",
    "#[test]\nfn opened() {\n    #![cfg(any())]\n    inner()\n}\n\n",
    "#[test]\nfn noted() { // note\n    # ! [cfg(any())]\n    inner()\n}\n\n",
    "mod headed { # ! [cfg(any())]\n    #[test]\n    fn t() {}\n}\n\n",
    "#[test]\n#[cfg_attr(\n    feature = \"x\",\n    ignore\n)]\nfn spanning() {\n    live()\n}\n\n",
    "#[allow(dead_code)] struct Packed;\n#[test]\nfn after() {\n    live()\n}\n\n",
    "#[test]\nfn later() {\n    let x = 1;\n    #[allow(unused)]\n    let y = x;\n}\n",
);

/// One item owns one whole run of attributes, in the listing as in the control-text reader.
/// A declaration with an attribute directly ahead of its attribute lines, on a line that is
/// none of them, and a function whose body opens with an inner attribute are a fault of the
/// listing, where it read the lines it knew and lost the gate. A module whose inner gate
/// stands on the line of its brace, with blanks between its tokens, is weighed and left out.
/// An attribute that spans lines, a run behind another item's packed attribute and an outer
/// attribute on a later statement of a body leave their functions listed.
#[test]
fn the_listing_takes_no_answer_from_a_run_or_a_body_it_does_not_read_whole() {
    let scratch = Scratch::new("lane-unowned");
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new(UNOWNED, &scratch.0, &source);
    let run = "behind an attribute on a line that is no line of its run of attributes";
    let body = "with a body that opens with an inner attribute";
    for (test, declared, clause) in [
        ("trailing", "fn trailing", run),
        ("spaced", "fn spaced", run),
        ("apart::t", "mod apart", run),
        ("opened", "fn opened", body),
        ("noted", "fn noted", body),
    ] {
        for arch in Arch::LANE {
            let fault = root.lane_compiles(test, arch, false).unwrap_err();
            assert!(unweighed(&fault) && !no_scope(&fault), "{test}: {fault}");
            let head = format!("the crate root declares the {declared} for {test} {clause}");
            assert!(told(&fault).1.starts_with(&head), "{test}: {fault}");
        }
    }
    let headed = both(|arch| root.lane_compiles("headed::t", arch, false));
    assert_eq!(headed, (false, false));
    for test in ["spanning", "after", "later"] {
        let compiled = both(|arch| root.lane_compiles(test, arch, false));
        assert_eq!(compiled, (true, true), "{test}");
    }
}

#[test]
fn the_measure_feature_reads_false_and_its_gate_holds_in_the_test_build() {
    assert_eq!(
        both(|arch| cfg_holds("any(test, feature = \"measure\")", arch)),
        (true, true)
    );
    assert_eq!(
        both(|arch| cfg_holds("feature = \"measure\"", arch)),
        (false, false)
    );
    assert_eq!(
        both(|arch| cfg_holds("not(any(test, feature = \"measure\"))", arch)),
        (false, false)
    );
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let read = |path: std::path::PathBuf| std::fs::read_to_string(path).unwrap();
    let mut manifests = vec![("Cargo.toml".to_owned(), read(crates.join("../Cargo.toml")))];
    for entry in std::fs::read_dir(&crates).unwrap() {
        let path = entry.unwrap().path().join("Cargo.toml");
        if path.is_file() {
            let member = path.parent().and_then(|member| member.file_name());
            let member = member.and_then(OsStr::to_str).expect("a member's name");
            manifests.push((format!("crates/{member}/Cargo.toml"), read(path)));
        }
    }
    let own = manifests.iter().find(|(name, _)| name == OWN);
    let (_, own) = own.expect("the kestrike manifest");
    let declared = feature_table(&toml::de::DeTable::parse(own).unwrap().into_inner());
    for feature in LANE_FEATURES_OFF {
        assert!(declared.contains_key(feature), "{feature}");
    }
    assert!(manifests.len() > 8, "{}", manifests.len());
    assert_eq!(turned_on(&manifests), Vec::<String>::new());
    let lock = read(crates.join("../Cargo.lock"));
    assert_eq!(unread_packages(&lock, &manifests), Vec::<String>::new());
}

fn unread_packages(lock: &str, manifests: &[(String, String)]) -> Vec<String> {
    let name = |package: &toml::de::DeTable<'_>| match package.get("name")?.get_ref() {
        toml::de::DeValue::String(name) => Some(name.to_string()),
        _ => None,
    };
    let read: BTreeSet<String> = manifests
        .iter()
        .filter_map(|(path, text)| {
            let document = toml::de::DeTable::parse(text).expect(path).into_inner();
            name(table(Some(&document), "package")?)
        })
        .collect();
    let document = toml::de::DeTable::parse(lock)
        .expect("the lock file")
        .into_inner();
    let Some(toml::de::DeValue::Array(packages)) =
        document.get("package").map(|value| value.get_ref())
    else {
        panic!("the lock file holds no package")
    };
    let mut local: Vec<String> = packages
        .iter()
        .filter_map(|package| match package.get_ref() {
            toml::de::DeValue::Table(package) if package.get("source").is_none() => name(package),
            _ => None,
        })
        .collect();
    local.sort();
    let mut unread: Vec<String> = local
        .iter()
        .filter(|name| !read.contains(*name))
        .cloned()
        .collect();
    unread.dedup();
    let mut twice: Vec<&String> = local
        .windows(2)
        .filter(|pair| pair[0] == pair[1])
        .map(|pair| &pair[0])
        .collect();
    twice.dedup();
    unread.extend(
        twice.into_iter().map(|name| {
            format!("{name}: two packages of the lock file with no source hold the name")
        }),
    );
    for (path, text) in manifests.iter().filter(|(path, _)| path == "Cargo.toml") {
        let document = toml::de::DeTable::parse(text).expect(path).into_inner();
        let workspace = table(Some(&document), "workspace");
        if workspace.is_some_and(|workspace| workspace.get("exclude").is_some()) {
            unread.push(format!(
                "{path}: workspace.exclude leaves a manifest out of the workspace"
            ));
        }
    }
    unread
}

#[test]
fn a_path_package_of_the_lock_file_with_no_manifest_among_those_read_is_named() {
    let manifest = |name: &str| {
        let text = format!("[package]\nname = \"{name}\"\n");
        (format!("crates/{name}/Cargo.toml"), text)
    };
    let root = (
        "Cargo.toml".to_owned(),
        "[workspace]\nmembers = [\"crates/*\"]\n".to_owned(),
    );
    let lock = concat!(
        "version = 4\n\n",
        "[[package]]\nname = \"helper\"\nversion = \"0.1.0\"\n\n",
        "[[package]]\nname = \"kestrike\"\nversion = \"0.1.0\"\ndependencies = [\n \"helper\",\n \"serde\",\n]\n\n",
        "[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n",
    );
    let read = [root.clone(), manifest("kestrike")];
    assert_eq!(unread_packages(lock, &read), ["helper"]);
    let whole = [root, manifest("kestrike"), manifest("helper")];
    assert_eq!(unread_packages(lock, &whole), Vec::<String>::new());
}

#[test]
fn a_name_that_two_path_packages_hold_and_a_root_exclude_are_named() {
    let manifest = |name: &str| {
        let text = format!("[package]\nname = \"{name}\"\n");
        (format!("crates/{name}/Cargo.toml"), text)
    };
    let root = |workspace: &str| ("Cargo.toml".to_owned(), workspace.to_owned());
    let members = "[workspace]\nmembers = [\"crates/*\"]\n";
    let package = |name: &str, version: &str| {
        format!("[[package]]\nname = \"{name}\"\nversion = \"{version}\"\n\n")
    };
    let once = [package("helper", "0.1.0"), package("kestrike", "0.1.0")].concat();
    let twice = [package("helper", "0.2.0"), once.clone()].concat();
    let read = [root(members), manifest("kestrike"), manifest("helper")];
    assert_eq!(unread_packages(&once, &read), Vec::<String>::new());
    assert_eq!(
        unread_packages(&twice, &read),
        ["helper: two packages of the lock file with no source hold the name"]
    );
    let excluding = format!("{members}exclude = [\"crates/helper\"]\n");
    let read = [root(&excluding), manifest("kestrike"), manifest("helper")];
    assert_eq!(
        unread_packages(&once, &read),
        ["Cargo.toml: workspace.exclude leaves a manifest out of the workspace"]
    );
}

const OWN: &str = "crates/kestrike/Cargo.toml";
const PACKAGE: &str = "kestrike";

/// `strings` returns each string of the array `value`, and an empty list for a missing member.
fn strings(value: Option<&toml::Spanned<toml::de::DeValue<'_>>>) -> Vec<String> {
    let Some(value) = value else {
        return Vec::new();
    };
    let toml::de::DeValue::Array(items) = value.get_ref() else {
        panic!("a list of features is an array, not {:?}", value.get_ref())
    };
    let name = |item: &toml::Spanned<toml::de::DeValue<'_>>| match item.get_ref() {
        toml::de::DeValue::String(name) => name.to_string(),
        other => panic!("a feature is a string, not {other:?}"),
    };
    items.iter().map(name).collect()
}

fn table<'a, 'i>(
    holder: Option<&'a toml::de::DeTable<'i>>,
    name: &str,
) -> Option<&'a toml::de::DeTable<'i>> {
    match holder?.get(name)?.get_ref() {
        toml::de::DeValue::Table(table) => Some(table),
        _ => None,
    }
}

/// `feature_table` maps each feature of the manifest `document` to the entries its line lists.
fn feature_table(
    document: &toml::de::DeTable<'_>,
) -> std::collections::BTreeMap<String, Vec<String>> {
    let features = table(Some(document), "features");
    let entries = features.into_iter().flat_map(|features| features.iter());
    entries
        .map(|(name, listed)| (name.get_ref().to_string(), strings(Some(listed))))
        .collect()
}

/// `enabled` returns the features that `asked` turn on under `table`: `asked` and each feature
/// that an enabled feature lists, to a fixed point. An entry `dep:key`, `key/feature` or
/// `key?/feature` names no feature of the table.
fn enabled(
    table: &std::collections::BTreeMap<String, Vec<String>>,
    asked: Vec<String>,
) -> BTreeSet<String> {
    let (mut on, mut pending) = (BTreeSet::new(), asked);
    while let Some(entry) = pending.pop() {
        if !entry.contains('/') && !entry.starts_with("dep:") && on.insert(entry.clone()) {
            pending.extend(table.get(&entry).into_iter().flatten().cloned());
        }
    }
    on
}

/// `names_package` is true for a dependency entry that names `kestrike`: by its `package`, by
/// its key, or by `workspace = true` under a key of `aliases`, the keys that the root's
/// `[workspace.dependencies]` binds to the package.
fn names_package(
    key: &str,
    spec: Option<&toml::de::DeTable<'_>>,
    aliases: &BTreeSet<String>,
) -> bool {
    let field = |name: &str| {
        spec.and_then(|spec| spec.get(name))
            .map(toml::Spanned::get_ref)
    };
    match field("package") {
        Some(toml::de::DeValue::String(package)) => package.as_ref() == PACKAGE,
        _ if key == PACKAGE => true,
        _ => {
            matches!(field("workspace"), Some(toml::de::DeValue::Boolean(true)))
                && aliases.contains(key)
        }
    }
}

/// `turned_on` lists each place of `manifests` that asks `kestrike` for a feature of
/// [`LANE_FEATURES_OFF`], as `<manifest>: <place> turns on <feature>`. The places are the
/// package's own `default`, each dependency entry on the package in a manifest's dependency
/// tables, target-specific and workspace tables included, and each entry `<key>/<feature>` or
/// `<key>?/<feature>` of any feature of a manifest, where `<key>` is the key of such a dependency
/// entry. An entry that inherits a key from the root's `[workspace.dependencies]` names the
/// package that table gives the key. Each list of features is closed over the features that an
/// enabled feature of `kestrike` lists. The reader reports a request wherever a manifest writes
/// one and resolves no build: a request behind a feature that no build enables is reported too.
fn turned_on(manifests: &[(String, String)]) -> Vec<String> {
    let parsed: Vec<(&str, toml::de::DeTable<'_>)> = manifests
        .iter()
        .map(|(name, text)| {
            let document = toml::de::DeTable::parse(text);
            (name.as_str(), document.expect(name).into_inner())
        })
        .collect();
    let own = parsed.iter().find(|(name, _)| *name == OWN);
    let package = feature_table(&own.expect("the kestrike manifest").1);
    let off = |asked: Vec<String>| -> Vec<String> {
        let on = enabled(&package, asked);
        let held = LANE_FEATURES_OFF.iter().filter(|name| on.contains(**name));
        held.map(|name| (*name).to_owned()).collect()
    };
    let none = BTreeSet::new();
    let root = parsed.iter().find(|(name, _)| *name == "Cargo.toml");
    let templates =
        root.and_then(|(_, root)| table(table(Some(root), "workspace"), "dependencies"));
    let aliases: BTreeSet<String> = (templates.into_iter())
        .flat_map(|templates| templates.iter())
        .filter(|(key, spec)| {
            let spec = match spec.get_ref() {
                toml::de::DeValue::Table(spec) => Some(spec),
                _ => None,
            };
            names_package(key.get_ref(), spec, &none)
        })
        .map(|(key, _)| key.get_ref().to_string())
        .collect();
    let mut found = Vec::new();
    for (name, document) in &parsed {
        let mut told = |place: String, asked: Vec<String>| {
            let turned = off(asked).into_iter();
            found.extend(turned.map(|feature| format!("{name}: {place} turns on {feature}")));
        };
        if *name == OWN {
            told("default".to_owned(), vec!["default".to_owned()]);
        }
        let mut holders = vec![
            (String::new(), Some(document)),
            ("workspace.".to_owned(), table(Some(document), "workspace")),
        ];
        let targets = table(Some(document), "target");
        for (target, _) in targets.into_iter().flat_map(|targets| targets.iter()) {
            let target = target.get_ref();
            holders.push((format!("target.{target}."), table(targets, target)));
        }
        let mut keys = BTreeSet::new();
        for (scope, holder) in holders {
            for kind in ["dependencies", "dev-dependencies", "build-dependencies"] {
                let entries = table(holder, kind);
                for (key, spec) in entries.into_iter().flat_map(|entries| entries.iter()) {
                    let key = key.get_ref().as_ref();
                    let spec = match spec.get_ref() {
                        toml::de::DeValue::Table(spec) => Some(spec),
                        _ => None,
                    };
                    if !names_package(key, spec, &aliases) {
                        continue;
                    }
                    keys.insert(key.to_owned());
                    let asked = strings(spec.and_then(|spec| spec.get("features")));
                    told(format!("{scope}{kind}.{key}"), asked);
                }
            }
        }
        for (feature, entries) in feature_table(document) {
            for entry in entries {
                let Some((key, asked)) = entry.split_once('/') else {
                    continue;
                };
                if keys.contains(key.trim_end_matches('?')) {
                    let place = format!("the feature {feature}, by {entry},");
                    told(place, vec![asked.to_owned()]);
                }
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

/// The reader finds a feature of [`LANE_FEATURES_OFF`] behind the package's `default`, behind a
/// member's or the workspace's dependency entry on the package, under the package's name, another
/// key or a key inherited from the workspace table, and behind any feature of a manifest that
/// names it through such a key. A feature that only names a dependency and an entry on another
/// package are no finding.
#[test]
fn a_feature_the_lane_leaves_off_is_found_behind_a_default_a_dependent_and_a_member_s_default() {
    let own = |features: &str| {
        let text = format!("[package]\nname = \"kestrike\"\n\n[features]\n{features}");
        (OWN.to_owned(), text)
    };
    let member = |text: &str| ("crates/member/Cargo.toml".to_owned(), text.to_owned());
    let plain = "measure = [\"dep:serde\"]\n";
    let wide = "measure = [\"dep:serde\"]\nwide = [\"narrow\"]\nnarrow = [\"measure\"]\n";
    let on = |manifests: &[(String, String)]| turned_on(manifests);
    let named = |place: &str| vec![format!("{place} turns on measure")];
    assert_eq!(on(&[own(plain)]), Vec::<String>::new());
    assert_eq!(
        on(&[own(&format!("{plain}default = [\"measure\"]\n"))]),
        named("crates/kestrike/Cargo.toml: default")
    );
    assert_eq!(
        on(&[own(&format!("{wide}default = [\"wide\"]\n"))]),
        named("crates/kestrike/Cargo.toml: default")
    );
    assert_eq!(
        on(&[own(&format!("{wide}default = [\"dep:serde\"]\n"))]),
        Vec::<String>::new()
    );
    let rows = [
        (
            "[dependencies]\nkestrike = { path = \"../kestrike\", features = [\"wide\"] }\n",
            Some("dependencies.kestrike"),
        ),
        (
            "[target.'cfg(unix)'.dev-dependencies]\ncache = { package = \"kestrike\", path = \"../kestrike\", features = [\"measure\"] }\n",
            Some("target.cfg(unix).dev-dependencies.cache"),
        ),
        (
            "[build-dependencies.kestrike]\npath = \"../kestrike\"\nfeatures = [\"narrow\"]\n",
            Some("build-dependencies.kestrike"),
        ),
        (
            "[workspace.dependencies]\nkestrike = { path = \"crates/kestrike\", features = [\"measure\"] }\n",
            Some("workspace.dependencies.kestrike"),
        ),
        (
            "[dependencies]\ncache = { package = \"kestrike\", path = \"../kestrike\", optional = true }\n\n[features]\ndefault = [\"timed\", \"dep:cache\"]\ntimed = [\"cache?/wide\"]\n",
            Some("the feature timed, by cache?/wide,"),
        ),
        (
            "[dependencies]\nkestrike = { path = \"../kestrike\" }\n\n[features]\ntimed = [\"kestrike/measure\"]\n",
            Some("the feature timed, by kestrike/measure,"),
        ),
        (
            "[dependencies]\nkestrike = { path = \"../kestrike\" }\nother = { path = \"../other\" }\n\n[features]\ntimed = [\"other/measure\", \"dep:serde\"]\n",
            None,
        ),
        (
            "[dependencies]\nkestrike = { path = \"../kestrike\", features = [\"dep:serde\"] }\nother = { path = \"../other\", features = [\"measure\"] }\n",
            None,
        ),
        ("[dependencies]\nkestrike = \"0.1\"\n", None),
    ];
    for (text, place) in rows {
        let expected = place.map_or_else(Vec::new, |place| {
            named(&format!("crates/member/Cargo.toml: {place}"))
        });
        assert_eq!(on(&[own(wide), member(text)]), expected, "{text}");
    }
    let root = |text: &str| ("Cargo.toml".to_owned(), text.to_owned());
    let aliased = "[workspace.dependencies]\ncache = { package = \"kestrike\", path = \"crates/kestrike\" }\n";
    let inherited = [
        (
            "[dependencies]\ncache = { workspace = true, features = [\"measure\"] }\n",
            Some("dependencies.cache"),
        ),
        (
            "[dev-dependencies]\ncache.workspace = true\ncache.features = [\"narrow\"]\n",
            Some("dev-dependencies.cache"),
        ),
        (
            "[dependencies]\ncache = { workspace = true }\n\n[features]\ndefault = [\"cache/measure\"]\n",
            Some("the feature default, by cache/measure,"),
        ),
        ("[dependencies]\ncache = { workspace = true }\n", None),
        (
            "[dependencies]\ncache = { path = \"../cache\", features = [\"measure\"] }\n",
            None,
        ),
    ];
    for (text, place) in inherited {
        let expected = place.map_or_else(Vec::new, |place| {
            named(&format!("crates/member/Cargo.toml: {place}"))
        });
        let found = on(&[root(aliased), own(wide), member(text)]);
        assert_eq!(found, expected, "{text}");
    }
}
