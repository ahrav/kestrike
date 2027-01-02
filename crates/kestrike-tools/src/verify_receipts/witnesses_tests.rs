//! A name that leaves its directory, a manifest or source outside UTF-8 and a crate with no root
//! are faults. A required witness that matches zero source tests also raises a problem.

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use super::fault::Fault;
use super::lane::Arch;
use super::witnesses::{compiled_ignores, libtest_root, witness_sources};
use crate::paths::tests::Scratch;
use crate::selector::parse_listing;
use crate::text::Text;

pub(super) fn written(top: &Path, files: &[(&str, &[u8])]) {
    for (name, bytes) in files {
        let path = top.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        File::create_new(path).unwrap().write_all(bytes).unwrap();
    }
}

fn told(fault: &Fault) -> (&str, &str) {
    (fault.class(), fault.reason().to_str().unwrap())
}

const MANIFEST: &[u8] = b"[package]
name = \"demo\"
edition = \"2024\"
path = \"src/lib.rs\"

[[test]]
name = \"unit\"
path = \"src/unit.rs\"

[[test]]
name = \"spaced\"
harness = false
path = \"src/spaced.rs\"

[[test]]
name = \"outside\"
path = \"tests/outside.rs\"

[[bin]]
name = \"tool\"\r\npath = \"src/tool.rs\"\r\n
[lib]
name = \"demo_crate\"
";

#[test]
fn a_libtest_target_roots_in_the_library_or_under_tests() {
    let scratch = Scratch::new("witness-roots");
    let top = &scratch.0;
    written(
        top,
        &[
            ("crates/demo-crate/Cargo.toml", MANIFEST),
            (
                "crates/binary/Cargo.toml",
                b"name = \"x\"\npath = \"src/x.rs\"\n\xff",
            ),
            ("crates/demo-crate/src/lib.rs", b"mod a;\r\n"),
            ("crates/demo-crate/src/unit.rs", b"mod b;\r\n"),
            ("crates/demo-crate/src/tool.rs", b"mod c;\n"),
            ("crates/demo-crate/src/main.rs", b"fn main() {}\n"),
            ("crates/demo-crate/src/spaced.rs", b"fn main() {}\n"),
            ("crates/demo-crate/tests/outside.rs", b""),
            (
                "crates/demo-crate/tests/service.rs",
                b"mod helper;\r\n#[test]\r\nfn runs() {}\n",
            ),
            (
                "crates/demo-crate/tests/returned.rs",
                b"// a\r#[test]\nfn runs() {}\n",
            ),
            ("crates/rootless/Cargo.toml", b"[package]\nname = \"rootless\"\n"),
            ("crates/rootless/src/other.rs", b""),
            (
                "crates/mainless/Cargo.toml",
                b"[package]\nname = \"mainless\"\n\n[[test]]\nname = \"x\"\npath = \"src/main.rs\"\n",
            ),
            ("crates/mainless/src/other.rs", b""),
            (
                "crates/sourceless/Cargo.toml",
                b"[package]\nname = \"sourceless\"\n\n[[test]]\nname = \"spaced\"\nharness = false\npath = \"src/spaced.rs\"\n",
            ),
            ("crates/sourceless/src/other.rs", b""),
            ("crates/returned/Cargo.toml", b"[package]\nname = \"returned\"\n"),
            ("crates/returned/src/lib.rs", b"mod a;\n// a\rmod b;\n"),
        ],
    );
    let package = top.join("crates/demo-crate");
    let header = |root: &str| format!("     Running {root} (target/debug/deps/");
    for (target, text, directory, listed) in [
        ("demo_crate", "mod a;\n", "src", "unittests src/lib.rs"),
        ("unit", "mod b;\n", "src", "src/unit.rs"),
        ("tool", "mod c;\n", "src", "unittests src/tool.rs"),
        (
            "service",
            "mod helper;\n#[test]\nfn runs() {}\n",
            "tests",
            "tests/service.rs",
        ),
    ] {
        let root = libtest_root(top, "demo-crate", target).unwrap();
        assert_eq!(root.text(), text, "{target}");
        assert_eq!(root.directory(), package.join(directory), "{target}");
        let names = ["a::one".to_owned()];
        let ignored = ["a::two".to_owned()];
        let (all, ignores) = root.listings(&names, &ignored);
        assert_eq!(
            all,
            format!(
                "{}{target}-0123abcd)\na::one: test\na::two: test\n\n2 tests, 0 benchmarks\n",
                header(listed)
            )
        );
        assert_eq!(
            ignores,
            format!(
                "{}{target}-0123abcd)\na::two: test\n\n1 test, 0 benchmarks\n",
                header(listed)
            )
        );
        let parsed = parse_listing(&Text::from(all), "--list").unwrap();
        let expected = vec![(
            target.to_owned(),
            vec!["a::one".to_owned(), "a::two".to_owned()],
        )];
        assert_eq!(parsed, expected, "{target}");
    }
    for (krate, target, class) in [
        ("demo-crate", "../service", "ValueError"),
        ("demo-crate", "", "ValueError"),
        ("..", "service", "ValueError"),
        ("demo-crate", "absent", "FileNotFoundError"),
        ("absent", "service", "FileNotFoundError"),
        ("binary", "x", "UnicodeDecodeError"),
        ("rootless", "rootless", "ValueError"),
        ("mainless", "x", "IndexError"),
        ("sourceless", "spaced", "IndexError"),
        ("demo-crate", "returned", "ValueError"),
        ("returned", "returned", "OSError"),
    ] {
        let fault = libtest_root(top, krate, target).err().unwrap();
        assert_eq!(fault.class(), class, "{krate} {target}: {fault}");
    }
    for name in ["", ".", "..", "../demo-crate", "demo-crate/", "a\0b"] {
        let fault = libtest_root(top, name, "service").err().unwrap();
        assert_eq!(fault.class(), "ValueError", "{name:?}");
        assert!(told(&fault).1.ends_with(" names no entry of its directory"));
    }
    let fault = libtest_root(top, "demo-crate", "returned").err().unwrap();
    let words = fault.to_string();
    let tail = "tests/returned.rs: line 1: a carriage return with no line feed behind it";
    assert!(words.ends_with(tail), "{words}");
    let fault = libtest_root(top, "returned", "returned").err().unwrap();
    let words = fault.to_string();
    assert!(words.contains("line 2: a carriage return"), "{words}");
    let fault = libtest_root(top, "rootless", "rootless").err().unwrap();
    let words = "the manifest of rootless leaves rootless to src/lib.rs or src/main.rs, where no \
                 regular file stands";
    assert_eq!(told(&fault), ("ValueError", words));
}

