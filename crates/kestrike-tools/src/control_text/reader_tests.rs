use super::is_test;
use crate::control_text::items::direct_items;

/// Each scope is a direct `#[test]` fn `named`; a comment between `fn` and the name leaves the
/// original header unmatched, and a comment behind the name keeps it a test.
#[test]
fn a_test_header_is_read_from_the_item_s_original_text() {
    for (scope, tested) in [
        ("#[test]\nfn /* x */ named() {}\n", false),
        ("#[test]\nfn named() {}\n", true),
        ("#[test]\nfn named/* x */() {}\n", true),
    ] {
        let items = direct_items(scope, "named");
        assert_eq!(items.len(), 1, "{scope:?}");
        assert_eq!(is_test(items[0], "named"), tested, "{scope:?}");
    }
}

/// The ids `named` and `::named` share the name before no separator and before the first one, and
/// the walk gives them different scopes: the crate root for the first, and the module of the empty
/// name, which no source declares, for the second. One reader answers each id as a reader of its
/// own does, whichever id it reads first.
#[test]
fn an_id_that_opens_with_the_separator_shares_no_scopes_with_the_bare_name() {
    use std::ffi::OsStr;
    use std::fs;

    use super::Reader;
    use crate::paths::tests::Scratch;

    let top = Scratch::new("reader-keys");
    let source = top.0.join("crates/k/src");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("lib.rs"), "#[test]\nfn named() {}\n").unwrap();
    fs::write(
        top.0.join("crates/k/Cargo.toml"),
        "[package]\nname = \"k\"\n",
    )
    .unwrap();
    let any = OsStr::new("*");
    let alone = |id: &str| Reader::new(&top.0).control_text(id, any).unwrap();
    let (bare, rooted) = (alone("named"), alone("::named"));
    assert_eq!(bare, "#[test]\nfn named() {}");
    assert_eq!(rooted, "");
    for order in [["named", "::named"], ["::named", "named"]] {
        let mut reader = Reader::new(&top.0);
        for id in order {
            let expected = if id == "named" { &bare } else { &rooted };
            assert_eq!(
                &reader.control_text(id, any).unwrap(),
                expected,
                "{order:?}"
            );
        }
    }
}

/// `headers` skips a line start that cannot open a header. For every Rust test id the committed
/// catalog cites, in every scope its module path reaches in any package, and in every item found
/// there, the skip gives the headers the pattern gives at every line start, so the admission's
/// report on the committed catalog is the report it gives with no skip. The counts hold the
/// comparison to scopes that hold headers and to line starts the skip passes over.
#[test]
fn the_skip_of_a_line_start_keeps_every_header_of_a_test_the_committed_catalog_cites() {
    use std::collections::BTreeSet;
    use std::ffi::OsStr;

    use super::Reader;
    use crate::control_text::item_tests::at_every_line;
    use crate::control_text::items::headers;
    use crate::control_text::recorded_tests::{array, checkout, field, string};

    let top = checkout();
    let catalog = std::fs::read_to_string(top.join("verification/obligations.json")).unwrap();
    let catalog = crate::json::parse_unique(&catalog).unwrap();
    let mut cited = BTreeSet::new();
    for record in array(field(&catalog, "records")) {
        let tests = array(field(record, "tests")).iter();
        let controls = array(field(record, "controls")).iter();
        for test in tests.chain(controls.map(|control| field(control, "test"))) {
            if string(test).contains("::") {
                cited.insert(string(test));
            }
        }
    }
    let mut reader = Reader::new(top);
    let (mut scopes, mut found, mut skipped) = (0, 0, 0);
    for test in cited {
        let name = test.rsplit("::").next().unwrap();
        for scope in reader.scopes(test, OsStr::new("*")).unwrap().iter() {
            let expected = at_every_line(&scope.text, &scope.code, name);
            assert_eq!(headers(&scope.text, &scope.code, name), expected, "{test}");
            scopes += 1;
            found += expected.len();
            skipped += scope
                .code
                .split('\n')
                .filter(|line| {
                    let line = line.trim_start_matches([' ', '\t']);
                    !["#[", "pub", "async", "fn"]
                        .iter()
                        .any(|word| line.starts_with(word))
                })
                .count();
            for item in scope.items(name) {
                assert_eq!(
                    headers(item, item, name),
                    at_every_line(item, item, name),
                    "{test}: {item}"
                );
            }
        }
    }
    assert!(scopes >= 1000, "{scopes} scopes");
    assert!(found >= 1000, "{found} headers");
    assert!(skipped >= 1_000_000, "{skipped} line starts");
}

