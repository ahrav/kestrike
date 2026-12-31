use crate::control_text::walk_tests::planted;

/// A comment between `fn` and the name of a test, or behind the name, is a blank of the header, as
/// it is to the compiler: the function is a test, with the comment in its text.
#[test]
fn a_comment_beside_a_function_s_name_leaves_it_a_test() {
    for header in ["fn /* x */ named()", "fn named/* x */()", "fn named()"] {
        let item = format!("#[test]\n{header} {{}}");
        let top = placed_sources("reader-header", &item);
        assert_eq!(placed_read(&top.0, "named"), (true, item));
    }
}

/// The ids `named` and `::named` share the name before no separator and before the first one, and
/// the walk gives them different scopes: the crate root for the first, and the module of the empty
/// name, which no source declares, for the second. One reader answers each id as a reader of its
/// own does, whichever id it reads first.
#[test]
fn an_id_that_opens_with_the_separator_shares_no_scopes_with_the_bare_name() {
    use super::{Reader, Start};
    use std::ffi::OsStr;

    let source = "#[test]\nfn named() {}\n";
    let top = planted("reader-keys", &[("crates/k/src/lib.rs", source)]);
    let read = |reader: &mut Reader<'_>, id: &str| {
        let text = reader.control_text_from(id, OsStr::new("k"), Start::Library);
        text.unwrap()
    };
    let alone = |id: &str| read(&mut Reader::new(&top.0), id);
    let (bare, rooted) = (alone("named"), alone("::named"));
    assert_eq!(bare, "#[test]\nfn named() {}");
    assert_eq!(rooted, "");
    for order in [["named", "::named"], ["::named", "named"]] {
        let mut reader = Reader::new(&top.0);
        for id in order {
            let expected = if id == "named" { &bare } else { &rooted };
            assert_eq!(&read(&mut reader, id), expected, "{order:?}");
        }
    }
}

/// When both roots define `bare`, `Start::Library` selects the library definition and
/// `Start::Binary` the binary's.
#[test]
fn a_lookup_from_the_library_root_reads_the_library_and_no_binary() {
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
    for (start, held) in [(library, "library()"), (Start::Binary, "binary()")] {
        let text = reader.control_text_from("bare", duo, start).unwrap();
        assert!(text.contains(held), "{text}");
    }
    let solo = OsStr::new("solo");
    assert!(
        !reader
            .declares_test_from("bench::t", solo, library)
            .unwrap()
    );
    let binary = Start::Binary;
    assert!(reader.declares_test_from("bench::t", solo, binary).unwrap());
    assert!(reader.declares_test_from("bench::t", duo, binary).unwrap());
    assert!(!reader.declares_test_from("shelf::t", duo, binary).unwrap());
    let absent = OsStr::new("absent");
    assert!(
        !reader
            .declares_test_from("shelf::t", absent, library)
            .unwrap()
    );
    for krate in ["*", "a/b", "a/", "/", "..", ".", "", "du\0o"] {
        let refused = reader.declares_test_from("shelf::t", OsStr::new(krate), library);
        let kind = refused.unwrap_err().error().kind();
        assert_eq!(kind, std::io::ErrorKind::InvalidInput, "{krate:?}");
    }
}

/// The root of an integration target resolves a file module and a relative path attribute under
/// `tests`, where the package's library resolves the same declarations under `src` to other
/// functions. A package with no `src` entry resolves its target all the same. A crate or a
/// target that holds a NUL names no directory entry and is refused.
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
        let text = reader.control_text_from(id, aux, Start::Library).unwrap();
        assert!(text.contains("under_src()"), "{id}: {text}");
    }
    let bare = OsStr::new("bare");
    let probe = Start::Target("probe");
    assert!(reader.declares_test_from("p::t", bare, probe).unwrap());
    let text = reader.control_text_from("p::t", bare, probe).unwrap();
    assert!(text.contains("probe()"), "{text}");
    let library = reader.declares_test_from("p::t", bare, Start::Library);
    assert!(!library.unwrap());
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
}

/// The module `words` holds one test. An id that ends at the separator names no function of it:
/// it is no test and has no text from any start. A crate that names no one package is still refused
/// for such an id.
#[test]
fn an_id_whose_last_segment_is_empty_names_no_function() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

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
    for start in [Start::Library, Start::Target("cases")] {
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
/// return there refuses the read from that root alone. A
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
            (
                "crates/joined/src/lib.rs",
                "::core::include!(\"body.rs\");\n",
            ),
            (
                "crates/joined/src/body.rs",
                "// note\r#[test]\nfn hidden() {}\n",
            ),
        ],
    );
    let k = OsStr::new("k");
    let mut reader = Reader::new(&top.0);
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
}

const SHAPED: &str = concat!(
    "macro_rules! hand_cases {\n    ($case:ident) => {\n        #[test]\n        fn $case() {\n",
    "            template()\n        }\n    };\n}\n\n",
    "macro_rules! unused {\n    () => {\n        #[test]\n        fn fixed() {\n",
    "            in_macro()\n        }\n        mod hidden {\n            #[test]\n",
    "            fn t() {}\n        }\n    };\n}\n\n",
    "fn outer() {\n    #[test]\n    fn inner() {\n        in_function()\n    }\n",
    "    mod local {\n        #[test]\n        fn t() {}\n    }\n}\n\n",
    "macro_rules! rounded (\n    () => (\n        #[test]\n        fn round() {\n",
    "            in_round()\n        }\n    );\n);\n\n",
    "#[test]\nfn _() {\n    unnamed()\n}\n\n",
    "#[test]\nfn real() {\n    direct()\n}\n\n",
    "mod guides {\n    #[test]\n    #[should_panic(\n        expected = \"lacks a] file\"\n    )]\n",
    "    fn refuses() {\n        panic!()\n    }\n\n",
    "    #[allow(\n        dead_code\n    )]\n    #[test]\n    fn above() {}\n\n",
    "    #[should_panic(\n        expected = \"plain\"\n    )]\n    fn untested() {}\n}\n",
);

/// A read from one root takes a function, and follows a module, at its module's outer depth
/// alone: a template's name, a function or a module inside a macro's definition or a function's
/// body name no test and have no text. An attribute that spans lines is read to its closing
/// bracket: a test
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
        for id in [
            "$case",
            "fixed",
            "inner",
            "hidden::t",
            "local::t",
            "round",
            "_",
        ] {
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
        assert!(text.contains("lacks a] file"), "{text}");
        let text = reader.control_text_from("guides::above", k, start).unwrap();
        assert!(text.starts_with("    #[allow(\n"), "{text}");
        let untested = "guides::untested";
        assert!(!reader.declares_test_from(untested, k, start).unwrap());
        let text = reader.control_text_from(untested, k, start).unwrap();
        assert!(text.contains("expected = \"plain\""), "{text}");
    }
}

/// A read from one root takes no function inside a macro call's input: a function with a body
/// under `#[test]` there is no test of its target and has no text, where a function of the
/// same shape at the module's outer depth is a test with its text.
#[test]
fn a_read_from_one_root_takes_no_function_inside_a_macro_call_s_input() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    let source = concat!(
        "cases! {\n    #[test]\n    fn inside() {\n        in_call()\n    }\n}\n\n",
        "#[test]\nfn outside() {\n    direct()\n}\n",
    );
    let top = planted(
        "reader-macro-call",
        &[
            ("crates/k/src/lib.rs", source),
            ("crates/k/tests/cases.rs", source),
        ],
    );
    let k = OsStr::new("k");
    let mut reader = Reader::new(&top.0);
    for start in [Start::Library, Start::Target("cases")] {
        let declared = reader.declares_test_from("inside", k, start).unwrap();
        assert!(!declared, "{start:?}");
        let text = reader.control_text_from("inside", k, start).unwrap();
        assert_eq!(text, "", "{start:?}");
        assert!(reader.declares_test_from("outside", k, start).unwrap());
        let text = reader.control_text_from("outside", k, start).unwrap();
        assert!(text.contains("direct()"), "{start:?}: {text}");
    }
}

