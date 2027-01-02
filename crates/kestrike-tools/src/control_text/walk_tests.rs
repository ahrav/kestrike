use std::ffi::OsStr;
use std::fs::{self, File, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use crate::ownership::PathError;
use crate::paths::tests::Scratch;

use super::recorded_tests::below;
use super::walk::{
    Declared, Input, STATE_LIMIT, constant_gate, gated_listing_walk, listing_walk, scopes_from,
    walk, walk_with,
};
use super::{Gate, Reader, Start};

/// The walk applies the byte limit to source text below its root.
const TOTAL_WORDS: &str =
    "the walk's module files, inline modules and splices hold more than 8388608 bytes in all";

#[track_caller]
fn over_limit<T: std::fmt::Debug>(walked: Result<T, PathError>, path: &Path) {
    let error = walked.unwrap_err();
    assert_eq!(error.path(), path);
    assert_eq!(error.error().kind(), ErrorKind::FileTooLarge);
    assert_eq!(error.error().to_string(), TOTAL_WORDS);
}

pub(super) fn planted(name: &str, files: &[(&str, &str)]) -> Scratch {
    let top = Scratch::new(name);
    for (file, text) in files {
        let path = top.0.join(below(file));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    top
}

fn replaced(path: &Path, text: &str) {
    let other = path.with_extension("other");
    fs::write(&other, text).unwrap();
    fs::rename(&other, path).unwrap();
}

#[test]
fn a_module_file_swapped_behind_its_open_gives_the_text_of_the_file_the_open_found() {
    let scratch = Scratch::new("module-swap");
    let directory = scratch.0.join("named");
    fs::create_dir(&directory).unwrap();
    let flat = scratch.0.join("named.rs");
    let nested = directory.join("mod.rs");
    let conventional = || Input::Conventional {
        flat: flat.clone(),
        directory: directory.clone(),
    };
    let walked = |input: Input, step: &mut dyn FnMut(&Path)| {
        walk_with(input, &[], &mut Declared::default(), step).unwrap()
    };
    let plain = |input: Input| walk(input, &[], &mut Declared::default()).unwrap();

    fs::write(&flat, "flat").unwrap();
    let swap = &mut |path: &Path| replaced(path, "later");
    assert_eq!(walked(conventional(), swap), ["flat"]);
    assert_eq!(plain(conventional()), ["later"]);

    fs::write(&flat, "flat").unwrap();
    let gone = &mut |path: &Path| fs::remove_file(path).unwrap();
    assert_eq!(walked(conventional(), gone), ["flat"]);
    assert!(plain(conventional()).is_empty());

    fs::write(&nested, "nested").unwrap();
    assert_eq!(walked(conventional(), swap), ["nested"]);
    assert_eq!(plain(conventional()), ["later"]);

    fs::write(&flat, "flat").unwrap();
    assert_eq!(walked(Input::Override(flat.clone()), swap), ["flat"]);
    assert_eq!(plain(Input::Override(flat.clone())), ["later"]);
}

#[test]
fn a_module_file_over_the_source_limit_is_a_fault_that_names_it() {
    let scratch = Scratch::new("module-limit");
    let directory = scratch.0.join("named");
    fs::create_dir(&directory).unwrap();
    let flat = scratch.0.join("named.rs");
    let nested = directory.join("mod.rs");
    let limit: u64 = 8 << 20;
    let over = |path: &Path, input: Input| {
        let file = File::create_new(path).unwrap();
        file.set_len(limit).unwrap();
        let found = walk(input, &[], &mut Declared::default()).unwrap();
        assert_eq!(found[0].len() as u64, limit);
        file.set_len(limit + 1).unwrap();
        let conventional = Input::Conventional {
            flat: flat.clone(),
            directory: directory.clone(),
        };
        for input in [conventional, Input::Override(path.to_owned())] {
            let error = walk(input, &[], &mut Declared::default()).unwrap_err();
            assert_eq!(error.path(), path);
            assert_eq!(error.error().kind(), ErrorKind::FileTooLarge);
        }
        fs::remove_file(path).unwrap();
    };
    over(&flat, Input::Override(flat.clone()));
    over(&nested, Input::Override(nested.clone()));
}

/// The scopes that `test` reaches from the library's root of the package `krate`.
fn library(top: &Path, test: &str, krate: &str) -> Result<Vec<String>, PathError> {
    let (declared, gate) = (&mut Declared::default(), &mut constant_gate);
    let found = scopes_from(top, test, krate.as_ref(), Start::Library, declared, gate)?;
    Ok(found
        .into_iter()
        .map(|(text, _)| text.unwrap_or_default())
        .collect())
}

#[test]
fn a_literal_package_under_an_unsearchable_top_contributes_no_scopes() {
    let scratch = Scratch::new("denied-crates");
    let top = scratch.0.join("top");
    let src = top.join("crates/ok/src");
    fs::create_dir_all(&src).unwrap();
    File::create_new(src.join("lib.rs")).unwrap();
    let named = || library(&top, "test", "ok");
    let full = named().unwrap();
    assert_eq!(full.len(), 1);
    fs::set_permissions(&top, Permissions::from_mode(0o000)).unwrap();
    let probe = fs::metadata(top.join("crates"));
    let seen = named();
    fs::set_permissions(&top, Permissions::from_mode(0o700)).unwrap();
    match probe {
        Err(e) => {
            assert_eq!(e.kind(), ErrorKind::PermissionDenied);
            assert!(seen.unwrap().is_empty());
        }
        Ok(_) => assert_eq!(seen.unwrap(), full),
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_fifo_at_a_module_path_gets_no_data_open_and_the_flat_file_beside_it_gets_one() {
    use super::roots_tests::{fifo, opens, watched};

    let scratch = Scratch::new("module-opens");
    let directory = scratch.0.join("named");
    fs::create_dir(&directory).unwrap();
    let flat = scratch.0.join("named.rs");
    let nested = directory.join("mod.rs");
    let conventional = || Input::Conventional {
        flat: flat.clone(),
        directory: directory.clone(),
    };
    let found = |input: Input| walk(input, &[], &mut Declared::default()).unwrap();
    fs::write(&flat, "flat").unwrap();
    fifo(&nested);
    let (mut at_flat, mut at_nested) = (watched(&flat), watched(&nested));
    assert_eq!(found(conventional()), ["flat"]);
    assert_eq!((opens(&mut at_flat), opens(&mut at_nested)), (1, 0));
    assert!(found(Input::Override(nested.clone())).is_empty());
    assert_eq!(opens(&mut at_nested), 0);
    fs::remove_file(&flat).unwrap();
    fifo(&flat);
    let mut at_flat = watched(&flat);
    assert!(found(conventional()).is_empty());
    assert_eq!((opens(&mut at_flat), opens(&mut at_nested)), (0, 0));
    fs::remove_file(&nested).unwrap();
    fs::write(&nested, "nested").unwrap();
    let mut at_nested = watched(&nested);
    assert_eq!(found(conventional()), ["nested"]);
    assert_eq!((opens(&mut at_flat), opens(&mut at_nested)), (0, 1));
}

#[test]
fn a_nested_file_this_process_may_not_read_is_a_fault_ahead_of_the_flat_file_s_text() {
    let scratch = Scratch::new("module-denied");
    let directory = scratch.0.join("named");
    fs::create_dir(&directory).unwrap();
    let flat = scratch.0.join("named.rs");
    let nested = directory.join("mod.rs");
    fs::write(&flat, "flat").unwrap();
    fs::write(&nested, "nested").unwrap();
    fs::set_permissions(&nested, Permissions::from_mode(0o000)).unwrap();
    let conventional = Input::Conventional {
        flat: flat.clone(),
        directory: directory.clone(),
    };
    let fault = walk(conventional, &[], &mut Declared::default()).unwrap_err();
    if File::open(&nested).is_ok() {
        // Both files read, so the module is one that Rust refuses.
        assert_eq!(fault.path(), flat);
        return;
    }
    assert_eq!(fault.path(), nested);
    assert_eq!(fault.error().kind(), ErrorKind::PermissionDenied);
    let fault = walk(
        Input::Override(nested.clone()),
        &[],
        &mut Declared::default(),
    )
    .unwrap_err();
    assert_eq!(fault.path(), nested);
    assert_eq!(fault.error().kind(), ErrorKind::PermissionDenied);
}

/// Rust drops one U+FEFF at a source file's start, so a `#[path]` behind it on the first line
/// belongs to the module declared below. A placed read drops the mark from a target's root, a
/// library's root and a module file, so `#[path]` selects `actual.rs` over `cases.rs`. A second
/// mark stays as text, which Rust refuses: the attribute behind it stands ahead of the header's
/// line in no run the header owns, so a placed read gives the module an empty scope and takes
/// neither file.
#[test]
fn a_placed_read_drops_one_byte_order_mark_at_a_file_s_start() {
    let marked = "\u{feff}#[path = \"actual.rs\"]\nmod cases;\n";
    let twice = format!("\u{feff}{marked}");
    let actual = "#[test]\nfn t() {\n    actual()\n}\n";
    let decoy = "#[test]\nfn t() {\n    decoy()\n}\n";
    let top = planted(
        "walk-mark",
        &[
            ("crates/k/tests/probe.rs", marked),
            ("crates/k/tests/twice.rs", &twice),
            ("crates/k/tests/actual.rs", actual),
            ("crates/k/tests/cases.rs", decoy),
            ("crates/k/tests/outer.rs", "mod inner;\n"),
            ("crates/k/tests/inner.rs", marked),
            ("crates/k/tests/inner/cases.rs", decoy),
            ("crates/k/src/lib.rs", marked),
            ("crates/k/src/actual.rs", actual),
            ("crates/k/src/cases.rs", decoy),
        ],
    );
    let k = OsStr::new("k");
    let mut reader = Reader::new(&top.0);
    for (id, start) in [
        ("cases::t", Start::Target("probe")),
        ("inner::cases::t", Start::Target("outer")),
        ("cases::t", Start::Library),
    ] {
        assert!(
            reader.declares_test_from(id, k, start).unwrap(),
            "{start:?}"
        );
        let text = reader.control_text_from(id, k, start).unwrap();
        assert!(text.contains("actual()"), "{start:?}: {text}");
    }
    let twice = Start::Target("twice");
    assert!(!reader.declares_test_from("cases::t", k, twice).unwrap());
    let text = reader.control_text_from("cases::t", k, twice).unwrap();
    assert_eq!(text, "");
    let scopes = scopes_from(
        &top.0,
        "t",
        k,
        Start::Target("twice"),
        &mut Declared::default(),
        &mut constant_gate,
    );
    let texts: Vec<Option<String>> = scopes.unwrap().into_iter().map(|(text, _)| text).collect();
    assert_eq!(texts, [Some(marked.to_owned())]);
}

/// Rust decodes the escapes of a cooked `#[path]` literal, so `"leaf\x2ers"` names `leaf.rs`,
/// while a raw `#[path]` literal preserves the backslash. A walk gives the escaped
/// cooked literal an empty scope.
#[test]
fn a_strict_walk_opens_no_file_for_a_cooked_path_literal_with_an_escape() {
    let decoded = "#[test]\nfn t() {\n    decoded()\n}\n";
    let spelled = "#[test]\nfn t() {\n    spelled()\n}\n";
    let root = concat!(
        "#[path = \"leaf\\x2ers\"]\nmod leaf;\n",
        "#[path = r\"leaf.rs\"]\nmod raw;\n",
        "#[path = r#\"leaf\\x2ers\"#]\nmod kept;\n",
        "#[path = \"leaf.rs\"]\nmod plain;\n",
    );
    let top = planted(
        "walk-cooked-path",
        &[
            ("crates/k/tests/probe.rs", root),
            ("crates/k/tests/leaf.rs", decoded),
            ("crates/k/tests/leaf\\x2ers", spelled),
            ("crates/k/src/lib.rs", root),
            ("crates/k/src/leaf.rs", decoded),
            ("crates/k/src/leaf\\x2ers", spelled),
        ],
    );
    let k = OsStr::new("k");
    let mut reader = Reader::new(&top.0);
    for start in [Start::Target("probe"), Start::Library] {
        let declared = reader.declares_test_from("leaf::t", k, start).unwrap();
        assert!(!declared, "{start:?}");
        let text = reader.control_text_from("leaf::t", k, start).unwrap();
        assert_eq!(text, "", "{start:?}");
        for (id, body) in [
            ("raw::t", "decoded()"),
            ("plain::t", "decoded()"),
            ("kept::t", "spelled()"),
        ] {
            assert!(reader.declares_test_from(id, k, start).unwrap(), "{id}");
            let text = reader.control_text_from(id, k, start).unwrap();
            assert!(text.contains(body), "{start:?} {id}: {text}");
        }
    }
    let tests = top.0.join("crates/k/tests");
    let first = || Input::Body(root.to_owned(), tests.clone(), tests.join("probe.rs"));
    let refused = listing_walk(first(), &["leaf"], &mut Declared::default()).unwrap_err();
    assert_eq!(refused.path(), tests.join("probe.rs"));
    let words = refused.error().to_string();
    let unread = "the module leaf on the way to the test is declared with a path attribute \
                  the reader does not read: ";
    assert!(words.starts_with(unread), "{words}");
    let read = walk(first(), &["leaf"], &mut Declared::default());
    assert_eq!(read.unwrap(), [""]);
}

/// Rust strips `r#` when it resolves a module's file: it loads `mod r#type;` from `type.rs`
/// or `type/mod.rs`. A walk reads those files for an id whose segment keeps the `r#`.
#[test]
fn a_strict_walk_reads_a_raw_named_module_from_the_file_of_its_bare_name() {
    let bare = "#[test]\nfn t() {\n    bare()\n}\n";
    let spelled = "#[test]\nfn t() {\n    spelled()\n}\n";
    let nested = "mod inner;\n#[test]\nfn t() {\n    nested()\n}\n";
    let below = "#[test]\nfn t() {\n    below()\n}\n";
    let root = "mod r#type;\nmod r#match;\n";
    let mut files = Vec::new();
    for (directory, name) in [("tests", "probe.rs"), ("src", "lib.rs")] {
        for (file, text) in [
            (name, root),
            ("type.rs", bare),
            ("r#type.rs", spelled),
            ("match/mod.rs", nested),
            ("match/inner.rs", below),
        ] {
            files.push((format!("crates/k/{directory}/{file}"), text));
        }
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(file, text)| (&**file, *text)).collect();
    let top = planted("walk-raw-module", &files);
    let k = OsStr::new("k");
    let mut reader = Reader::new(&top.0);
    for start in [Start::Target("probe"), Start::Library] {
        for (id, body) in [
            ("r#type::t", "bare()"),
            ("r#match::t", "nested()"),
            ("r#match::inner::t", "below()"),
        ] {
            let declared = reader.declares_test_from(id, k, start).unwrap();
            assert!(declared, "{start:?} {id}");
            let text = reader.control_text_from(id, k, start).unwrap();
            assert!(text.contains(body), "{start:?} {id}: {text}");
        }
    }
    let tests = top.0.join("crates/k/tests");
    let first = || Input::Body(root.to_owned(), tests.clone(), tests.join("probe.rs"));
    let listed = listing_walk(first(), &["r#type"], &mut Declared::default());
    assert_eq!(listed.unwrap(), [bare]);
    let listed = listing_walk(first(), &["r#match", "inner"], &mut Declared::default());
    assert_eq!(listed.unwrap(), [below]);
}

/// libtest lists a module by its identifier's NFC form, with `r#` kept ahead of a keyword alone:
/// `mod r#held` is `held`, `mod r#type` is `r#type`, and a name written decomposed is listed
/// composed. A placed walk follows the module whose name libtest spells as the id's segment,
/// inline or in the file of its bare name, and no module for another spelling of the segment.
#[test]
fn a_placed_walk_follows_the_module_that_libtest_lists_under_the_segment() {
    let body = |call: &str| format!("#[test]\nfn t() {{\n    {call}()\n}}\n");
    let root = concat!(
        "mod r#held {\n    #[test]\n    fn t() {\n        inline()\n    }\n    mod below;\n}\n",
        "mod r#outer;\n",
        "mod r#type {\n    #[test]\n    fn t() {\n        keyword()\n    }\n}\n",
        "mod cafe\u{301} {\n    #[test]\n    fn t() {\n        composed()\n    }\n}\n",
    );
    let (below, file, spelled) = (body("below"), body("file"), body("spelled"));
    let mut files = Vec::new();
    for (directory, name) in [("tests", "probe.rs"), ("src", "lib.rs")] {
        for (path, text) in [
            (name, root),
            ("held/below.rs", &*below),
            ("outer.rs", &*file),
            ("r#outer.rs", &*spelled),
        ] {
            files.push((format!("crates/k/{directory}/{path}"), text));
        }
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(file, text)| (&**file, *text)).collect();
    let top = planted("walk-listed-module", &files);
    let k = OsStr::new("k");
    let mut reader = Reader::new(&top.0);
    for start in [Start::Target("probe"), Start::Library] {
        for (id, call) in [
            ("held::t", "inline()"),
            ("held::below::t", "below()"),
            ("outer::t", "file()"),
            ("r#type::t", "keyword()"),
            ("caf\u{e9}::t", "composed()"),
        ] {
            let declared = reader.declares_test_from(id, k, start).unwrap();
            assert!(declared, "{start:?} {id}");
            let text = reader.control_text_from(id, k, start).unwrap();
            assert!(text.contains(call), "{start:?} {id}: {text}");
        }
        for id in ["r#held::t", "r#held::below::t", "r#outer::t", "type::t"] {
            let declared = reader.declares_test_from(id, k, start).unwrap();
            assert!(!declared, "{start:?} {id}");
            let text = reader.control_text_from(id, k, start).unwrap();
            assert_eq!(text, "", "{start:?} {id}");
        }
    }
}

/// The listing walk follows the module whose name libtest lists as the segment, as the placed
/// walk does: `outer` reaches `mod r#outer;` in the file of its bare name, `held` the inline
/// `mod r#held` and the module file below its bare directory, and `r#type` the inline
/// `mod r#type`. A segment libtest does not print for the declaration, `r#outer` or `r#held`
/// or `type`, reaches no module, so one declaration answers to one id.
#[test]
fn a_listing_walk_follows_the_module_that_libtest_lists_under_the_segment() {
    let body = |call: &str| format!("#[test]\nfn t() {{\n    {call}()\n}}\n");
    let root = concat!(
        "mod r#held {\n    #[test]\n    fn t() {\n        inline()\n    }\n    mod below;\n}\n",
        "mod r#outer;\n",
        "mod r#type {\n    #[test]\n    fn t() {\n        keyword()\n    }\n}\n",
    );
    let (below, file, spelled) = (body("below"), body("file"), body("spelled"));
    let top = planted(
        "walk-listed-listing",
        &[
            ("tests/held/below.rs", below.as_str()),
            ("tests/outer.rs", file.as_str()),
            ("tests/r#outer.rs", spelled.as_str()),
        ],
    );
    let tests = top.0.join("tests");
    let first = || Input::Body(root.to_owned(), tests.clone(), tests.join("probe.rs"));
    let listed = |names: &[&str]| listing_walk(first(), names, &mut Declared::default()).unwrap();
    assert_eq!(listed(&["outer"]), [file]);
    assert_eq!(listed(&["held", "below"]), [below]);
    let [held] = &listed(&["held"])[..] else {
        panic!("one scope for the inline module");
    };
    assert!(held.contains("inline()"), "{held}");
    let [keyword] = &listed(&["r#type"])[..] else {
        panic!("one scope for the inline module");
    };
    assert!(keyword.contains("keyword()"), "{keyword}");
    for names in [
        &["r#outer"][..],
        &["r#held"],
        &["r#held", "below"],
        &["type"],
    ] {
        assert!(listed(names).is_empty(), "{names:?}");
    }
}

/// `cfg(any())` and `cfg(false)` evaluate to false in every build. The placed walk skips a module
/// under either, as an outer attribute or as an inner attribute at the head of its text. The
/// same words in a comment or a literal, and a `cfg` that some build satisfies, keep the module.
#[test]
fn a_placed_walk_skips_a_module_that_cfg_disables_in_every_build() {
    let test = "#[test]\nfn t() {}\n";
    let root = concat!(
        "mod off;\nmod falsy;\nmod live;\nmod noted;\nmod quoted;\n",
        "#[cfg(false)]\nmod gated {\n    #[test]\n    fn t() {}\n}\n",
        "mod inline {\n    #![cfg(any())]\n    #[test]\n    fn t() {}\n}\n",
        "#[cfg(not(any()))]\nmod kept {\n    #[test]\n    fn t() {}\n}\n",
    );
    let off = "//! Docs.\n#![allow(dead_code)]\n#![cfg(any())]\nmod child;\n#[test]\nfn t() {}\n";
    let noted = format!("// #![cfg(any())]\n/* #![cfg(false)] */\n{test}");
    let quoted =
        format!("#![doc = \"#![cfg(any())]\"]\nconst TEXT: &str = \"#![cfg(false)]\";\n{test}");
    let dead = format!("#!/usr/bin/env run\n#![cfg(any())]\n{test}");
    let mut files = vec![("crates/k/tests/dead.rs".to_owned(), dead.as_str())];
    for (directory, name) in [("tests", "probe.rs"), ("src", "lib.rs")] {
        for (file, text) in [
            (name, root),
            ("off.rs", off),
            ("off/child.rs", test),
            ("falsy.rs", "#![cfg( false )]\n#[test]\nfn t() {}\n"),
            ("live.rs", "#![cfg(test)]\n#[test]\nfn t() {}\n"),
            ("noted.rs", &noted),
            ("quoted.rs", &quoted),
        ] {
            files.push((format!("crates/k/{directory}/{file}"), text));
        }
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(file, text)| (&**file, *text)).collect();
    let top = planted("walk-disabled", &files);
    let k = OsStr::new("k");
    let mut reader = Reader::new(&top.0);
    let disabled = [
        "off::t",
        "off::child::t",
        "falsy::t",
        "gated::t",
        "inline::t",
    ];
    let enabled = ["live::t", "noted::t", "quoted::t", "kept::t"];
    for start in [Start::Target("probe"), Start::Library] {
        for id in disabled {
            let declared = &mut Declared::default();
            let scopes = scopes_from(&top.0, id, k, start, declared, &mut constant_gate);
            assert!(scopes.unwrap().is_empty(), "{start:?} {id}");
            let declared = reader.declares_test_from(id, k, start).unwrap();
            assert!(!declared, "{start:?} {id}");
            let text = reader.control_text_from(id, k, start).unwrap();
            assert_eq!(text, "", "{start:?} {id}");
        }
        for id in enabled {
            let declared = reader.declares_test_from(id, k, start).unwrap();
            assert!(declared, "{start:?} {id}");
        }
    }
    let dead = Start::Target("dead");
    assert!(!reader.declares_test_from("t", k, dead).unwrap());
    let tests = top.0.join("crates/k/tests");
    let first = || Input::Body(root.to_owned(), tests.clone(), tests.join("probe.rs"));
    for (module, scopes) in [("gated", 1), ("inline", 1), ("off", 1), ("falsy", 1)] {
        let listed = listing_walk(first(), &[module], &mut Declared::default());
        assert_eq!(listed.unwrap().len(), scopes, "{module}");
    }
}

const STARTS: [Start<'static>; 3] = [Start::Library, Start::Binary, Start::Target("probe")];

fn rooted(top: &Path) {
    for root in ["src/lib.rs", "src/main.rs", "tests/probe.rs"] {
        let path = top.join("crates/k").join(root);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "#[test]\nfn t() {}\n").unwrap();
    }
}

/// A fresh `Reader` observes the tree as it exists at each lookup.
fn asked(top: &Path) -> Vec<Result<(bool, String), PathError>> {
    let k = OsStr::new("k");
    let answer = |start| {
        let mut reader = Reader::new(top);
        let declared = reader.declares_test_from("t", k, start)?;
        Ok((declared, reader.control_text_from("t", k, start)?))
    };
    STARTS.into_iter().map(answer).collect()
}

fn told(answers: Vec<Result<(bool, String), PathError>>) -> Vec<(bool, String)> {
    answers.into_iter().map(Result::unwrap).collect()
}

fn full() -> Vec<(bool, String)> {
    vec![(true, "#[test]\nfn t() {}".to_owned()); STARTS.len()]
}

fn none() -> Vec<(bool, String)> {
    vec![(false, String::new()); STARTS.len()]
}

/// `refused` tests whether the permission change actually blocks this process.
fn refused(path: &Path) -> bool {
    match fs::metadata(path) {
        Ok(_) => {
            eprintln!("this process passes permission checks, so no denial is exercised");
            false
        }
        Err(error) => {
            assert_eq!(error.kind(), ErrorKind::PermissionDenied);
            true
        }
    }
}

/// Search permission on `crates` lets the process read package metadata even when the package
/// has mode `0o000`. When the process lacks search permission on the package, every start
/// treats the package as absent. When the process lacks read permission on a root file in a
/// searchable package, the lookup returns a `PermissionDenied` fault that names the file.
#[test]
fn a_package_closed_to_search_is_absent_for_a_lookup_from_one_root() {
    let top = Scratch::new("walk-closed-package");
    rooted(&top.0);
    let package = top.0.join("crates/k");
    assert_eq!(told(asked(&top.0)), full());
    fs::set_permissions(&package, Permissions::from_mode(0o000)).unwrap();
    let status = fs::metadata(&package);
    let closed = refused(&package.join("src"));
    let seen = asked(&top.0);
    fs::set_permissions(&package, Permissions::from_mode(0o700)).unwrap();
    assert!(status.unwrap().is_dir());
    assert_eq!(told(seen), if closed { none() } else { full() });
    let probe = package.join("tests/probe.rs");
    fs::set_permissions(&probe, Permissions::from_mode(0o000)).unwrap();
    let closed = File::open(&probe).is_err();
    let seen = asked(&top.0).pop().unwrap();
    fs::set_permissions(&probe, Permissions::from_mode(0o600)).unwrap();
    if closed {
        let fault = seen.unwrap_err();
        assert_eq!(fault.path(), probe);
        assert_eq!(fault.error().kind(), ErrorKind::PermissionDenied);
    } else {
        assert_eq!(seen.unwrap(), full()[0]);
    }
}

/// A lookup from one root reads an absent or non-directory `top`, `crates` or package, and a
/// `crates` closed to search, as a package with no scope. A `top` whose own status is denied
/// is a fault that names it.
#[test]
fn a_lookup_from_one_root_reads_an_absent_or_closed_ancestor_as_no_scope() {
    let scratch = Scratch::new("walk-ancestors");
    let at = |name: &str| scratch.0.join(name);
    fs::write(at("file"), "").unwrap();
    fs::create_dir(at("bare")).unwrap();
    fs::create_dir(at("flat")).unwrap();
    fs::write(at("flat/crates"), "").unwrap();
    fs::create_dir_all(at("empty/crates")).unwrap();
    fs::create_dir_all(at("filed/crates")).unwrap();
    fs::write(at("filed/crates/k"), "").unwrap();
    for state in ["absent", "file", "bare", "flat", "empty", "filed"] {
        assert_eq!(told(asked(&at(state))), none(), "{state}");
    }
    rooted(&at("held"));
    assert_eq!(told(asked(&at("held"))), full());
    let crates = at("held/crates");
    fs::set_permissions(&crates, Permissions::from_mode(0o000)).unwrap();
    let closed = refused(&crates.join("k"));
    let seen = asked(&at("held"));
    fs::set_permissions(&crates, Permissions::from_mode(0o700)).unwrap();
    assert_eq!(told(seen), if closed { none() } else { full() });
    let top = at("outer/top");
    rooted(&top);
    fs::set_permissions(at("outer"), Permissions::from_mode(0o000)).unwrap();
    let closed = refused(&top);
    let seen = asked(&top);
    fs::set_permissions(at("outer"), Permissions::from_mode(0o700)).unwrap();
    if !closed {
        assert_eq!(told(seen), full());
        return;
    }
    for answer in seen {
        let fault = answer.unwrap_err();
        assert_eq!(fault.path(), top);
        assert_eq!(fault.error().kind(), ErrorKind::PermissionDenied);
    }
}

/// Rust refuses `mod named;` where both `named.rs` and `named/mod.rs` stand, so neither file
/// proves a test there. A walk refuses the module with both paths. A path attribute
/// names one file, and a directory with no `mod.rs` beside the flat file is no second file.
#[test]
fn a_strict_walk_refuses_a_module_that_two_files_stand_for() {
    let flat = "#[test]\nfn t() {\n    flat()\n}\n";
    let nested = "#[test]\nfn t() {\n    nested()\n}\n";
    let root = "mod named;\n#[path = \"named.rs\"]\nmod chosen;\nmod alone;\nmod single;\n";
    let mut files = Vec::new();
    for (directory, name) in [("tests", "probe.rs"), ("src", "lib.rs")] {
        for (file, text) in [
            (name, root),
            ("named.rs", flat),
            ("named/mod.rs", nested),
            ("alone/mod.rs", nested),
            ("single.rs", flat),
            ("single/below.rs", nested),
        ] {
            files.push((format!("crates/k/{directory}/{file}"), text));
        }
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(file, text)| (&**file, *text)).collect();
    let top = planted("walk-two-files", &files);
    let k = OsStr::new("k");
    let mut reader = Reader::new(&top.0);
    for (start, directory) in [(Start::Target("probe"), "tests"), (Start::Library, "src")] {
        let both = top.0.join("crates/k").join(directory);
        let refused = |error: PathError| {
            assert_eq!(error.path(), both.join("named.rs"), "{start:?}");
            assert_eq!(error.error().kind(), ErrorKind::InvalidData, "{start:?}");
            let words = error.error().to_string();
            let other = both.join("named/mod.rs");
            assert!(words.contains(other.to_str().unwrap()), "{words}");
        };
        refused(reader.declares_test_from("named::t", k, start).unwrap_err());
        refused(reader.control_text_from("named::t", k, start).unwrap_err());
        for (id, call) in [
            ("chosen::t", "flat()"),
            ("alone::t", "nested()"),
            ("single::t", "flat()"),
        ] {
            let declared = reader.declares_test_from(id, k, start).unwrap();
            assert!(declared, "{start:?} {id}");
            let text = reader.control_text_from(id, k, start).unwrap();
            assert!(text.contains(call), "{start:?} {id}: {text}");
        }
    }
    // The listing walk, which the lane's reader takes, refuses the same module at the same
    // file and follows the module that one file stands for.
    let tests = top.0.join("crates/k/tests");
    let first = || Input::Body(root.to_owned(), tests.clone(), tests.join("probe.rs"));
    let error = listing_walk(first(), &["named"], &mut Declared::default()).unwrap_err();
    assert_eq!(error.path(), tests.join("named.rs"));
    assert_eq!(error.error().kind(), ErrorKind::InvalidData);
    let single = listing_walk(first(), &["single"], &mut Declared::default()).unwrap();
    assert_eq!(single, [flat]);
    let tests = top.0.join("crates/k/tests");
    let first = || Input::Body(root.to_owned(), tests.clone(), tests.join("probe.rs"));
    let listed = listing_walk(first(), &["named"], &mut Declared::default());
    assert_eq!(listed.unwrap_err().path(), tests.join("named.rs"));
    let listed = listing_walk(first(), &["alone"], &mut Declared::default());
    assert_eq!(listed.unwrap(), [nested]);
}

/// A text's declarations are parsed once, and each route to a scope is one state of the
/// walk. A walk charges a state where it enqueues it, its start among them, and refuses the
/// declaration that passes 65,536 states with the file of its scope. A walk within the bound
/// gives each scope it reaches, in source order. One build holds one module on the way, so
/// a walk's states are the declarations of the last module below one module on the way.
#[test]
fn a_walk_is_refused_at_the_state_that_passes_its_bound() {
    let scratch = Scratch::new("walk-states");
    let source = scratch.0.join("probe.rs");
    let rooted = |inner: usize| {
        let below = "mod b {}\n".repeat(inner);
        let root = format!("mod a {{\n{below}}}\n");
        Input::Body(root, scratch.0.clone(), source.clone())
    };
    type Walked = fn(Input, &[&str], &mut Declared) -> Result<Vec<String>, PathError>;
    let walks: [Walked; 2] = [listing_walk, walk];
    // The walk counts the root and the outer scope toward STATE_LIMIT alongside the inner
    // scopes that counted returns.
    let (within, past) = (STATE_LIMIT - 2, STATE_LIMIT - 1);
    for walked in walks {
        let counted = |inner| {
            let found = walked(rooted(inner), &["a", "b"], &mut Declared::default());
            found.map(|scopes| scopes.len()).map_err(|error| {
                let io = error.error();
                (error.path().to_owned(), io.kind(), io.to_string())
            })
        };
        assert_eq!(counted(within), Ok(within));
        let words = "the walk reaches more than 65536 module scopes".to_owned();
        let refused = (source.clone(), ErrorKind::InvalidData, words);
        assert_eq!(counted(past), Err(refused));
    }
    let ordered = "mod a {\n    first();\n}\nmod a {\n    second();\n}\n";
    let first = Input::Body(ordered.to_owned(), scratch.0.clone(), source.clone());
    let found = listing_walk(first, &["a"], &mut Declared::default()).unwrap();
    assert_eq!(found, ["\n    first();\n", "\n    second();\n"]);
}

/// A walk takes a module's path from one whole direct `path` attribute of the run its
/// header owns. A `path` inside another attribute's arguments, a raw literal that holds a
/// quote and a bracket ahead of its own end, and a second `path` attribute select no file:
/// the module's scope is empty, and neither the file a part of the run names nor the default
/// file answers. A direct attribute, alone or behind another attribute, and a raw literal
/// that names a plain file are read.
#[test]
fn a_strict_walk_takes_a_path_from_one_whole_direct_attribute_alone() {
    let body = |call: &str| format!("#[test]\nfn t() {{\n    {call}()\n}}\n");
    let root = concat!(
        "#[rustfmt::skip::attributes(#[path = \"other.rs\"])]\nmod nested;\n",
        "#[path = r#\"leaf.rs\"]tail\"#]\nmod cut;\n",
        "#[path = \"other.rs\"]\n#[path = \"leaf.rs\"]\nmod twice;\n",
        "#[allow(unused)]\n#[path = \"other.rs\"]\nmod direct;\n",
        "#[path = r#\"leaf.rs\"#]\nmod raw;\n",
        "#[cfg(test)]\nmod plain;\n",
    );
    let (default, other, leaf, plain) =
        (body("default"), body("other"), body("leaf"), body("plain"));
    let mut files = Vec::new();
    for (directory, name) in [("tests", "probe.rs"), ("src", "lib.rs")] {
        for (file, text) in [
            (name, root),
            ("nested.rs", &*default),
            ("cut.rs", &*default),
            ("twice.rs", &*default),
            ("other.rs", &*other),
            ("leaf.rs", &*leaf),
            ("plain.rs", &*plain),
        ] {
            files.push((format!("crates/k/{directory}/{file}"), text));
        }
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(file, text)| (&**file, *text)).collect();
    let top = planted("walk-whole-path", &files);
    let k = OsStr::new("k");
    let mut reader = Reader::new(&top.0);
    for start in [Start::Target("probe"), Start::Library] {
        for id in ["nested::t", "cut::t", "twice::t"] {
            let declared = reader.declares_test_from(id, k, start).unwrap();
            assert!(!declared, "{start:?} {id}");
            let text = reader.control_text_from(id, k, start).unwrap();
            assert_eq!(text, "", "{start:?} {id}");
        }
        for (id, call) in [
            ("direct::t", "other()"),
            ("raw::t", "leaf()"),
            ("plain::t", "plain()"),
        ] {
            let declared = reader.declares_test_from(id, k, start).unwrap();
            assert!(declared, "{start:?} {id}");
            let text = reader.control_text_from(id, k, start).unwrap();
            assert!(text.contains(call), "{start:?} {id}: {text}");
        }
    }
    let tests = top.0.join("crates/k/tests");
    let first = || Input::Body(root.to_owned(), tests.clone(), tests.join("probe.rs"));
    for name in ["nested", "cut", "twice"] {
        let refused = listing_walk(first(), &[name], &mut Declared::default()).unwrap_err();
        assert_eq!(refused.path(), tests.join("probe.rs"), "{name}");
        let words = refused.error().to_string();
        let unread = format!(
            "the module {name} on the way to the test is declared with a path attribute the \
             reader does not read: "
        );
        assert!(words.starts_with(&unread), "{name}: {words}");
    }
    let listed = listing_walk(first(), &["direct"], &mut Declared::default());
    assert_eq!(listed.unwrap(), [other]);
}

/// The walk counts the target's bytes once per declaration, including repeated declarations of
/// the same name. A file on the way to the selected scope counts as the selected files do, and
/// each `\r\n` counts as `\n`.
#[test]
fn a_walk_whose_module_files_pass_the_source_limit_together_is_a_fault_that_names_the_file() {
    let scratch = Scratch::new("walk-sum");
    let limit: usize = 8 << 20;
    let part = scratch.0.join("part.rs");
    let declared = "#[path = \"part.rs\"]\nmod named;\n";
    let root = |count: usize| {
        let source = scratch.0.join("lib.rs");
        Input::Body(declared.repeat(count), scratch.0.clone(), source)
    };
    let lengths = |first: Input, names: &[&str]| {
        walk(first, names, &mut Declared::default())
            .map(|found| found.iter().map(String::len).collect::<Vec<_>>())
    };

    fs::write(&part, "a".repeat(limit / 8)).unwrap();
    assert_eq!(lengths(root(8), &["named"]).unwrap(), [limit / 8; 8]);
    over_limit(lengths(root(9), &["named"]), &part);
    fs::write(&part, "a".repeat(limit / 8 + 1)).unwrap();
    over_limit(lengths(root(8), &["named"]), &part);

    let lines = "a\r\n".repeat(limit / 16);
    assert!(8 * lines.len() > limit);
    fs::write(&part, &lines).unwrap();
    assert_eq!(lengths(root(8), &["named"]).unwrap(), [limit / 8; 8]);
    fs::write(&part, format!("{lines}a")).unwrap();
    over_limit(lengths(root(8), &["named"]), &part);

    let outer = scratch.0.join("outer.rs");
    let half = format!("{}{}", declared.repeat(4), "a".repeat(limit / 2));
    fs::write(&outer, &half[..limit / 2]).unwrap();
    let above = || {
        let source = scratch.0.join("lib.rs");
        Input::Body("mod outer;".to_owned(), scratch.0.clone(), source)
    };
    fs::write(&part, "a".repeat(limit / 8)).unwrap();
    let names = ["outer", "named"];
    assert_eq!(lengths(above(), &names).unwrap(), [limit / 8; 4]);
    fs::write(&outer, &half[..=limit / 2]).unwrap();
    over_limit(lengths(above(), &names), &part);
    fs::write(&outer, &half[..limit / 2]).unwrap();
    fs::write(&part, "a".repeat(limit / 8 + 1)).unwrap();
    over_limit(lengths(above(), &names), &part);
    assert_eq!(lengths(above(), &["outer"]).unwrap(), [limit / 2]);
}

/// A walk counts an inline module's text and the bytes a splice adds to it toward the limit
/// that module-file reads share. A module on the way to the selected one counts as the
/// selected one does.
#[test]
fn a_walk_whose_splices_pass_the_source_limit_together_is_a_fault_that_names_the_root() {
    use super::roots::spliced_with;

    let scratch = Scratch::new("walk-spliced-sum");
    let package = scratch.0.join("package");
    let source = package.join("src");
    fs::create_dir_all(&source).unwrap();
    let (root, part, file) = (
        source.join("lib.rs"),
        source.join("part.rs"),
        source.join("file.rs"),
    );
    let limit: usize = 8 << 20;
    let eighth = limit / 8;
    let call = "::core::include!(\"part.rs\");";
    let held = format!("mod named {{\n{call}\n}}\n");
    let pathed = "#[path = \"file.rs\"]\nmod named;\n";
    let lengths = |text: String, names: &[&str]| {
        let read = spliced_with(&text, &source, &package, &root, &mut |_| {});
        let first = Input::Root(read.unwrap(), source.clone(), root.clone());
        listing_walk(first, names, &mut Declared::default())
            .map(|found| found.iter().map(String::len).collect::<Vec<_>>())
    };
    let named = ["named"];

    // A spliced module holds one line feed on each side of the sibling's text.
    fs::write(&part, "a".repeat(eighth - 2)).unwrap();
    assert_eq!(lengths(held.repeat(8), &named).unwrap(), [eighth; 8]);
    over_limit(lengths(held.repeat(9), &named), &root);
    let wider = format!("{}mod named {{\n{call}\n }}\n", held.repeat(7));
    over_limit(lengths(wider, &named), &root);

    let mixed = format!("{}{}", held.repeat(4), pathed.repeat(4));
    fs::write(&file, "a".repeat(eighth)).unwrap();
    assert_eq!(lengths(mixed.clone(), &named).unwrap(), [eighth; 8]);
    fs::write(&file, "a".repeat(eighth + 1)).unwrap();
    over_limit(lengths(mixed, &named), &file);

    let inner = format!("\n{call}\n");
    // One build holds one `outer`, so the modules of the selected name stand in one module
    // on the way: its text and its splice are counted beside theirs.
    let nested = |count: usize, pad: &str| {
        let named = format!("mod named {{{inner}}}\n").repeat(count);
        format!("mod outer {{\n{call}\n{named}{pad}}}\n")
    };
    let wrap = "mod outer {".len() + "}\n".len();
    let own = nested(7, "").len() - wrap + 7 * inner.len();
    let pad = " ".repeat((limit - own) % 8);
    // Seven selected modules and the one on the way count their texts and eight splices:
    // the limit. The sibling ends an item, so the module behind its include starts where
    // an item may.
    let sibling = call.len() + (limit - own - pad.len()) / 8;
    fs::write(&part, format!("{};", "a".repeat(sibling - 1))).unwrap();
    let way = ["outer", "named"];
    let selected = inner.len() + sibling - call.len();
    assert_eq!(lengths(nested(7, &pad), &way).unwrap(), [selected; 7]);
    assert!(8 * selected < limit);
    over_limit(lengths(nested(8, &pad), &way), &root);
    let longer = nested(7, &format!("{pad} "));
    over_limit(lengths(longer, &way), &root);
}

#[test]
fn a_walk_whose_nested_inline_modules_pass_the_source_limit_together_is_a_fault() {
    let scratch = Scratch::new("walk-nested-sum");
    let source = scratch.0.join("lib.rs");
    let limit: usize = 8 << 20;
    let names = ["a"; 8];
    let wraps: usize = (0..names.len()).map(|level| level * "mod a {}".len()).sum();
    let innermost = (limit - wraps) / names.len();
    assert_eq!(innermost * names.len() + wraps, limit);
    let rooted = |outermost: &str| {
        let mut body = "a".repeat(innermost);
        for level in 1..=names.len() {
            if level == names.len() {
                body.push_str(outermost);
            }
            body = format!("mod a {{{body}}}");
        }
        Input::Body(body, scratch.0.clone(), source.clone())
    };
    type Walked = fn(Input, &[&str], &mut Declared) -> Result<Vec<String>, PathError>;
    let walks: [Walked; 2] = [listing_walk, walk];
    for walked in walks {
        let lengths = |first: Input| {
            walked(first, &names, &mut Declared::default())
                .map(|found| found.iter().map(String::len).collect::<Vec<_>>())
        };
        assert_eq!(lengths(rooted("")).unwrap(), [innermost]);
        over_limit(lengths(rooted(" ")), &source);
    }
}

#[test]
fn the_constant_gate_reads_a_cfg_as_the_head_of_a_direct_attribute_alone() {
    for (run, answer) in [
        ("#![cfg(any())]", Some(false)),
        ("#[cfg(false)]", Some(false)),
        ("#[doc = \"a\"] #[cfg( any ( ) )]", Some(false)),
        ("#![doc = stringify!(#[cfg(any())])]", Some(true)),
        ("#[doc = stringify!(#![cfg(false)])]", Some(true)),
        ("#[cfg(unix)]", Some(true)),
    ] {
        assert_eq!(constant_gate(run), answer, "{run}");
    }
}

#[test]
fn a_walk_reads_a_cfg_as_the_head_of_a_direct_attribute_alone() {
    let body = "\n    #[test]\n    fn t() {}\n";
    let root = format!(
        "#[doc = stringify!(#[cfg(any())])]\nmod kept {{{body}}}\n#[cfg(any())]\nmod never {{{body}}}\n#[doc = \"a\"] #[cfg( any ( ) )]\nmod beside {{{body}}}\n"
    );
    let top = planted("walk-roots-nested-cfg", &[("crates/k/src/lib.rs", &root)]);
    let texts = |id: &str| library(&top.0, id, "k").unwrap();
    assert_eq!(texts("kept::t"), [body]);
    assert!(texts("never::t").is_empty());
    assert!(texts("beside::t").is_empty());
}

#[test]
fn a_listing_walk_counts_an_inline_module_once_its_gate_selects_the_module() {
    let limit: usize = 8 << 20;
    let scratch = Scratch::new("walk-listed-left-out");
    let source = scratch.0.join("lib.rs");
    let out = format!("mod a {{#![cfg(any())]\n{}\n}}\n", "/".repeat(limit));
    let kept = "fn kept() {}";
    let lengths = |text: String, gate: &mut Gate<'_>| {
        let first = Input::Body(text, scratch.0.clone(), source.clone());
        gated_listing_walk(first, &["a"], &mut Declared::default(), gate).map(
            |(found, rejected)| {
                let lengths: Vec<_> = found.iter().map(|(text, _)| text.len()).collect();
                (lengths, rejected)
            },
        )
    };
    let alone = lengths(out.clone(), &mut constant_gate).unwrap();
    assert_eq!(alone, (Vec::new(), 1));
    let beside = format!("{out}mod a {{{kept}}}\n{out}");
    let beside = lengths(beside, &mut constant_gate).unwrap();
    assert_eq!(beside, (vec![kept.len()], 2));
    over_limit(lengths(out, &mut |_| Some(true)), &source);
}

#[test]
fn a_placed_walk_counts_an_inline_module_once_its_gate_selects_the_module() {
    let limit: usize = 8 << 20;
    let off = format!(
        "mod cases {{#![cfg(any())]\n{}\n}}\n",
        "/".repeat(5 * limit / 8)
    );
    let held = "\n    #[test]\n    fn t() {}\n";
    let platform = format!("{off}mod cases {{{held}}}\n");
    let top = planted(
        "walk-placed-left-out",
        &[
            ("crates/k/src/lib.rs", "mod platform;\n"),
            ("crates/k/src/platform.rs", &platform),
        ],
    );
    let lengths = |gate: &mut Gate<'_>| {
        let (declared, k) = (&mut Declared::default(), OsStr::new("k"));
        scopes_from(
            &top.0,
            "platform::cases::t",
            k,
            Start::Library,
            declared,
            gate,
        )
        .map(|found| {
            let texts = found.iter().filter_map(|(text, _)| text.as_ref());
            texts.map(String::len).collect::<Vec<_>>()
        })
    };
    assert_eq!(lengths(&mut constant_gate).unwrap(), [held.len()]);
    let file = top.0.join("crates/k/src/platform.rs");
    over_limit(lengths(&mut |_| Some(true)), &file);
}

/// One build holds one module of a name. Where the lookup's build compiles two declarations
/// of a module on the way to the test, the walk refuses at that module with
/// the file that holds the declarations, whichever of the two holds the module below: no
/// declaration answers for the pair. A declaration that the gate passes and whose file is
/// absent is one of the build's: beside it a lookup refuses the module as
/// declared twice, and the listing walk keeps its own fault of the absent file. Two
/// declarations that the build's gate separates, by
/// the run above a header or by the inner attributes of a body, are one, and the walk reads
/// on through it.
#[test]
fn a_strict_walk_refuses_a_module_on_the_way_that_its_build_declares_twice() {
    let child =
        "    mod b {\n        #[test]\n        fn t() {\n            live()\n        }\n    }\n";
    let holds = format!("mod a {{\n{child}}}\n");
    let k = OsStr::new("k");
    let words = "the module a on the way to the test is declared more than once in the build";
    let planted = |source: &str| {
        let top = Scratch::new("walk-twice-on-the-way");
        for root in ["src/lib.rs", "tests/cases.rs"] {
            let path = top.0.join("crates/k").join(root);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, source).unwrap();
        }
        top
    };
    let listed = |top: &Path, source: &str, gate: &mut Gate<'_>| {
        let directory = top.join("crates/k/src");
        let first = Input::Body(
            source.to_owned(),
            directory.clone(),
            directory.join("lib.rs"),
        );
        let walked = gated_listing_walk(first, &["a", "b"], &mut Declared::default(), gate);
        walked.map(|(scopes, _)| scopes.len())
    };
    for twice in [
        format!("{holds}mod a {{}}\n"),
        format!("mod a {{}}\n{holds}"),
        format!("#[allow(dead_code)]\nmod a {{\n    #![allow(unused)]\n}}\n{holds}"),
        format!("{holds}{holds}"),
    ] {
        let top = planted(&twice);
        let mut reader = Reader::new(&top.0);
        for (start, file) in [
            (Start::Library, "src/lib.rs"),
            (Start::Target("cases"), "tests/cases.rs"),
        ] {
            let refused = reader.declares_test_from("a::b::t", k, start).unwrap_err();
            assert_eq!(refused.path(), top.0.join("crates/k").join(file), "{twice}");
            assert_eq!(refused.error().kind(), ErrorKind::InvalidData, "{twice}");
            let told = refused.error().to_string();
            assert!(told.contains(words), "{twice}: {told}");
            assert!(reader.control_text_from("a::b::t", k, start).is_err());
        }
        let refused = listed(&top.0, &twice, &mut |_| Some(true)).unwrap_err();
        assert_eq!(refused.path(), top.0.join("crates/k/src/lib.rs"), "{twice}");
        assert!(refused.error().to_string().contains(words), "{twice}");
    }
    let pathed = "#[path = \"absent.rs\"]\nmod a;\n";
    for fileless in [
        format!("{holds}mod a;\n"),
        format!("mod a;\n{holds}"),
        format!("{holds}{pathed}"),
        format!("{pathed}{holds}"),
    ] {
        let top = planted(&fileless);
        let mut reader = Reader::new(&top.0);
        for (start, file) in [
            (Start::Library, "src/lib.rs"),
            (Start::Target("cases"), "tests/cases.rs"),
        ] {
            let refused = reader.declares_test_from("a::b::t", k, start).unwrap_err();
            assert_eq!(
                refused.path(),
                top.0.join("crates/k").join(file),
                "{fileless}"
            );
            let told = refused.error().to_string();
            assert!(told.contains(words), "{fileless}: {told}");
        }
        let refused = listed(&top.0, &fileless, &mut |_| Some(true)).unwrap_err();
        let told = refused.error().to_string();
        assert!(
            told.contains("is declared with no file at"),
            "{fileless}: {told}"
        );
    }
    for once in [
        holds.clone(),
        format!("#[cfg(any())]\nmod a {{}}\n{holds}"),
        format!("{holds}#[cfg(false)]\nmod a {{}}\n"),
        format!("mod a {{\n    #![cfg(any())]\n}}\n{holds}"),
        format!("mod other {{\n    mod a {{}}\n}}\n{holds}"),
    ] {
        let top = planted(&once);
        let mut reader = Reader::new(&top.0);
        for start in [Start::Library, Start::Target("cases")] {
            assert!(reader.declares_test_from("a::b::t", k, start).unwrap());
            let text = reader.control_text_from("a::b::t", k, start).unwrap();
            assert!(text.contains("live()"), "{once}: {text}");
        }
        let gate: &mut Gate<'_> = &mut |run: &str| Some(!run.contains("cfg("));
        assert_eq!(listed(&top.0, &once, gate).ok(), Some(1), "{once}");
    }
    let sided = format!("#[cfg(left)]\nmod a {{}}\n#[cfg(right)]\n{holds}");
    let top = planted(&sided);
    let mut reader = Reader::new(&top.0);
    let side =
        |build: &'static str| move |run: &str| Some(!run.contains("cfg(") || run.contains(build));
    let mut read = |build: &'static str, gate: &mut Gate<'_>| {
        reader.declares_test_in("a::b::t", k, Start::Library, build, gate)
    };
    assert!(!read("left", &mut side("left")).unwrap());
    assert!(read("right", &mut side("right")).unwrap());
    let both = read("both", &mut |_| Some(true)).unwrap_err();
    assert!(both.error().to_string().contains(words), "{both}");
}