#[test]
fn a_package_with_main_rs_alone_lists_its_library_s_name_under_that_binary_root() {
    let scratch = Scratch::new("witness-binary");
    let top = &scratch.0;
    written(
        top,
        &[
            (
                "crates/solo-kit/Cargo.toml",
                b"[package]\nname = \"solo-kit\"\n",
            ),
            ("crates/solo-kit/src/main.rs", b"mod a;\nfn main() {}\n"),
            ("crates/duo/Cargo.toml", b"[package]\nname = \"duo\"\n"),
            ("crates/duo/src/lib.rs", b"mod b;\n"),
        ],
    );
    let root = libtest_root(top, "solo-kit", "solo_kit").unwrap();
    assert_eq!(root.text(), "mod a;\nfn main() {}\n");
    assert_eq!(root.directory(), top.join("crates/solo-kit/src"));
    let (all, _) = root.listings(&[], &[]);
    let header = "     Running unittests src/main.rs (target/debug/deps/solo_kit-0123abcd)\n";
    assert!(all.starts_with(header), "{all}");
    let root = libtest_root(top, "duo", "duo").unwrap();
    assert_eq!(root.text(), "mod b;\n");
    let (all, _) = root.listings(&[], &[]);
    let header = "     Running unittests src/lib.rs (target/debug/deps/duo-0123abcd)\n";
    assert!(all.starts_with(header), "{all}");
}