/// A `cfg` or `cfg_attr` on a root's include of a sibling file gates the whole expansion, Rust
/// ignores any other attribute there, and the spliced text would carry it on the first item
/// alone. The root's read is refused with
/// the root's path, for an attribute on one line and for one that spans lines with a doc comment
/// behind it. An inner attribute ahead of the include reads on. A splice asks
/// for an include's file ahead of the include's attributes: where the file of an attributed
/// include does not stand, the read refuses the file as one it cannot read.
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
                "#[cfg(any())]\n::core::include!(\"body.rs\");\n",
            ),
            ("crates/gated/src/body.rs", body),
            (
                "crates/spanned/src/lib.rs",
                "#[cfg(any(\n    unix,\n    windows,\n))]\n/// The body.\n::core::include!(\"body.rs\");\n",
            ),
            ("crates/spanned/src/body.rs", body),
            (
                "crates/inner/src/lib.rs",
                "#![allow(dead_code)]\n\n::core::include!(\"body.rs\");\n",
            ),
            ("crates/inner/src/body.rs", body),
            (
                "crates/absent/src/lib.rs",
                "#[cfg(any())]\n::core::include!(\"body.rs\");\n#[test]\nfn own() {}\n",
            ),
        ],
    );
    let mut reader = Reader::new(&top.0);
    for krate in ["gated", "spanned"] {
        let root = top.0.join("crates").join(krate).join("src/lib.rs");
        let refused = reader.declares_test_from("second", OsStr::new(krate), Start::Library);
        let refused = refused.unwrap_err();
        assert_eq!(refused.path(), root, "{krate}");
        assert_eq!(refused.error().kind(), ErrorKind::InvalidData);
        let words = refused.error().to_string();
        assert!(
            words.starts_with("an outer attribute on the include"),
            "{words}"
        );
    }
    let inner = OsStr::new("inner");
    assert!(
        reader
            .declares_test_from("second", inner, Start::Library)
            .unwrap()
    );
    let absent = OsStr::new("absent");
    let refused = reader.declares_test_from("own", absent, Start::Library);
    let refused = refused.unwrap_err();
    let unread = top.0.join("crates/absent/src/body.rs");
    assert_eq!(refused.path(), unread);
    assert_eq!(refused.error().kind(), ErrorKind::InvalidData);
    let words = refused.error().to_string();
    let named = "includes this file, and a strict read takes no sibling it cannot read: ";
    assert!(words.contains(named), "{words}");
}

/// Rust decodes the escapes of a cooked string literal, so the root's `include!("a\x2ers")`
/// includes `a.rs`. A read from the library's root opens no file for that literal and refuses the
/// root with its path: the id `t` names no test there and reads no text, beside a file named by the
/// literal's written spelling whose `t` holds other text.
#[test]
fn a_read_from_one_root_opens_no_file_for_an_include_with_an_escaped_literal() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    let top = planted(
        "reader-escaped-include",
        &[
            (
                "crates/escaped/src/lib.rs",
                "::core::include!(\"a\\x2ers\");\n",
            ),
            (
                "crates/escaped/src/a.rs",
                "#[test]\nfn t() {\n    assert!(real())\n}\n",
            ),
            (
                "crates/escaped/src/a\\x2ers",
                "#[test]\nfn t() {\n    assert!(decoy())\n}\n",
            ),
        ],
    );
    let escaped = OsStr::new("escaped");
    let mut reader = Reader::new(&top.0);
    let root = top.0.join("crates/escaped/src/lib.rs");
    let declared = reader.declares_test_from("t", escaped, Start::Library);
    assert_eq!(declared.unwrap_err().path(), root);
    let text = reader.control_text_from("t", escaped, Start::Library);
    assert_eq!(text.unwrap_err().path(), root);
}

/// An include with an outer attribute inside a macro call's parentheses or brackets is the
/// call's input. The read leaves it as written and answers every id of the package: the
/// root's own test and a module's test are found, and the test of the included file is not.
#[test]
fn an_attributed_include_inside_a_macro_call_faults_no_lookup_of_its_package() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    for (open, close) in [("(", ")"), ("[", "]")] {
        let root = format!(
            "discard!{open}\n#[cfg(any())]\n::core::include!(\"body.rs\");\n{close};\n\
             #[test]\nfn own() {{}}\nmod below;\n"
        );
        let top = planted(
            "reader-grouped-include",
            &[
                ("crates/grouped/src/lib.rs", &root),
                ("crates/grouped/src/body.rs", "#[test]\nfn inert() {}\n"),
                ("crates/grouped/src/below.rs", "#[test]\nfn held() {}\n"),
            ],
        );
        let grouped = OsStr::new("grouped");
        let mut reader = Reader::new(&top.0);
        for (id, held) in [("own", true), ("below::held", true), ("inert", false)] {
            let declared = reader.declares_test_from(id, grouped, Start::Library);
            assert_eq!(declared.unwrap(), held, "{id} {open}");
        }
    }
}

/// `placed_read` expects identical source in crate `k`'s library root and integration target
/// `cases`. It returns whether `id` names a test there and the control text for `id`, and
/// asserts that both starts and a repeated lookup through one reader agree.
fn placed_read(top: &std::path::Path, id: &str) -> (bool, String) {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    let k = OsStr::new("k");
    let mut reader = Reader::new(top);
    let mut read = |start| {
        let declared = reader.declares_test_from(id, k, start).unwrap();
        (declared, reader.control_text_from(id, k, start).unwrap())
    };
    let library = read(Start::Library);
    assert_eq!(read(Start::Target("cases")), library, "{id}");
    assert_eq!(read(Start::Library), library, "{id}");
    library
}

fn placed_sources(name: &str, source: &str) -> crate::paths::tests::Scratch {
    planted(
        name,
        &[
            ("crates/k/src/lib.rs", source),
            ("crates/k/tests/cases.rs", source),
        ],
    )
}

const RUNS: &str = concat!(
    "#[test]\n#[should_panic(\n    expected = \"lacks a file\"\n)] // reason\n",
    "fn refuses() {\n    panic!()\n}\n\n",
    "#[test]\n#[doc = stringify!([x]\n)]\nfn nested() {\n    inner_close()\n}\n\n",
    "#[test]\n#[allow(dead_code)] fn actual() {} #[allow(dead_code)]\n",
    "fn helper() {\n    helped()\n}\n\n",
    "#[allow(unused_macros)] macro_rules! unused { () => { #[allow(dead_code)]\n",
    "#[test]\nfn phantom() {\n    in_macro()\n}\n} }\n\n",
    "#[test]\n#[doc = stringify!(x\nfn unclosed() {\n    never()\n}\n",
);

/// `Reader` matches each `#[` to the attribute's outer closing bracket. A trailing comment
/// preserves the attribute run and appears in the returned control text. A token after the
/// outer bracket ends no attribute run the reader owns: `Reader` refuses the inline `actual`,
/// and refuses `helper`, whose attribute stands at the end of the line ahead of its header,
/// for its test status and for its text. It returns an empty text for `phantom` inside the
/// `unused` macro definition and for `unclosed`, below an
/// attribute that never closes. `Reader` returns the same declaration status and
/// LF-normalized control text for LF and CRLF input.
#[test]
fn a_read_from_one_root_reads_each_attribute_to_its_own_closing_bracket() {
    let folded = RUNS.replace('\n', "\r\n");
    for (name, source) in [("reader-runs", RUNS), ("reader-runs-crlf", &folded)] {
        let top = placed_sources(name, source);
        let read = |id| placed_read(&top.0, id);
        let refuses = concat!(
            "#[test]\n#[should_panic(\n    expected = \"lacks a file\"\n)] // reason\n",
            "fn refuses() {\n    panic!()\n}",
        );
        assert_eq!(read("refuses"), (true, refuses.to_owned()), "{name}");
        let nested = "#[test]\n#[doc = stringify!([x]\n)]\nfn nested() {\n    inner_close()\n}";
        assert_eq!(read("nested"), (true, nested.to_owned()), "{name}");
        for id in ["actual", "helper", "phantom", "unclosed"] {
            assert_eq!(read(id), (false, String::new()), "{name} {id}");
        }
    }
}

const OWNED: &str = concat!(
    "#[cfg(any())] #[allow(dead_code)]\n#[test]\nfn packed() {\n    gated()\n}\n\n",
    "# [cfg(any())]\n#[test]\nfn spaced() {\n    gated()\n}\n\n",
    "struct Before; #[cfg(any())]\n#[test]\nfn trailing() {\n    gated()\n}\n\n",
    "#[cfg(unix)] #[test]\nfn twice() {\n    first()\n}\n\n",
    "#[test]\nfn twice() {\n    second()\n}\n\n",
    "#[test]\n#[cfg_attr(\n    feature = \"x\",\n    ignore\n)]\nfn spanning() {\n    live()\n}\n\n",
    "#[allow(dead_code)] struct Packed;\n#[test]\nfn after() {\n    live()\n}\n",
);

/// One function owns one whole run of attributes. A gate that shares its line with a second
/// attribute, one written with a blank behind its `#`, and one at the end of the line ahead
/// of the run each belong to the function below, so the lines behind them are no run of
/// their own: the function is refused for its test status and for its text, and a second
/// function of its name does not answer for it. An attribute that spans lines, and a run
/// behind another item's packed attribute, are read.
#[test]
fn a_read_from_one_root_takes_no_part_of_an_attribute_run_for_the_whole() {
    let top = placed_sources("reader-owned", OWNED);
    for id in ["packed", "spaced", "trailing", "twice"] {
        assert_eq!(placed_read(&top.0, id), (false, String::new()), "{id}");
    }
    let spanning = concat!(
        "#[test]\n#[cfg_attr(\n    feature = \"x\",\n    ignore\n)]\n",
        "fn spanning() {\n    live()\n}",
    );
    let read = placed_read(&top.0, "spanning");
    assert_eq!(read, (true, spanning.to_owned()));
    let after = "#[test]\nfn after() {\n    live()\n}";
    assert_eq!(placed_read(&top.0, "after"), (true, after.to_owned()));
}

