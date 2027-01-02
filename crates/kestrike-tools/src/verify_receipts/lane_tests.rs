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
    Arch, LANE_FEATURES_OFF, LANE_OPTIONS, LANE_VALUES, LaneRoot, lane_values, no_scope, unweighed,
};
use crate::control_text::placed_root;
#[cfg(target_os = "linux")]
use crate::control_text::roots_tests::{opens, watched};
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

fn cfg_holds(predicate: &str, arch: Arch) -> Result<bool, Fault> {
    super::lane::cfg_holds("kestrike", predicate, arch)
}

fn attributes_hold(attributes: &str, arch: Arch) -> Result<bool, Fault> {
    super::lane::attributes_hold("kestrike", attributes, arch)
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
    // The literal of an attribute that is neither a `cfg` nor a `cfg_attr` names no option
    // and applies nothing: the run holds as its direct `cfg` attributes do.
    let literal = [
        ("#[cfg(test)]\n#[doc = \"target_arch\"]\n", (true, true)),
        (
            "#[cfg(target_arch = \"aarch64\")]\n#[doc = \"target_arch\"]\n",
            (false, true),
        ),
        (
            "#[cfg(not(test))]\n#[doc = \"cfg(test)\"]\n",
            (false, false),
        ),
        ("#[doc = \"target_arch\"]\n#[test]\n", (true, true)),
        (
            "#[deprecated(note = \"cfg(target_arch)\")]\n#[cfg(unix)]\n",
            (true, true),
        ),
    ];
    for (text, expected) in literal {
        assert_eq!(holds(text), expected, "{text}");
    }
    let refused = [
        (
            "#[cfg_attr(test,\n  cfg(target_os = \"linux\"))]\n#[test]\n",
            "an attribute that is no cfg applies one: #[cfg_attr(test, cfg(target_os = \"linux\"))] #[test]",
        ),
        (
            "#[cfg(test)]\n#[cfg_attr(unix, doc = \"target_arch\")]\n",
            "an attribute that is no cfg names target_arch: #[cfg(test)] #[cfg_attr(unix, doc = \"target_arch\")]",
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
/// as a file's name and evaluates a `cfg` beside the attribute. The same text inside the
/// literal of another attribute that is no `cfg_attr`, as a `doc`, names nothing either. It
/// refuses a `cfg_attr` whose `path` literal holds `target_arch`, and a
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
    for text in [
        "#[doc = \"#[path = \\\"target_arch.rs\\\"]\"]",
        "#[doc = \"#[path = \\\"cfg(test).rs\\\"]\"]",
    ] {
        assert_eq!(holds(text), (true, true), "{text}");
    }
    let refused = [
        (
            "#[cfg_attr(test, path = \"target_arch.rs\")]",
            "an attribute that is no cfg names target_arch: #[cfg_attr(test, path = \"target_arch.rs\")]",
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

#[test]
fn a_measure_gate_written_in_a_comment_or_a_doc_literal_excludes_nothing() {
    let holds = |text: &str| both(|arch| attributes_hold(text, arch));
    let commented = [
        "/// `#[cfg(feature = \"measure\")]` gates the binary.\n#[test]\n",
        "/* #[cfg(feature = \"measure\")] */\n#[test]\n",
        "#[doc = \"#[cfg(feature = \\\"measure\\\")]\"]\n#[test]\n",
    ];
    for text in commented {
        assert_eq!(holds(text), (true, true), "{text}");
    }
    // A `cfg_attr` is read as written, its literal among it, since the reader expands none.
    let literal = "#[cfg_attr(test, doc = \"#[cfg(feature = \\\"measure\\\")]\")]\n#[test]\n";
    for arch in Arch::LANE {
        let fault = attributes_hold(literal, arch).unwrap_err();
        assert!(unweighed(&fault));
        let reason = told(&fault).1;
        assert!(
            reason.starts_with("an attribute that is no cfg applies one: "),
            "{reason}"
        );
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
        let filed = format!("{}: {reason}", source.display());
        assert_eq!(told(&fault).1, filed, "{test}");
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

/// On Aarch64, `outer` remains a lookup scope, but its inner `cfg` stops the walk at `outer`.
/// On X86_64, `first.rs` and `second.rs` together exceed the walk's 8 MiB limit.
#[test]
fn a_module_an_inner_cfg_excludes_leads_to_no_scope_below_it() {
    let scratch = Scratch::new("lane-inner-ancestor");
    std::fs::create_dir_all(scratch.0.join("outer/first")).unwrap();
    let padding = "/".repeat(5 << 20);
    let first = format!("mod second;\n{padding}");
    let second = format!("#[test]\nfn t() {{}}\n{padding}");
    written(
        &scratch,
        &[
            ("outer/first.rs", first.as_bytes()),
            ("outer/first/second.rs", second.as_bytes()),
        ],
    );
    let source = scratch.0.join("lib.rs");
    let text = "mod outer {\n    #![cfg(target_arch = \"x86_64\")]\n    mod first;\n}\n";
    let root = LaneRoot::new(text, &scratch.0, &source);
    assert_eq!(root.lane_witness("outer", Arch::Aarch64).unwrap(), None);
    let fault = root
        .scope_views(&["outer", "first"], Arch::Aarch64)
        .map(|_| ())
        .unwrap_err();
    assert!(no_scope(&fault), "{fault}");
    let fault = root.lane_witness("outer", Arch::X86_64).unwrap_err();
    assert!(!unweighed(&fault) && !no_scope(&fault), "{fault}");
    let reason = fault.reason().to_str().unwrap();
    assert!(reason.contains("outer/first/second.rs"), "{reason}");
    assert!(reason.contains("more than 8388608 bytes"), "{reason}");
}

fn other(arch: Arch) -> Arch {
    match arch {
        Arch::X86_64 => Arch::Aarch64,
        Arch::Aarch64 => Arch::X86_64,
    }
}

const LEFT_OUT: &str = "\
mod wide {
    #![cfg(target_arch = \"x86_64\")]
    #[test]
    fn t() {}
}
mod narrow {
    #![cfg(target_arch = \"aarch64\")]
    #[test]
    fn t() {}
}
mod never {
    #![cfg(any())]
    #[test]
    fn t() {}
}
mod never {
    #![cfg(any())]
    #[test]
    fn t() {}
}
mod ghost;
";

#[test]
fn a_declared_module_its_inner_cfg_leaves_out_reads_false_and_an_absent_file_is_a_fault() {
    let scratch = Scratch::new("lane-left-out");
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new(LEFT_OUT, &scratch.0, &source);
    let compiled = [
        ("wide", true, (true, false)),
        ("wide::t", false, (true, false)),
        ("narrow", true, (false, true)),
        ("narrow::t", false, (false, true)),
        ("never", true, (false, false)),
        ("never::t", false, (false, false)),
    ];
    for (test, module, expected) in compiled {
        let answer = both(|arch| root.lane_compiles(test, arch, module));
        assert_eq!(answer, expected, "{test}");
    }
    let witness = |module: &str| both(|arch| root.lane_witness(module, arch));
    assert_eq!(witness("wide"), (Some("wide::t".to_owned()), None));
    assert_eq!(witness("narrow"), (None, Some("narrow::t".to_owned())));
    assert_eq!(witness("never"), (None, None));
    for arch in Arch::LANE {
        let fault = root.lane_compiles("ghost", arch, true).unwrap_err();
        assert!(!unweighed(&fault) && !no_scope(&fault), "{fault}");
        let reason = fault.reason().to_str().unwrap();
        let absent = "a module on the way to the test is declared with no file at ";
        assert!(reason.starts_with(absent), "{reason}");
        assert!(reason.contains("/ghost.rs or "), "{reason}");
        assert!(reason.ends_with("/lib.rs'"), "{reason}");
    }
}

#[test]
fn a_last_scope_whose_inner_cfg_is_outside_the_tables_is_an_unweighed_fault_with_its_file() {
    let scratch = Scratch::new("lane-last-unweighed");
    let filed = b"#![cfg(feature = \"wide\")]\n#[test]\nfn t() {}\n";
    written(&scratch, &[("filed.rs", filed)]);
    let source = scratch.0.join("lib.rs");
    let text = "mod inline {\n    #![cfg(feature = \"wide\")]\n    #[test]\n    fn t() {}\n}\nmod filed;\n";
    let root = LaneRoot::new(text, &scratch.0, &source);
    let named = "cfg(feature = \"wide\") names feature, which the workspace lane's build declares no value for";
    for arch in Arch::LANE {
        for (module, file) in [("inline", "lib.rs"), ("filed", "filed.rs")] {
            let expected = format!("/{file}: {named}");
            let test = format!("{module}::t");
            for fault in [
                root.lane_compiles(&test, arch, false).unwrap_err(),
                root.lane_compiles(module, arch, true).unwrap_err(),
                root.scope_views(&[module], arch).map(|_| ()).unwrap_err(),
            ] {
                assert!(unweighed(&fault) && !no_scope(&fault), "{module}: {fault}");
                let reason = fault.reason().to_str().unwrap();
                assert!(reason.ends_with(&expected), "{module}: {reason}");
            }
            assert_eq!(root.lane_witness(module, arch), Ok(None), "{module}");
        }
    }
}

#[test]
fn two_declarations_whose_inner_cfgs_one_build_compiles_are_two_scopes_and_a_fault() {
    let scratch = Scratch::new("lane-twins");
    let source = scratch.0.join("lib.rs");
    let twin = "mod twin {\n    #![cfg(unix)]\n    #[test]\n    fn t() {}\n}\n";
    let never = "mod twin {\n    #![cfg(any())]\n    #[test]\n    fn t() {}\n}\n";
    let text = [twin, never, twin].concat();
    let root = LaneRoot::new(&text, &scratch.0, &source);
    let twice = "the module path 'twin' resolves to 2 module scopes";
    for arch in Arch::LANE {
        for (test, module) in [("twin::t", false), ("twin", true)] {
            let fault = root.lane_compiles(test, arch, module).unwrap_err();
            assert_eq!(told(&fault), ("LookupError", twice), "{test}");
        }
    }
}

/// A root handed over as its file writes it is walked without its interpreter line: the line hides no
/// inner `cfg` below it, and a test below it is one of the root. A root in which the mask opens a
/// literal elsewhere than the compiler does is refused with its path.
#[test]
fn a_root_as_its_file_writes_it_is_walked_without_its_interpreter_line() {
    let scratch = Scratch::new("lane-raw-root");
    let source = scratch.0.join("lib.rs");
    let test = "#[test]\nfn t() {}\n";
    let gated = ["", " /*"].map(|end| format!("#!/bin/tool{end}\n#![cfg(any())] // */\n{test}"));
    let live = format!("#!/bin/tool \"\n{test}");
    let parted = format!("quiet!(\"a\"r\"b\");\n{test}");
    for arch in Arch::LANE {
        for text in &gated {
            let views = LaneRoot::new(text, &scratch.0, &source).scope_views(&[], arch);
            assert!(views.unwrap().is_none(), "{text}");
        }
        let root = LaneRoot::new(&live, &scratch.0, &source);
        assert_eq!(root.lane_compiles("t", arch, false), Ok(true));
        let views = LaneRoot::new(&parted, &scratch.0, &source).scope_views(&[], arch);
        let fault = views.map(|_| ()).unwrap_err().to_string();
        assert!(fault.contains(&source.display().to_string()), "{fault}");
    }
}

/// An include inside a scope that the build leaves out stays as written whatever its file:
/// each module here also includes a file that does not stand, and the left-out module's is
/// neither opened nor refused. The module the build compiles is refused for its first
/// sibling, ahead of that file.
#[test]
fn the_sibling_file_of_a_last_scope_is_opened_by_the_build_that_compiles_the_scope_alone() {
    let scratch = Scratch::new("lane-sibling-left-out");
    let source = scratch.0.join("src");
    std::fs::create_dir(&source).unwrap();
    let text = "mod wide {\n    #![cfg(target_arch = \"x86_64\")]\n    ::core::include!(\"wide_part.rs\");\n    ::core::include!(\"absent.rs\");\n}\nmod narrow {\n    #![cfg(target_arch = \"aarch64\")]\n    ::core::include!(\"narrow_part.rs\");\n    ::core::include!(\"absent.rs\");\n}\n";
    let returned: &[u8] = b"// note\r#[test]\nfn held() {}\n";
    written(
        &scratch,
        &[
            ("src/lib.rs", text.as_bytes()),
            ("src/wide_part.rs", returned),
            ("src/narrow_part.rs", returned),
        ],
    );
    let (_, read) = placed_root(&scratch.0, false).unwrap().unwrap();
    let lib = source.join("lib.rs");
    let root = LaneRoot::new(&read.text, &source, &lib).with_siblings(&read);
    #[cfg(target_os = "linux")]
    let queue = |module: &str| watched(&source.join(format!("{module}_part.rs")));
    #[cfg(target_os = "linux")]
    let mut queues = [queue("wide"), queue("narrow")];
    for (arch, built) in [(Arch::X86_64, "wide"), (Arch::Aarch64, "narrow")] {
        let left_out = if built == "wide" { "narrow" } else { "wide" };
        assert_eq!(root.lane_compiles(left_out, arch, true), Ok(false));
        assert_eq!(root.lane_witness(left_out, arch), Ok(None));
        #[cfg(target_os = "linux")]
        assert_eq!(queues.each_mut().map(opens), [0, 0], "{left_out}");
        let fault = root.lane_compiles(built, arch, true).unwrap_err();
        assert!(!unweighed(&fault) && !no_scope(&fault), "{fault}");
        let reason = fault.reason().to_str().unwrap();
        assert!(reason.contains(&format!("{built}_part.rs")), "{reason}");
        #[cfg(target_os = "linux")]
        {
            let [wide, narrow] = queues.each_mut().map(opens);
            let (opened, closed) = if built == "wide" {
                (wide, narrow)
            } else {
                (narrow, wide)
            };
            assert!(opened >= 1 && closed == 0, "{built}: {wide} {narrow}");
        }
    }
}

/// A refusal of a gate the lane's tables cannot weigh names the file that holds the
/// declaration: the sibling file whose text stands in the root in the place of its include,
/// for a module that sibling declares, and the module's own file for a function of a module
/// file. The module tree of a root that includes it is such a sibling, so a gate there is
/// found in the tree's file and not in the root that holds one `include!` line.
#[test]
fn a_gate_the_lane_cannot_weigh_is_refused_with_the_file_that_holds_its_declaration() {
    let scratch = Scratch::new("lane-sibling-gate-words");
    let source = scratch.0.join("src");
    std::fs::create_dir(&source).unwrap();
    let wide = "#[cfg(feature = \"wide\")]\n";
    let tree = format!("{wide}mod gated;\nmod known;\n");
    let known = format!("{wide}#[test]\nfn broad() {{}}\n#[test]\nfn t() {{}}\n");
    written(
        &scratch,
        &[
            ("src/lib.rs", b"::core::include!(\"mod.rs\");\n"),
            ("src/mod.rs", tree.as_bytes()),
            ("src/known.rs", known.as_bytes()),
        ],
    );
    let (_, read) = placed_root(&scratch.0, false).unwrap().unwrap();
    let lib = source.join("lib.rs");
    let root = LaneRoot::new(&read.text, &source, &lib).with_siblings(&read);
    let named = "cfg(feature = \"wide\") names feature, which the workspace lane's build declares no value for";
    for arch in Arch::LANE {
        for (test, file) in [("gated::t", "mod.rs"), ("known::broad", "known.rs")] {
            let faults = [
                root.lane_compiles(test, arch, false).unwrap_err(),
                root.lane_listing(&[test], &[], &[], arch).unwrap_err(),
                root.lane_ignores(&[test], arch).unwrap_err(),
            ];
            let expected = format!("/src/{file}: {named}");
            for fault in faults {
                assert!(unweighed(&fault) && !no_scope(&fault), "{test}: {fault}");
                let reason = fault.reason().to_str().unwrap();
                assert!(reason.ends_with(&expected), "{test}: {reason}");
            }
        }
        assert_eq!(root.lane_compiles("known::t", arch, false), Ok(true));
    }
}

/// The lookups of one root share its sibling files: each lookup that passes an inline
/// module splices the module's includes from the same record of files read, so a sibling
/// is opened once for every lookup and both architectures, and the bytes read are charged
/// to the root over all of them. Two siblings of half the limit and one byte each, included
/// by two modules, pass the root's total at the second module's lookup, where a record of
/// its own for each lookup holds each file below it. The record keeps that refusal too, and
/// behind it the lookup of a module whose sibling no splice has read is refused for the
/// total with no file opened.
#[test]
fn the_lookups_of_one_root_read_each_sibling_once_and_share_one_charge() {
    let scratch = Scratch::new("lane-sibling-shared");
    let source = scratch.0.join("src");
    std::fs::create_dir(&source).unwrap();
    let text = "mod a {\n    ::core::include!(\"part.rs\");\n    mod x {\n        #[test]\n        fn t() {}\n    }\n}\nmod b {\n    ::core::include!(\"first.rs\");\n}\nmod c {\n    ::core::include!(\"second.rs\");\n}\nmod d {\n    ::core::include!(\"third.rs\");\n}\n";
    let half = vec![b' '; (4 << 20) + 1];
    written(
        &scratch,
        &[
            ("src/lib.rs", text.as_bytes()),
            ("src/part.rs", b"#[test]\nfn held() {}\n"),
            ("src/first.rs", &half),
            ("src/second.rs", &half),
            ("src/third.rs", b"#[test]\nfn late() {}\n"),
        ],
    );
    let (_, read) = placed_root(&scratch.0, false).unwrap().unwrap();
    let lib = source.join("lib.rs");
    let root = LaneRoot::new(&read.text, &source, &lib).with_siblings(&read);
    let siblings = read.siblings.as_ref().expect("a placed root's siblings");
    assert_eq!(siblings.opened(), 0);
    for arch in Arch::LANE {
        assert_eq!(root.lane_compiles("a::held", arch, false), Ok(true));
        assert_eq!(root.lane_compiles("a::x::t", arch, false), Ok(true));
        let found = Ok(Some("a::held".to_owned()));
        assert_eq!(root.lane_witness("a", arch), found);
    }
    assert_eq!(siblings.opened(), 1);
    assert_eq!(root.lane_compiles("b", Arch::X86_64, true), Ok(true));
    assert_eq!(siblings.opened(), 2);
    let fault = root.lane_compiles("c", Arch::X86_64, true).unwrap_err();
    assert!(!unweighed(&fault) && !no_scope(&fault), "{fault}");
    let reason = fault.reason().to_str().unwrap();
    let total = "the root includes sibling files of more than 8388608 bytes in all";
    assert!(reason.starts_with(total), "{reason}");
    assert!(reason.ends_with("/src/lib.rs'"), "{reason}");
    // A refusal is kept as a text is: the next lookup answers the same and opens nothing.
    let again = root.lane_compiles("c", Arch::X86_64, true).unwrap_err();
    assert_eq!(again.reason(), fault.reason());
    assert_eq!(siblings.opened(), 3);
    // Past the limit a sibling not yet read is refused for the total and stays unopened.
    let late = root.lane_compiles("d", Arch::X86_64, true).unwrap_err();
    assert_eq!(late.reason(), fault.reason());
    assert_eq!(siblings.opened(), 3);
}

const DIVIDED_WITHIN: &str = "\
mod cpu {
    #![cfg(target_arch = \"x86_64\")]
    #[test]
    fn wide() {}
    mod checks {
        #[test]
        fn t() {}
    }
}
mod cpu {
    #![cfg(target_arch = \"aarch64\")]
    #[test]
    fn narrow() {}
    mod checks {
        #[test]
        fn t() {}
    }
}
";

#[test]
fn two_declarations_their_inner_cfgs_divide_are_one_scope_for_each_architecture() {
    let scratch = Scratch::new("lane-divided-within");
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new(DIVIDED_WITHIN, &scratch.0, &source);
    let compiles = |test: &str, module| both(|arch| root.lane_compiles(test, arch, module));
    assert_eq!(compiles("cpu", true), (true, true));
    assert_eq!(compiles("cpu::checks", true), (true, true));
    assert_eq!(compiles("cpu::checks::t", false), (true, true));
    let witness = |module: &str| both(|arch| root.lane_witness(module, arch));
    let below = Some("cpu::checks::t".to_owned());
    assert_eq!(witness("cpu::checks"), (below.clone(), below));
    let own = (Some("cpu::wide".to_owned()), Some("cpu::narrow".to_owned()));
    assert_eq!(witness("cpu"), own);
    for (arch, held, absent) in [
        (Arch::X86_64, "cpu::wide", "cpu::narrow"),
        (Arch::Aarch64, "cpu::narrow", "cpu::wide"),
    ] {
        assert_eq!(root.lane_compiles(held, arch, false), Ok(true), "{held}");
        let fault = root.lane_compiles(absent, arch, false).unwrap_err();
        let name = absent.trim_start_matches("cpu::");
        let undeclared = format!("cpu declares no fn {name} for {absent}");
        assert_eq!(told(&fault), ("LookupError", undeclared.as_str()));
    }
}

#[test]
fn a_last_scope_is_counted_and_spliced_by_the_build_that_compiles_it_alone() {
    let total =
        "the walk's module files, inline modules and splices hold more than 8388608 bytes in all";
    for arch in Arch::LANE {
        let scratch = Scratch::new("lane-left-out-sum");
        let source = scratch.0.join("src");
        std::fs::create_dir(&source).unwrap();
        let padding = "/".repeat(3 << 20);
        let wide = format!("{padding}\n");
        let text = format!(
            "mod cpu {{\n    #![cfg(target_arch = \"{}\")]\n    ::core::include!(\"wide.rs\");\n{padding}\n}}\nmod cpu {{\n    #[test]\n    fn t() {{}}\n{padding}\n}}\n",
            other(arch).name()
        );
        written(
            &scratch,
            &[
                ("src/lib.rs", text.as_bytes()),
                ("src/wide.rs", wide.as_bytes()),
            ],
        );
        let (_, read) = placed_root(&scratch.0, false).unwrap().unwrap();
        let lib = source.join("lib.rs");
        let root = LaneRoot::new(&read.text, &source, &lib).with_siblings(&read);
        let found = Ok(Some("cpu::t".to_owned()));
        assert_eq!(root.lane_witness("cpu", arch), found, "{arch:?}");
        assert_eq!(root.lane_compiles("cpu::t", arch, false), Ok(true));
        let fault = root.lane_witness("cpu", other(arch)).unwrap_err();
        assert!(!unweighed(&fault) && !no_scope(&fault), "{fault}");
        let reason = fault.reason().to_str().unwrap();
        assert!(reason.starts_with(total), "{reason}");
    }
}

#[test]
fn an_inline_module_on_the_way_is_counted_by_the_build_that_compiles_it_alone() {
    for arch in Arch::LANE {
        let scratch = Scratch::new("lane-way-left-out-sum");
        let padding = "/".repeat(4 << 20);
        let parent = format!(
            "mod off {{\n    #![cfg(target_arch = \"{}\")]\n{padding}\n    mod leaf {{\n        #[test]\n        fn t() {{}}\n    }}\n}}\n",
            other(arch).name()
        );
        written(&scratch, &[("parent.rs", parent.as_bytes())]);
        let source = scratch.0.join("lib.rs");
        let root = LaneRoot::new("mod parent;\n", &scratch.0, &source);
        let leaf = "parent::off::leaf";
        assert_eq!(root.lane_witness(leaf, arch), Ok(None), "{arch:?}");
        let fault = root.lane_witness(leaf, other(arch)).unwrap_err();
        assert!(!unweighed(&fault) && !no_scope(&fault), "{fault}");
        let reason = fault.reason().to_str().unwrap();
        assert!(reason.contains("parent.rs"), "{reason}");
        assert!(reason.contains("more than 8388608 bytes"), "{reason}");
    }
}

#[test]
fn an_inner_cfg_on_the_way_outside_the_tables_is_an_unweighed_fault_with_its_file() {
    let scratch = Scratch::new("lane-way-unweighed");
    std::fs::create_dir(scratch.0.join("outer")).unwrap();
    std::fs::create_dir(scratch.0.join("filed")).unwrap();
    let returned: &[u8] = b"// note\r#[test]\nfn held() {}\n";
    written(
        &scratch,
        &[
            ("filed.rs", b"#![cfg(feature = \"wide\")]\nmod below;\n"),
            ("outer/below.rs", returned),
            ("filed/below.rs", returned),
        ],
    );
    let source = scratch.0.join("lib.rs");
    let text = "mod outer {\n    #![cfg(feature = \"wide\")]\n    mod below;\n}\nmod filed;\n";
    let root = LaneRoot::new(text, &scratch.0, &source);
    let named = "cfg(feature = \"wide\") names feature, which the workspace lane's build declares no value for";
    for arch in Arch::LANE {
        for (way, file) in [("outer", "lib.rs"), ("filed", "filed.rs")] {
            let fault = root.scope_views(&[way, "below"], arch).map(|_| ());
            let fault = fault.unwrap_err();
            assert!(unweighed(&fault) && !no_scope(&fault), "{way}: {fault}");
            let reason = fault.reason().to_str().unwrap();
            assert!(reason.ends_with(&format!("/{file}: {named}")), "{reason}");
            let below = format!("{way}::below");
            assert_eq!(root.lane_witness(&below, arch), Ok(None), "{way}");
        }
    }
}

#[test]
fn a_module_inside_a_function_body_is_no_module_of_the_scope() {
    let scratch = Scratch::new("lane-nested-declarations");
    let source = scratch.0.join("lib.rs");
    let out = " {\n    #![cfg(any())]\n}\n";
    let held = " {\n        #[test]\n        fn t() {}\n    }\n";
    let text = format!("mod cpu{out}fn helper() {{\n    mod cpu{held}}}\n");
    let root = LaneRoot::new(&text, &scratch.0, &source);
    for arch in Arch::LANE {
        assert_eq!(root.lane_compiles("cpu::t", arch, false), Ok(false));
        assert_eq!(root.lane_compiles("cpu", arch, true), Ok(false));
        assert_eq!(root.lane_witness("cpu", arch), Ok(None));
    }
}

const SHARED_LINE: &str = "\
#![rustfmt::skip::attributes(mod wide, mod narrow)]
#[cfg(target_arch = \"x86_64\")] mod wide {
    #[test] fn t() {}
}
#[cfg(target_arch = \"aarch64\")]
mod wide {}
#[cfg(target_arch = \"aarch64\")] pub(crate) mod narrow {
    #[cfg(unix)] #[test] fn t() {}
}
#[cfg(target_arch = \"x86_64\")]
mod narrow {}
mod leaves {
    #[cfg(windows)]
    #[test]
    fn t() {}
    #[test] fn t() {}
}
mod nested {
    #![cfg(any())]
}
#[doc = stringify!(a[b[c]])] mod nested {
    #[test]
    fn t() {}
}
";

#[test]
fn a_declaration_whose_attributes_share_its_header_s_line_is_read_and_weighed() {
    let scratch = Scratch::new("lane-shared-line");
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new(SHARED_LINE, &scratch.0, &source);
    let asked = [
        ("wide", true),
        ("narrow", true),
        ("leaves::t", false),
        ("nested", true),
        ("nested::t", false),
    ];
    let answers = asked.map(|(test, module)| {
        let [x86_64, aarch64] = Arch::LANE.map(|arch| root.lane_compiles(test, arch, module));
        (test, x86_64, aarch64)
    });
    let compiled = asked.map(|(test, _)| (test, Ok(true), Ok(true)));
    assert_eq!(answers, compiled);
    let compiled = |test: &str, arch| root.lane_compiles(test, arch, false);
    assert_eq!(compiled("wide::t", Arch::X86_64), Ok(true));
    assert_eq!(compiled("narrow::t", Arch::Aarch64), Ok(true));
    let witness = |module: &str| both(|arch| root.lane_witness(module, arch));
    assert_eq!(witness("wide"), (Some("wide::t".to_owned()), None));
    assert_eq!(witness("narrow"), (None, Some("narrow::t".to_owned())));
    let leaf = Some("leaves::t".to_owned());
    assert_eq!(witness("leaves"), (leaf.clone(), leaf));
    let inner = Some("nested::t".to_owned());
    assert_eq!(witness("nested"), (inner.clone(), inner));
}

const UNREAD_FORMS: &str = "\
#[cfg(windows)]
mod behind {}
struct Held; mod behind {
    #[test]
    fn t() {}
}
#[cfg(windows)]
mod spaced {}
pub (crate) mod spaced {
    #[test]
    fn t() {}
}
mod leaves {
    #[cfg(windows)]
    #[test]
    fn t() {}
    #[test]
    const fn t() {}
}
keep! {
    mod cpu {
        #[test]
        fn t() {}
    }
}
#[cfg(windows)]
mod cpu {}
mod called {
    keep!(
        #[test]
        fn t() {}
    );
    #[cfg(windows)]
    #[test]
    fn t() {}
    keep![
        mod inner {}
    ];
}
macro_rules! made {
    () => {
        mod ruled {}
    };
}
#[cfg(windows)]
mod ruled {}
mod lone {
    #[cfg(windows)]
    #[test]
    fn t() {}
    #[test]
    const
    fn t() {}
}
";

#[test]
fn a_declaration_in_a_form_the_reader_takes_no_header_from_is_a_fault_of_the_lookup() {
    let scratch = Scratch::new("lane-unread-forms");
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new(UNREAD_FORMS, &scratch.0, &source);
    let form = "behind a qualifier or other code, a form the reader takes no header from";
    let input = "in the input of a macro, which the reader expands for no declaration";
    let top = "the crate root";
    for (test, module, place, item, clause) in [
        ("behind", true, top, "mod behind", form),
        ("behind::t", false, top, "mod behind", form),
        ("spaced", true, top, "mod spaced", form),
        ("leaves::t", false, "leaves", "fn t", form),
        ("lone::t", false, "lone", "fn t", form),
        ("cpu", true, top, "mod cpu", input),
        ("cpu::t", false, top, "mod cpu", input),
        ("called::t", false, "called", "fn t", input),
        ("called::inner", true, "called", "mod inner", input),
        ("ruled", true, top, "mod ruled", input),
    ] {
        let answers = Arch::LANE.map(|arch| {
            let answer = root.lane_compiles(test, arch, module);
            answer.map_err(|fault| (unweighed(&fault), told(&fault).1.to_owned()))
        });
        let words = format!("{place} declares the {item} for {test} {clause}");
        let refused = Err((true, words));
        assert_eq!(answers, [refused.clone(), refused], "{test}");
    }
    for module in [
        "behind", "spaced", "leaves", "lone", "cpu", "called", "ruled",
    ] {
        let found = Arch::LANE.map(|arch| root.lane_witness(module, arch));
        assert_eq!(found, [Ok(None), Ok(None)], "{module}");
    }
}

#[test]
fn a_declaration_the_walk_cannot_read_is_a_fault_beside_one_the_build_leaves_out() {
    let scratch = Scratch::new("lane-unread");
    written(
        &scratch,
        &[
            ("off.rs", b"#![cfg(any())]\n/*\n"),
            ("on.rs", b"#[test]\nfn t() {}\n"),
            ("wide.rs", b"#![cfg(feature = \"wide\")]\n/*\n"),
        ],
    );
    let source = scratch.0.join("lib.rs");
    let out = " {\n    #![cfg(any())]\n}\n";
    let text = format!(
        "#[path = \"off\\x2ers\"]\nmod cooked;\nmod cooked{out}#[doc = stringify!(a[b[c[d]]])]\nmod ahead;\nmod ahead{out}mod gone;\nmod gone{out}mod twice;\nmod twice{out}mod twice{out}#[path = \"nowhere.rs\"]\nmod pathed;\nmod pathed{out}#[path = \"off.rs\"]\nmod n;\n#[path = \"on.rs\"]\nmod n;\n#[path = \"wide.rs\"]\nmod w;\n"
    );
    let root = LaneRoot::new(&text, &scratch.0, &source);
    let unread = "the module cooked on the way to the test is declared with a path attribute the reader does not read: #[path = \"off\\x2ers\"]";
    let unowned = "the module ahead on the way to the test is declared behind an attribute outside the run its header owns or behind a qualifier, where no item may start, a form the reader does not read";
    let absent = "a module on the way to the test is declared with no file at ";
    for arch in Arch::LANE {
        for (module, words, named) in [
            ("cooked", unread, ""),
            ("gone", absent, "/gone.rs or "),
            ("twice", absent, "/twice/mod.rs"),
            ("pathed", absent, "/nowhere.rs"),
        ] {
            let test = format!("{module}::t");
            for fault in [
                root.lane_compiles(module, arch, true).unwrap_err(),
                root.lane_compiles(&test, arch, false).unwrap_err(),
                root.lane_witness(module, arch).unwrap_err(),
            ] {
                assert!(!unweighed(&fault) && !no_scope(&fault), "{module}: {fault}");
                let reason = fault.reason().to_str().unwrap();
                assert!(reason.starts_with(words), "{module}: {reason}");
                assert!(reason.contains(named), "{module}: {reason}");
                assert!(reason.ends_with("/lib.rs'"), "{module}: {reason}");
            }
        }
        let fault = root.lane_compiles("ahead", arch, true).unwrap_err();
        let run = "the crate root declares the mod ahead for ahead behind an attribute on a line";
        assert!(
            unweighed(&fault) && told(&fault).1.starts_with(run),
            "{fault}"
        );
        let fault = root.lane_witness("ahead", arch).unwrap_err();
        assert!(!unweighed(&fault) && !no_scope(&fault), "{fault}");
        let reason = fault.reason().to_str().unwrap();
        assert!(reason.starts_with(unowned), "{reason}");
        assert!(reason.ends_with("/lib.rs'"), "{reason}");
        for module in ["n", "w"] {
            let test = format!("{module}::t");
            let comment = format!("{module}:2 opens a block comment that never closes");
            for fault in [
                root.lane_compiles(&test, arch, false).unwrap_err(),
                root.lane_witness(module, arch).unwrap_err(),
            ] {
                assert_eq!(told(&fault), ("Crash", comment.as_str()), "{module}");
            }
        }
    }
}

#[test]
fn a_cfg_inside_another_attribute_s_arguments_is_an_unweighed_fault_and_drops_no_module() {
    let scratch = Scratch::new("lane-nested-cfg");
    let source = scratch.0.join("lib.rs");
    let inner = "#![doc = stringify!(#[cfg(any())])]";
    let outer = "#[doc = stringify!(#[cfg(any())])]";
    let held = "    #[test]\n    fn t() {}\n}\n";
    let text = format!("mod kept {{\n    {inner}\n{held}");
    let root = LaneRoot::new(&text, &scratch.0, &source);
    for arch in Arch::LANE {
        for run in [inner, outer] {
            let fault = attributes_hold(run, arch).unwrap_err();
            let applied = format!("an attribute that is no cfg applies one: {run}");
            assert_eq!(told(&fault), ("ValueError", applied.as_str()));
        }
        assert_eq!(attributes_hold("#![cfg(any())]", arch), Ok(false));
        assert_eq!(
            attributes_hold("#![doc = \"a\"]\n#![cfg(unix)]", arch),
            Ok(true)
        );
        let fault = root.lane_compiles("kept::t", arch, false).unwrap_err();
        assert!(unweighed(&fault) && !no_scope(&fault), "{fault}");
        let reason = fault.reason().to_str().unwrap();
        let applied = format!("/lib.rs: an attribute that is no cfg applies one: {inner}");
        assert!(reason.ends_with(&applied), "{reason}");
        assert_eq!(root.lane_witness("kept", arch), Ok(None));
    }
    let text = format!(
        "{outer}\nmod alone {{\n{held}{outer}\nmod beside {{\n{held}#[cfg(windows)]\nmod beside {{}}\nmod leaves {{\n    {outer}\n    #[test]\n    fn t() {{}}\n    #[cfg(windows)]\n    #[test]\n    fn t() {{}}\n}}\n"
    );
    let root = LaneRoot::new(&text, &scratch.0, &source);
    let applied = format!("an attribute that is no cfg applies one: {outer}");
    let marked = format!("{applied} #[test]");
    for (test, module, reason) in [
        ("beside", true, &applied),
        ("beside::t", false, &applied),
        ("leaves::t", false, &marked),
        ("alone", true, &applied),
        ("alone::t", false, &applied),
    ] {
        let answers = Arch::LANE.map(|arch| {
            let answer = root.lane_compiles(test, arch, module);
            answer.map_err(|fault| (unweighed(&fault), told(&fault).1.to_owned()))
        });
        let refused = Err((true, format!("{}: {reason}", source.display())));
        assert_eq!(answers, [refused.clone(), refused], "{test}");
    }
    for module in ["alone", "beside", "leaves"] {
        let found = Arch::LANE.map(|arch| root.lane_witness(module, arch));
        assert_eq!(found, [Ok(None), Ok(None)], "{module}");
    }
}

#[test]
fn a_module_no_declaration_compiles_is_passed_by_with_no_item_and_no_child_charged() {
    let scratch = Scratch::new("lane-no-declaration-compiles");
    let source = scratch.0.join("lib.rs");
    let text = "mod off {\n    #![cfg(any())]\n    mod child {}\n    #[test]\n    fn t() {}\n}\n";
    let root = LaneRoot::new(text, &scratch.0, &source);
    for arch in Arch::LANE {
        assert_eq!(root.witness_within("off", arch, 1), Ok(None));
        let absent = root
            .scope_views(&["off"], arch)
            .map(|scope| scope.is_none());
        assert_eq!(absent, Ok(true));
        for (test, module) in [("off", true), ("off::t", false), ("off::child", true)] {
            assert_eq!(root.lane_compiles(test, arch, module), Ok(false), "{test}");
        }
    }
}

#[test]
fn an_inner_attribute_inside_a_macro_call_weighs_nothing_for_its_scope() {
    let scratch = Scratch::new("lane-one-weighing");
    let source = scratch.0.join("lib.rs");
    let text =
        "mod cpu {\n    discard!(\n    #![cfg(any())]\n    );\n    #[test]\n    fn t() {}\n}\n";
    let root = LaneRoot::new(text, &scratch.0, &source);
    for arch in Arch::LANE {
        assert_eq!(root.lane_compiles("cpu", arch, true), Ok(true));
        assert_eq!(root.lane_compiles("cpu::t", arch, false), Ok(true));
        let found = Ok(Some("cpu::t".to_owned()));
        assert_eq!(root.lane_witness("cpu", arch), found);
    }
}

#[test]
fn an_inline_module_named_with_a_combining_mark_is_read_by_its_brace_group() {
    let scratch = Scratch::new("lane-combining-mark");
    let source = scratch.0.join("lib.rs");
    for arch in Arch::LANE {
        let text = format!(
            "mod cafe\u{301} {{\n    #![cfg(target_arch = \"{}\")]\n    #[test]\n    fn t() {{}}\n}}\nmod caf\u{e9} {{\n    #![cfg(target_arch = \"{}\")]\n    #[test]\n    fn u() {{}}\n}}\n",
            arch.name(),
            other(arch).name()
        );
        let root = LaneRoot::new(&text, &scratch.0, &source);
        let listed = "caf\u{e9}";
        for (build, test) in [(arch, "t"), (other(arch), "u")] {
            let id = format!("{listed}::{test}");
            assert_eq!(root.lane_compiles(&id, build, false), Ok(true), "{id}");
            assert_eq!(root.lane_witness(listed, build), Ok(Some(id)));
        }
    }
}

/// The compiler discards a module file's interpreter line ahead of its lexer, so what the line
/// opens hides nothing below it: the gate behind the line leaves the module out of each build. A
/// file in which the mask and the compiler part at a literal is a fault with its path, and one
/// that spells an `r` between two quotes is read.
#[test]
fn a_module_file_is_read_without_its_interpreter_line_and_refused_where_the_mask_parts() {
    let scratch = Scratch::new("lane-interpreter-line");
    written(
        &scratch,
        &[
            (
                "m.rs",
                b"#!/usr/bin/env tool /*\n#![cfg(any())] // */\n#[test]\nfn t() {}\n",
            ),
            (
                "quoted.rs",
                b"#!/usr/bin/env tool \"\n#![cfg(any())] // \"\n#[test]\nfn t() {}\n",
            ),
            (
                "plain.rs",
                b"#!/usr/bin/env tool // note\n#![cfg(any())]\n#[test]\nfn t() {}\n",
            ),
            ("first.rs", b"#!/usr/bin/env tool\n#[test]\nfn t() {}\n"),
            (
                "parted.rs",
                b"quiet!(\"a\"r\"\\\" /* \");\n#[test]\nfn t() {}\n// */ \"\n",
            ),
            (
                "listed.rs",
                b"const L: [&str; 2] = [\"r\",\"\\\" /* \"];\n#[test]\nfn t() {}\n// */ \"\n",
            ),
        ],
    );
    let source = scratch.0.join("lib.rs");
    let declared = "mod m;\nmod quoted;\nmod plain;\nmod first;\nmod parted;\nmod listed;\n";
    let root = LaneRoot::new(declared, &scratch.0, &source);
    for module in ["m", "quoted", "plain"] {
        let test = format!("{module}::t");
        let compiled = both(|arch| root.lane_compiles(&test, arch, false));
        assert_eq!(compiled, (false, false), "{module}");
        let found = both(|arch| root.lane_witness(module, arch));
        assert_eq!(found, (None, None), "{module}");
    }
    for module in ["first", "listed"] {
        let test = format!("{module}::t");
        let compiled = both(|arch| root.lane_compiles(&test, arch, false));
        assert_eq!(compiled, (true, true), "{module}");
        let found = both(|arch| root.lane_witness(module, arch));
        assert_eq!(found, (Some(test.clone()), Some(test)), "{module}");
    }
    let words = "the file holds an `r` ahead of a quote that the compiler reads into the token";
    let told_so = |fault: Fault| {
        let reason = told(&fault).1;
        let named = reason.ends_with("/parted.rs'");
        reason.starts_with(words) && named && !unweighed(&fault) && !no_scope(&fault)
    };
    for arch in Arch::LANE {
        let compiled = root.lane_compiles("parted::t", arch, false);
        assert_eq!(compiled.map_err(told_so), Err(true));
        let found = root.lane_witness("parted", arch);
        assert_eq!(found.map_err(told_so), Err(true));
    }
}

#[test]
fn an_included_file_is_read_without_its_interpreter_line_as_the_compiler_reads_it() {
    let scratch = Scratch::new("lane-included-interpreter-line");
    let packages = ["quoted", "plain"].map(|package| scratch.0.join(package));
    for package in &packages {
        std::fs::create_dir_all(package.join("src")).unwrap();
    }
    let root = b"//! docs\n::core::include!(\"part.rs\");\n";
    let ghost =
        b"#!/usr/bin/env tool \"\nconst HEAD: &str = \"\n;\n#[test]\nfn ghost() {}\n// \";\n";
    written(
        &scratch,
        &[
            ("quoted/src/lib.rs", root),
            ("quoted/src/part.rs", ghost),
            ("plain/src/lib.rs", root),
            (
                "plain/src/part.rs",
                b"#!/usr/bin/env tool\n#[test]\nfn t() {}\n",
            ),
        ],
    );
    // The compiler holds `ghost` in a string, which the line of `quoted` closes to a mask.
    let absent = "the crate root declares no fn ghost for ghost".to_owned();
    for (package, test, built) in [
        (&packages[0], "ghost", Err(absent)),
        (&packages[1], "t", Ok(true)),
    ] {
        let (_, read) = placed_root(package, false).unwrap().unwrap();
        let source = package.join("src");
        let lib = source.join("lib.rs");
        let root = LaneRoot::new(&read.text, &source, &lib).with_siblings(&read);
        for arch in Arch::LANE {
            let compiled = root.lane_compiles(test, arch, false);
            let compiled = compiled.map_err(|fault| told(&fault).1.to_owned());
            assert_eq!(compiled, built, "{test}");
        }
    }
}

#[test]
fn a_scope_that_opens_with_an_inner_path_attribute_is_a_fault_for_a_module_below_it() {
    let scratch = Scratch::new("lane-inner-path");
    for directory in ["outer", "other", "filed"] {
        std::fs::create_dir(scratch.0.join(directory)).unwrap();
    }
    written(
        &scratch,
        &[
            ("outer/leaf.rs", b"#[test]\nfn stale() {}\n"),
            ("other/leaf.rs", b"#[test]\nfn real() {}\n"),
            (
                "filed.rs",
                b"#![path = \"moved\"]\nmod leaf;\n#[test]\nfn own() {}\n",
            ),
            ("filed/leaf.rs", b"#[test]\nfn stale() {}\n"),
            ("leaf.rs", b"#[test]\nfn real() {}\n"),
        ],
    );
    let source = scratch.0.join("lib.rs");
    let text = "mod outer {\n    #![path = \"other\"]\n    mod leaf;\n    #[test]\n    fn own() {}\n}\nmod filed;\n";
    let root = LaneRoot::new(text, &scratch.0, &source);
    let words = "a module on the way to the test opens with an inner path attribute, which the \
                 reader does not read: #![path = ";
    for (module, file) in [("outer", "lib.rs"), ("filed", "filed.rs")] {
        let told_so = |fault: Fault| {
            let reason = told(&fault).1;
            let named = reason.ends_with(&format!("/{file}'"));
            reason.starts_with(words) && named && !unweighed(&fault) && !no_scope(&fault)
        };
        let stale = format!("{module}::leaf::stale");
        let compiled = Arch::LANE.map(|arch| {
            let answer = root.lane_compiles(&stale, arch, false);
            answer.map_err(told_so)
        });
        assert_eq!(compiled, [Err(true), Err(true)], "{module}");
        let below = format!("{module}::leaf");
        let found = Arch::LANE.map(|arch| root.lane_witness(&below, arch).map_err(told_so));
        assert_eq!(found, [Err(true), Err(true)], "{module}");
        let own = format!("{module}::own");
        let compiled = both(|arch| root.lane_compiles(&own, arch, false));
        assert_eq!(compiled, (true, true), "{module}");
        let found = both(|arch| root.lane_witness(module, arch));
        assert_eq!(found, (Some(own.clone()), Some(own)), "{module}");
    }
}

const FIRST_FALSE: &str = "\
mod inline {
    #![cfg(any())]
    #![cfg(feature = \"wide\")]
    #[test]
    fn t() {}
}
mod noted {
    #![cfg(windows)]
    #![doc = \"target_arch\"]
    #[test]
    fn t() {}
}
#[cfg(any())]
#[cfg(feature = \"wide\")]
mod outer {
    #[test]
    fn t() {}
}
#[cfg(any())]
mod never {
    #[test]
    fn t() {}
}
mod leaves {
    #[cfg(any())]
    #[cfg(feature = \"wide\")]
    #[test]
    fn t() {}
    #[test]
    fn kept() {}
}
#[cfg(feature = \"wide\")]
#[cfg(any())]
mod divided;
mod divided {
    #[test]
    fn t() {}
}
mod diverges {
    fn stop() -> ! {
        fn t() {}
        loop {}
    }
    #[test]
    fn t() {}
}
mod twice {
    #[cfg(feature = \"wide\")]
    #[cfg(any())]
    #[test]
    fn t() {}
    struct Held; #[allow(dead_code)]
    #[cfg(false)]
    #[test]
    fn t() {}
    #[test]
    fn t() {}
}
";

#[test]
fn a_run_is_weighed_up_to_its_first_cfg_that_fails() {
    let scratch = Scratch::new("lane-first-false");
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new(FIRST_FALSE, &scratch.0, &source);
    let asked = [
        ("inline", true),
        ("inline::t", false),
        ("noted", true),
        ("noted::t", false),
        ("outer", true),
        ("outer::t", false),
        ("never", true),
        ("never::t", false),
        ("leaves::t", false),
    ];
    let answers = asked.map(|(test, module)| {
        let [x86_64, aarch64] = Arch::LANE.map(|arch| {
            let answer = root.lane_compiles(test, arch, module);
            answer.map_err(|fault| told(&fault).1.to_owned())
        });
        (test, x86_64, aarch64)
    });
    let left_out = asked.map(|(test, _)| (test, Ok(false), Ok(false)));
    assert_eq!(answers, left_out);
    for kept in ["leaves::kept", "twice::t", "divided::t", "diverges::t"] {
        let compiled = both(|arch| root.lane_compiles(kept, arch, false));
        assert_eq!(compiled, (true, true), "{kept}");
    }
    for module in ["divided", "diverges"] {
        let compiled = both(|arch| root.lane_compiles(module, arch, true));
        assert_eq!(compiled, (true, true), "{module}");
        let witness = Some(format!("{module}::t"));
        let found = both(|arch| root.lane_witness(module, arch));
        assert_eq!(found, (witness.clone(), witness), "{module}");
    }
    for module in ["inline", "noted", "outer", "never"] {
        assert_eq!(both(|arch| root.lane_witness(module, arch)), (None, None));
    }
    let witness = Some("leaves::kept".to_owned());
    let found = both(|arch| root.lane_witness("leaves", arch));
    assert_eq!(found, (witness.clone(), witness));
    for arch in Arch::LANE {
        for run in [
            "#![cfg(feature = \"wide\")]\n#![cfg(any())]",
            "#[cfg_attr(test, cfg(unix))]\n#[cfg(false)]",
        ] {
            let fault = attributes_hold(run, arch).unwrap_err();
            assert!(unweighed(&fault), "{run}: {fault}");
        }
        // A `doc` literal names no option, so the run ends at its `cfg` that fails.
        let noted = "#![doc = \"target_arch\"]\n#![cfg(any())]";
        assert_eq!(attributes_hold(noted, arch), Ok(false));
    }
}

#[test]
fn a_module_file_its_inner_cfg_leaves_out_is_counted_by_the_build_that_compiles_it_alone() {
    let scratch = Scratch::new("lane-file-left-out-sum");
    let padding = "/".repeat(5 << 20);
    let file = |arch: Arch| {
        let name = arch.name();
        format!("#![cfg(target_arch = \"{name}\")]\n#[test]\nfn t() {{}}\n{padding}\n")
    };
    let (wide, narrow) = (file(Arch::X86_64), file(Arch::Aarch64));
    written(
        &scratch,
        &[
            ("wide.rs", wide.as_bytes()),
            ("narrow.rs", narrow.as_bytes()),
        ],
    );
    let source = scratch.0.join("lib.rs");
    let text = "#[path = \"wide.rs\"]\nmod cpu;\n#[path = \"narrow.rs\"]\nmod cpu;\n";
    let root = LaneRoot::new(text, &scratch.0, &source);
    let compiled = Arch::LANE.map(|arch| {
        let answer = root.lane_compiles("cpu::t", arch, false);
        answer.map_err(|fault| told(&fault).1.to_owned())
    });
    assert_eq!(compiled, [Ok(true), Ok(true)]);
    let witness = Some("cpu::t".to_owned());
    let found = both(|arch| root.lane_witness("cpu", arch));
    assert_eq!(found, (witness.clone(), witness));
}

#[test]
fn a_module_file_below_a_scope_the_build_leaves_out_is_not_read() {
    let scratch = Scratch::new("lane-below-left-out");
    for directory in ["wide", "narrow"] {
        std::fs::create_dir(scratch.0.join(directory)).unwrap();
    }
    let returned: &[u8] = b"// note\r#[test]\nfn held() {}\n";
    written(
        &scratch,
        &[("wide/below.rs", returned), ("narrow/below.rs", returned)],
    );
    let source = scratch.0.join("lib.rs");
    let text = "mod wide {\n    #![cfg(target_arch = \"x86_64\")]\n    mod below;\n}\nmod narrow {\n    #![cfg(target_arch = \"aarch64\")]\n    mod below;\n}\n";
    let root = LaneRoot::new(text, &scratch.0, &source);
    for (arch, built, left_out) in [
        (Arch::X86_64, "wide", "narrow"),
        (Arch::Aarch64, "narrow", "wide"),
    ] {
        let held = format!("{left_out}::below::held");
        assert_eq!(root.lane_compiles(&held, arch, false), Ok(false), "{held}");
        let below = format!("{left_out}::below");
        assert_eq!(root.lane_compiles(&below, arch, true), Ok(false), "{below}");
        assert_eq!(root.lane_witness(left_out, arch), Ok(None), "{left_out}");
        assert_eq!(root.lane_witness(&below, arch), Ok(None), "{below}");
        let held = format!("{built}::below::held");
        let fault = root.lane_compiles(&held, arch, false).unwrap_err();
        let reason = fault.reason().to_str().unwrap();
        let words = "line 1: a carriage return with no line feed behind it";
        assert!(reason.starts_with(words), "{reason}");
        assert!(reason.ends_with(&format!("/{built}/below.rs'")), "{reason}");
    }
}

#[test]
fn a_root_its_own_inner_cfg_leaves_out_compiles_nothing_and_one_outside_the_tables_is_a_fault() {
    let scratch = Scratch::new("lane-root-gate");
    let source = scratch.0.join("lib.rs");
    let below = "mod m {\n    #[test]\n    fn t() {}\n}\n#[test]\nfn top() {}\n";
    for arch in Arch::LANE {
        let text = format!("#![cfg(target_arch = \"{}\")]\n{below}", arch.name());
        let root = LaneRoot::new(&text, &scratch.0, &source);
        for (test, module) in [("m", true), ("m::t", false), ("top", false)] {
            let answers = (
                root.lane_compiles(test, arch, module),
                root.lane_compiles(test, other(arch), module),
            );
            assert_eq!(answers, (Ok(true), Ok(false)), "{test}");
        }
        let found = (
            root.lane_witness("m", arch),
            root.lane_witness("m", other(arch)),
        );
        assert_eq!(found, (Ok(Some("m::t".to_owned())), Ok(None)));
        let left_out = root
            .scope_views(&[], other(arch))
            .map(|scope| scope.is_none());
        assert_eq!(left_out, Ok(true));
    }
    let text = format!("#![cfg(feature = \"wide\")]\n{below}");
    let root = LaneRoot::new(&text, &scratch.0, &source);
    let named = "/lib.rs: cfg(feature = \"wide\") names feature, which the workspace lane's build declares no value for";
    for arch in Arch::LANE {
        for (test, module) in [("m", true), ("m::t", false), ("top", false)] {
            let fault = root.lane_compiles(test, arch, module).unwrap_err();
            assert!(unweighed(&fault) && !no_scope(&fault), "{test}: {fault}");
            assert!(told(&fault).1.ends_with(named), "{test}: {fault}");
        }
        assert_eq!(root.lane_witness("m", arch), Ok(None));
    }
}

#[test]
fn a_last_scope_whose_block_comment_closes_is_weighed_as_any_other() {
    let scratch = Scratch::new("lane-closed-comment");
    let source = scratch.0.join("lib.rs");
    let text = "mod wide {\n    #![cfg(target_arch = \"x86_64\")]\n    /* a note /* nested */ */\n    #[test]\n    fn t() {}\n}\nmod narrow {\n    /* a note */\n    #![cfg(target_arch = \"aarch64\")]\n    #[test]\n    fn t() {}\n}\n";
    let root = LaneRoot::new(text, &scratch.0, &source);
    let compiles = |test: &str, module| both(|arch| root.lane_compiles(test, arch, module));
    assert_eq!(compiles("wide", true), (true, false));
    assert_eq!(compiles("wide::t", false), (true, false));
    assert_eq!(compiles("narrow", true), (false, true));
    assert_eq!(compiles("narrow::t", false), (false, true));
    let witness = |module: &str| both(|arch| root.lane_witness(module, arch));
    assert_eq!(witness("wide"), (Some("wide::t".to_owned()), None));
    assert_eq!(witness("narrow"), (None, Some("narrow::t".to_owned())));
}

#[test]
fn a_declaration_the_build_leaves_out_is_not_read_for_its_path_or_its_file() {
    let scratch = Scratch::new("lane-rejected-unread");
    let source = scratch.0.join("lib.rs");
    let held = " {\n    #[test]\n    fn t() {}\n}\n";
    let text = format!(
        "#[cfg(windows)]\n#[path = \"off\\x2ers\"]\nmod cooked;\nmod cooked{held}#[cfg(windows)]\nmod gone;\nmod gone{held}"
    );
    let root = LaneRoot::new(&text, &scratch.0, &source);
    for module in ["cooked", "gone"] {
        let test = format!("{module}::t");
        let compiled = both(|arch| root.lane_compiles(&test, arch, false));
        assert_eq!(compiled, (true, true), "{module}");
        let witness = Some(test.clone());
        let found = both(|arch| root.lane_witness(module, arch));
        assert_eq!(found, (witness.clone(), witness), "{module}");
    }
}

#[test]
fn an_unread_declaration_in_a_module_file_is_a_fault_that_names_that_file() {
    let scratch = Scratch::new("lane-unread-in-file");
    let parent: &[u8] =
        b"#[path = \"off\\x2ers\"]\nmod cooked;\n#[doc = stringify!(a[b[c[d]]])]\nmod ahead;\nmod gone;\n";
    written(&scratch, &[("parent.rs", parent)]);
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new("mod parent;\n", &scratch.0, &source);
    for arch in Arch::LANE {
        for (module, words) in [
            (
                "cooked",
                "the module cooked on the way to the test is declared with a path attribute",
            ),
            (
                "ahead",
                "the module ahead on the way to the test is declared behind an attribute",
            ),
            (
                "gone",
                "a module on the way to the test is declared with no file at ",
            ),
        ] {
            let read = root.scope_views(&["parent", module], arch);
            let fault = read.map(|_| ()).unwrap_err();
            assert!(!unweighed(&fault) && !no_scope(&fault), "{module}: {fault}");
            let reason = fault.reason().to_str().unwrap();
            assert!(reason.starts_with(words), "{module}: {reason}");
            assert!(reason.ends_with("/parent.rs'"), "{module}: {reason}");
        }
    }
}

#[test]
fn the_witness_search_charges_the_modules_its_scope_declares_directly_alone() {
    let scratch = Scratch::new("lane-charged-local");
    let source = scratch.0.join("lib.rs");
    let text = "mod a {\n    fn helper() {\n        mod local {}\n    }\n    #[cfg(any())]\n    mod never {}\n    #[test]\n    fn t() {}\n}\nmod b {\n    mod child {}\n    #[test]\n    fn t() {}\n}\n";
    let root = LaneRoot::new(text, &scratch.0, &source);
    for arch in Arch::LANE {
        let found = root.witness_within("a", arch, 1);
        assert_eq!(found, Ok(Some("a::t".to_owned())));
        let fault = root.witness_within("b", arch, 1).unwrap_err();
        let over = "the module b holds more than 1 module scopes";
        assert_eq!(told(&fault), ("Crash", over));
        let found = root.witness_within("b", arch, 2);
        assert_eq!(found, Ok(Some("b::t".to_owned())));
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
    assert_eq!(nested.witness_within("a", Arch::X86_64, 3).unwrap(), None);
    assert!(nested.witness_within("a", Arch::X86_64, 2).is_err());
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
        build.compiles("kestrike", attributes, false)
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
        Arch::LANE.map(|arch| Build { arch, mode }.compiles("kestrike", attributes, false))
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
        assert_eq!(asan.compiles(package, &own, false), Some(true), "{package}");
        for (other, foreign) in SANITIZED {
            if other != package {
                let gate = format!("#[cfg({foreign})]\n");
                assert_eq!(
                    asan.compiles(package, &gate, false),
                    None,
                    "{package}: {foreign}"
                );
            }
        }
        let script = top.join("crates").join(package).join("build.rs");
        let script = std::fs::read_to_string(script).expect(package);
        let written = format!("println!(\"cargo::rustc-cfg={flag}\")");
        assert!(script.contains(&written), "{package}: {written}");
    }
    assert_eq!(
        asan.compiles("another", "#[cfg(kestrike_asan)]\n", false),
        None
    );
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
        let admitted = Build { arch, mode }.compiles("kept-threads", run, false);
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

#[test]
fn a_test_behind_the_negation_of_its_package_s_sanitizer_flag_is_compiled_by_both_readers() {
    use super::lane::{Build, Mode, SANITIZED};

    let scratch = Scratch::new("lane-sanitized");
    let source = scratch.0.join("lib.rs");
    for (krate, flag) in SANITIZED {
        let run = format!("#[cfg(not({flag}))]\n#[test]\n");
        for arch in Arch::LANE {
            let mode = Mode::Plain;
            let listed = attributes_hold(&run, arch).ok();
            let admitted = Build { arch, mode }.compiles(krate, &run, false);
            assert_eq!((listed, admitted), (Some(true), Some(true)), "{flag}");
        }
        let text = format!("{run}fn kept() {{}}\n#[cfg({flag})]\n#[test]\nfn dropped() {{}}\n");
        let root = LaneRoot::new(&text, &scratch.0, &source);
        let compiles = |test: &str| both(|arch| root.lane_compiles(test, arch, false));
        assert_eq!(compiles("kept"), (true, true), "{flag}");
        assert_eq!(compiles("dropped"), (false, false), "{flag}");
    }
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
    assert_eq!(LANE_FEATURES_OFF, [(PACKAGE, "measure")]);
    let other = super::lane::cfg_holds("kestrike-tools", "feature = \"measure\"", Arch::X86_64);
    assert!(other.is_err_and(|fault| unweighed(&fault)));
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
    for (_, feature) in LANE_FEATURES_OFF {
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
/// that an enabled feature lists, to a fixed point. An entry `key/feature` also turns on the
/// feature named `key`, as Cargo does for a dependency feature with no `?`. An entry `dep:key` or
/// `key?/feature` names no feature of the table.
fn enabled(
    table: &std::collections::BTreeMap<String, Vec<String>>,
    asked: Vec<String>,
) -> BTreeSet<String> {
    let (mut on, mut pending) = (BTreeSet::new(), asked);
    while let Some(entry) = pending.pop() {
        let named = match entry.split_once('/') {
            Some((key, _)) if !key.ends_with('?') => key.to_owned(),
            Some(_) => continue,
            None => entry,
        };
        if !named.starts_with("dep:") && on.insert(named.clone()) {
            pending.extend(table.get(&named).into_iter().flatten().cloned());
        }
    }
    on
}

fn names_package(
    key: &str,
    spec: Option<&toml::de::DeTable<'_>>,
    aliases: &BTreeSet<String>,
) -> bool {
    let field = |name: &str| {
        spec.and_then(|spec| spec.get(name))
            .map(toml::Spanned::get_ref)
    };
    if matches!(field("workspace"), Some(toml::de::DeValue::Boolean(true))) {
        return aliases.contains(key);
    }
    match field("package") {
        Some(toml::de::DeValue::String(package)) => package.as_ref() == PACKAGE,
        _ => key == PACKAGE,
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
        let held = LANE_FEATURES_OFF
            .iter()
            .filter(|(krate, name)| *krate == PACKAGE && on.contains(*name));
        held.map(|(_, name)| (*name).to_owned()).collect()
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
            for kind in [
                "dependencies",
                "dev-dependencies",
                "dev_dependencies",
                "build-dependencies",
                "build_dependencies",
            ] {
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

#[test]
fn a_strong_entry_an_inherited_key_and_an_underscore_table_are_read_as_cargo_reads_them() {
    let own = |features: &str| {
        let text = format!("[package]\nname = \"kestrike\"\n\n[features]\n{features}");
        (OWN.to_owned(), text)
    };
    let member = |text: &str| ("crates/member/Cargo.toml".to_owned(), text.to_owned());
    let root = |text: &str| ("Cargo.toml".to_owned(), text.to_owned());
    let named = |place: &str| vec![format!("{place} turns on measure")];
    let keyed = "measure = []\nhelper = [\"dep:helper\", \"measure\"]\n";
    let strong = format!("{keyed}timed = [\"helper/x\"]\ndefault = [\"timed\"]\n");
    assert_eq!(
        turned_on(&[own(&strong)]),
        named("crates/kestrike/Cargo.toml: default")
    );
    let weak = format!("{keyed}timed = [\"helper?/x\"]\ndefault = [\"timed\"]\n");
    assert_eq!(turned_on(&[own(&weak)]), Vec::<String>::new());

    let plain = "measure = []\n";
    let other =
        "[workspace.dependencies]\nkestrike = { package = \"other\", path = \"crates/other\" }\n";
    let inherits = "[dependencies]\nkestrike = { workspace = true, features = [\"measure\"] }\n";
    assert_eq!(
        turned_on(&[root(other), own(plain), member(inherits)]),
        Vec::<String>::new()
    );
    let direct = "[workspace.dependencies]\nkestrike = { path = \"crates/kestrike\" }\n";
    assert_eq!(
        turned_on(&[root(direct), own(plain), member(inherits)]),
        named("crates/member/Cargo.toml: dependencies.kestrike")
    );

    for (table, place) in [
        ("[dev_dependencies]", "dev_dependencies.kestrike"),
        ("[build_dependencies]", "build_dependencies.kestrike"),
        (
            "[target.'cfg(unix)'.dev_dependencies]",
            "target.cfg(unix).dev_dependencies.kestrike",
        ),
    ] {
        let text =
            format!("{table}\nkestrike = {{ path = \"../kestrike\", features = [\"measure\"] }}\n");
        assert_eq!(
            turned_on(&[own(plain), member(&text)]),
            named(&format!("crates/member/Cargo.toml: {place}")),
            "{table}"
        );
    }
}

/// The witness search holds the bytes of the module paths it enqueues and of the code of
/// the scope views it keeps to a budget, [`WITNESS_BYTES`] for a listing. Nine module
/// files of seven and a half mebibytes each, none with a test, pass that budget: the
/// search reads eight of them within it and ends with the search's fault at the ninth,
/// where a count of scopes alone reads all nine and answers that no witness stands.
///
/// [`WITNESS_BYTES`]: super::lane::WITNESS_BYTES
#[test]
fn the_witness_search_holds_its_paths_and_views_to_a_byte_budget() {
    let scratch = Scratch::new("lane-witness-bytes");
    std::fs::create_dir(scratch.0.join("heavy")).unwrap();
    let padding = "/".repeat(15 << 19);
    let file = format!("fn helper() {{}}\n{padding}\n");
    let names: Vec<String> = (0..9).map(|at| format!("heavy/m{at}.rs")).collect();
    let files: Vec<(&str, &[u8])> = names
        .iter()
        .map(|name| (name.as_str(), file.as_bytes()))
        .collect();
    written(&scratch, &files);
    let declared: String = (0..9).map(|at| format!("    mod m{at};\n")).collect();
    let text = format!("mod heavy {{\n{declared}}}\n");
    let source = scratch.0.join("lib.rs");
    let root = LaneRoot::new(&text, &scratch.0, &source);
    let found = root.lane_witness("heavy", Arch::X86_64);
    let over = format!(
        "the search below the module heavy holds more than {} bytes of module paths and scope \
         views",
        64 << 20
    );
    assert_eq!(
        found.as_ref().map_err(told),
        Err(("Crash", over.as_str())),
        "nine files of {} bytes",
        file.len()
    );

    // A search whose paths and views fit its budget to the byte gives its witness, and one
    // byte less is the search's fault: the module's path and view, the paths of its two
    // modules, and the views of both, the second of which holds the test.
    let arch = Arch::X86_64;
    let small =
        "mod m {\n    mod one {}\n    mod two {\n        #[test]\n        fn last() {}\n    }\n}\n";
    let root = LaneRoot::new(small, &scratch.0, &source);
    let view = |names: &[&str]| root.scope_views(names, arch).unwrap().unwrap().code().len();
    let paths = "m".len() + "m::one".len() + "m::two".len();
    let charged = paths + view(&["m"]) + view(&["m", "one"]) + view(&["m", "two"]);
    let found = root.witness_bounded("m", arch, 8, charged);
    assert_eq!(found, Ok(Some("m::two::last".to_owned())));
    let fault = root.witness_bounded("m", arch, 8, charged - 1).unwrap_err();
    let over = format!(
        "the search below the module m holds more than {} bytes of module paths and scope views",
        charged - 1
    );
    assert_eq!(told(&fault), ("Crash", over.as_str()));

    // A witness that stands in a scope inside the budget is given, though the module
    // beside it is never read: the budget holds the first scope and the one path it adds.
    let first = "mod w {\n    #[test]\n    fn first() {}\n    mod rest {\n        fn helper() {}\n    }\n}\n";
    let root = LaneRoot::new(first, &scratch.0, &source);
    let view = root
        .scope_views(&["w"], arch)
        .unwrap()
        .unwrap()
        .code()
        .len();
    let inside = "w".len() + view + "w::rest".len();
    let found = root.witness_bounded("w", arch, 8, inside);
    assert_eq!(found, Ok(Some("w::first".to_owned())));
    // The root and the module are read, and the module beside the test is not.
    assert_eq!(root.lookups(), 2);
}