fn planted(name: &str, files: &[(&str, &str)]) -> crate::paths::tests::Scratch {
    let top = crate::paths::tests::Scratch::new(name);
    for (file, text) in files {
        let path = top.0.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    top
}

/// A lookup from a package's first root reads its library alone: a test that only the binary's
/// root reaches is no test there, and a bare name that both roots hold reads the library's
/// function, where the lookup over both roots finds two definitions and so no text. A package
/// with no library starts at its binary. Such a lookup reads one literal package.
#[test]
fn a_lookup_from_the_first_root_reads_the_library_and_no_binary() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    let top = planted(
        "reader-first-root",
        &[
            (
                "crates/duo/src/lib.rs",
                "mod shelf {\n    #[test]\n    fn t() {\n        library()\n    }\n}\n\n#[test]\nfn bare() {\n    library()\n}\n",
            ),
            (
                "crates/duo/src/main.rs",
                "mod bench {\n    #[test]\n    fn t() {\n        binary()\n    }\n}\n\n#[test]\nfn bare() {\n    binary()\n}\n\nfn main() {}\n",
            ),
            (
                "crates/solo/src/main.rs",
                "mod bench {\n    #[test]\n    fn t() {}\n}\n",
            ),
        ],
    );
    let mut reader = Reader::new(&top.0);
    let duo = OsStr::new("duo");
    let library = Start::Library;
    assert!(reader.declares_test_from("shelf::t", duo, library).unwrap());
    assert!(!reader.declares_test_from("bench::t", duo, library).unwrap());
    assert!(reader.declares_test("bench::t", duo).unwrap());
    let text = reader.control_text_from("bare", duo, library).unwrap();
    assert!(text.contains("library()"), "{text}");
    assert_eq!(reader.control_text("bare", duo).unwrap(), "");
    let solo = OsStr::new("solo");
    assert!(
        reader
            .declares_test_from("bench::t", solo, library)
            .unwrap()
    );
    let absent = OsStr::new("absent");
    assert!(
        !reader
            .declares_test_from("shelf::t", absent, library)
            .unwrap()
    );
    for krate in ["*", "a/b", "..", "du\0o"] {
        let refused = reader.declares_test_from("shelf::t", OsStr::new(krate), library);
        let kind = refused.unwrap_err().error().kind();
        assert_eq!(kind, std::io::ErrorKind::InvalidInput, "{krate:?}");
    }
}

/// The root of an integration target resolves a file module and a relative path attribute under
/// `tests`, where the package's library resolves the same declarations under `src` to other
/// functions. A package with no `src` entry resolves its target all the same. A crate or a
/// target that holds a NUL names no directory entry and is refused, where the lookup over a
/// package's roots reads such a crate as absent.
#[test]
fn a_lookup_from_a_target_s_root_resolves_its_modules_under_tests_and_needs_no_src() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    let top = planted(
        "reader-target-root",
        &[
            (
                "crates/aux/tests/service.rs",
                "mod helper;\n#[path = \"moved/place.rs\"]\nmod placed;\n",
            ),
            (
                "crates/aux/tests/helper.rs",
                "#[test]\nfn t() {\n    under_tests()\n}\n",
            ),
            (
                "crates/aux/tests/moved/place.rs",
                "#[test]\nfn t() {\n    under_tests()\n}\n",
            ),
            (
                "crates/aux/src/lib.rs",
                "mod helper;\n#[path = \"moved/place.rs\"]\nmod placed;\n",
            ),
            (
                "crates/aux/src/helper.rs",
                "#[test]\nfn t() {\n    under_src()\n}\n",
            ),
            (
                "crates/aux/src/moved/place.rs",
                "#[test]\nfn t() {\n    under_src()\n}\n",
            ),
            (
                "crates/bare/tests/probe.rs",
                "mod p {\n    #[test]\n    fn t() {\n        probe()\n    }\n}\n",
            ),
        ],
    );
    let mut reader = Reader::new(&top.0);
    let aux = OsStr::new("aux");
    let service = Start::Target("service");
    for id in ["helper::t", "placed::t"] {
        assert!(reader.declares_test_from(id, aux, service).unwrap(), "{id}");
        let text = reader.control_text_from(id, aux, service).unwrap();
        assert!(text.contains("under_tests()"), "{id}: {text}");
        let text = reader.control_text(id, aux).unwrap();
        assert!(text.contains("under_src()"), "{id}: {text}");
    }
    let bare = OsStr::new("bare");
    let probe = Start::Target("probe");
    assert!(reader.declares_test_from("p::t", bare, probe).unwrap());
    let text = reader.control_text_from("p::t", bare, probe).unwrap();
    assert!(text.contains("probe()"), "{text}");
    assert!(!reader.declares_test("p::t", bare).unwrap());
    let absent = Start::Target("absent");
    assert!(!reader.declares_test_from("p::t", bare, absent).unwrap());
    for (krate, target) in [("ba\0re", "probe"), ("bare", "pro\0be"), ("*", "probe")] {
        let start = Start::Target(target);
        let refused = reader.declares_test_from("p::t", OsStr::new(krate), start);
        let kind = refused.unwrap_err().error().kind();
        assert_eq!(
            kind,
            std::io::ErrorKind::InvalidInput,
            "{krate:?} {target:?}"
        );
        let refused = reader.control_text_from("p::t", OsStr::new(krate), start);
        let kind = refused.unwrap_err().error().kind();
        assert_eq!(
            kind,
            std::io::ErrorKind::InvalidInput,
            "{krate:?} {target:?}"
        );
    }
    assert!(!reader.declares_test("p::t", OsStr::new("ba\0re")).unwrap());
}