const SPACED_FUNCTIONS: &str = concat!(
    "#[cfg(any())]\n#[test]\npub (crate)\nfn phantom() {\n    gated()\n}\n\n",
    "#[test]\n#[cfg(any())]\npub\n(crate)\nfn broken() {\n    gated()\n}\n\n",
    "#[test]\n#[cfg(any())]\npub /* in */ (crate) fn noted() {\n    gated()\n}\n\n",
    "#[cfg(any())]\n#[test]\npub\u{200e}(crate) fn marked() {\n    gated()\n}\n\n",
    "#[test]\npub\u{200f}(crate) fn lit() {\n    live()\n}\n\n",
    "#[test]\npub(crate) fn joined() {\n    live()\n}\n\n",
    "#[test]\npub (crate)\nfn open() {\n    live()\n}\n\n",
    "#[test]\npub (in crate) fn pathed() {\n    live()\n}\n",
);

#[test]
fn a_read_from_one_root_gives_a_function_the_run_ahead_of_its_visibility_in_any_spelling() {
    let top = placed_sources("reader-spaced-functions", SPACED_FUNCTIONS);
    for id in ["phantom", "broken", "noted", "marked"] {
        assert_eq!(placed_read(&top.0, id), (false, String::new()), "{id}");
    }
    let lit = "#[test]\npub\u{200f}(crate) fn lit() {\n    live()\n}";
    assert_eq!(placed_read(&top.0, "lit"), (true, lit.to_owned()));
    let joined = "#[test]\npub(crate) fn joined() {\n    live()\n}";
    assert_eq!(placed_read(&top.0, "joined"), (true, joined.to_owned()));
    let open = "#[test]\npub (crate)\nfn open() {\n    live()\n}";
    assert_eq!(placed_read(&top.0, "open"), (true, open.to_owned()));
    let pathed = "#[test]\npub (in crate) fn pathed() {\n    live()\n}";
    assert_eq!(placed_read(&top.0, "pathed"), (true, pathed.to_owned()));
}

const HEADERS: &str = concat!(
    "#[cfg(any())] #[allow(dead_code)]\nmod packed {\n    #[test]\n    fn t() {}\n}\n\n",
    "# [cfg(any())]\nmod spaced {\n    #[test]\n    fn t() {}\n}\n\n",
    "struct Before; #[cfg(any())]\nmod trailing {\n    #[test]\n    fn t() {}\n}\n\n",
    "#[allow(dead_code)] #[cfg(any())] mod inline {\n    #[test]\n    fn t() {}\n}\n\n",
    "#[allow(dead_code)]\nmod open {\n    #[test]\n    fn t() {}\n}\n",
);

/// A module's header is read with its run of attributes as a function's is. A gate that
/// names a `cfg` alone and takes the module out of every build stands in each layout the
/// build reads: packed on one line with a second attribute, written with a blank behind its
/// `#`, at the end of the line ahead of the header, and on the header's own line behind
/// another attribute. A lookup from one root follows none of those modules: a test below
/// each is no test of the root and has no text. A module under a lint attribute alone is
/// followed.
#[test]
fn a_read_from_one_root_follows_no_module_whose_gate_stands_in_another_layout_of_its_run() {
    let top = placed_sources("reader-headers", HEADERS);
    for module in ["packed", "spaced", "trailing", "inline"] {
        let id = format!("{module}::t");
        assert_eq!(placed_read(&top.0, &id), (false, String::new()), "{id}");
    }
    let (declared, text) = placed_read(&top.0, "open::t");
    assert!(declared && text.contains("fn t() {}"), "{text}");
}

const SPACED_MODULES: &str = concat!(
    "#[cfg(any())]\npub (crate)\nmod phantom;\n\n",
    "#[cfg(any())]\npub (crate)\nmod inline {\n    #[test]\n    fn t() {\n        gated()\n    }\n}\n\n",
    "#[cfg(any())]\npub\n(crate)\nmod broken {\n    #[test]\n    fn t() {\n        gated()\n    }\n}\n\n",
    "#[cfg(any())] pub /* in */ (crate) mod noted {\n    #[test]\n    fn t() {\n        gated()\n    }\n}\n\n",
    "#[cfg(any())]\npub\u{200e}(crate) mod marked {\n    #[test]\n    fn t() {\n        gated()\n    }\n}\n\n",
    "pub\u{200f}(crate) mod lit {\n    #[test]\n    fn t() {\n        live()\n    }\n}\n\n",
    "pub(crate) mod joined {\n    #[test]\n    fn t() {\n        live()\n    }\n}\n\n",
    "pub (crate) mod open {\n    #[test]\n    fn t() {\n        live()\n    }\n}\n\n",
    "pub (crate)\nmod filed;\n\n",
    "pub (in crate) mod pathed {\n    #[test]\n    fn t() {\n        live()\n    }\n}\n",
);

#[test]
fn a_read_from_one_root_gives_a_module_the_run_ahead_of_its_visibility_in_any_spelling() {
    let gated = "#[test]\nfn t() {\n    gated()\n}\n";
    let live = "#[test]\nfn t() {\n    live()\n}\n";
    let top = planted(
        "reader-spaced-modules",
        &[
            ("crates/k/src/lib.rs", SPACED_MODULES),
            ("crates/k/src/phantom.rs", gated),
            ("crates/k/src/filed.rs", live),
            ("crates/k/tests/cases.rs", SPACED_MODULES),
            ("crates/k/tests/phantom.rs", gated),
            ("crates/k/tests/filed.rs", live),
        ],
    );
    for module in ["phantom", "inline", "broken", "noted", "marked"] {
        let id = format!("{module}::t");
        assert_eq!(placed_read(&top.0, &id), (false, String::new()), "{id}");
    }
    for module in ["joined", "open", "filed", "pathed", "lit"] {
        let (declared, text) = placed_read(&top.0, &format!("{module}::t"));
        assert!(declared && text.contains("live()"), "{module}: {text}");
    }
}

const MARKED_VISIBILITIES: &str = concat!(
    "#[cfg(any())]\npub(crate)\u{200e}\nmod gated {\n    #[test]\n    fn t() {\n",
    "        gated()\n    }\n}\n\n",
    "#[cfg(any())]\npub\u{200f}\nmod bare {\n    #[test]\n    fn t() {\n",
    "        gated()\n    }\n}\n\n",
    "pub(crate)\u{200e}\nmod lit {\n    #[test]\n    fn t() {\n        live()\n    }\n}\n\n",
    "pub\u{200f}\nmod open {\n    #[test]\n    fn t() {\n        live()\n    }\n}\n\n",
    "#[cfg(any())]\n#[test]\npub(crate)\u{200f}\nfn phantom() {\n    gated()\n}\n\n",
    "#[cfg(any())]\n#[test]\npub\u{200e}\nfn hidden() {\n    gated()\n}\n\n",
    "#[test]\npub(crate)\u{200e}\nfn kept() {\n    live()\n}\n\n",
    "#[test]\npub\u{200f}fn joined() {\n    live()\n}\n",
);

/// The lexer reads U+200E and U+200F as white space, so one behind a visibility, ahead of
/// the line break or in its place, parts the visibility from the keyword as a space does:
/// the header starts at its visibility and owns the run above it. A module and a function
/// so written under `cfg(any())` are compiled in no build and give no test and no text, and
/// a live module or function so written is read. A constant is still no declaration with
/// a mark in the place of the blank behind its keyword, which no pattern of the table takes.
#[test]
fn a_read_from_one_root_reads_a_lexer_s_mark_behind_a_visibility_as_a_blank() {
    let top = placed_sources("reader-marked-visibilities", MARKED_VISIBILITIES);
    for id in ["gated::t", "bare::t", "phantom", "hidden"] {
        assert_eq!(placed_read(&top.0, id), (false, String::new()), "{id}");
    }
    for id in ["lit::t", "open::t"] {
        let (declared, text) = placed_read(&top.0, id);
        assert!(declared && text.contains("live()"), "{id}: {text}");
    }
    let kept = "#[test]\npub(crate)\u{200e}\nfn kept() {\n    live()\n}";
    assert_eq!(placed_read(&top.0, "kept"), (true, kept.to_owned()));
    let joined = "#[test]\npub\u{200f}fn joined() {\n    live()\n}";
    assert_eq!(placed_read(&top.0, "joined"), (true, joined.to_owned()));
    for mark in ["\u{200e}", "\u{200f}"] {
        let named = format!(
            "const{mark}NAME: &str = \"phantom::case\";\nconst CASES: [Case; 1] = [(NAME, run)];\n"
        );
        let words = super::table_cases(&named).unwrap_err();
        assert!(words.contains("by `NAME`"), "{named}: {words}");
    }
}

