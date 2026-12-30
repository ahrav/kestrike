//! Package discovery distinguishes directory enumeration order from returned scope order.

use std::ffi::OsStr;
use std::fs::{self, File, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::ownership::PathError;
use crate::paths::tests::Scratch;

use super::recorded_tests::padded;
use super::walk::{
    Declared, Input, STATE_LIMIT, constant_gate, gated_listing_walk, listing_walk, scopes_from,
    walk, walk_with,
};
use super::{Gate, Reader, Start, module_scopes};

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
        let path = top.0.join(file);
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

#[test]
fn selectors_distinguish_invalid_names_from_absent_packages() {
    let scratch = Scratch::new("selectors");
    let top = &scratch.0;
    let crates = top.join("crates");
    let lookup = |name: &str| module_scopes(top, "test", name.as_ref());
    assert!(lookup("*").unwrap().is_empty());
    let nested = crates.join("parent/child/src");
    fs::create_dir_all(&nested).unwrap();
    File::create_new(nested.join("main.rs")).unwrap();
    for name in ["", ".", "..", "/", "parent/child", "parent/"] {
        let error = lookup(name).unwrap_err();
        assert_eq!(error.path(), crates);
        assert_eq!(error.error().kind(), ErrorKind::InvalidInput);
    }
    for name in ["parent", "missing", "none\0"] {
        assert!(lookup(name).unwrap().is_empty());
    }
    let src = crates.join("parent/src");
    fs::create_dir(&src).unwrap();
    File::create_new(src.join("lib.rs")).unwrap();
    assert_eq!(lookup("parent").unwrap().len(), 1);
    let missing = top.join("absent-top");
    assert!(
        module_scopes(&missing, "test", "parent/child".as_ref())
            .unwrap()
            .is_empty()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn discovery_classifies_before_sorting_and_stops_at_a_denied_package() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;

    use super::walk::select_packages;

    let scratch = Scratch::new("discovery-order");
    let crates = scratch.0.join("crates");
    fs::create_dir(&crates).unwrap();
    let ordered = [
        OsStr::new("😀"),
        OsStr::new("b"),
        OsStr::from_bytes(b"\xff"),
        OsStr::new("a"),
    ];
    for name in ordered {
        let package = scratch.0.join(name).join("pkg");
        fs::create_dir_all(package.join("src")).unwrap();
        symlink(package, crates.join(name)).unwrap();
    }
    let select = || select_packages(&crates, ordered.map(|name| (name.to_owned(), None))).unwrap();
    let full = [ordered[3], ordered[1], ordered[2], ordered[0]].map(|name| crates.join(name));
    assert_eq!(select(), full);
    let parent = scratch.0.join("b");
    let denied = |path: &Path| match fs::metadata(path) {
        Ok(_) => false,
        Err(e) => {
            assert_eq!(e.kind(), ErrorKind::PermissionDenied);
            true
        }
    };
    for (restricted, probe, expected) in [
        (
            parent.clone(),
            crates.join("b"),
            vec![crates.join(ordered[0])],
        ),
        (
            parent.join("pkg"),
            crates.join("b/src"),
            vec![full[0].clone(), full[2].clone(), full[3].clone()],
        ),
    ] {
        fs::set_permissions(&restricted, Permissions::from_mode(0o000)).unwrap();
        let inaccessible = denied(&probe);
        let found = select();
        fs::set_permissions(&restricted, Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            found,
            if inaccessible {
                expected
            } else {
                full.to_vec()
            }
        );
        assert_eq!(select(), full);
    }
}

#[test]
fn a_denied_package_listing_contributes_no_scopes() {
    let scratch = Scratch::new("denied-listing");
    let top = &scratch.0;
    let crates = top.join("crates");
    let src = crates.join("ok/src");
    fs::create_dir_all(&src).unwrap();
    File::create_new(src.join("lib.rs")).unwrap();
    let all = || module_scopes(top, "test", "*".as_ref()).unwrap();
    let full = all();
    assert_eq!(full.len(), 1);
    fs::set_permissions(&crates, Permissions::from_mode(0o000)).unwrap();
    let probe = fs::read_dir(&crates);
    let seen = all();
    fs::set_permissions(&crates, Permissions::from_mode(0o700)).unwrap();
    match probe {
        Err(e) => {
            assert_eq!(e.kind(), ErrorKind::PermissionDenied);
            assert!(seen.is_empty());
        }
        Ok(_) => assert_eq!(seen, full),
    }
    assert_eq!(all(), full);
}

#[test]
fn a_literal_package_under_an_unsearchable_top_contributes_no_scopes() {
    let scratch = Scratch::new("denied-crates");
    let top = scratch.0.join("top");
    let src = top.join("crates/ok/src");
    fs::create_dir_all(&src).unwrap();
    File::create_new(src.join("lib.rs")).unwrap();
    let named = || module_scopes(&top, "test", "ok".as_ref());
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

#[test]
fn a_listed_entry_is_asked_by_name_once_its_joined_path_passes_the_longest_path() {
    let scratch = Scratch::new("entry-kind");
    let long = "z".repeat(240);
    let joined = |top: &Path| top.join("crates").join(&long);
    let limit = libc::PATH_MAX as usize - 1;
    let (real, at) = padded(&scratch.0, limit - "/crates/".len() - long.len());
    let valid = real.join("crates/ok/src");
    fs::create_dir_all(&valid).unwrap();
    File::create_new(valid.join("lib.rs")).unwrap();
    File::create_new(joined(&real)).unwrap();
    assert_eq!(joined(&at).as_os_str().len(), limit);
    let scopes = module_scopes(&at, "test", "*".as_ref()).unwrap();
    assert_eq!(scopes.len(), 1);
    assert_eq!(scopes[0].crate_name, "ok");
    let past = PathBuf::from(at.to_str().unwrap().replacen("/./", "//./", 1));
    assert_eq!(joined(&past).as_os_str().len(), limit + 1);
    let error = module_scopes(&past, "test", "*".as_ref()).unwrap_err();
    assert_eq!(error.path().as_os_str(), joined(&past).as_os_str());
    assert_eq!(error.error().raw_os_error(), Some(libc::ENAMETOOLONG));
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
    let found = walk(conventional, &[], &mut Declared::default());
    if File::open(&nested).is_ok() {
        assert_eq!(found.unwrap(), ["flat"]);
        return;
    }
    let fault = found.unwrap_err();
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
/// neither file. The read over a package's roots keeps the mark and takes the default file.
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
    let text = reader
        .control_text_from("cases::t", k, Start::Roots)
        .unwrap();
    assert!(text.contains("decoy()"), "{text}");
    let scopes = scopes_from(
        &top.0,
        "t",
        k,
        Start::Target("twice"),
        &mut Declared::default(),
        &mut constant_gate,
    );
    assert_eq!(scopes.unwrap()[0].text, marked);
}

/// Rust decodes the escapes of a cooked `#[path]` literal, so `"leaf\x2ers"` names `leaf.rs`,
/// while a raw `#[path]` literal preserves the backslash. A strict walk gives the escaped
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
    let text = reader.control_text("leaf::t", k).unwrap();
    assert!(text.contains("spelled()"), "{text}");
    let tests = top.0.join("crates/k/tests");
    let first = || Input::Body(root.to_owned(), tests.clone(), tests.join("probe.rs"));
    let refused = listing_walk(first(), &["leaf"], &mut Declared::default()).unwrap_err();
    assert_eq!(refused.path(), tests.join("probe.rs"));
    let words = refused.error().to_string();
    let unread = "the module leaf on the way to the test is declared with a path attribute \
                  the reader does not read: ";
    assert!(words.starts_with(unread), "{words}");
    let read = walk(first(), &["leaf"], &mut Declared::default());
    assert_eq!(read.unwrap(), [spelled]);
}

/// Rust strips `r#` when it resolves a module's file: it loads `mod r#type;` from `type.rs`
/// or `type/mod.rs`. A strict walk reads those files for an id whose segment keeps the `r#`.
/// The walk over a package's roots reads `r#type.rs`.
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
    let text = reader.control_text("r#type::t", k).unwrap();
    assert!(text.contains("spelled()"), "{text}");
    let tests = top.0.join("crates/k/tests");
    let first = || Input::Body(root.to_owned(), tests.clone(), tests.join("probe.rs"));
    let listed = listing_walk(first(), &["r#type"], &mut Declared::default());
    assert_eq!(listed.unwrap(), [bare]);
    let listed = listing_walk(first(), &["r#match", "inner"], &mut Declared::default());
    assert_eq!(listed.unwrap(), [below]);
    let read = walk(first(), &["r#type"], &mut Declared::default());
    assert_eq!(read.unwrap(), [spelled]);
}

/// libtest lists a module by its identifier's NFC form, with `r#` kept ahead of a keyword alone:
/// `mod r#held` is `held`, `mod r#type` is `r#type`, and a name written decomposed is listed
/// composed. A placed walk follows the module whose name libtest spells as the id's segment,
/// inline or in the file of its bare name, and no module for another spelling of the segment.
/// The walk over a package's roots compares the name as written.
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
    assert!(!reader.declares_test("outer::t", k).unwrap());
    let text = reader.control_text("r#outer::t", k).unwrap();
    assert!(text.contains("spelled()"), "{text}");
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
    let read = walk(first(), &["r#outer"], &mut Declared::default());
    assert_eq!(read.unwrap(), [spelled]);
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
    for id in disabled.into_iter().chain(enabled) {
        assert!(reader.declares_test(id, k).unwrap(), "{id}");
    }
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
/// proves a test there. A strict walk refuses the module with both paths. A path attribute
/// names one file, a directory with no `mod.rs` beside the flat file is no second file, and
/// the walk over a package's roots takes the flat file.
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
    let text = reader.control_text("named::t", k).unwrap();
    assert!(text.contains("flat()"), "{text}");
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
    let read = walk(first(), &["named"], &mut Declared::default());
    assert_eq!(read.unwrap(), [flat]);
}