/// The module `words` holds one test. An id that ends at the separator names no function of it:
/// it is no test and has no text from any start, where the matcher alone would find the empty
/// name ahead of the one function's own. A crate that names no one package is still refused for
/// such an id from one root.
#[test]
fn an_id_whose_last_segment_is_empty_names_no_function() {
    use std::ffi::OsStr;

    use super::{Reader, Start, control_text, declares_test};

    let top = planted(
        "reader-empty-leaf",
        &[
            (
                "crates/k/src/lib.rs",
                "mod words {\n    #[test]\n    fn holds() {\n        only()\n    }\n}\n",
            ),
            (
                "crates/k/tests/cases.rs",
                "mod words {\n    #[test]\n    fn holds() {\n        only()\n    }\n}\n",
            ),
        ],
    );
    let k = OsStr::new("k");
    let mut reader = Reader::new(&top.0);
    let starts = [Start::Roots, Start::Library, Start::Target("cases")];
    for start in starts {
        assert!(reader.declares_test_from("words::holds", k, start).unwrap());
        let text = reader.control_text_from("words::holds", k, start).unwrap();
        assert!(text.contains("only()"), "{start:?}: {text}");
        for id in ["words::", "::", ""] {
            let declared = reader.declares_test_from(id, k, start).unwrap();
            assert!(!declared, "{start:?} {id:?}");
            let text = reader.control_text_from(id, k, start).unwrap();
            assert_eq!(text, "", "{start:?} {id:?}");
        }
    }
    assert!(declares_test(&top.0, "words::holds", k).unwrap());
    assert!(!declares_test(&top.0, "words::", k).unwrap());
    assert_eq!(control_text(&top.0, "words::", k).unwrap(), "");
    let any = OsStr::new("*");
    for start in [Start::Library, Start::Target("cases")] {
        let refused = reader.declares_test_from("words::", any, start);
        let kind = refused.unwrap_err().error().kind();
        assert_eq!(kind, std::io::ErrorKind::InvalidInput, "{start:?}");
        let refused = reader.control_text_from("words::", any, start);
        let kind = refused.unwrap_err().error().kind();
        assert_eq!(kind, std::io::ErrorKind::InvalidInput, "{start:?}");
    }
}