const QUALIFIED_HEADERS: &str = concat!(
    "#[cfg(any())]\nunsafe\nmod lone {\n    #[test]\n    fn t() {\n        gated()\n    }\n}\n\n",
    "#[cfg(any())]\npub unsafe\nmod public {\n    #[test]\n    fn t() {\n",
    "        gated()\n    }\n}\n\n",
    "#[cfg(any())] unsafe\nmod trailing {\n    #[test]\n    fn t() {\n",
    "        gated()\n    }\n}\n\n",
    "#[cfg(any())] pub unsafe\nmod both {\n    #[test]\n    fn t() {\n",
    "        gated()\n    }\n}\n\n",
    "#[cfg(any())]\npub(crate) unsafe\nmod scoped {\n    #[test]\n    fn t() {\n",
    "        gated()\n    }\n}\n\n",
    "#[cfg(any())]\nunsafe\nfn gone() {\n    gated()\n}\n\n",
    "#[cfg(any())]\nmod direct {\n    #[test]\n    fn t() {\n        gated()\n    }\n}\n\n",
    "#[cfg(any())]\nunsafe mod joined {\n    #[test]\n    fn t() {\n",
    "        gated()\n    }\n}\n\n",
    "mod open {\n    #[test]\n    fn t() {\n        live()\n    }\n}\n\n",
    "fn plain() {\n    live()\n}\n",
);

/// A qualifier that ends the line above a header belongs to the header's item, and the
/// run of attributes above it is that item's: `unsafe` or `pub unsafe`, on a line of its
/// own or behind the attribute on its line. A reader that starts the item at the keyword's
/// line reads such a module or function with no gate. The lookup asks whether an item may
/// start behind the text ahead of the header, and refuses the module and the function where
/// it may not: a test below such a module is no test and has no text, and the function has
/// none. A gate directly above a header, and a qualifier on the header's own line, are
/// refused too, and a module and a function behind the end of an item are read.
#[test]
fn a_read_from_one_root_takes_no_header_behind_a_qualifier_that_ends_the_line_above_it() {
    let top = placed_sources("reader-qualified-headers", QUALIFIED_HEADERS);
    let layouts = ["lone", "public", "trailing", "both", "scoped"];
    for module in layouts.into_iter().chain(["direct", "joined"]) {
        let id = format!("{module}::t");
        assert_eq!(placed_read(&top.0, &id), (false, String::new()), "{id}");
    }
    assert_eq!(placed_read(&top.0, "gone"), (false, String::new()));
    let (declared, text) = placed_read(&top.0, "open::t");
    assert!(declared && text.contains("live()"), "{text}");
    let plain = "fn plain() {\n    live()\n}";
    assert_eq!(placed_read(&top.0, "plain"), (false, plain.to_owned()));
}

/// The `main` that passes a table of cases is one the build compiles. A `main` behind a
/// qualifier that ends the line above it, under `cfg(any())`, is compiled in no build:
/// the reader takes no `main` from it in any of the five layouts, and the table counts for
/// no case. The same root with a plain `main` gives its case.
#[test]
fn a_main_behind_a_qualifier_that_ends_the_line_above_it_passes_no_table() {
    use std::ffi::OsStr;

    use super::{Reader, Start, constant_gate};

    let table = "const CASES: [Case; 1] = [(\"held::case\", run)];\nfn run(_: &[Case]) {}\n";
    let main = "fn main() {\n    run(&CASES);\n}\n";
    let layouts = [
        ("lone", "\nunsafe\n"),
        ("public", "\npub unsafe\n"),
        ("trailing", " unsafe\n"),
        ("both", " pub unsafe\n"),
        ("scoped", "\npub(crate) unsafe\n"),
    ];
    let mut files = vec![(
        "crates/plain/tests/probe.rs".to_owned(),
        format!("{table}{main}"),
    )];
    for (name, ahead) in layouts {
        let root = format!("{table}#[cfg(any())]{ahead}{main}");
        files.push((format!("crates/{name}/tests/probe.rs"), root));
    }
    let held: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, root)| (path.as_str(), root.as_str()))
        .collect();
    let top = planted("reader-qualified-main", &held);
    let mut reader = Reader::new(&top.0);
    let mut read = |krate: &str| {
        let gate = &mut constant_gate;
        let found = reader.cases_from(OsStr::new(krate), Start::Target("probe"), "", gate);
        found.unwrap()
    };
    assert_eq!(read("plain"), Ok(vec!["held::case".to_owned()]));
    let found = layouts.map(|(name, _)| read(name));
    for (answer, (name, _)) in found.iter().zip(layouts) {
        let none = |words: &String| words.contains("declares no one `fn main`");
        assert!(answer.as_ref().is_err_and(none), "{name}: {answer:?}");
    }
}

const BODIES: &str = concat!(
    "#![allow(dead_code)]\n\n",
    "#[test]\nfn gated() {\n    #![cfg(any())]\n    inner()\n}\n\n",
    "#[test]\nfn spaced() { // note\n    # ! [cfg(any())]\n    inner()\n}\n\n",
    "#[test]\nfn linted() {\n    #![allow(unused)]\n    inner()\n}\n\n",
    "mod below {\n    #![allow(unused)]\n    #[test]\n    fn kept() {\n        live()\n    }\n}\n\n",
    "#[test]\nfn later() {\n    let x = 1;\n    #[allow(unused)]\n    let y = x;\n}\n",
);

/// An inner attribute at the head of a function's body can take the function out of a build,
/// and the run above its header does not hold it. A function whose body opens with one, with
/// or without blanks and a comment between the tokens, is refused for its test status and for
/// its text. An inner attribute at the head of the file or of a module, and an outer attribute
/// on a later statement of a body, leave their functions tests.
#[test]
fn a_read_from_one_root_refuses_a_function_whose_body_opens_with_an_inner_attribute() {
    let top = placed_sources("reader-bodies", BODIES);
    for id in ["gated", "spaced", "linted"] {
        assert_eq!(placed_read(&top.0, id), (false, String::new()), "{id}");
    }
    let (declared, text) = placed_read(&top.0, "below::kept");
    assert!(declared && text.contains("live()"), "{text}");
    let (declared, text) = placed_read(&top.0, "later");
    assert!(declared && text.contains("let y = x;"), "{text}");
}

const SPACED_SCOPES: &str = concat!(
    "mod off {\n    # ! [cfg(any())]\n    #[test]\n    fn t() {\n        gated()\n    }\n}\n\n",
    "mod noted {\n    #/* gate */![cfg(false)]\n    #[test]\n    fn t() {\n",
    "        gated()\n    }\n}\n\n",
    "mod on {\n    # ! [cfg(all())]\n    #[test]\n    fn t() {\n        live()\n    }\n}\n\n",
    "mod packed {\n    #![cfg(any())]\n    #[test]\n    fn t() {\n        gated()\n    }\n}\n\n",
    "mod led {\n    // a note ahead of the gate\n    /* one /* nested */ more */\n",
    "    # // and one between\n    ![cfg(any())]\n    #[test]\n    fn t() {\n",
    "        gated()\n    }\n}\n\n",
    "mod told {\n    /* a /* nested */ note */ #![cfg(all())]\n    #[test]\n    fn t() {\n",
    "        live()\n    }\n}\n",
);

/// A scope's inner attributes are read token by token on its masked code: blanks or a
/// comment may stand between `#`, `!` and the bracket, and comments ahead of the first
/// attribute, as the build reads them. A scope that such a gate takes out of every build
/// gives no test and no text, as one whose gate is written with no blank does, and a scope
/// whose spaced gate every build satisfies keeps its test.
#[test]
fn a_read_from_one_root_weighs_a_scope_s_inner_gate_written_with_blanks_between_its_tokens() {
    let top = placed_sources("reader-spaced-scopes", SPACED_SCOPES);
    for id in ["off::t", "noted::t", "packed::t", "led::t"] {
        assert_eq!(placed_read(&top.0, id), (false, String::new()), "{id}");
    }
    for id in ["on::t", "told::t"] {
        let (declared, text) = placed_read(&top.0, id);
        assert!(declared && text.contains("live()"), "{id}: {text}");
    }
}