/// The listing reader takes `tests/<target>.rs` for a target's root only where the crate's
/// manifest builds the target at that file. A file of the target's name that no `[[test]]`
/// table names, in a crate with automatic discovery off, and a flat file beside a table that
/// roots the target at another path are refused with the manifest's words, and the reader
/// follows no other path. A target the manifest roots at another path is refused with those
/// words where no flat file stands too. A target that no table names and no file gives keeps
/// the fault of the file's read.
#[test]
fn a_libtest_target_the_manifest_does_not_build_under_tests_is_refused() {
    let scratch = Scratch::new("witness-built");
    let top = &scratch.0;
    written(
        top,
        &[
            (
                "crates/kit/Cargo.toml",
                b"[package]\nname = \"kit\"\nautotests = false\n\n[[test]]\nname = \"cases\"\n\n\
                  [[test]]\nname = \"nested\"\npath = \"tests/nested/main.rs\"\n\n\
                  [[test]]\nname = \"deep\"\npath = \"tests/deep/main.rs\"\n",
            ),
            ("crates/kit/tests/cases.rs", b"#[test]\nfn runs() {}\n"),
            ("crates/kit/tests/launcher.rs", b"#[test]\nfn runs() {}\n"),
            ("crates/kit/tests/nested.rs", b"#[test]\nfn decoy() {}\n"),
            (
                "crates/kit/tests/nested/main.rs",
                b"#[test]\nfn runs() {}\n",
            ),
            ("crates/kit/tests/deep/main.rs", b"#[test]\nfn runs() {}\n"),
        ],
    );
    let root = libtest_root(top, "kit", "cases").unwrap();
    assert_eq!(root.text(), "#[test]\nfn runs() {}\n");
    let fault = libtest_root(top, "kit", "launcher").err().unwrap();
    let unbuilt = "the manifest of kit builds no test target launcher at tests/launcher.rs";
    assert_eq!(told(&fault), ("ValueError", unbuilt));
    let fault = libtest_root(top, "kit", "nested").err().unwrap();
    let elsewhere = "the manifest of kit roots nested at tests/nested/main.rs, and a target's \
                     listing is read from tests/nested.rs alone";
    assert_eq!(told(&fault), ("ValueError", elsewhere));
    let fault = libtest_root(top, "kit", "deep").err().unwrap();
    let elsewhere = "the manifest of kit roots deep at tests/deep/main.rs, and a target's \
                     listing is read from tests/deep.rs alone";
    assert_eq!(told(&fault), ("ValueError", elsewhere));
    let fault = libtest_root(top, "kit", "ghost").err().unwrap();
    assert_eq!(fault.class(), "FileNotFoundError");
}

/// The listing reader roots a crate's library by the manifest read too. A manifest that roots
/// the library at another file is refused with the manifest's words ahead of any source read:
/// the `src/lib.rs` that stands beside it holds a lone carriage return, which a read of it
/// would refuse with another fault.
#[test]
fn a_library_the_manifest_roots_at_another_file_is_refused_ahead_of_any_read() {
    let scratch = Scratch::new("witness-library");
    let top = &scratch.0;
    written(
        top,
        &[
            (
                "crates/far/Cargo.toml",
                b"[package]\nname = \"far\"\n\n[lib]\npath = \"src/other.rs\"\n",
            ),
            ("crates/far/src/lib.rs", b"// stale\r#[test]\nfn old() {}\n"),
            ("crates/far/src/other.rs", b"#[test]\nfn runs() {}\n"),
            ("crates/bare/src/lib.rs", b"#[test]\nfn runs() {}\n"),
        ],
    );
    let fault = libtest_root(top, "far", "far").err().unwrap();
    let words = "the manifest of far roots its library at src/other.rs";
    assert_eq!(told(&fault), ("ValueError", words));
    let fault = libtest_root(top, "bare", "bare").err().unwrap();
    assert_eq!(fault.class(), "FileNotFoundError");
    assert!(told(&fault).1.contains("crates/bare/Cargo.toml"), "{fault}");
}

/// A target is listed from the one root its manifest declares: a binary's table at
/// `src/main.rs` reads that root alone, a table at another file directly in `src` reads that
/// file and not the library beside it, and a table at `src/lib.rs` and the library read the
/// library's root. The bytes, the module directory and the header are one root's. The table
/// `other` stands at `src/held.rs`, so a root made from the target's name, `src/other.rs`,
/// reads no file where the manifest's `path` gives one.
#[test]
fn a_libtest_target_at_the_binary_root_reads_that_root_alone() {
    let scratch = Scratch::new("witness-binary");
    let top = &scratch.0;
    written(
        top,
        &[
            (
                "crates/duo/Cargo.toml",
                b"[package]\nname = \"duo\"\n\n[[bin]]\nname = \"tool\"\npath = \"src/main.rs\"\n\n\
                  [[test]]\nname = \"unit\"\npath = \"src/unit.rs\"\n\n\
                  [[test]]\nname = \"other\"\npath = \"src/held.rs\"\n\n\
                  [[test]]\nname = \"whole\"\npath = \"src/lib.rs\"\n",
            ),
            ("crates/duo/src/lib.rs", b"#[test]\nfn library() {}\n"),
            (
                "crates/duo/src/main.rs",
                b"#[test]\nfn binary() {}\n\nfn main() {}\n",
            ),
            ("crates/duo/src/unit.rs", b"#[test]\nfn unit() {}\n"),
            ("crates/duo/src/held.rs", b"#[test]\nfn held() {}\n"),
        ],
    );
    let library = "#[test]\nfn library() {}\n";
    let binary = "#[test]\nfn binary() {}\n\nfn main() {}\n";
    let unit = "#[test]\nfn unit() {}\n";
    let held = "#[test]\nfn held() {}\n";
    for (target, text, listed) in [
        ("tool", binary, "unittests src/main.rs"),
        ("unit", unit, "src/unit.rs"),
        ("other", held, "src/held.rs"),
        ("whole", library, "src/lib.rs"),
        ("duo", library, "unittests src/lib.rs"),
    ] {
        let root = libtest_root(top, "duo", target).unwrap();
        assert_eq!(root.text(), text, "{target}");
        assert_eq!(root.directory(), top.join("crates/duo/src"), "{target}");
        let (all, _) = root.listings(&[], &[]);
        let header = format!("     Running {listed} (target/debug/deps/{target}-0123abcd)\n");
        assert!(all.starts_with(&header), "{target}: {all}");
    }
}