/// A read from one root refuses a source with a carriage return that no line feed follows, in
/// the root, in a module file it reaches and in a sibling file the root includes, with the
/// file's path and the line: Rust reads on through such a return inside a line comment, so the
/// `#[test]` behind it is no code. A read of the library does not read the binary's root, so a
/// return there refuses the read from that root alone. The read
/// over a package's roots takes the return for a line end, as its recorded cases hold, and a
/// source whose lines end in a carriage return and a line feed reads from either start.
#[test]
fn a_read_from_one_root_refuses_a_lone_carriage_return_in_each_source_it_reads() {
    use std::ffi::OsStr;
    use std::io::ErrorKind;

    use super::{Reader, Start};

    let top = planted(
        "reader-lone-return",
        &[
            (
                "crates/k/src/lib.rs",
                "// note\r#[test]\nfn hidden() {}\nmod clean;\n",
            ),
            ("crates/k/src/clean.rs", "#[test]\r\nfn t() {}\r\n"),
            ("crates/k/tests/cases.rs", "mod helper;\nmod clean;\n"),
            (
                "crates/k/tests/helper.rs",
                "// note\r#[test]\nfn hidden() {}\n",
            ),
            ("crates/k/tests/clean.rs", "#[test]\r\nfn t() {}\r\n"),
            ("crates/own/src/lib.rs", "#[test]\nfn t() {}\n"),
            ("crates/own/src/main.rs", "// note\rfn main() {}\n"),
            ("crates/joined/src/lib.rs", "include!(\"body.rs\");\n"),
            (
                "crates/joined/src/body.rs",
                "// note\r#[test]\nfn hidden() {}\n",
            ),
        ],
    );
    let k = OsStr::new("k");
    let mut reader = Reader::new(&top.0);
    assert!(reader.declares_test("hidden", k).unwrap());
    assert!(reader.declares_test("clean::t", k).unwrap());
    let refused = reader.declares_test_from("hidden", k, Start::Library);
    let refused = refused.unwrap_err();
    assert_eq!(refused.path(), top.0.join("crates/k/src/lib.rs"));
    assert_eq!(refused.error().kind(), ErrorKind::InvalidData);
    let words = refused.error().to_string();
    assert_eq!(
        words,
        "line 1: a carriage return with no line feed behind it"
    );
    let cases = Start::Target("cases");
    assert!(reader.declares_test_from("clean::t", k, cases).unwrap());
    let text = reader.control_text_from("clean::t", k, cases).unwrap();
    assert_eq!(text, "#[test]\nfn t() {}");
    let refused = reader.control_text_from("helper::hidden", k, cases);
    let refused = refused.unwrap_err();
    assert_eq!(refused.path(), top.0.join("crates/k/tests/helper.rs"));
    assert_eq!(refused.error().kind(), ErrorKind::InvalidData);
    let own = OsStr::new("own");
    assert!(reader.declares_test_from("t", own, Start::Library).unwrap());
    let refused = reader.declares_test_from("t", own, Start::Binary);
    let refused = refused.unwrap_err();
    assert_eq!(refused.path(), top.0.join("crates/own/src/main.rs"));
    let joined = OsStr::new("joined");
    let refused = reader.declares_test_from("hidden", joined, Start::Library);
    let refused = refused.unwrap_err();
    assert_eq!(refused.path(), top.0.join("crates/joined/src/body.rs"));
    assert_eq!(refused.error().kind(), ErrorKind::InvalidData);
    assert!(!reader.declares_test("hidden", joined).unwrap());
}

/// A root that holds test-shaped text below its outer depth, in two macro definitions and in a
/// function's body, a test at its outer depth, and a module with attributes that span lines.
const SHAPED: &str = concat!(
    "macro_rules! hand_cases {\n    ($case:ident) => {\n        #[test]\n        fn $case() {\n",
    "            template()\n        }\n    };\n}\n\n",
    "macro_rules! unused {\n    () => {\n        #[test]\n        fn fixed() {\n",
    "            in_macro()\n        }\n        mod hidden {\n            #[test]\n",
    "            fn t() {}\n        }\n    };\n}\n\n",
    "fn outer() {\n    #[test]\n    fn inner() {\n        in_function()\n    }\n",
    "    mod local {\n        #[test]\n        fn t() {}\n    }\n}\n\n",
    "#[test]\nfn real() {\n    direct()\n}\n\n",
    "mod guides {\n    #[test]\n    #[should_panic(\n        expected = \"lacks [a] file\"\n    )]\n",
    "    fn refuses() {\n        panic!()\n    }\n\n",
    "    #[allow(\n        dead_code\n    )]\n    #[test]\n    fn above() {}\n\n",
    "    #[should_panic(\n        expected = \"plain\"\n    )]\n    fn untested() {}\n}\n",
);