const MARKED: &str = concat!(
    "struct Before; #[cfg(any())]\u{200e}\n#[test]\nfn cut() {\n    gated()\n}\n\n",
    "#[test]\nfn opened() {\n    #\u{200f}![cfg(any())]\n    gated()\n}\n\n",
    "#[cfg\u{200e}(any())]\n#[test]\nfn hidden() {\n    gated()\n}\n\n",
    "mod off {\n    #!\u{200f}[cfg(any())]\n    #[test]\n    fn t() {\n        gated()\n    }\n}\n\n",
    "#[test]\nfn plain() {\n    live(\"\u{200e}\") // \u{200f}\n}\n",
);

/// U+200E and U+200F are white space to the Rust lexer. One behind an attribute's bracket
/// cuts the attribute from no item, one between the tokens that open an inner attribute
/// hides it from no body and no scope, and a run that holds one between the tokens of a
/// `cfg` has no answer: each such function is refused for its test status and for its text,
/// and a module whose inner gate is written so is a fault of the walk. A mark inside a
/// literal or a comment of a function is no blank of an attribute.
#[test]
fn a_read_from_one_root_reads_the_lexer_s_marks_as_blanks_of_an_attribute() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    let top = placed_sources("reader-marks", MARKED);
    for id in ["cut", "opened", "hidden"] {
        assert_eq!(placed_read(&top.0, id), (false, String::new()), "{id}");
    }
    let mut reader = Reader::new(&top.0);
    let k = OsStr::new("k");
    let refused = reader.declares_test_from("off::t", k, Start::Library);
    let refused = refused.unwrap_err().to_string();
    let unweighed = "an attribute on the way to the test holds a condition the reader cannot weigh";
    assert!(refused.contains(unweighed), "{refused}");
    let (declared, text) = placed_read(&top.0, "plain");
    assert!(declared && text.contains("live("), "{text}");
}

const ROUTES: &str = concat!(
    "#[cfg(left)]\nmod side {\n    #[cfg(right)]\n    #[test]\n    fn crossed() {\n",
    "        body()\n    }\n    #[test]\n    fn plain() {\n        body()\n    }\n}\n\n",
    "mod inner {\n    #![cfg(right)]\n    #[test]\n    fn t() {\n        body()\n    }\n}\n\n",
    "#[cfg(left)]\n#[path = \"returned.rs\"]\nmod broken;\n\n",
    "#[cfg(open)]\n#[test]\nfn leaf() {\n    body()\n}\n\n",
    "#[cfg(open)]\nmod hidden {\n    #[test]\n    fn t() {}\n}\n",
);

/// A lookup for one build asks the caller's gate for the attributes of each module on the way,
/// of each scope it reaches and of the function, and follows what that build compiles from the
/// root through the function: a function one build holds below a module the other holds is in
/// neither, and a module file behind an attribute the build does not hold is not opened. An
/// attribute the gate has no meaning for refuses the function it stands on, and on a module it
/// is an error with the file's path. The scopes of one build are kept under its name.
#[test]
fn a_read_for_one_build_weighs_the_whole_way_with_that_build_s_gate() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    let top = placed_sources("reader-routes", ROUTES);
    for directory in ["src", "tests"] {
        let returned = top.0.join("crates/k").join(directory).join("returned.rs");
        std::fs::write(returned, "// note\r#[test]\nfn t() {}\n").unwrap();
    }
    let k = OsStr::new("k");
    let mut reader = Reader::new(&top.0);
    let gate = |build: &'static str| {
        move |attributes: &str| {
            let holds = |word: &str| attributes.contains(&format!("cfg({word})"));
            if holds("open") {
                return None;
            }
            let other = if build == "left" { "right" } else { "left" };
            Some(!holds(other))
        }
    };
    for start in [Start::Library, Start::Target("cases")] {
        let mut read = |id: &str, build: &'static str| {
            let declared = reader.declares_test_in(id, k, start, build, &mut gate(build));
            let text = reader.control_text_in(id, k, start, build, &mut gate(build));
            (declared.unwrap(), !text.unwrap().is_empty())
        };
        for (id, left, right) in [
            ("side::crossed", false, false),
            ("side::plain", true, false),
            ("inner::t", false, true),
            ("broken::t", false, false),
            ("leaf", false, false),
        ] {
            if id != "broken::t" {
                assert_eq!(read(id, "left"), (left, left), "{start:?} {id}");
            }
            assert_eq!(read(id, "right"), (right, right), "{start:?} {id}");
        }
        let returned = reader.declares_test_in("broken::t", k, start, "left", &mut gate("left"));
        assert!(returned.unwrap_err().path().ends_with("returned.rs"));
        for build in ["left", "right"] {
            let refused = reader.declares_test_in("hidden::t", k, start, build, &mut gate(build));
            let refused = refused.unwrap_err();
            let words = refused.error().to_string();
            assert!(words.contains("cannot weigh: #[cfg(open)]"), "{words}");
            let file = if start == Start::Library {
                "lib.rs"
            } else {
                "cases.rs"
            };
            assert!(refused.path().ends_with(file), "{refused}");
        }
        assert!(
            reader
                .declares_test_from("side::crossed", k, start)
                .unwrap()
        );
    }
}

const TWICE: &str = concat!(
    "#[path = \"\\x61.rs\"]\nmod held;\n",
    "mod held {\n    #[test]\n    fn t() {\n        inline()\n    }\n}\n\n",
    "mod pair {\n    #[test]\n    fn t() {\n        same()\n    }\n}\n",
    "mod pair {\n    #[test]\n    fn t() {\n        same()\n    }\n}\n\n",
    "mod both {\n    #[test]\n    fn t() {\n        same()\n    }\n    #[test]\n    fn t() {\n        same()\n    }\n}\n\n",
    "mod single {\n    #[test]\n    fn t() {\n        only()\n    }\n}\n",
);

/// One build holds one module and one function of a name. A lookup from one root whose module path
/// reaches two scopes names no test and gives no text: a declaration with a path the reader does not
/// read is not answered for by a second declaration of the module, and two declarations with one
/// text are still two, of a module as of a function. A module declared once is read.
#[test]
fn a_read_from_one_root_lets_no_second_declaration_of_a_module_or_a_function_answer() {
    let top = placed_sources("reader-twice", TWICE);
    for id in ["held::t", "pair::t", "both::t"] {
        assert_eq!(placed_read(&top.0, id), (false, String::new()), "{id}");
    }
    let (declared, text) = placed_read(&top.0, "single::t");
    assert!(declared && text.contains("only()"), "{text}");
}

#[test]
fn the_cases_of_a_table_come_from_the_module_that_holds_it_in_the_root_and_no_other() {
    use std::ffi::OsStr;

    use super::{Reader, Start, constant_gate};

    let table = |case: &str| format!("pub const CASES: [Case; 1] = [(\"{case}\", run)];\n");
    let main = "fn run() {}\nfn main() {\n    run(&cases::CASES);\n}\n";
    let disabled = format!(
        "#[cfg(any())]\nmod cases {{\n    {}}}\n",
        table("inline::case")
    );
    let filed = format!("{disabled}mod cases;\n{main}");
    let unreached = format!("{disabled}{main}");
    let sole = format!("mod cases {{\n    {}}}\n{main}", table("sole::case"));
    let lined = format!("#!/usr/bin/env tool /*\n{sole}");
    let linux = "#[cfg(all(target_os = \"linux\", target_pointer_width = \"64\"))]";
    let worker = format!(
        "{linux}\nmod cases {{\n    {}    mod contract {{\n        ::core::include!(\"part.rs\");\n    }}\n}}\n{main}",
        table("worker::case")
    );
    let stub = format!(
        "{linux}\nmod cases {{\n    {}}}\n#[cfg(not(unix))]\nmod cases {{}}\n{main}",
        table("live::case")
    );
    let attributed = format!("#[cfg(unix)]\n{}", table("attributed::case"));
    let spliced = format!(
        "mod cases {{\n    ::core::include!(\"part.rs\");\n    {}}}\n{main}",
        table("spliced::case")
    );
    let top = planted(
        "reader-table-origin",
        &[
            ("crates/gated/tests/probe.rs", filed.as_str()),
            ("crates/gated/tests/cases.rs", attributed.as_str()),
            ("crates/other/tests/probe.rs", filed.as_str()),
            ("crates/other/tests/cases.rs", table("other::case").as_str()),
            ("crates/left/tests/probe.rs", unreached.as_str()),
            ("crates/sole/tests/probe.rs", sole.as_str()),
            ("crates/worker/src/worker.rs", worker.as_str()),
            ("crates/worker/src/part.rs", "fn part() {}\n"),
            ("crates/spliced/src/worker.rs", spliced.as_str()),
            ("crates/spliced/src/part.rs", "fn part() {}\n"),
            ("crates/stub/tests/probe.rs", stub.as_str()),
            ("crates/lined/tests/probe.rs", lined.as_str()),
        ],
    );
    let mut reader = Reader::new(&top.0);
    let mut read = |krate: &str, start| {
        let gate = &mut |attributes: &str| match attributes {
            run if run.contains("linux") || run.contains("cfg(unix)") => Some(true),
            run if run.contains("not(unix)") => Some(false),
            run => constant_gate(run),
        };
        reader
            .cases_from(OsStr::new(krate), start, "", gate)
            .unwrap()
    };
    let target = Start::Target("probe");
    let elsewhere = "declares its table `const CASES` in an inline module whose text the build \
                     reaches by no walk of the module's path: a second declaration of a module \
                     on the way stands in its place, or the module includes a sibling file";
    assert_eq!(read("gated", target), Err(elsewhere.to_owned()));
    assert_eq!(read("other", target), Err(elsewhere.to_owned()));
    let left = "declares its table `const CASES` in a module that the build leaves out";
    assert_eq!(read("left", target), Err(left.to_owned()));
    assert_eq!(read("sole", target), Ok(vec!["sole::case".to_owned()]));
    assert_eq!(read("lined", target), Ok(vec!["sole::case".to_owned()]));
    let source = Start::Source("worker.rs");
    assert_eq!(read("worker", source), Ok(vec!["worker::case".to_owned()]));
    assert_eq!(read("spliced", source), Err(elsewhere.to_owned()));
    assert_eq!(read("stub", target), Ok(vec!["live::case".to_owned()]));
}