/// A libtest root under `tests` reads without its one leading byte order mark and with its
/// interpreter line blank, also where that line opens a comment.
#[test]
fn a_libtest_root_reads_without_its_leading_mark_and_its_interpreter_line() {
    let scratch = Scratch::new("witness-mark");
    let top = &scratch.0;
    written(
        top,
        &[
            ("crates/kit/Cargo.toml", b"[package]\nname = \"kit\"\n"),
            (
                "crates/kit/tests/marked.rs",
                "\u{feff}#[test]\nfn runs() {}\n".as_bytes(),
            ),
            (
                "crates/kit/tests/twice.rs",
                "\u{feff}\u{feff}#[test]\nfn runs() {}\n// \u{feff}\n".as_bytes(),
            ),
            (
                "crates/kit/tests/line.rs",
                b"#!/bin/tool /*\n#[test]\nfn runs() {}\n",
            ),
        ],
    );
    let root = libtest_root(top, "kit", "marked").unwrap();
    assert_eq!(root.text(), "#[test]\nfn runs() {}\n");
    let root = libtest_root(top, "kit", "twice").unwrap();
    assert_eq!(root.text(), "\u{feff}#[test]\nfn runs() {}\n// \u{feff}\n");
    let root = libtest_root(top, "kit", "line").unwrap();
    let blank = " ".repeat("#!/bin/tool /*".len());
    assert_eq!(root.text(), format!("{blank}\n#[test]\nfn runs() {{}}\n"));
}

#[test]
fn a_required_witness_that_names_no_source_test_is_a_problem() {
    let scratch = Scratch::new("witness-sources");
    let top = &scratch.0;
    written(
        top,
        &[
            (
                "crates/kestrike/Cargo.toml",
                b"[package]\nname = \"kestrike\"\n",
            ),
            (
                "crates/kestrike/src/lib.rs",
                b"mod net;\nmod storage;\nmod flat;\n",
            ),
            ("crates/kestrike/src/net/mod.rs", b"mod put_tests;\n"),
            (
                "crates/kestrike/src/net/put_tests.rs",
                b"#[test]\nfn put() {}\n",
            ),
            ("crates/kestrike/src/storage/mod.rs", b"mod device;\n"),
            (
                "crates/kestrike/src/storage/device/arena.rs",
                b"fn a() {}\n",
            ),
            ("crates/kestrike/src/storage/notes.txt", b"#[test]\n"),
            (
                "crates/kestrike/src/flat.rs",
                b"#[test]\nfn flat_test() {}\nfn helper_fn () {}\nmacro_fn edge() {}\n",
            ),
            ("crates/kestrike/src/early/a.rs", b"\xff"),
            ("crates/kestrike/src/early/b.rs", b"#[test]\n"),
            ("crates/kestrike/src/late/a.rs", b"#[test]\n"),
            ("crates/kestrike/src/late/b/c.rs", b"\xff"),
        ],
    );
    let modules = ["net", "storage", "flat", "absent", "net::put_tests", "late"];
    let tests = [
        "net::put_tests::put",
        "flat::flat_test",
        "flat::helper_fn",
        "flat::edge",
        "flat::test",
        "ghost::held",
    ];
    let problems = witness_sources(top, "kestrike", "kestrike", &modules, &tests).unwrap();
    let absent =
        "is no #[test] fn under its module path in the target kestrike of the kestrike sources";
    assert_eq!(
        problems,
        [
            "kestrike/kestrike: required module storage holds no #[test] in its sources".to_owned(),
            "kestrike/kestrike: required module absent holds no #[test] in its sources".to_owned(),
            format!("kestrike/kestrike: required test flat::helper_fn {absent}"),
            format!("kestrike/kestrike: required test flat::edge {absent}"),
            format!("kestrike/kestrike: required test flat::test {absent}"),
            format!("kestrike/kestrike: required test ghost::held {absent}"),
        ]
    );
    let clean = witness_sources(top, "kestrike", "kestrike", &["net"], &tests[..2]).unwrap();
    assert!(clean.is_empty());
    let fault = witness_sources(top, "kestrike", "kestrike", &["early"], &[]).unwrap_err();
    assert_eq!(fault.class(), "UnicodeDecodeError");
    assert!(told(&fault).1.contains("early/a.rs"), "{fault}");
    for module in ["..", "net::..::flat", "net/put_tests", "::net", "net::"] {
        let fault = witness_sources(top, "kestrike", "kestrike", &[module], &[]).unwrap_err();
        assert_eq!(fault.class(), "ValueError", "{module}");
    }
    let fault = witness_sources(top, "../kestrike", "kestrike", &["net"], &[]).unwrap_err();
    assert_eq!(fault.class(), "ValueError");
}