/// A read from one root takes a function, and follows a module, at its module's outer depth
/// alone: a template's name, a function or a module inside a macro's definition or a function's
/// body name no test and have no text, where the read over a package's roots finds them, as its
/// recorded cases hold. An attribute that spans lines is read to its closing bracket: a test
/// with one behind or ahead of `#[test]` is a test whose text starts at its first attribute and
/// holds the attribute's words, and a function with one and no `#[test]` is no test.
#[test]
fn a_read_from_one_root_takes_a_function_at_its_module_s_outer_depth_alone() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    let top = planted(
        "reader-outer-depth",
        &[
            ("crates/k/src/lib.rs", SHAPED),
            ("crates/k/tests/cases.rs", SHAPED),
        ],
    );
    let k = OsStr::new("k");
    let mut reader = Reader::new(&top.0);
    for start in [Start::Library, Start::Target("cases")] {
        assert!(reader.declares_test_from("real", k, start).unwrap());
        let text = reader.control_text_from("real", k, start).unwrap();
        assert!(text.contains("direct()"), "{start:?}: {text}");
        for id in ["$case", "fixed", "inner", "hidden::t", "local::t"] {
            let declared = reader.declares_test_from(id, k, start).unwrap();
            assert!(!declared, "{start:?} {id}");
            let text = reader.control_text_from(id, k, start).unwrap();
            assert_eq!(text, "", "{start:?} {id}");
        }
        for id in ["guides::refuses", "guides::above"] {
            assert!(reader.declares_test_from(id, k, start).unwrap(), "{id}");
        }
        let text = reader.control_text_from("guides::refuses", k, start);
        let text = text.unwrap();
        assert!(
            text.starts_with("    #[test]\n    #[should_panic("),
            "{text}"
        );
        assert!(text.contains("lacks [a] file"), "{text}");
        let text = reader.control_text_from("guides::above", k, start).unwrap();
        assert!(text.starts_with("    #[allow(\n"), "{text}");
        let untested = "guides::untested";
        assert!(!reader.declares_test_from(untested, k, start).unwrap());
        let text = reader.control_text_from(untested, k, start).unwrap();
        assert!(text.contains("expected = \"plain\""), "{text}");
    }
    for id in ["fixed", "inner", "$case"] {
        assert!(reader.declares_test(id, k).unwrap(), "{id}");
    }
    assert!(reader.declares_test("guides::refuses", k).unwrap());
}

/// Rust applies an outer attribute on a root's include of a sibling file to every item of the
/// file, and the spliced text would carry it on the first alone. The root's read is refused with
/// the root's path, for an attribute on one line and for one that spans lines with a doc comment
/// behind it, from each start. An inner attribute ahead of the include reads on, and so does an
/// attributed include of a file that does not stand, which is left as written.
#[test]
fn an_outer_attribute_on_a_root_s_sibling_include_is_refused() {
    use std::ffi::OsStr;
    use std::io::ErrorKind;

    use super::{Reader, Start};

    let body = "#[test]\nfn first() {}\n\n#[test]\nfn second() {}\n";
    let top = planted(
        "reader-attributed-include",
        &[
            (
                "crates/gated/src/lib.rs",
                "#[cfg(any())]\ninclude!(\"body.rs\");\n",
            ),
            ("crates/gated/src/body.rs", body),
            (
                "crates/spanned/src/lib.rs",
                "#[cfg(any(\n    unix,\n    windows,\n))]\n/// The body.\ninclude!(\"body.rs\");\n",
            ),
            ("crates/spanned/src/body.rs", body),
            (
                "crates/inner/src/lib.rs",
                "#![allow(dead_code)]\n\ninclude!(\"body.rs\");\n",
            ),
            ("crates/inner/src/body.rs", body),
            (
                "crates/absent/src/lib.rs",
                "#[cfg(any())]\ninclude!(\"body.rs\");\n#[test]\nfn own() {}\n",
            ),
        ],
    );
    let mut reader = Reader::new(&top.0);
    for krate in ["gated", "spanned"] {
        let root = top.0.join("crates").join(krate).join("src/lib.rs");
        for start in [Start::Roots, Start::Library] {
            let refused = reader.declares_test_from("second", OsStr::new(krate), start);
            let refused = refused.unwrap_err();
            assert_eq!(refused.path(), root, "{krate} {start:?}");
            assert_eq!(refused.error().kind(), ErrorKind::InvalidData);
            let words = refused.error().to_string();
            assert!(
                words.starts_with("an outer attribute on the include"),
                "{words}"
            );
        }
    }
    let inner = OsStr::new("inner");
    assert!(reader.declares_test("second", inner).unwrap());
    assert!(
        reader
            .declares_test_from("second", inner, Start::Library)
            .unwrap()
    );
    assert!(reader.declares_test("own", OsStr::new("absent")).unwrap());
}