/// A table of cases counts where the build's one `main` passes it to a function of the
/// target itself: a function that the root declares, at its own scope or in a module on
/// the path the call writes, and that the build compiles. A call's path that opens with
/// `crate::` or `self::` names that function from the root, where `main` stands, and one
/// that names it under no module of the root is refused. A call of a function the root
/// does not declare, as one of the prelude or of another crate, or of one that the build
/// leaves out, runs no case the reader can name. A `main` whose body binds a name of its
/// own, here an import that gives the table's module another meaning, is refused.
#[test]
fn a_table_of_cases_counts_where_a_compiled_main_passes_it_to_a_function_of_its_root() {
    use std::ffi::OsStr;

    use super::{Reader, Start, constant_gate};

    let table = "pub const CASES: [Case; 1] = [(\"held::case\", run)];\n";
    let runner = "pub fn run(_: &[Case]) {}\n";
    let cases = format!("mod cases {{\n    {table}    {runner}}}\n");
    let bare = format!("mod cases {{\n    {table}}}\n");
    let main = |body: &str| format!("fn main() {{\n    {body}\n}}\n");
    let inner = main("cases::run(&cases::CASES);");
    let rebound = main("use crate::other as cases;\n    cases::run(&cases::CASES);");
    let roots = [
        ("inner", format!("{cases}{inner}")),
        (
            "nested",
            format!(
                "{cases}{}",
                main("std::process::exit(cases::run(&cases::CASES));")
            ),
        ),
        (
            "outer",
            format!("{bare}{runner}{}", main("run(&cases::CASES);")),
        ),
        (
            "rooted",
            format!("{cases}{}", main("crate::cases::run(&cases::CASES);")),
        ),
        (
            "own",
            format!("{bare}{runner}{}", main("self::run(&cases::CASES);")),
        ),
        (
            "misplaced",
            format!("{cases}{}", main("crate::run(&cases::CASES);")),
        ),
        (
            "dropped",
            format!("{cases}{}", main("drop(&cases::CASES);")),
        ),
        (
            "foreign",
            format!("{cases}{}", main("::harness::run(&cases::CASES);")),
        ),
        (
            "gated",
            format!(
                "{bare}#[cfg(any())]\n{runner}{}",
                main("run(&cases::CASES);")
            ),
        ),
        (
            "rebound",
            format!("{cases}mod other {{\n    {runner}}}\n{rebound}"),
        ),
    ];
    let files: Vec<(String, &str)> = roots
        .iter()
        .map(|(name, root)| (format!("crates/{name}/tests/probe.rs"), root.as_str()))
        .collect();
    let planted_files: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, root)| (path.as_str(), *root))
        .collect();
    let top = planted("reader-table-callee", &planted_files);
    let mut reader = Reader::new(&top.0);
    let mut read = |krate: &str| {
        let gate = &mut constant_gate;
        let found = reader.cases_from(OsStr::new(krate), Start::Target("probe"), "", gate);
        match found.unwrap() {
            Ok(cases) => cases.join(" "),
            Err(words) => {
                let kinds = [
                    "which is no function that the root declares and the build compiles",
                    "passes its table to no call the reader reads",
                ];
                let kind = kinds.iter().find(|kind| words.contains(*kind));
                kind.map_or(words.clone(), |kind| (*kind).to_owned())
            }
        }
    };
    let found: Vec<(&str, String)> = roots.iter().map(|(name, _)| (*name, read(name))).collect();
    let undeclared = "which is no function that the root declares and the build compiles";
    let expected = [
        ("inner", "held::case"),
        ("nested", "held::case"),
        ("outer", "held::case"),
        ("rooted", "held::case"),
        ("own", "held::case"),
        ("misplaced", undeclared),
        ("dropped", undeclared),
        ("foreign", undeclared),
        ("gated", undeclared),
        ("rebound", "passes its table to no call the reader reads"),
    ];
    let expected: Vec<(&str, String)> = expected
        .iter()
        .map(|(name, answer)| (*name, (*answer).to_owned()))
        .collect();
    assert_eq!(found, expected);
}

const NAMES: &str = concat!(
    "mod keyword {\n    #[test]\n    fn r#type() {\n        raw_keyword()\n    }\n}\n\n",
    "mod word {\n    #[test]\n    fn r#probe() {\n        raw_word()\n    }\n}\n\n",
    "mod marked {\n    #[test]\n    fn e\u{301}() {\n        combined()\n    }\n}\n\n",
    "mod dotted {\n    #[test]\n    fn x\u{b7}y() {\n        middle_dot()\n    }\n}\n",
);

/// Single-root lookup uses libtest's spelling. Libtest retains `r#` for keywords and lists
/// non-keywords by their bare names, in NFC.
#[test]
fn a_read_from_one_root_selects_a_function_by_its_whole_listed_name() {
    let top = placed_sources("reader-names", NAMES);
    for (id, body) in [
        ("keyword::r#type", "raw_keyword()"),
        ("word::probe", "raw_word()"),
        ("marked::\u{e9}", "combined()"),
        ("dotted::x\u{b7}y", "middle_dot()"),
    ] {
        let (declared, text) = placed_read(&top.0, id);
        assert!(declared, "{id}");
        assert!(text.starts_with("    #[test]\n    fn "), "{id}: {text}");
        assert!(text.contains(body), "{id}: {text}");
    }
    for id in [
        "keyword::r",
        "keyword::type",
        "word::r",
        "word::r#probe",
        "marked::e",
        "marked::e\u{301}",
        "dotted::x",
    ] {
        assert_eq!(placed_read(&top.0, id), (false, String::new()), "{id}");
    }
}

const EDITIONS: &str = concat!(
    "mod r#gen {\n    #[test]\n    fn inner() {\n        below()\n    }\n}\n\n",
    "#[test]\nfn r#try() {\n    raw()\n}\n\n",
    "#[test]\nfn r#dyn() {\n    raw()\n}\n\n",
    "#[test]\nfn r#type() {\n    keyword()\n}\n\n",
    "#[test]\nfn r#probe() {\n    word()\n}\n\n",
    "#[test]\nfn generic() {\n    plain()\n}\n",
);

/// libtest lists a raw identifier with `r#` where the crate's edition reserves its word. The
/// editions differ on `async`, `await`, `dyn`, `gen` and `try`, and the reader holds no
/// crate's edition, so a raw identifier of one of them is listed under neither spelling, as a
/// function's name and as a module's. A word every edition reserves keeps `r#`, a word none
/// reserves is listed bare, and a name written with no `r#` is read as written.
#[test]
fn a_read_from_one_root_certifies_no_spelling_of_a_raw_name_the_editions_differ_on() {
    let top = placed_sources("reader-editions", EDITIONS);
    for id in ["r#gen::inner", "gen::inner", "r#try", "try", "r#dyn", "dyn"] {
        assert_eq!(placed_read(&top.0, id), (false, String::new()), "{id}");
    }
    for (id, body) in [
        ("r#type", "keyword()"),
        ("probe", "word()"),
        ("generic", "plain()"),
    ] {
        let (declared, text) = placed_read(&top.0, id);
        assert!(declared && text.contains(body), "{id}: {text}");
    }
}

const SIGNATURES: &str = concat!(
    "#[test]\nfn sized() -> Result<(), [u8; { 2 }]> {\n    violation()\n}\n\n",
    "#[test]\nfn bounded<const N: usize>() -> u8\nwhere\n    [(); { N }]: Sized,\n",
    "{\n    bounded_violation()\n}\n\n",
    "#[test]\nfn shifted() -> [u8; 1 << 3] {\n    shifted_violation()\n}\n\n",
    "#[test]\nfn called() -> Shape<fn() -> u8, { 2 }> {\n    called_violation()\n}\n\n",
    "fn declared();\n\n",
    "#[test]\nfn neighbour() {\n    other()\n}\n",
);