/// A required test is one that a build of the lane compiles: the compiler builds `named.rs` for
/// `m` and leaves the file `m.rs` beside it. `gone` stands in that file alone, `arm` behind a
/// `cfg` of one architecture and `off` behind one that no build holds. Where the `#` of the
/// module's attribute stands apart from its `[`, the reader follows it into neither file, so each
/// of the four is a problem. So is a test of `src/lib.rs` in a package whose manifest roots its
/// library at another file.
#[test]
fn a_required_test_that_no_build_of_the_lane_compiles_is_a_problem() {
    let scratch = Scratch::new("witness-beside");
    let top = &scratch.0;
    let named = "#[test]\nfn t() {}\n#[cfg(target_arch = \"aarch64\")]\n#[test]\nfn arm() {}\n\
                 #[cfg(any())]\n#[test]\nfn off() {}\n";
    let beside = "#[test]\nfn t() {}\n#[test]\nfn gone() {}\n";
    for (krate, head, library) in [
        ("touching", "#[path", ""),
        ("apart", "# [path", ""),
        ("stale", "#[path", "\n[lib]\npath = \"src/m.rs\"\n"),
    ] {
        let root = format!("{head} = \"named.rs\"]\nmod m;\n");
        let manifest = format!("[package]\nname = \"{krate}\"\n{library}");
        for (file, text) in [
            ("Cargo.toml", manifest.as_str()),
            ("src/lib.rs", root.as_str()),
            ("src/named.rs", named),
            ("src/m.rs", beside),
        ] {
            let path = format!("crates/{krate}/{file}");
            written(top, &[(path.as_str(), text.as_bytes())]);
        }
    }
    let tests = ["m::t", "m::gone", "m::arm", "m::off"];
    let problems = |krate| witness_sources(top, krate, krate, &[], &tests).unwrap();
    let words = "is no #[test] fn under its module path in the target";
    let named = |krate: &str, tests: &[&str]| -> Vec<String> {
        let line = |test| {
            format!("{krate}/{krate}: required test {test} {words} {krate} of the {krate} sources")
        };
        tests.iter().map(line).collect()
    };
    let expected = named("touching", &["m::gone", "m::off"]);
    assert_eq!(problems("touching"), expected);
    assert_eq!(problems("apart"), named("apart", &tests));
    let rooted = "the manifest of stale roots its library at src/m.rs";
    let stale = problems("stale");
    assert!(
        stale.len() == 4 && stale.iter().all(|line| line.ends_with(rooted)),
        "{stale:?}"
    );
}

#[test]
fn the_compiled_ignores_are_the_declared_ones_in_their_order() {
    let compiled = ["a::x".to_owned(), "b::y".to_owned()];
    let problem = |declared: &[&str]| {
        compiled_ignores("kestrike", "unit", Arch::Aarch64, &compiled, declared)
    };
    assert_eq!(problem(&["a::x", "b::y"]), None);
    assert_eq!(
        problem(&["b::y", "a::x"]).unwrap(),
        "kestrike/unit on aarch64: the sources compile the ignores ['a::x', 'b::y'], and the inventory declares ['b::y', 'a::x']"
    );
    assert_eq!(
        problem(&["a::x"]).unwrap(),
        "kestrike/unit on aarch64: the sources compile the ignores ['a::x', 'b::y'], and the inventory declares ['a::x']"
    );
    assert_eq!(
        compiled_ignores("kestrike", "unit", Arch::X86_64, &[], &["it's"]).unwrap(),
        "kestrike/unit on x86_64: the sources compile the ignores [], and the inventory declares [\"it's\"]"
    );
}