/// A text's declarations are parsed once, and each route to a scope is one state of the
/// walk. A walk charges a state where it enqueues it, its start among them, and refuses the
/// declaration that passes 65,536 states with the file of its scope. A walk within the bound
/// gives each scope it reaches, in source order. The walk over a package's roots
/// follows each declaration of a module on the way; a strict walk takes one, so its states
/// are the declarations of the last module below one module on the way.
#[test]
fn a_walk_is_refused_at_the_state_that_passes_its_bound() {
    let scratch = Scratch::new("walk-states");
    let source = scratch.0.join("probe.rs");
    let rooted = |outer: usize, inner: usize| {
        let below = "mod b {}\n".repeat(inner);
        let root = format!("mod a {{\n{below}}}\n").repeat(outer);
        Input::Body(root, scratch.0.clone(), source.clone())
    };
    type Walked = fn(Input, &[&str], &mut Declared) -> Result<Vec<String>, PathError>;
    // The walk counts the root and outer scopes toward STATE_LIMIT alongside the inner
    // scopes that counted returns.
    assert_eq!(1 + 255 + 255 * 256, STATE_LIMIT);
    assert_eq!(1 + 256 + 256 * 255, STATE_LIMIT + 1);
    let walks: [(Walked, [(usize, usize); 2]); 2] = [
        (listing_walk, [(1, STATE_LIMIT - 2), (1, STATE_LIMIT - 1)]),
        (walk, [(255, 256), (256, 255)]),
    ];
    for (walked, [within, past]) in walks {
        let counted = |(outer, inner): (usize, usize)| {
            let found = walked(rooted(outer, inner), &["a", "b"], &mut Declared::default());
            found.map(|scopes| scopes.len()).map_err(|error| {
                let io = error.error();
                (error.path().to_owned(), io.kind(), io.to_string())
            })
        };
        assert_eq!(counted(within), Ok(within.0 * within.1));
        let words = "the walk reaches more than 65536 module scopes".to_owned();
        let refused = (source.clone(), ErrorKind::InvalidData, words);
        assert_eq!(counted(past), Err(refused));
    }
    let ordered = "mod a {\n    first();\n}\nmod a {\n    second();\n}\n";
    let first = Input::Body(ordered.to_owned(), scratch.0.clone(), source.clone());
    let found = listing_walk(first, &["a"], &mut Declared::default()).unwrap();
    assert_eq!(found, ["\n    first();\n", "\n    second();\n"]);
}