/// A single-root lookup includes the whole function body when the return type contains
/// `Shape<fn() -> u8, { 2 }>`. A
/// declaration that ends at `;` has an empty control text, and the next function keeps its
/// own body.
#[test]
fn a_read_from_one_root_takes_the_body_at_the_signature_s_depth() {
    let top = placed_sources("reader-signatures", SIGNATURES);
    for (id, text) in [
        (
            "sized",
            "#[test]\nfn sized() -> Result<(), [u8; { 2 }]> {\n    violation()\n}",
        ),
        (
            "bounded",
            concat!(
                "#[test]\nfn bounded<const N: usize>() -> u8\nwhere\n    [(); { N }]: Sized,\n",
                "{\n    bounded_violation()\n}",
            ),
        ),
        (
            "shifted",
            "#[test]\nfn shifted() -> [u8; 1 << 3] {\n    shifted_violation()\n}",
        ),
        (
            "called",
            "#[test]\nfn called() -> Shape<fn() -> u8, { 2 }> {\n    called_violation()\n}",
        ),
        ("neighbour", "#[test]\nfn neighbour() {\n    other()\n}"),
    ] {
        assert_eq!(placed_read(&top.0, id), (true, text.to_owned()), "{id}");
    }
    assert_eq!(placed_read(&top.0, "declared"), (false, String::new()));
}

const MACROS: &str = concat!(
    "#[test]\nfn typed() -> shape! { u8 } {\n    violation()\n}\n\n",
    "#[test]\nfn pathed() -> crate::kinds::shape ! { [u8; 2] }\n{\n    pathed_violation()\n}\n\n",
    "#[test]\nfn never() -> ! {\n    never_violation()\n}\n\n",
    "#[test]\nfn neighbour() {\n    other()\n}\n",
);

/// The braces of a type macro's call in a signature hold the macro's input, and the function's
/// body opens behind them. A single-root lookup passes over the braces behind a macro's path
/// and `!`, and returns the whole function with its body. A `!` that ends no path, the never
/// type behind `->`, calls no macro: the brace behind it opens the body.
#[test]
fn a_read_from_one_root_passes_over_the_braces_of_a_type_macro_in_a_signature() {
    let top = placed_sources("reader-macros", MACROS);
    for (id, text) in [
        (
            "typed",
            "#[test]\nfn typed() -> shape! { u8 } {\n    violation()\n}",
        ),
        (
            "pathed",
            concat!(
                "#[test]\nfn pathed() -> crate::kinds::shape ! { [u8; 2] }\n",
                "{\n    pathed_violation()\n}",
            ),
        ),
        (
            "never",
            "#[test]\nfn never() -> ! {\n    never_violation()\n}",
        ),
        ("neighbour", "#[test]\nfn neighbour() {\n    other()\n}"),
    ] {
        assert_eq!(placed_read(&top.0, id), (true, text.to_owned()), "{id}");
    }
}

const GATED: &str = concat!(
    "#[cfg(any())]\n#[test]\nfn never() {\n    disabled()\n}\n\n",
    "#[test]\n#[cfg ( false )]\nfn unbuilt() {\n    disabled()\n}\n\n",
    "#[cfg(any())]\n// a note between two attributes\n#[test]\nfn parted() {\n",
    "    disabled()\n}\n\n",
    "// #[cfg(any())]\n#[doc = \"#[cfg(any())]\"]\n#[test]\n// #[cfg(false)]\n",
    "fn live() {\n    enabled()\n}\n\n",
    "#[cfg(target_arch = \"aarch64\")]\n#[test]\nfn arch() {\n    enabled()\n}\n\n",
    "#[cfg(feature = \"extra\")]\n#[test]\nfn featured() {\n    enabled()\n}\n",
);

/// `#[cfg(any())]` and `#[cfg(false)]` always evaluate to false. A single-root lookup returns
/// an empty control text and `false` for a function under either, also with a comment line
/// between the attribute and `#[test]`. The lookup treats `cfg` syntax in comments and
/// string literals as source text, and keeps a function under an architecture or a feature
/// condition a test.
#[test]
fn a_read_from_one_root_passes_over_a_function_that_no_build_holds() {
    let top = placed_sources("reader-gated", GATED);
    for id in ["never", "unbuilt", "parted"] {
        assert_eq!(placed_read(&top.0, id), (false, String::new()), "{id}");
    }
    for id in ["live", "arch", "featured"] {
        let (declared, text) = placed_read(&top.0, id);
        assert!(declared, "{id}");
        assert!(text.contains("enabled()"), "{id}: {text}");
    }
    let (_, live) = placed_read(&top.0, "live");
    assert!(live.starts_with("#[doc = "), "{live}");
    assert!(
        live.contains("#[test]\n// #[cfg(false)]\nfn live()"),
        "{live}"
    );
}

#[test]
fn the_empty_id_names_no_test_and_has_no_text() {
    use std::ffi::OsStr;

    use super::{Reader, Start};

    let source = "#[test]\nfn holds() {\n    only()\n}\n";
    let top = planted(
        "reader-empty-id",
        &[
            ("crates/k/src/lib.rs", source),
            ("crates/k/src/main.rs", source),
        ],
    );
    let k = OsStr::new("k");
    let item = source.trim_end();
    let mut reader = Reader::new(&top.0);
    for _ in 0..2 {
        for start in [Start::Library, Start::Binary] {
            assert!(reader.declares_test_from("holds", k, start).unwrap());
            let text = reader.control_text_from("holds", k, start).unwrap();
            assert_eq!(text, item, "{start:?}");
            assert!(!reader.declares_test_from("", k, start).unwrap());
            let text = reader.control_text_from("", k, start).unwrap();
            assert_eq!(text, "", "{start:?}");
        }
    }
}

/// The text and the expected panic text of one id come from one selection: the reader keeps the
/// span it selects on an id's first read, and the other answer reads that. In each order of
/// the two reads the kept selection is replaced behind the first by one with no span, and the
/// second read gives that selection's answer, where a second lookup by the function's name
/// would find the `fn` and its text again.
#[test]
fn the_second_answer_for_an_id_reads_the_selection_that_the_first_kept() {
    use std::ffi::OsStr;

    use super::{Reader, Root, Start, constant_gate};
    use crate::control_text::ExpectedPanic;

    let item = "#[test]\n#[should_panic(expected = \"a text\")]\nfn named() {}";
    let top = planted("reader-selection", &[("crates/k/src/lib.rs", item)]);
    let k = OsStr::new("k");
    let text = |reader: &mut Reader<'_>| {
        let text = reader.control_text_from("named", k, Start::Library);
        text.unwrap()
    };
    let expected = |reader: &mut Reader<'_>| {
        let gate = &mut constant_gate;
        let said = reader.expected_panic_in("named", k, Start::Library, "", gate);
        said.unwrap()
    };
    let key = ("named".to_owned(), k.to_owned(), Root::First, String::new());
    let emptied = |reader: &mut Reader| {
        let kept = reader
            .definitions
            .get_mut(&key)
            .expect("the first read kept a selection");
        kept.1 = None;
    };

    let mut reader = Reader::new(&top.0);
    assert_eq!(text(&mut reader), item);
    emptied(&mut reader);
    assert_eq!(expected(&mut reader), ExpectedPanic::NoText);

    let mut reader = Reader::new(&top.0);
    let said = ExpectedPanic::Text("a text".to_owned());
    assert_eq!(expected(&mut reader), said);
    emptied(&mut reader);
    assert_eq!(text(&mut reader), "");
}