/// The listing reader walks a root with its sibling's declarations in the place of the
/// include. A module of the sibling whose gate the lane's tables give no value for is a
/// fault that opens with the sibling file's path, where the fault held no path at all; a
/// module of the sibling behind a gate the tables weigh is read and its test is compiled.
#[test]
fn a_listing_s_refused_gate_names_the_sibling_file_that_holds_its_declaration() {
    use super::lane::unweighed;

    let scratch = Scratch::new("witness-sibling-gates");
    let top = &scratch.0;
    let wide = "#[cfg(feature = \"wide\")]\n";
    let tree = format!("{wide}mod gated;\n#[cfg(test)]\nmod known;\n");
    written(
        top,
        &[
            (
                "crates/k/Cargo.toml",
                b"[package]\nname = \"k\"\nedition = \"2024\"\n",
            ),
            ("crates/k/src/lib.rs", b"::core::include!(\"mod.rs\");\n"),
            ("crates/k/src/mod.rs", tree.as_bytes()),
            ("crates/k/src/known.rs", b"#[test]\nfn t() {}\n"),
        ],
    );
    let root = libtest_root(top, "k", "k").unwrap();
    let lane = root.lane();
    let Err(fault) = lane.scope_views(&["gated"], Arch::X86_64) else {
        panic!("the gate of gated is weighed");
    };
    assert!(unweighed(&fault), "{fault}");
    let place = format!("{}: cfg(feature", top.join("crates/k/src/mod.rs").display());
    let (_, reason) = told(&fault);
    assert!(reason.starts_with(&place), "{reason}");
    assert!(lane.scope_views(&["known"], Arch::X86_64).is_ok());
    assert_eq!(
        lane.lane_compiles("known::t", Arch::X86_64, false),
        Ok(true)
    );
}

/// The lane's root and each module file its walk opens are held to the checkout the root is
/// read in. A root that is a link to a file outside the checkout is a fault of the root's
/// read with its path. Below a root inside it, a module file that resolves outside, by a
/// `#[path]` attribute or by a link at its default place, is a fault of the lookup with
/// the file's path, on each architecture; a module file of the checkout compiles its test.
#[test]
fn a_lane_s_root_and_its_module_files_are_held_to_the_checkout() {
    use std::os::unix::fs::symlink;

    let scratch = Scratch::new("witness-outside-checkout");
    let top = &scratch.0.join("checkout");
    let test: &[u8] = b"#[test]\nfn t() {}\n";
    let declared =
        b"#[path = \"../../../../outside/leaf.rs\"]\nmod leaf;\nmod linked;\nmod plain;\n";
    written(
        &scratch.0,
        &[
            ("outside/leaf.rs", test),
            ("checkout/crates/k/Cargo.toml", b"[package]\nname = \"k\"\n"),
            ("checkout/crates/k/src/lib.rs", declared),
            ("checkout/crates/k/src/plain.rs", test),
            ("checkout/crates/r/Cargo.toml", b"[package]\nname = \"r\"\n"),
            ("checkout/crates/r/src/other.rs", b""),
        ],
    );
    let outside = scratch.0.join("outside/leaf.rs");
    symlink(&outside, top.join("crates/k/src/linked.rs")).unwrap();
    symlink(&outside, top.join("crates/r/src/lib.rs")).unwrap();
    let refused = |fault: &Fault, file: &str| {
        let (_, reason) = told(fault);
        reason.contains("the file resolves outside the checkout") && reason.contains(file)
    };
    let fault = libtest_root(top, "r", "r").err().unwrap();
    assert!(refused(&fault, "crates/r/src/lib.rs"), "{fault}");
    let root = libtest_root(top, "k", "k").unwrap();
    let lane = root.lane();
    for arch in Arch::LANE {
        for (test, file) in [
            ("leaf::t", "outside/leaf.rs"),
            ("linked::t", "src/linked.rs"),
        ] {
            let fault = lane.lane_compiles(test, arch, false).unwrap_err();
            assert!(refused(&fault, file), "{test}: {fault}");
        }
        assert_eq!(lane.lane_compiles("plain::t", arch, false), Ok(true));
    }
}