/// A strict walk takes a module's path from one whole direct `path` attribute of the run its
/// header owns. A `path` inside another attribute's arguments, a raw literal that holds a
/// quote and a bracket ahead of its own end, and a second `path` attribute select no file:
/// the module's scope is empty, and neither the file a part of the run names nor the default
/// file answers. A direct attribute, alone or behind another attribute, and a raw literal
/// that names a plain file are read. The walk over a package's roots takes the first `path`
/// its pattern finds.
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
    assert_eq!(listed.unwrap(), std::slice::from_ref(&other));
    let read = walk(first(), &["nested"], &mut Declared::default());
    assert_eq!(read.unwrap(), [other]);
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
    use super::walk::Walk;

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
    let call = "include!(\"part.rs\");";
    let held = format!("mod named {{\n{call}\n}}\n");
    let pathed = "#[path = \"file.rs\"]\nmod named;\n";
    let lengths = |text: String, names: &[&str]| {
        let read = spliced_with(&text, &source, &package, &root, Walk::Placed, &mut |_| {});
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
fn a_walk_over_a_package_s_roots_reads_a_cfg_as_the_head_of_a_direct_attribute_alone() {
    let body = "\n    #[test]\n    fn t() {}\n";
    let root = format!(
        "#[doc = stringify!(#[cfg(any())])]\nmod kept {{{body}}}\n#[cfg(any())]\nmod never {{{body}}}\n#[doc = \"a\"] #[cfg( any ( ) )]\nmod beside {{{body}}}\n"
    );
    let top = planted("walk-roots-nested-cfg", &[("crates/k/src/lib.rs", &root)]);
    let texts = |id: &str| -> Vec<String> {
        let scopes = module_scopes(&top.0, id, OsStr::new("k")).unwrap();
        scopes.into_iter().map(|scope| scope.text).collect()
    };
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
            found
                .iter()
                .map(|scope| scope.text.len())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(lengths(&mut constant_gate).unwrap(), [held.len()]);
    let file = top.0.join("crates/k/src/platform.rs");
    over_limit(lengths(&mut |_| Some(true)), &file);
}

#[test]
fn each_root_of_one_lookup_counts_its_module_files_apart() {
    let limit: usize = 8 << 20;
    let part = "/".repeat(5 * limit / 8);
    let top = planted(
        "walk-roots-sum",
        &[
            ("crates/k/src/lib.rs", "mod part;\n"),
            ("crates/k/src/main.rs", "mod part;\n"),
            ("crates/k/src/part.rs", &part),
        ],
    );
    let scopes = module_scopes(&top.0, "part::t", OsStr::new("k")).unwrap();
    let found: Vec<_> = scopes
        .iter()
        .map(|scope| (scope.root, scope.text.len()))
        .collect();
    assert_eq!(found, [("lib.rs", part.len()), ("main.rs", part.len())]);
}

/// One build holds one module of a name. Where the lookup's build compiles two declarations
/// of a module on the way to the test, a strict walk refuses the walk at that module with
/// the file that holds the declarations, whichever of the two holds the module below: no
/// declaration answers for the pair. A declaration that the gate passes and whose file is
/// absent is one of the build's: beside it the walk from one root refuses the module as
/// declared twice, and the listing walk keeps its own fault of the absent file. Two
/// declarations that the build's gate separates, by
/// the run above a header or by the inner attributes of a body, are one, and the walk reads
/// on through it. The walk over a package's roots follows each declaration of the name.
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
        assert!(reader.declares_test("a::b::t", k).unwrap(), "{twice}");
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
        assert!(reader.declares_test("a::b::t", k).unwrap(), "{fileless}");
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

/// The compiler discards the first line of a file that opens with `#!` where no `[` follows
/// as the next token, and the reader's mask reads that line. A comment or a literal that the
/// line opens and that ends below it hides from the mask what the build reads there, the
/// file's gate among it. Each strict read refuses such a file with its path and one
/// sentence: the listing walk, the splice of a sibling, and the walk from one root, for a
/// root under `src`, a root under `tests` and a module file. The walk over a package's roots
/// refuses nothing. A line whose marks end on it hides nothing below: the file is read, a
/// gate below the line is weighed and the test behind it is read. The table reader takes no
/// table behind an interpreter line of either kind.
#[test]
fn a_strict_read_refuses_a_file_whose_interpreter_line_opens_what_ends_below_it() {
    let test = "#[test]\nfn t() {\n    live()\n}\n";
    let table = "const CASES: [Case; 1] = [(\"held::case\", run)];\nfn run(_: &[Case]) {}\n\
                 fn main() {\n    run(&CASES);\n}\n";
    let planted = |first: &str| {
        let top = Scratch::new("walk-interpreter-line");
        let (source, tabled) = (format!("{first}{test}"), format!("{first}{table}"));
        for (file, text) in [
            ("k/src/lib.rs", source.as_str()),
            ("k/tests/cases.rs", &source),
            ("filed/src/lib.rs", "mod m;\n"),
            ("filed/src/m.rs", &source),
            ("spliced/src/lib.rs", "include!(\"part.rs\");\n"),
            ("spliced/src/part.rs", &source),
            ("tabled/tests/probe.rs", &tabled),
        ] {
            let path = top.0.join("crates").join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        top
    };
    let listed = |top: &Path| {
        let directory = top.join("crates/filed/src");
        let first = Input::Body(
            "mod m;\n".to_owned(),
            directory.clone(),
            directory.join("lib.rs"),
        );
        listing_walk(first, &["m"], &mut Declared::default())
    };
    let cases = |reader: &mut Reader<'_>| {
        let gate = &mut constant_gate;
        reader.cases_from(OsStr::new("tabled"), Start::Target("probe"), "", gate)
    };
    let placed = [
        ("k", "t", Start::Library, "k/src/lib.rs"),
        ("k", "t", Start::Source("lib.rs"), "k/src/lib.rs"),
        ("k", "t", Start::Target("cases"), "k/tests/cases.rs"),
        ("filed", "m::t", Start::Library, "filed/src/m.rs"),
        ("spliced", "t", Start::Library, "spliced/src/part.rs"),
    ];
    let words = "the file's interpreter line opens a comment or a literal that ends below it";
    for first in [
        "#!/usr/bin/env run /*\n#![cfg(any())] // */\n",
        "#!/usr/bin/env run \"\n#![cfg(any())] // \"\n",
        "#!/usr/bin/env run r#\"\n#![cfg(any())] // \"#\n",
        "#!/usr/bin/env run /*\n// */\n",
    ] {
        let top = planted(first);
        let told = |refused: PathError, file: &str| {
            assert_eq!(refused.path(), top.0.join("crates").join(file), "{first}");
            assert_eq!(refused.error().kind(), ErrorKind::InvalidData, "{first}");
            assert!(refused.error().to_string().contains(words), "{refused}");
        };
        told(listed(&top.0).unwrap_err(), "filed/src/m.rs");
        let mut reader = Reader::new(&top.0);
        for (krate, id, start, file) in placed {
            let krate = OsStr::new(krate);
            told(
                reader.declares_test_from(id, krate, start).unwrap_err(),
                file,
            );
            told(
                reader.control_text_from(id, krate, start).unwrap_err(),
                file,
            );
            assert!(reader.declares_test(id, krate).is_ok(), "{first}");
        }
        told(cases(&mut reader).unwrap_err(), "tabled/tests/probe.rs");
    }
    for (first, gated) in [
        ("#!/usr/bin/env run // note\n#![cfg(any())]\n", true),
        ("#!/usr/bin/env run\n#![cfg(any())]\n", true),
        (
            "#!/usr/bin/env run /* a note */ \"quoted\"\n#![cfg(any())]\n",
            true,
        ),
        ("#!/usr/bin/env run // note\n", false),
        ("#!/usr/bin/env run /* a note */ \"quoted\"\n", false),
    ] {
        let top = planted(first);
        assert_eq!(listed(&top.0).unwrap().len(), 1, "{first}");
        let mut reader = Reader::new(&top.0);
        for (krate, id, start, _) in placed {
            let krate = OsStr::new(krate);
            let declared = reader.declares_test_from(id, krate, start).unwrap();
            assert_eq!(declared, !gated, "{first} {krate:?}");
            let text = reader.control_text_from(id, krate, start).unwrap();
            let read = if gated { "" } else { test.trim_end() };
            assert_eq!(text, read, "{first} {krate:?}");
        }
        let refused = cases(&mut reader).unwrap().unwrap_err();
        let lined = refused.contains("opens with an interpreter line");
        assert!(lined || gated, "{first}: {refused}");
    }
    let top = planted("#![allow(dead_code)]\n");
    let found = cases(&mut Reader::new(&top.0)).unwrap();
    assert_eq!(found, Ok(vec!["held::case".to_owned()]));
}

/// A strict walk reads the files of its checkout. A module file that resolves outside the
/// checkout's top is refused with its path: one that a `#[path]` attribute names, and one
/// at its default place, `<name>.rs` or `<name>/mod.rs`, that is a link to a file outside.
/// So is a root that is a link to a file outside it, of a library, of a target at a file of
/// `src` and of a target under `tests`. A file that resolves inside the checkout is read:
/// a module of another package, a module file and a root that are links to a file
/// of the checkout, and a package whose directory is a link to one inside it. The walk over
/// a package's roots holds no file to the checkout and reads each of them.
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
        assert!(reader.declares_test(id, krate).unwrap(), "{id}");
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