/// One reader's charge, over all its walks and builds, is the text and the mask of each
/// scope it keeps and of each scope text whose declarations it has read, and the runs of
/// attributes, the inline bodies and the paths that the index of a name's declarations
/// holds. That sum is bound. A lookup that would take the reader
/// past its ceiling is a fault that names the file of the scope that passes it, and the
/// scopes of that lookup are not kept, while what the walk read on the way stays read and
/// charged. Eight modules that one file stands for by a `#[path]` each are eight scopes of
/// that file's text, behind one read of the root's declarations: four of them fit under a
/// ceiling of four such modules, the root and the index entry of a fifth, whose scope is
/// refused with the module's file; a sixth is refused at its index entry with the root. A
/// scope the reader keeps answers again and is charged once. The same module path read for
/// another build is a scope of its own. One byte less than four modules refuses the fourth,
/// and a ceiling below the root's own charge refuses the first lookup with the root. The
/// index is charged for an inline module that the gate then leaves out: its copy alone
/// takes a reader past a ceiling that holds the root and the scope of the module the build
/// compiles. A lookup of two scopes whose second passes the ceiling gives the first one's
/// charge back: a lookup of one scope behind it fits by exactly those bytes. A reader under
/// its own ceiling holds all of them.
#[test]
fn one_reader_s_retained_source_is_bound_over_its_walks_and_names_the_scope_past_it() {
    use std::ffi::OsStr;
    use std::io::ErrorKind;

    use super::{Reader, Start, constant_gate};
    use crate::ownership::PathError;

    let leaf = format!("#[test]\nfn t() {{}}\n// {}\n", "x".repeat(1000));
    let aliases: String = (0..8)
        .map(|n| format!("#[path = \"leaf.rs\"]\nmod a{n};\n"))
        .collect();
    let filler = format!("    // {}\n", "y".repeat(2000));
    let live = "\n    #[test]\n    fn t() {}\n";
    let gated = format!("#[cfg(any())]\nmod big {{\n{filler}}}\nmod big {{{live}}}\n");
    let inner = format!(
        "\n    #[test]\n    fn t() {{}}\n    // {}\n",
        "z".repeat(500)
    );
    let twins = format!("mod twin {{{inner}}}\nmod twin {{{inner}}}\nmod single {{{inner}}}\n");
    let top = planted(
        "reader-retained",
        &[
            ("crates/k/src/lib.rs", &aliases),
            ("crates/k/src/leaf.rs", &leaf),
            ("crates/gated/src/lib.rs", &gated),
            ("crates/twins/src/lib.rs", &twins),
        ],
    );
    let k = OsStr::new("k");
    // The index of one alias holds its run of attributes and its path.
    let indexed = ("#[path = \"leaf.rs\"]\n".len() + "leaf.rs".len()) as u64;
    let (rooted, scope) = (2 * aliases.len() as u64, indexed + 2 * leaf.len() as u64);
    let id = |n: usize| format!("a{n}::t");
    let past = |refused: PathError, file: &str, ceiling: u64| {
        assert_eq!(refused.path(), top.0.join("crates").join(file));
        assert_eq!(refused.error().kind(), ErrorKind::FileTooLarge);
        let words = format!("the reader would retain more than {ceiling} bytes of prepared source");
        assert!(refused.error().to_string().contains(&words), "{refused}");
    };
    let ceiling = rooted + 4 * scope + indexed;
    let mut reader = Reader::with_ceiling(&top.0, ceiling);
    let placed =
        |reader: &mut Reader<'_>, n: usize| reader.declares_test_from(&id(n), k, Start::Library);
    for _ in 0..2 {
        for n in 0..4 {
            assert!(placed(&mut reader, n).unwrap(), "{n}");
        }
    }
    for _ in 0..2 {
        past(
            placed(&mut reader, 4).unwrap_err(),
            "k/src/leaf.rs",
            ceiling,
        );
    }
    past(placed(&mut reader, 5).unwrap_err(), "k/src/lib.rs", ceiling);
    let text = reader.control_text_from(&id(6), k, Start::Library);
    past(text.unwrap_err(), "k/src/lib.rs", ceiling);
    let other = reader.declares_test_in(&id(0), k, Start::Library, "other", &mut constant_gate);
    past(other.unwrap_err(), "k/src/leaf.rs", ceiling);
    assert!(placed(&mut reader, 3).unwrap());

    let fourth = rooted + 4 * scope - 1;
    let mut reader = Reader::with_ceiling(&top.0, fourth);
    for n in 0..3 {
        assert!(placed(&mut reader, n).unwrap(), "{n}");
    }
    past(placed(&mut reader, 3).unwrap_err(), "k/src/leaf.rs", fourth);
    let mut reader = Reader::with_ceiling(&top.0, rooted - 1);
    past(
        placed(&mut reader, 0).unwrap_err(),
        "k/src/lib.rs",
        rooted - 1,
    );

    let big = |reader: &mut Reader<'_>| {
        reader.declares_test_from("big::t", OsStr::new("gated"), Start::Library)
    };
    let compiled = 2 * (gated.len() + live.len()) as u64;
    let short = compiled + filler.len() as u64;
    let mut reader = Reader::with_ceiling(&top.0, short);
    past(big(&mut reader).unwrap_err(), "gated/src/lib.rs", short);
    let mut reader = Reader::with_ceiling(&top.0, compiled + gated.len() as u64);
    assert!(big(&mut reader).unwrap());

    let twin = OsStr::new("twins");
    let body = inner.len() as u64;
    let returned = 2 * twins.len() as u64 + 5 * body;
    let mut reader = Reader::with_ceiling(&top.0, returned);
    let both = reader.declares_test_from("twin::t", twin, Start::Library);
    past(both.unwrap_err(), "twins/src/lib.rs", returned);
    let one = reader.declares_test_from("single::t", twin, Start::Library);
    assert!(one.unwrap());

    let mut reader = Reader::new(&top.0);
    for n in 0..8 {
        assert!(placed(&mut reader, n).unwrap(), "{n}");
    }
    assert!(big(&mut reader).unwrap());
}

/// The cases of a table inside an inline module are read from that module's body, so the
/// declarations of a constant's name are counted there: a `const` of the same name at the
/// root, outside the module, is no second declaration, and the constant of the table's own
/// scope names the case. A `static` of the name in a module nested in the table's module
/// stands in the body and leaves the name unbound.
#[test]
fn the_constants_of_a_nested_table_are_counted_in_the_body_of_its_module() {
    use std::ffi::OsStr;

    use super::{Reader, Start, constant_gate};

    let root = |deeper: &str| {
        format!(
            "const NAME: &str = \"outer::case\";\nmod cases {{\n    \
             const NAME: &str = \"inner::case\";\n{deeper}    \
             pub const CASES: [Case; 1] = [(NAME, run)];\n}}\n\
             fn run(_: &[Case]) {{}}\nfn main() {{\n    run(&cases::CASES);\n}}\n"
        )
    };
    let nested = "    mod deeper {\n        static NAME: usize = 1;\n    }\n";
    let top = planted(
        "reader-nested-table",
        &[
            ("crates/outside/tests/probe.rs", &root("")),
            ("crates/inside/tests/probe.rs", &root(nested)),
        ],
    );
    let mut reader = Reader::new(&top.0);
    let mut read = |krate: &str| {
        let gate = &mut constant_gate;
        let found = reader.cases_from(OsStr::new(krate), Start::Target("probe"), "", gate);
        found.unwrap()
    };
    assert_eq!(read("outside"), Ok(vec!["inner::case".to_owned()]));
    let unbound = read("inside").unwrap_err();
    assert!(unbound.contains("by `NAME`"), "{unbound}");
}

/// The compiler discards a file's interpreter line ahead of its lexer: nothing on the line
/// opens a comment or a literal, and nothing on it is code. The table below such a line is
/// the one the build compiles, and the reader gives its cases, below a line that opens a
/// block comment or a string, below one that a later line's comment mark would close, and
/// below one that spells a table of its own. A reader that masks the whole text reads the
/// line's comment on through the table and finds none, and one that reads the line as code
/// takes the table spelled there. A first line whose `#!` has a bracket as its next token,
/// on that line or the next, is an inner attribute and no interpreter line.
#[test]
fn the_table_below_an_interpreter_line_is_the_one_the_compiler_builds() {
    use std::ffi::OsStr;

    use super::{Reader, Start, constant_gate};

    let table = "const CASES: [(&str, fn()); 1] = [(\"below::the_line\", run)];\n";
    let rest =
        "fn run() {}\nfn cases(table: &[(&str, fn())]) {}\nfn main() {\n    cases(&CASES);\n}\n";
    let spelled = "const CASES: [(&str, fn()); 1] = [(\"on::the_line\", run)];";
    for (line, closed) in [
        ("", ""),
        ("#!/usr/bin/env tool\n", ""),
        ("#!/usr/bin/env tool /*\n", ""),
        ("#!/usr/bin/env tool \"\n", ""),
        ("#!/usr/bin/env tool /*\n", "// */\n"),
        (&*format!("#!/usr/bin/env tool {spelled} /*\n"), "// */\n"),
        ("#! /* a note */ [allow(dead_code)]\n", ""),
        ("#!\n[allow(dead_code)]\n", ""),
    ] {
        let root = format!("{line}{table}{closed}{rest}");
        let top = planted(
            "reader-table-below-a-line",
            &[("crates/k/tests/probe.rs", &root)],
        );
        let mut reader = Reader::new(&top.0);
        let gate = &mut constant_gate;
        let found = reader.cases_from(OsStr::new("k"), Start::Target("probe"), "", gate);
        assert_eq!(
            found.unwrap(),
            Ok(vec!["below::the_line".to_owned()]),
            "{root}"
        );
    }
}