/// The listing reader opens the sibling of an include inside an inline module for the
/// architecture whose build compiles the module. A sibling with a carriage return alone,
/// included by a module of one architecture, is no fault of the root's read and none of the
/// other architecture's listing; it is that architecture's fault, with the sibling's path. A
/// sibling of a module both builds compile is spliced and its test is listed.
#[test]
fn a_listing_opens_the_sibling_of_an_inline_module_for_the_build_that_compiles_the_module() {
    let scratch = Scratch::new("witness-sibling-selected");
    let top = &scratch.0;
    let root = concat!(
        "#[cfg(target_arch = \"aarch64\")]\nmod arm {\n    ::core::include!(\"returned.rs\");\n}\n",
        "mod on {\n    ::core::include!(\"body.rs\");\n}\n",
    );
    written(
        top,
        &[
            (
                "crates/k/Cargo.toml",
                b"[package]\nname = \"k\"\nedition = \"2024\"\n",
            ),
            ("crates/k/src/lib.rs", root.as_bytes()),
            (
                "crates/k/src/returned.rs",
                b"// note\r#[test]\nfn hidden() {}\n",
            ),
            ("crates/k/src/body.rs", b"#[test]\nfn t() {}\n"),
        ],
    );
    let root = libtest_root(top, "k", "k").unwrap();
    let lane = root.lane();
    assert_eq!(lane.lane_compiles("on::t", Arch::X86_64, false), Ok(true));
    assert_eq!(
        lane.lane_compiles("arm::hidden", Arch::X86_64, false),
        Ok(false)
    );
    let fault = lane
        .lane_compiles("arm::hidden", Arch::Aarch64, false)
        .unwrap_err();
    let (_, reason) = told(&fault);
    assert!(reason.contains("returned.rs"), "{reason}");
    let listed = lane.lane_listing(&["on::t"], &["on"], &[], Arch::X86_64);
    assert_eq!(listed.unwrap(), ["on::t"]);
}

#[test]
fn the_measure_feature_reads_off_in_the_package_that_declares_it_and_is_unweighed_elsewhere() {
    use super::lane::unweighed;
    let scratch = Scratch::new("witness-feature");
    let top = &scratch.0;
    let root = "#[cfg(feature = \"measure\")]\n#[test]\nfn gated() {}\n\
                #[cfg(any(test, feature = \"measure\"))]\n#[test]\nfn both() {}\n\
                #[test]\nfn plain() {}\n";
    written(
        top,
        &[
            (
                "crates/kestrike/Cargo.toml",
                b"[package]\nname = \"kestrike\"\n",
            ),
            ("crates/kestrike/src/lib.rs", root.as_bytes()),
            ("crates/other/Cargo.toml", b"[package]\nname = \"other\"\n"),
            ("crates/other/src/lib.rs", root.as_bytes()),
        ],
    );
    let own = libtest_root(top, "kestrike", "kestrike").unwrap();
    let other = libtest_root(top, "other", "other").unwrap();
    for arch in Arch::LANE {
        let lane = own.lane();
        assert_eq!(lane.lane_compiles("gated", arch, false), Ok(false));
        assert_eq!(lane.lane_compiles("both", arch, false), Ok(true));
        assert_eq!(lane.lane_compiles("plain", arch, false), Ok(true));
        let lane = other.lane();
        assert_eq!(lane.lane_compiles("both", arch, false), Ok(true));
        assert_eq!(lane.lane_compiles("plain", arch, false), Ok(true));
        let fault = lane.lane_compiles("gated", arch, false).unwrap_err();
        assert!(unweighed(&fault), "{fault}");
        let (_, reason) = told(&fault);
        let named = "cfg(feature = \"measure\") names feature, which the workspace lane's \
                     build declares no value for";
        assert!(reason.ends_with(named), "{reason}");
    }
}