/// A walk reads the files of its checkout. A module file that resolves outside the
/// checkout's top is refused with its path: one that a `#[path]` attribute names, and one
/// at its default place, `<name>.rs` or `<name>/mod.rs`, that is a link to a file outside.
/// So is a root that is a link to a file outside it, of a library, of a target at a file of
/// `src` and of a target under `tests`. A file that resolves inside the checkout is read:
/// a module of another package, a module file and a root that are links to a file
/// of the checkout, and a package whose directory is a link to one inside it.
#[test]
fn a_strict_walk_refuses_a_file_that_resolves_outside_its_checkout() {
    use std::os::unix::fs::symlink;

    let scratch = Scratch::new("walk-outside-checkout");
    let (top, outside) = (scratch.0.join("checkout"), scratch.0.join("outside"));
    let test = "#[test]\nfn t() {\n    live()\n}\n";
    let declared = concat!(
        "#[path = \"../../../../outside/leaf.rs\"]\nmod leaf;\n",
        "#[path = \"../../other/src/shared.rs\"]\nmod shared;\n",
        "mod plain;\nmod linked;\nmod deep;\nmod homed;\n",
    );
    for (file, text) in [
        ("outside/leaf.rs", test),
        ("outside/root.rs", test),
        ("checkout/crates/other/src/shared.rs", test),
        ("checkout/crates/k/src/lib.rs", declared),
        ("checkout/crates/k/src/plain.rs", test),
        ("checkout/elsewhere/original/src/lib.rs", test),
    ] {
        let path = scratch.0.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    for directory in ["r/src", "r/tests", "inner/src", "k/src/deep"] {
        fs::create_dir_all(top.join("crates").join(directory)).unwrap();
    }
    let crates = top.join("crates");
    symlink(outside.join("leaf.rs"), crates.join("k/src/linked.rs")).unwrap();
    symlink(outside.join("leaf.rs"), crates.join("k/src/deep/mod.rs")).unwrap();
    symlink("../../other/src/shared.rs", crates.join("k/src/homed.rs")).unwrap();
    symlink(outside.join("root.rs"), crates.join("r/src/lib.rs")).unwrap();
    symlink(outside.join("root.rs"), crates.join("r/tests/cases.rs")).unwrap();
    symlink("../../other/src/shared.rs", crates.join("inner/src/lib.rs")).unwrap();
    symlink("../elsewhere/original", crates.join("alias")).unwrap();
    let mut reader = Reader::new(&top);
    for (krate, id, start, file) in [
        ("k", "leaf::t", Start::Library, "outside/leaf.rs"),
        ("k", "linked::t", Start::Library, "crates/k/src/linked.rs"),
        ("k", "deep::t", Start::Library, "crates/k/src/deep/mod.rs"),
        ("r", "t", Start::Library, "crates/r/src/lib.rs"),
        ("r", "t", Start::Target("cases"), "crates/r/tests/cases.rs"),
        ("r", "t", Start::Source("lib.rs"), "crates/r/src/lib.rs"),
    ] {
        let krate = OsStr::new(krate);
        let refused = reader.declares_test_from(id, krate, start).unwrap_err();
        assert!(refused.path().ends_with(file), "{id}: {refused}");
        assert_eq!(refused.error().kind(), ErrorKind::InvalidData, "{id}");
        let told = refused.error().to_string();
        assert!(
            told.contains("resolves outside the checkout"),
            "{id}: {told}"
        );
        assert!(reader.control_text_from(id, krate, start).is_err(), "{id}");
    }
    for (krate, id) in [
        ("k", "shared::t"),
        ("k", "plain::t"),
        ("k", "homed::t"),
        ("inner", "t"),
        ("alias", "t"),
    ] {
        let krate = OsStr::new(krate);
        let declared = reader.declares_test_from(id, krate, Start::Library);
        assert!(declared.unwrap(), "{id}");
        let text = reader.control_text_from(id, krate, Start::Library).unwrap();
        assert_eq!(text, test.trim_end(), "{id}");
    }
}

/// A walk holds a module file to its checkout as the file its open found, by the descriptor
/// it reads the file through, and opens no entry anew for the check. A file that is moved to
/// another name of the checkout behind the walk's open, with another text put at its path,
/// is read as the open found it. One that is moved out of the checkout behind the open is
/// refused with the module's path, whatever stands at the path then, and so is one whose
/// last name is removed, since the kernel spells no place for it. Each walk here has a
/// holder of its own: one holder asks for a file that its checkout holds once.
///
/// The rows that move a name behind the open run on Linux alone. On another host the check
/// resolves the module's path anew and is of the file that the name stands for then: there
/// it passes the text put at the path of a file moved out of the checkout, while the walk
/// reads the file it opened. The walk of a file that stands still runs on every host.
#[test]
fn a_walk_holds_a_module_file_to_its_checkout_as_the_file_its_open_found() {
    use super::Root;

    let scratch = Scratch::new("walk-held-descriptor");
    let top = scratch.0.join("checkout");
    let directory = top.join("crates/k/src");
    fs::create_dir_all(&directory).unwrap();
    let (flat, source) = (directory.join("named.rs"), directory.join("lib.rs"));
    let walked = |step: &mut dyn FnMut(&Path)| {
        fs::write(&flat, "first").unwrap();
        let mut root = Root::plain("mod named;\n".to_owned());
        root.within = Some(top.clone());
        let first = Input::Root(root, directory.clone(), source.clone());
        walk_with(first, &["named"], &mut Declared::default(), step)
    };
    assert_eq!(walked(&mut |_| {}).unwrap(), ["first"]);

    #[cfg(target_os = "linux")]
    {
        // Each step acts once, at the open of the module's flat file.
        fn at_open<'a>(flat: &'a Path, act: &'a dyn Fn()) -> impl FnMut(&Path) + 'a {
            let mut acted = false;
            move |path: &Path| {
                if path == flat && !acted {
                    acted = true;
                    act();
                }
            }
        }

        let kept = directory.join("kept.rs");
        let moved = walked(&mut at_open(&flat, &|| {
            fs::rename(&flat, &kept).unwrap();
            fs::write(&flat, "later").unwrap();
        }));
        assert_eq!(moved.unwrap(), ["first"]);

        let outside = scratch.0.join("outside.rs");
        let refused = walked(&mut at_open(&flat, &|| {
            fs::rename(&flat, &outside).unwrap();
            fs::write(&flat, "later").unwrap();
        }))
        .unwrap_err();
        assert_eq!(refused.path(), flat);
        assert_eq!(refused.error().kind(), ErrorKind::InvalidData);
        let told = refused.error().to_string();
        assert!(told.contains("resolves outside the checkout"), "{told}");

        let gone = walked(&mut at_open(&flat, &|| fs::remove_file(&flat).unwrap()));
        let refused = gone.unwrap_err();
        assert_eq!(refused.path(), flat);
        let told = refused.error().to_string();
        assert!(told.contains("the entry has no link left"), "{told}");
    }
}

/// One build holds one module of a name, the last module of an id among them. A declaration
/// of the last module that the gate passes and whose file is absent is one of the build's:
/// beside it a lookup refuses the module as declared twice, with the file that holds the
/// declarations, as the compiler refuses that text for the absent file and for the name
/// defined twice. A lookup that drops the declaration with no file answers from the other
/// one, which is no module of any build. A lone declaration with no file reaches no scope,
/// and a twin that the build's gate leaves out is none.
#[test]
fn a_strict_walk_refuses_the_last_module_beside_a_twin_with_no_file() {
    let holds = "mod a {\n    #[test]\n    fn t() {\n        live()\n    }\n}\n";
    let pathed = "#[path = \"absent.rs\"]\nmod a;\n";
    let k = OsStr::new("k");
    let roots = [
        (Start::Library, "src/lib.rs"),
        (Start::Target("cases"), "tests/cases.rs"),
    ];
    let rooted = |source: &str| {
        let files = roots.map(|(_, root)| (format!("crates/k/{root}"), source));
        let files = files.each_ref().map(|(root, source)| (&**root, *source));
        planted("walk-twin-with-no-file", &files)
    };
    for twin in [
        format!("{holds}mod a;\n"),
        format!("mod a;\n{holds}"),
        format!("{holds}{pathed}"),
        format!("{pathed}{holds}"),
        "mod a;\nmod a;\n".to_owned(),
    ] {
        let top = rooted(&twin);
        let mut reader = Reader::new(&top.0);
        for (start, file) in roots {
            let refused = reader.declares_test_from("a::t", k, start).unwrap_err();
            assert_eq!(refused.path(), top.0.join("crates/k").join(file), "{twin}");
            assert_eq!(refused.error().kind(), ErrorKind::InvalidData, "{twin}");
            let told = refused.error().to_string();
            let twice = "the module a that holds the test is declared more than once";
            assert!(told.contains(twice), "{twin}: {told}");
            assert!(told.contains("with no file"), "{twin}: {told}");
            assert!(reader.control_text_from("a::t", k, start).is_err());
        }
    }
    for once in [
        holds.to_owned(),
        format!("{holds}#[cfg(any())]\nmod a;\n"),
        format!("#[cfg(false)]\n{pathed}{holds}"),
    ] {
        let top = rooted(&once);
        let mut reader = Reader::new(&top.0);
        for (start, _) in roots {
            assert!(
                reader.declares_test_from("a::t", k, start).unwrap(),
                "{once}"
            );
            let text = reader.control_text_from("a::t", k, start).unwrap();
            assert!(text.contains("live()"), "{once}: {text}");
        }
    }
    let top = rooted("mod a;\n");
    let mut reader = Reader::new(&top.0);
    for (start, _) in roots {
        assert!(!reader.declares_test_from("a::t", k, start).unwrap());
        assert_eq!(reader.control_text_from("a::t", k, start).unwrap(), "");
    }
}

/// A module's header stands wherever an item may start, and the lexer reads U+200E and U+200F
/// as white space between `mod` and a name. The walk takes the headers that open a line with a
/// space behind `mod`. Every other header of the name at the scope's outer depth is a
/// declaration of the build from which it reads no scope: behind another item on its line,
/// behind the brace that closes one, and parted from its name by such a mark. Beside one, a
/// lookup and the listing walk refuse the module as declared twice, with the file that holds
/// the declarations, as the compiler refuses the name defined twice. A walk that reads the
/// headers of line starts alone answers from the declaration it sees, the last module of an
/// id and a module on the way alike. One such header alone reaches no scope. A header
/// inside a macro's definition or a function's body is none of the scope, and one behind
/// a gate that no build holds is none of the build: the walk weighs the attributes ahead
/// of such a header, read by their tokens.
#[test]
fn a_header_that_the_line_s_reader_does_not_take_counts_as_a_declaration() {
    let last = "mod a {\n    #[test]\n    fn t() {\n        live()\n    }\n}\n";
    let way = "mod a {\n    mod b {\n        #[test]\n        fn t() {\n            live()\n        }\n    }\n}\n";
    let k = OsStr::new("k");
    let rooted = |root: &str| planted("walk-header-off-its-line", &[("crates/k/src/lib.rs", root)]);
    let listed = |top: &Path, root: &str, names: &[&str]| {
        let directory = top.join("crates/k/src");
        let source = directory.join("lib.rs");
        let first = Input::Body(root.to_owned(), directory, source);
        gated_listing_walk(first, names, &mut Declared::default(), &mut constant_gate)
    };
    let ended = "the module a that holds the test is declared more than once";
    let passed = "the module a on the way to the test is declared more than once";
    for second in [
        "fn f() {} mod a {}\n",
        "mod c {\n} mod a {}\n",
        "mod\u{200e}a {}\n",
        "mod\u{200f}a;\n",
        "pub(crate) mod\u{200e}a {}\n",
        "fn f() {} #[allow(dead_code)] mod a {}\n",
    ] {
        for (first, id, names, words) in [
            (last, "a::t", &["a"][..], ended),
            (way, "a::b::t", &["a", "b"], passed),
        ] {
            for root in [format!("{first}{second}"), format!("{second}{first}")] {
                let top = rooted(&root);
                let file = top.0.join("crates/k/src/lib.rs");
                let mut reader = Reader::new(&top.0);
                let read = reader.declares_test_from(id, k, Start::Library);
                let Err(refused) = read else {
                    panic!("{root} is read: {read:?}");
                };
                let walked = listed(&top.0, &root, names).unwrap_err();
                for fault in [refused, walked] {
                    assert_eq!(fault.path(), file, "{root}");
                    assert_eq!(fault.error().kind(), ErrorKind::InvalidData, "{root}");
                    let told = fault.error().to_string();
                    assert!(told.contains(words), "{root}: {told}");
                }
                assert!(reader.control_text_from(id, k, Start::Library).is_err());
            }
        }
    }
    for alone in [
        "fn f() {} mod a {\n    #[test]\n    fn t() {}\n}\n",
        "mod\u{200f}a {\n    #[test]\n    fn t() {}\n}\n",
    ] {
        let top = rooted(alone);
        let mut reader = Reader::new(&top.0);
        let declares = reader.declares_test_from("a::t", k, Start::Library);
        assert!(!declares.unwrap(), "{alone}");
        let unread = reader.unread_in("a::t", k, Start::Library, "", &mut constant_gate);
        assert!(unread.unwrap(), "{alone}");
        assert_eq!(listed(&top.0, alone, &["a"]).unwrap().0.len(), 0, "{alone}");
    }
    for apart in [
        "macro_rules! m {\n    () => { mod a {} };\n}\n",
        "fn f() {\n    mod a {}\n}\n",
        "const A: u8 = 0; #[cfg(any())] pub(crate) mod a {}\n",
        "fn f() {} #[cfg(false)] /* a note */ mod\u{200e}a {}\n",
    ] {
        let root = format!("{last}{apart}");
        let top = rooted(&root);
        let mut reader = Reader::new(&top.0);
        let declares = reader.declares_test_from("a::t", k, Start::Library);
        assert!(declares.unwrap(), "{root}");
        assert_eq!(listed(&top.0, &root, &["a"]).unwrap().0.len(), 1, "{root}");
    }
}

/// The fault of a module that one build declares twice names the file in which the second
/// header stands, by the place of the header's own keyword. Where a sibling that ends in
/// blanks with no line feed is spliced ahead of that header on its line, the header's line
/// starts inside the sibling's text and the header stands in the root: the fault names the
/// root. A walk that takes a header's place from the start of its line names the sibling,
/// which holds no declaration. A second header that the sibling's own text holds is named
/// by the sibling's file.
#[test]
fn a_twice_declared_module_s_fault_names_the_file_that_holds_the_second_header() {
    let way = "mod a {\n    mod b {\n        #[test]\n        fn t() {}\n    }\n}\n";
    let k = OsStr::new("k");
    let inline = format!("{way}::core::include!(\"part.rs\"); mod a {{}}\n");
    let plain = format!("{way}::core::include!(\"part.rs\");\n");
    for (root, part, holder) in [
        (&inline, "const PART: u8 = 0;\n    ", "lib.rs"),
        (&inline, "  ", "lib.rs"),
        (&inline, "const PART: u8 = 0;\n", "lib.rs"),
        (&inline, "const PART: u8 = 0;", "lib.rs"),
        (&plain, "mod a {}\n", "part.rs"),
        (&plain, "const PART: u8 = 0;\n    mod a {}\n", "part.rs"),
    ] {
        let files = [
            ("crates/k/src/lib.rs", &**root),
            ("crates/k/src/part.rs", part),
        ];
        let top = planted("walk-fault-file", &files);
        let mut reader = Reader::new(&top.0);
        let refused = reader
            .declares_test_from("a::b::t", k, Start::Library)
            .unwrap_err();
        let told = refused.error().to_string();
        assert!(
            told.contains("is declared more than once"),
            "{part:?}: {told}"
        );
        assert_eq!(
            refused.path(),
            top.0.join("crates/k/src").join(holder),
            "{part:?}"
        );
    }
}

/// Holds each pair of a module that holds the test and a second header of its name: a
/// lookup of the test in the module, and of a test one module below it, is refused with
/// the root's path for the module declared twice. A row names the module, whether it
/// stands ahead of the second header, and that header.
fn refused_beside(rows: &[(&str, bool, &str)]) {
    let k = OsStr::new("k");
    for &(name, first, second) in rows {
        let last =
            format!("mod {name} {{\n    #[test]\n    fn t() {{\n        live()\n    }}\n}}\n");
        let way = format!(
            "mod {name} {{\n    mod b {{\n        #[test]\n        fn t() {{\n            live()\n        }}\n    }}\n}}\n"
        );
        for (module, id, place) in [
            (last, format!("{name}::t"), "that holds the test"),
            (way, format!("{name}::b::t"), "on the way to the test"),
        ] {
            let root = match first {
                true => format!("{module}{second}"),
                false => format!("{second}{module}"),
            };
            let top = planted("walk-header-unfollowed", &[("crates/k/src/lib.rs", &root)]);
            let mut reader = Reader::new(&top.0);
            let read = reader.declares_test_from(&id, k, Start::Library);
            let Err(refused) = read else {
                panic!("{root} is read: {read:?}");
            };
            assert_eq!(refused.path(), top.0.join("crates/k/src/lib.rs"), "{root}");
            assert_eq!(refused.error().kind(), ErrorKind::InvalidData, "{root}");
            let told = refused.error().to_string();
            let words = format!("the module {name} {place} is declared more than once");
            assert!(told.contains(&words), "{root}: {told}");
            assert!(reader.control_text_from(&id, k, Start::Library).is_err());
        }
    }
}

/// Holds that `id` names no test of the one root `alone` and that the build can hold it
/// unread: the root's one header of the module gives the walk no scope.
fn unread_alone(id: &str, alone: &str) {
    let k = OsStr::new("k");
    let top = planted("walk-header-alone", &[("crates/k/src/lib.rs", alone)]);
    let mut reader = Reader::new(&top.0);
    let declares = reader.declares_test_from(id, k, Start::Library);
    assert!(!declares.unwrap(), "{alone}");
    assert_eq!(reader.control_text_from(id, k, Start::Library).unwrap(), "");
    let unread = reader.unread_in(id, k, Start::Library, "", &mut constant_gate);
    assert!(unread.unwrap(), "{alone}");
}

/// One build holds one module of a name. An inline header whose brace never closes is a
/// declaration of its module from which the walk reads no scope: the compiler refuses the
/// text, and beside such a header the declaration with a scope would answer alone. A
/// lookup refuses the module as declared twice, the last module of an id and a module on
/// the way alike. A reader that drops a header with no closing brace passes the pair.
/// Alone, the open header reaches no scope, and the build reads as one that can hold the
/// test.
#[test]
fn a_header_whose_brace_never_closes_counts_beside_its_twin() {
    // The open header stands last: the text behind it is its own.
    refused_beside(&[
        ("a", true, "mod a {\n"),
        ("a", true, "pub(crate) mod a {\n    fn held() {}\n"),
    ]);
    unread_alone("a::t", "mod a {\n    #[test]\n    fn t() {}\n");
}

/// A header whose name is the module's word in a spelling that no listing certifies is a
/// declaration of the module from which the walk reads no scope. `mod r#gen` is the module
/// `gen` of a crate whose edition does not reserve the word: the compiler refuses it beside
/// `mod gen` for the name defined twice, and a reader that takes a header for the module
/// where libtest's spelling of it is certified alone passes over the raw twin and answers
/// from the bare one. Beside it a lookup refuses the module as declared twice. Alone, the
/// raw header reaches no scope under either spelling of the id, and the build reads as one
/// that can hold the test. A header of another word, one that no build holds and one
/// inside a function's body is no twin.
#[test]
fn a_raw_header_of_a_word_that_one_edition_reserves_counts_beside_its_twin() {
    refused_beside(&[
        ("gen", true, "fn end() {} mod r#gen {}\n"),
        ("gen", false, "fn end() {} mod r#gen {}\n"),
        ("gen", true, "mod r#gen {}\n"),
        ("gen", false, "mod r#gen;\n"),
        ("try", false, "mod r#try {}\n"),
    ]);
    let raw = "mod r#gen {\n    #[test]\n    fn t() {}\n}\n";
    unread_alone("gen::t", raw);
    unread_alone("r#gen::t", raw);
    let k = OsStr::new("k");
    let bare = "mod gen {\n    #[test]\n    fn t() {\n        live()\n    }\n}\n";
    for apart in [
        "mod r#genus {}\n",
        "#[cfg(any())]\nmod r#gen {}\n",
        "fn f() {\n    mod r#gen {}\n}\n",
    ] {
        let root = format!("{bare}{apart}");
        let top = planted("walk-header-apart", &[("crates/k/src/lib.rs", &root)]);
        let mut reader = Reader::new(&top.0);
        let declares = reader.declares_test_from("gen::t", k, Start::Library);
        assert!(declares.unwrap(), "{root}");
    }
}

/// A limit of the walk, kept. A module's file is opened for a header that the walk follows,
/// and for no other. Behind a header that it counts and does not follow, as `mod a;` behind
/// another item on its line, the file's own inner gate is not weighed: the pair of that
/// header and an inline module of the name is refused as declared twice, also where the file
/// opens with `#![cfg(any())]` and the build holds the inline module alone. The same gate as
/// an outer attribute ahead of the header is weighed, and the inline module answers.
#[test]
fn a_file_s_own_gate_behind_a_header_that_the_walk_does_not_follow_is_not_weighed() {
    let holds = "mod a {\n    #[test]\n    fn t() {\n        live()\n    }\n}\n";
    let k = OsStr::new("k");
    let rooted = |header: &str| {
        let root = format!("{header}{holds}");
        let files = [
            ("crates/k/src/lib.rs", &*root),
            ("crates/k/src/a.rs", "#![cfg(any())]\n"),
        ];
        planted("walk-unfollowed-file-gate", &files)
    };
    let top = rooted("fn end() {} mod a;\n");
    let mut reader = Reader::new(&top.0);
    let refused = reader
        .declares_test_from("a::t", k, Start::Library)
        .unwrap_err();
    assert_eq!(refused.path(), top.0.join("crates/k/src/lib.rs"));
    let told = refused.error().to_string();
    let twice = "the module a that holds the test is declared more than once";
    assert!(told.contains(twice), "{told}");
    for weighed in ["mod a;\n", "fn end() {} #[cfg(any())] mod a;\n"] {
        let top = rooted(weighed);
        let mut reader = Reader::new(&top.0);
        let declares = reader.declares_test_from("a::t", k, Start::Library);
        assert!(declares.unwrap(), "{weighed}");
    }
}