/// Cargo 1.99.0 heads the unit tests of a library and of each binary with `unittests`
/// ahead of the root's path, and an integration test with its path alone: a plain
/// package's `src/main.rs` and a `[[bin]]` table's file are headed as the library is,
/// and a `[[test]]` table at `src/main.rs`, at another file of `src` and the flat file
/// of `tests` keep their paths.
#[test]
fn a_binary_s_listing_is_headed_as_unit_tests_and_an_integration_test_s_by_its_path() {
    let scratch = Scratch::new("witness-headers");
    let top = &scratch.0;
    let kit = b"[package]\nname = \"kit\"\nedition = \"2024\"\nautobins = false\n\n\
                [[bin]]\nname = \"tool\"\npath = \"src/tool.rs\"\n\n\
                [[test]]\nname = \"at_main\"\npath = \"src/main.rs\"\n\n\
                [[test]]\nname = \"unit\"\npath = \"src/unit.rs\"\n";
    written(
        top,
        &[
            ("crates/solo/Cargo.toml", b"[package]\nname = \"solo\"\n"),
            ("crates/solo/src/main.rs", b"fn main() {}\n"),
            ("crates/kit/Cargo.toml", kit),
            ("crates/kit/src/lib.rs", b""),
            ("crates/kit/src/tool.rs", b"fn main() {}\n"),
            ("crates/kit/src/main.rs", b"fn main() {}\n"),
            ("crates/kit/src/unit.rs", b""),
            ("crates/kit/tests/flat.rs", b""),
        ],
    );
    let rows = [
        ("solo", "solo", "unittests src/main.rs"),
        ("kit", "tool", "unittests src/tool.rs"),
        ("kit", "kit", "unittests src/lib.rs"),
        ("kit", "at_main", "src/main.rs"),
        ("kit", "unit", "src/unit.rs"),
        ("kit", "flat", "tests/flat.rs"),
    ];
    for (krate, target, listed) in rows {
        let root = libtest_root(top, krate, target).unwrap();
        let (all, _) = root.listings(&[], &[]);
        let header = format!("     Running {listed} (target/debug/deps/{target}-0123abcd)\n");
        assert!(all.starts_with(&header), "{krate} {target}: {all}");
    }
}

/// The listing reads the flat root `tests/<target>.rs` within the bound that the admission
/// reads it in: a root of that many bytes is read by both, and one byte more is a fault
/// of both that names the file.
#[test]
fn the_flat_root_of_a_listing_is_read_within_the_admission_s_bound() {
    const BOUND: usize = 8 << 20;
    let head = "#[test]\nfn runs() {}\n/*";
    let tail = "*/\n";
    let sized = |bytes: usize| {
        let padding = "-".repeat(bytes - head.len() - tail.len());
        format!("{head}{padding}{tail}")
    };
    for (bytes, read) in [(BOUND, true), (BOUND + 1, false)] {
        let scratch = Scratch::new("witness-bound");
        let top = &scratch.0;
        let text = sized(bytes);
        assert_eq!(text.len(), bytes);
        written(
            top,
            &[
                ("crates/far/Cargo.toml", b"[package]\nname = \"far\"\n"),
                ("crates/far/tests/probe.rs", text.as_bytes()),
            ],
        );
        let named = |fault: &Fault| told(fault).1.contains("crates/far/tests/probe.rs");
        let listed = libtest_root(top, "far", "probe").map(|_| ());
        let listed = listed.as_ref().map_err(named);
        let admitted = witness_sources(top, "far", "probe", &[], &["runs"]);
        let admitted = admitted.as_ref().map_err(named);
        if read {
            assert_eq!(listed, Ok(&()), "the listing at {bytes} bytes");
            assert_eq!(admitted, Ok(&Vec::new()), "the admission at {bytes} bytes");
        } else {
            assert_eq!(listed, Err(true), "the listing at {bytes} bytes");
            assert_eq!(admitted, Err(true), "the admission at {bytes} bytes");
        }
    }
}

/// A missing manifest and a missing root of a test target are one class of fault, and the
/// path tells them apart: a target of a crate with no manifest is the manifest's fault,
/// with the manifest's path, and a target whose manifest stands and whose flat root does
/// not is the root's, with the root's path.
#[test]
fn a_missing_manifest_and_a_missing_root_of_a_test_target_are_named_by_their_own_paths() {
    let scratch = Scratch::new("witness-missing");
    let top = &scratch.0;
    written(
        top,
        &[("crates/held/Cargo.toml", b"[package]\nname = \"held\"\n")],
    );
    fs::create_dir_all(top.join("crates/bare")).unwrap();
    let rows = [
        (
            "bare",
            "crates/bare/Cargo.toml",
            "crates/bare/tests/probe.rs",
        ),
        (
            "held",
            "crates/held/tests/probe.rs",
            "crates/held/Cargo.toml",
        ),
    ];
    for (krate, named, unnamed) in rows {
        let fault = libtest_root(top, krate, "probe").err().unwrap();
        let (class, reason) = told(&fault);
        assert_eq!(class, "FileNotFoundError", "{krate}: {reason}");
        assert!(reason.ends_with(&format!("{named}'")), "{krate}: {reason}");
        assert!(!reason.contains(unnamed), "{krate}: {reason}");
    }
}
