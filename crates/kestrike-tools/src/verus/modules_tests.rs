use std::collections::BTreeSet;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;

use super::{Sources, check_items, module_files, shown};
use crate::genmc::refusal::{Code, Error};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::paths::{resolve, resolve_spelled_text};
use crate::red_green::tree::blob_id;
use crate::rust_text::{code_text, source_text};
use crate::text::Text;
use crate::verus::command::tests::{CUT, committed_blob};

/// The commit whose scripts the recorder ran to write the rows.
const RECORDED_AT: &str = "c965fe60f58bc4bae0d0ca703054987d3cf38d50";

/// The files the recorder takes from [`RECORDED_AT`], in the order the document's head names them.
const SCRIPTS: [&str; 2] = ["scripts/judge-verus.py", "scripts/judge-rc11.py"];

const PACKAGE: &str = "verification/verus/src";

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("modules_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn members(value: &Value) -> &Object {
    match value {
        Value::Object(members) => members,
        other => panic!("an object, not {other:?}"),
    }
}

fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

fn utf8(value: &Value) -> &str {
    text(value).to_str().expect("a recorded text is UTF-8")
}

fn text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a string, not {other:?}"),
    }
}

fn head() -> &'static Object {
    members(at(&RECORDED, "recorded"))
}

fn rows() -> impl Iterator<Item = &'static Object> {
    match at(&RECORDED, "rows") {
        Value::Array(rows) => rows.iter().map(members),
        other => panic!("the rows are an array, not {other:?}"),
    }
}

fn row(name: &str) -> &'static Object {
    rows()
        .find(|row| utf8(at(row, "name")) == name)
        .unwrap_or_else(|| panic!("the document records the row {name}"))
}

/// `relative` checks that `path` holds normal path components alone, so the path joined to a row's
/// top stays lexically under it.
fn relative(path: &Path) -> &Path {
    assert!(
        path.components()
            .all(|part| matches!(part, Component::Normal(_))),
        "{} is a relative path of plain names",
        path.display()
    );
    path
}

fn place(top: &Path, path: &Path, spec: &Value) {
    let parent = path.parent().expect("a placed file has a parent");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .expect("the parents are made");
    if let Value::Object(link) = spec {
        let mut target = std::ffi::OsString::new();
        for (index, part) in utf8(at(link, "link")).split("{top}").enumerate() {
            if index > 0 {
                target.push(top.as_os_str());
            }
            target.push(part);
        }
        symlink(target, path).expect("the link is made");
        return;
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the file is made");
    file.write_all(utf8(spec).as_bytes())
        .expect("the file is written");
}

/// `listed` appends each entry under `directory` whose name ends in `.rs`, and descends into each entry
/// whose own type is a directory. Where `package` is true, a link loop at `directory` lists nothing, as
/// the row of a looping package root needs; every other error of `read_dir` fails the case.
fn listed(directory: &Path, package: bool, found: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if package && error.raw_os_error() == Some(libc::ELOOP) => return,
        Err(error) => panic!("{}: {error}", directory.display()),
    };
    for entry in entries {
        let entry = entry.expect("the package lists");
        let path = entry.path();
        if entry.file_name().as_encoded_bytes().ends_with(b".rs") {
            found.push(path.clone());
        }
        if entry.file_type().expect("the entry has a type").is_dir() {
            listed(&path, false, found);
        }
    }
}

fn read(path: &Path) -> String {
    let text = source_text(path).unwrap_or_else(|error| panic!("{error}"));
    code_text(&text, path).unwrap_or_else(|error| panic!("{error}"))
}

/// `sources` reads the package's sources under `top` and the row's declared sources. A listed path is
/// keyed by its resolved path as [`Text::from_os`] decodes it, and a declared name by the resolution
/// of its own spelling under `top`.
fn sources(top: &Path, row: &Object) -> Sources {
    let mut paths = Vec::new();
    listed(&top.join(PACKAGE), true, &mut paths);
    paths.sort();
    let mut found: Sources = paths
        .into_iter()
        .map(|path| {
            let resolved = resolve(&path).expect("a source resolves");
            (Text::from_os(resolved.as_os_str()), read(&path))
        })
        .collect();
    let Value::Array(declared) = at(row, "sources") else {
        panic!("the declared sources are an array");
    };
    let mut declared: Vec<&Text> = declared.iter().map(text).collect();
    declared.sort_unstable();
    for name in declared {
        let encoded = name.to_os().expect("a declared name encodes");
        relative(Path::new(&encoded));
        let mut spelled = Text::from_os(top.as_os_str());
        spelled.push_str("/");
        spelled.push_text(name);
        let key = resolve_spelled_text(&spelled).expect("a source resolves");
        found.insert(key, read(&top.join(encoded)));
    }
    found
}

#[derive(Debug, PartialEq)]
enum Seen {
    Map(Vec<(String, String)>),
    Passed,
    Refused(String),
    /// A recorded refusal whose words hold a lone surrogate, kept code point for code point.
    Surrogate(Text),
    Raised(String),
}

const UNRESOLVED: &str = " does not resolve: ";

/// Where `differs` is `Some("r")`, `stated` keeps a refusal's text through the first [`UNRESOLVED`],
/// since the interpreter supplies the rest of the script's words. Where it is `Some("s")`, `stated`
/// turns `Seen::Surrogate(words)` into `Seen::Refused` of the words with each surrogate written as its
/// backslash escape, as the Rust reason writes it.
fn stated(seen: Seen, differs: Option<&str>) -> Seen {
    match seen {
        Seen::Refused(words) if differs == Some("r") => {
            Seen::Refused(match words.find(UNRESOLVED) {
                Some(at) => words[..at + UNRESOLVED.len()].to_owned(),
                None => words,
            })
        }
        Seen::Surrogate(words) if differs == Some("s") => Seen::Refused(words.to_string()),
        other => other,
    }
}

fn recorded(observation: &Value) -> Seen {
    let observation = members(observation);
    let keys: Vec<&str> = observation
        .iter()
        .map(|(key, _)| key.to_str().expect("a key is UTF-8"))
        .collect();
    match (keys.as_slice(), observation.get("refused")) {
        (["map"], _) => Seen::Map(
            members(at(observation, "map"))
                .iter()
                .map(|(name, file)| (name.to_string(), utf8(file).to_owned()))
                .collect(),
        ),
        (["passed"], _) if *at(observation, "passed") == Value::Bool(true) => Seen::Passed,
        (["refused", "code"], Some(Value::String(words)))
            if *at(observation, "code") == Value::Integer(2_u64.into()) =>
        {
            match words.to_str() {
                Some(words) => Seen::Refused(words.to_owned()),
                None => Seen::Surrogate(words.clone()),
            }
        }
        (["raised", "words"], _) if matches!(at(observation, "words"), Value::String(_)) => {
            Seen::Raised(utf8(at(observation, "raised")).to_owned())
        }
        _ => panic!("an observation of no recorded shape: {observation:?}"),
    }
}

/// `seen` reads a tool failure by its reason, [`Error::Runtime`] and [`Error::Loop`] as
/// `RuntimeError`, and every other error by its `Debug` text.
fn seen<T>(result: Result<T, Error>, value: impl FnOnce(T) -> Seen) -> Seen {
    match result {
        Ok(found) => value(found),
        Err(Error::Refusal(refusal)) if refusal.code() == Code::ToolFailure => {
            Seen::Refused(refusal.reason().to_owned())
        }
        Err(Error::Runtime(_) | Error::Loop(_)) => Seen::Raised("RuntimeError".to_owned()),
        Err(other) => Seen::Raised(format!("{other:?}")),
    }
}

/// `placed` builds the row's files under a fresh top inside `parent` and reads the sources there.
/// It then overwrites each file whose spec is a text, so a function that reads an overwritten file in
/// place of its entry of the sources gives another result.
fn placed(row: &Object, parent: &Path) -> (Scratch, PathBuf, Sources) {
    let scratch = Scratch::under(parent, "verus-modules");
    let top = scratch.0.join("top");
    let files = members(at(row, "files"));
    for (name, spec) in files.iter() {
        let name = Path::new(name.to_str().expect("a file name is UTF-8"));
        place(&top, &top.join(relative(name)), spec);
    }
    let sources = sources(&top, row);
    for (name, spec) in files.iter() {
        if let Value::String(_) = spec {
            let name = Path::new(name.to_str().expect("a file name is UTF-8"));
            fs::write(top.join(relative(name)), "pub mod other;\nfn other() {}\n")
                .expect("the file is written again");
        }
    }
    (scratch, top, sources)
}

/// `observed` returns what `module_files` and `check_items` give on the row under `parent`, each path
/// written as the functions write one, with `{top}` for the row's top and `{parent}` for the
/// directory that holds it.
fn observed(row: &Object, parent: &Path) -> [(&'static str, Seen); 2] {
    let (scratch, top, sources) = placed(row, parent);
    let (shown_top, shown_parent) = (shown(&top).to_string(), shown(&scratch.0).to_string());
    // The top's path starts with the parent's, so `{top}` replaces first.
    let placeholders = |text: String| {
        text.replace(&shown_top, "{top}")
            .replace(&shown_parent, "{parent}")
    };
    let mapped = seen(module_files(&top, &sources), |modules| {
        Seen::Map(
            modules
                .iter()
                .map(|(name, file)| (name.clone(), shown(file).to_string()))
                .collect(),
        )
    });
    let checked = seen(
        check_items(&top, members(at(row, "tests")), &sources),
        |()| Seen::Passed,
    );
    [("module_files", mapped), ("check_items", checked)].map(|(function, seen)| {
        let seen = match seen {
            Seen::Refused(words) => Seen::Refused(placeholders(words)),
            Seen::Map(pairs) => Seen::Map(
                pairs
                    .into_iter()
                    .map(|(name, file)| (name, placeholders(file)))
                    .collect(),
            ),
            other => other,
        };
        (function, seen)
    })
}

fn mismatch(row: &Object) -> Option<String> {
    let scratch = Scratch::new("verus-modules");
    mismatch_under(row, &scratch.0)
}

fn mismatch_under(row: &Object, parent: &Path) -> Option<String> {
    let differs = row.get("differs").map(utf8);
    let mut found = Vec::new();
    for (function, ours) in observed(row, parent) {
        let ours = stated(ours, differs);
        let raw = recorded(at(row, function));
        if differs == Some("s") && matches!(raw, Seen::Refused(_)) {
            found.push(format!(
                "{function}: the row of difference s records {raw:?}"
            ));
        }
        let expected = match differs {
            Some("u") => rust_side(utf8(at(row, "name")), function),
            _ => stated(raw, differs),
        };
        if ours != expected {
            found.push(format!(
                "{function}: {ours:?} where the row expects {expected:?}"
            ));
        }
    }
    (!found.is_empty()).then(|| format!("{}: {}", utf8(at(row, "name")), found.join("; ")))
}

/// `rust_side` returns what the functions give on the row `name` of the stated difference `u`. Behind
/// U+0870 the crate's lexer reads a raw string's prefix `r"` as part of an identifier, which masks the
/// path attribute, and reads `r#r"` as a raw string at the later `r`, which keeps it.
fn rust_side(name: &str, function: &str) -> Seen {
    let (arithmetic, check) = match name {
        "map-later-letter-ahead-of-a-raw-prefix" => {
            let outside = "{top}/verification/verus/src/arithmetic.rs";
            (
                outside,
                Seen::Refused(format!(
                    "arithmetic::extent_counts names {outside}, outside the scanned sources"
                )),
            )
        }
        "map-later-letter-ahead-of-a-raw-identifier" => {
            ("{top}/crates/kestrike/src/arithmetic.rs", Seen::Passed)
        }
        other => panic!("{other} is no row of difference u"),
    };
    match function {
        "module_files" => Seen::Map(vec![
            ("arithmetic".to_owned(), arithmetic.to_owned()),
            (
                "proof".to_owned(),
                "{top}/verification/verus/src/proof.rs".to_owned(),
            ),
        ]),
        _ => check,
    }
}

#[test]
fn the_raw_prefix_behind_a_later_letter_differs_as_stated() {
    let name = "map-later-letter-ahead-of-a-raw-prefix";
    let row = row(name);
    assert_eq!(mismatch(row), None);
    let script = Seen::Map(vec![
        (
            "arithmetic".to_owned(),
            "{top}/crates/kestrike/src/arithmetic.rs".to_owned(),
        ),
        (
            "proof".to_owned(),
            "{top}/verification/verus/src/proof.rs".to_owned(),
        ),
    ]);
    assert_eq!(recorded(at(row, "module_files")), script);
    assert_eq!(recorded(at(row, "check_items")), Seen::Passed);
    for function in ["module_files", "check_items"] {
        assert_ne!(
            recorded(at(row, function)),
            rust_side(name, function),
            "{function}"
        );
    }
}

#[test]
fn the_raw_identifier_behind_a_later_letter_differs_as_stated() {
    let name = "map-later-letter-ahead-of-a-raw-identifier";
    let row = row(name);
    assert_eq!(mismatch(row), None);
    let inside = "{top}/verification/verus/src/arithmetic.rs";
    let script = Seen::Map(vec![
        ("arithmetic".to_owned(), inside.to_owned()),
        (
            "proof".to_owned(),
            "{top}/verification/verus/src/proof.rs".to_owned(),
        ),
    ]);
    assert_eq!(recorded(at(row, "module_files")), script);
    assert_eq!(
        recorded(at(row, "check_items")),
        Seen::Refused(format!(
            "arithmetic::extent_counts names {inside}, outside the scanned sources"
        ))
    );
    for function in ["module_files", "check_items"] {
        assert_ne!(
            recorded(at(row, function)),
            rust_side(name, function),
            "{function}"
        );
    }
}

/// `looping_root_words` checks the `Error::Loop` message from `module_files` and `check_items` for
/// `map-looping-root` under `parent`, with the root's path spelled by [`Text::from_os`].
fn looping_root_words(parent: &Path) {
    let (_scratch, top, sources) = placed(row("map-looping-root"), parent);
    let words = format!(
        "symlink loop from {}/verification/verus/src/lib.rs",
        Text::from_os(top.as_os_str())
    );
    let tests = members(at(row("map-looping-root"), "tests"));
    for result in [
        module_files(&top, &sources).map(|_| ()),
        check_items(&top, tests, &sources),
    ] {
        match result {
            Err(Error::Loop(found)) => assert_eq!(found, words),
            other => panic!("a looping root is an error of the class Loop, not {other:?}"),
        }
    }
}

#[test]
fn the_stated_rows_give_the_module_s_own_words() {
    let scratch = Scratch::new("verus-modules-words");
    let parent = &scratch.0;
    let unresolved = |module: &str, words: &str| {
        let words = format!("module {module} names a path that does not resolve: {words}");
        [
            ("module_files", Seen::Refused(words.clone())),
            ("check_items", Seen::Refused(words)),
        ]
    };
    assert_eq!(
        observed(row("map-looping-path"), parent),
        unresolved(
            "arithmetic",
            "symlink loop from {top}/verification/verus/src/looped"
        )
    );
    assert_eq!(
        observed(row("map-second-default-candidate-does-not-resolve"), parent),
        unresolved(
            "proof",
            "symlink loop from {top}/verification/verus/src/proof/mod.rs"
        )
    );
    assert_eq!(
        observed(row("map-change-08"), parent),
        unresolved("arithmetic", "embedded null byte")
    );
    looping_root_words(parent);
}

#[test]
fn a_first_default_candidate_that_does_not_resolve_refuses_its_module() {
    let scratch = Scratch::new("verus-modules-first");
    let (_inner, top, sources) = placed(row("map-module-as-mod-rs"), &scratch.0);
    let first = top.join(PACKAGE).join("proof.rs");
    symlink("proof.rs", &first).expect("the link is made");
    let words = format!(
        "module proof names a path that does not resolve: symlink loop from {}",
        Text::from_os(first.as_os_str())
    );
    assert_eq!(
        seen(module_files(&top, &sources), |_| Seen::Passed),
        Seen::Refused(words)
    );
}

#[test]
fn a_path_outside_utf8_is_written_as_the_functions_write_it() {
    let scratch = Scratch::new("verus-modules-spelling");
    let parent = scratch.0.join(std::ffi::OsStr::from_bytes(b"p\xff"));
    DirBuilder::new()
        .mode(0o700)
        .create(&parent)
        .expect("the parent is made");
    for name in ["map-missing-root", "names-base-package-passes"] {
        assert_eq!(mismatch_under(row(name), &parent), None, "{name}");
    }
    looping_root_words(&parent);
    let (_inner, top, sources) = placed(row("map-missing-root"), &parent);
    let Err(Error::Refusal(refusal)) = module_files(&top, &sources) else {
        panic!("a missing root is refused");
    };
    assert!(
        refusal.reason().contains(r"/p\udcff/"),
        "{}",
        refusal.reason()
    );
}

fn surrogate(words: &str) -> Text {
    Text::from_code_points(words.chars().map(|c| match c {
        '\u{fffd}' => 0xdc80,
        other => u32::from(other),
    }))
    .expect("the code points form a text")
}

#[test]
fn a_surrogate_and_its_literal_escape_are_recorded_apart_and_refused_alike() {
    let words = |name: &str| recorded(at(row(name), "check_items"));
    assert_eq!(
        words("names-surrogate-in-the-module"),
        Seen::Surrogate(surrogate(
            "pro\u{fffd}of::lemma names missing public module pro\u{fffd}of"
        ))
    );
    assert_ne!(
        words("names-surrogate-in-the-module"),
        Seen::Surrogate(surrogate(
            "pro\u{fffd}of::lemma names missing public module pro\\udc80of"
        ))
    );
    assert_eq!(
        words("names-surrogate-in-the-function"),
        Seen::Surrogate(surrogate(
            "{top}/verification/verus/src/proof.rs declares no function for proof::lem\u{fffd}ma"
        ))
    );
    assert_eq!(
        words("names-literal-escape-in-the-module"),
        Seen::Refused(r"pro\udc80of::lemma names missing public module pro\udc80of".to_owned())
    );
    let scratch = Scratch::new("verus-modules-surrogate");
    assert_eq!(
        observed(row("names-surrogate-in-the-module"), &scratch.0),
        observed(row("names-literal-escape-in-the-module"), &scratch.0)
    );
}

#[test]
fn a_row_altered_in_one_observation_fails() {
    let mut altered = row("names-missing-module").clone();
    assert_eq!(mismatch(&altered), None);
    let mut passed = Object::new();
    passed.insert("passed", Value::Bool(true));
    altered.insert("check_items", Value::Object(passed));
    assert!(mismatch(&altered).is_some_and(|found| found.contains("check_items:")));
    let mut reordered = row("map-modules-keep-the-root-s-order").clone();
    assert_eq!(mismatch(&reordered), None);
    let mut map = Object::new();
    let recorded_map = members(at(members(at(&reordered, "module_files")), "map"));
    let pairs: Vec<_> = recorded_map.iter().collect();
    for &(name, file) in pairs.iter().rev() {
        map.insert(name.clone(), file.clone());
    }
    let mut observation = Object::new();
    observation.insert("map", Value::Object(map));
    reordered.insert("module_files", Value::Object(observation));
    let found = mismatch(&reordered).expect("a reordered map fails");
    assert!(
        found.contains("module_files:") && !found.contains("check_items:"),
        "{found}"
    );
}

#[test]
fn a_row_of_difference_s_records_a_surrogate() {
    let mut marked = row("names-literal-escape-in-the-module").clone();
    assert_eq!(mismatch(&marked), None);
    marked.insert("differs", Value::String(Text::from("s")));
    assert!(mismatch(&marked).is_some());
}

#[test]
fn an_observation_of_no_recorded_shape_is_refused() {
    for shape in [
        r#"{"passed": false}"#,
        r#"{"passed": 1}"#,
        r#"{"refused": "x", "code": 1}"#,
        r#"{"refused": "x"}"#,
        r#"{"refused": 1, "code": 2}"#,
        r#"{"raised": "RuntimeError"}"#,
        r#"{"raised": "RuntimeError", "words": 1}"#,
        r#"{"map": {}, "passed": true}"#,
    ] {
        let value = json::parse_unique(shape).expect("the shape is JSON");
        assert!(
            std::panic::catch_unwind(|| recorded(&value)).is_err(),
            "{shape}"
        );
    }
}

/// `RECORDED_REFUSALS` pairs each row with an expected refusal substring from `module_files` and
/// `check_items` where the root is refused, and from `check_items` alone where the map stands.
const RECORDED_REFUSALS: &[(&str, &[&str], &str)] = &[
    (
        "map-change-01",
        BOTH,
        "module arithmetic carries an attribute the module map cannot resolve: #[path = r\"",
    ),
    (
        "map-change-02",
        BOTH,
        "module arithmetic carries an attribute the module map cannot resolve: #[cfg_attr(all(), path = ",
    ),
    (
        "map-change-03",
        BOTH,
        "lib.rs:4 holds an item other than an attribute or a `pub mod` declaration",
    ),
    (
        "map-change-04",
        BOTH,
        "module arithmetic carries an attribute the module map cannot resolve: #[cfg(any())]",
    ),
    (
        "map-change-05",
        BOTH,
        "the package root maps module arithmetic to more than one file",
    ),
    (
        "map-change-06",
        BOTH,
        "lib.rs:5 holds an item other than an attribute or a `pub mod` declaration",
    ),
    (
        "map-change-07",
        BOTH,
        "lib.rs:5 holds an item other than an attribute or a `pub mod` declaration",
    ),
    (
        "map-change-08",
        BOTH,
        "module arithmetic names a path that does not resolve: embedded null byte",
    ),
    (
        "map-change-09",
        BOTH,
        "the package root carries an attribute the module map cannot resolve: #[doc = '\"']",
    ),
    (
        "map-change-10",
        BOTH,
        "the package root carries an attribute the module map cannot resolve: #[doc = '\"']",
    ),
    (
        "map-change-11",
        BOTH,
        "lib.rs:3 holds an item other than an attribute or a `pub mod` declaration",
    ),
    (
        "map-change-12",
        BOTH,
        "the package root maps module extra to more than one file",
    ),
    (
        "map-change-13",
        BOTH,
        "the package root carries an attribute the module map cannot resolve: #![cfg(any())]",
    ),
    (
        "map-change-14",
        BOTH,
        "the package root carries an attribute the module map cannot resolve: #![cfg_attr(all(), cfg(any()))]",
    ),
    (
        "map-trailing-attribute",
        BOTH,
        "lib.rs ends with an attribute that no `pub mod` declaration follows",
    ),
    (
        "map-module-with-both-files",
        BOTH,
        "module proof has both {top}/verification/verus/src/proof.rs and {top}/verification/verus/src/proof/mod.rs",
    ),
    (
        "map-missing-root",
        BOTH,
        "the package root {top}/verification/verus/src/lib.rs is outside the scanned sources",
    ),
    (
        "map-repeated-module-with-a-looping-path",
        BOTH,
        "the package root maps module proof to more than one file",
    ),
    (
        "map-extra-closing-bracket-behind-an-attribute",
        BOTH,
        "lib.rs:1 holds an item other than an attribute or a `pub mod` declaration",
    ),
    (
        "names-absent-function",
        CHECK,
        "declares no function for arithmetic::absent",
    ),
    (
        "names-missing-module",
        CHECK,
        "absent::extent_counts names missing public module absent",
    ),
    (
        "names-module-file-outside-the-sources",
        CHECK,
        "arithmetic::extent_counts names {top}/crates/kestrike/src/arithmetic.rs, outside the scanned sources",
    ),
    (
        "names-declared-source-spelled-with-surrogate-escapes",
        CHECK,
        "arithmetic::extent_counts names {top}/crates/kestrike/src/\u{e9}.rs, outside the scanned sources",
    ),
    (
        "map-second-default-on-disk-outside-the-sources-and-no-first",
        CHECK,
        "proof::lemma names {top}/verification/verus/src/proof.rs, outside the scanned sources",
    ),
];

const BOTH: &[&str] = &["module_files", "check_items"];
const CHECK: &[&str] = &["check_items"];

#[test]
fn each_listed_row_records_its_rule_s_refusal() {
    for &(name, functions, words) in RECORDED_REFUSALS {
        for function in functions {
            match recorded(at(row(name), function)) {
                Seen::Refused(found) => {
                    assert!(found.contains(words), "{name} {function}: {found}")
                }
                other => panic!("{name} {function} records {other:?}"),
            }
        }
    }
}

fn rekeyed(mut sources: Sources, path: &Path) -> Sources {
    let key = Text::from_os(path.as_os_str());
    let code = sources.remove(&key).expect("the sources hold the key");
    let mut doubled = Text::from("/");
    doubled.push_text(&key);
    sources.insert(doubled, code);
    sources
}

#[test]
fn a_key_under_a_double_slash_is_another_source() {
    let scratch = Scratch::new("verus-modules-doubled");
    let (_inner, top, sources) = placed(row("names-base-package-passes"), &scratch.0);
    let root = top.join(PACKAGE).join("lib.rs");
    let sources = rekeyed(sources, &root);
    let words = format!(
        "the package root {} is outside the scanned sources",
        Text::from_os(root.as_os_str())
    );
    assert_eq!(
        seen(module_files(&top, &sources), |_| Seen::Passed),
        Seen::Refused(words.clone())
    );
    let tests = members(at(row("names-base-package-passes"), "tests"));
    assert_eq!(
        seen(check_items(&top, tests, &sources), |()| Seen::Passed),
        Seen::Refused(words)
    );
    let (_both, top, sources) = placed(row("map-module-with-both-files"), &scratch.0);
    let tests = members(at(row("map-module-with-both-files"), "tests"));
    for (doubled, kept) in [("proof/mod.rs", "proof.rs"), ("proof.rs", "proof/mod.rs")] {
        let sources = rekeyed(sources.clone(), &top.join(PACKAGE).join(doubled));
        let modules = module_files(&top, &sources).expect("the map stands");
        assert_eq!(
            modules[1],
            ("proof".to_owned(), top.join(PACKAGE).join(kept))
        );
        assert!(check_items(&top, tests, &sources).is_ok(), "{kept}");
    }
}

#[test]
fn a_relative_top_maps_as_its_absolute_spelling() {
    let scratch = Scratch::new("verus-modules-relative");
    let top = scratch.0.join("top");
    let src = top.join(PACKAGE);
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(src.join("sub/proof"))
        .expect("the package is made");
    fs::write(src.join("lib.rs"), "pub mod proof;\n").expect("the root is written");
    fs::write(src.join("sub/proof/mod.rs"), "fn lemma() {}\n").expect("the module is written");
    symlink(src.join("proof/../sub/proof"), src.join("proof")).expect("the link is made");
    let mut files = Vec::new();
    listed(&src, true, &mut files);
    let sources: Sources = files
        .iter()
        .map(|path| {
            let resolved = resolve(path).expect("a source resolves");
            (Text::from_os(resolved.as_os_str()), read(path))
        })
        .collect();
    let here = std::env::current_dir().expect("the working directory reads");
    let mut relative = PathBuf::new();
    for _ in here.components().skip(1) {
        relative.push("..");
    }
    relative.push(top.strip_prefix("/").expect("the top is absolute"));
    let Value::Object(tests) = json::parse_unique(r#"{"proof::lemma": "claim"}"#).expect("JSON")
    else {
        panic!("an object");
    };
    for spelled in [&top, &relative] {
        let modules = module_files(spelled, &sources).expect("the map stands");
        assert_eq!(
            modules,
            [("proof".to_owned(), src.join("sub/proof/mod.rs"))],
            "{}",
            spelled.display()
        );
        assert!(check_items(spelled, &tests, &sources).is_ok());
    }
}

#[test]
fn the_listing_absorbs_a_looping_package_directory_alone() {
    let scratch = Scratch::new("verus-modules-listing");
    let looped = scratch.0.join("looped");
    symlink("looped", &looped).expect("the link is made");
    let mut found = Vec::new();
    listed(&looped, true, &mut found);
    assert!(found.is_empty());
    assert!(std::panic::catch_unwind(|| listed(&looped, false, &mut Vec::new())).is_err());
    let absent = scratch.0.join("absent");
    assert!(std::panic::catch_unwind(|| listed(&absent, true, &mut Vec::new())).is_err());
}

/// `RULES` pairs each rule's case name with its row names.
const RULES: &[(&str, &[&str])] = &[
    (
        "a_credited_name_needs_its_module_a_scanned_file_and_a_function",
        &[
            "names-absent-function",
            "names-prefix-of-a-function",
            "names-no-separator",
            "names-empty-function",
            "names-missing-module",
            "names-module-file-outside-the-sources",
            "names-attributes-across-lines-and-brackets-in-a-string",
            "names-function-inside-a-nested-comment-alone",
        ],
    ),
    (
        "a_credited_name_is_a_whole_function_name",
        &[
            "names-refused-renamed-ahead-of-a-combining-mark",
            "names-refused-spaced-ahead-of-a-middle-dot",
            "names-refused-width-is-no-function",
            "names-refused-signature-text",
            "names-whole-names-admitted",
        ],
    ),
    (
        "the_package_root_maps_each_module_to_one_file",
        &[
            "map-change-01",
            "map-change-02",
            "map-change-03",
            "map-change-04",
            "map-change-05",
            "map-change-06",
            "map-change-07",
            "map-change-08",
            "map-change-09",
            "map-change-10",
            "map-change-11",
            "map-change-12",
            "map-change-13",
            "map-change-14",
            "map-trailing-attribute",
            "map-path-inside-a-raw-string-of-a-doc-attribute",
            "map-inner-attributes-whose-strings-hold-cfg-and-path",
            "map-module-as-mod-rs",
            "map-module-with-both-files",
        ],
    ),
    (
        "a_missing_package_root_is_refused_by_name",
        &["map-missing-root", "map-missing-root-with-empty-tests"],
    ),
    (
        "a_looping_root_is_an_error_of_its_own_class",
        &["map-looping-root"],
    ),
    (
        "the_root_is_read_item_by_item_with_its_literals_masked",
        &[
            "map-comment-between-two-items",
            "map-attribute-and-module-on-one-line",
            "map-empty-root",
            "map-root-of-white-space-alone",
            "map-modules-keep-the-root-s-order",
            "map-a-module-without-a-semicolon",
            "map-crate-attribute-with-a-bracket-in-code",
            "map-change-03",
            "map-change-11",
            "map-path-behind-a-literal-outside-ascii",
            "map-mod-joined-to-the-name",
            "map-pub-joined-to-mod",
            "map-root-is-a-link",
            "map-root-link-with-a-stray-item",
            "map-extra-closing-bracket-behind-an-attribute",
        ],
    ),
    (
        "a_quote_or_an_inner_condition_refuses_the_root",
        &[
            "map-change-09",
            "map-change-10",
            "map-change-13",
            "map-change-14",
            "map-char-literal-outside-ascii-in-an-attribute",
            "map-char-literal-in-an-inner-attribute",
            "map-refused-attribute-quotes-its-comment-blanked-text",
            "map-inner-attributes-whose-strings-hold-cfg-and-path",
            "map-inner-attribute-between-an-outer-one-and-its-module",
            "map-words-that-only-hold-path-and-cfg",
            "map-root-ends-with-an-admitted-inner-attribute",
            "map-root-of-inner-attributes-alone",
            "map-apostrophe-in-a-string-of-an-outer-attribute",
            "map-inner-cfg-attr-naming-no-path",
        ],
    ),
    (
        "a_module_attribute_is_one_path_or_names_no_condition",
        &[
            "map-change-01",
            "map-change-02",
            "map-change-04",
            "map-path-inside-a-raw-string-of-a-doc-attribute",
            "map-white-space-around-the-path-attribute",
            "map-path-with-a-backslash",
            "map-path-with-a-line-feed",
            "map-empty-path",
            "map-cfg-attr-word-in-a-module-attribute",
            "map-word-path-in-a-module-attribute",
            "map-path-attribute-with-a-trailing-word",
            "map-path-attribute-with-a-leading-word",
            "map-path-attribute-with-a-second-string",
        ],
    ),
    (
        "a_module_name_maps_to_one_file",
        &[
            "map-change-05",
            "map-change-12",
            "map-two-modules-of-one-name",
            "map-repeated-module-with-a-looping-path",
        ],
    ),
    (
        "a_module_s_file_is_its_candidate_among_the_sources",
        &[
            "map-change-08",
            "map-looping-path",
            "map-path-through-a-link",
            "map-module-as-mod-rs",
            "map-module-with-both-files",
            "map-two-spellings-of-one-file",
            "names-module-file-outside-the-sources",
            "map-candidate-outside-the-package-and-the-top",
            "names-module-with-neither-file",
            "names-base-package-passes",
            "map-path-through-a-regular-file",
            "map-path-with-a-long-component",
            "map-second-default-candidate-does-not-resolve",
            "map-candidate-resolves-under-a-double-slash-root",
            "map-nul-behind-a-self-link-that-a-later-step-cancels",
            "map-nul-behind-a-self-link-that-stays",
            "map-nul-ahead-of-a-self-link",
            "map-second-default-on-disk-outside-the-sources",
            "map-second-default-on-disk-outside-the-sources-and-no-first",
        ],
    ),
    (
        "the_root_ends_behind_its_last_module",
        &[
            "map-change-06",
            "map-change-07",
            "map-trailing-attribute",
            "map-line-of-a-stray-item-behind-literals-outside-ascii",
            "map-module-name-with-a-letter-of-unicode-14",
        ],
    ),
    (
        "a_credited_name_names_a_module_of_the_map",
        &[
            "names-missing-module",
            "names-empty-module",
            "names-surrogate-in-the-module",
            "names-literal-escape-in-the-module",
            "map-empty-root-and-a-credited-name",
            "names-lone-colon-stays-in-the-module",
            "names-lone-colon-ahead-of-the-separator",
        ],
    ),
    (
        "a_credited_module_s_file_is_a_scanned_source",
        &[
            "names-module-file-outside-the-sources",
            "names-module-with-neither-file",
            "map-candidate-outside-the-package-and-the-top",
            "names-declared-source-spelled-with-surrogate-escapes",
            "names-declared-source-spelled-as-its-decoded-text",
        ],
    ),
    (
        "a_credited_name_is_a_function_of_its_module_s_file",
        &[
            "names-absent-function",
            "names-prefix-of-a-function",
            "names-no-separator",
            "names-empty-function",
            "names-function-inside-a-nested-comment-alone",
            "names-word-character-ahead-of-fn",
            "names-refused-match-resumes-behind-its-start",
            "names-function-in-a-string-literal",
            "names-fn-and-name-across-lines",
            "names-name-holds-a-regex-meta",
            "names-digit-first-name",
            "names-second-separator-stays-in-the-name",
            "names-three-colons-leave-one-in-the-name",
            "names-surrogate-in-the-function",
            "names-first-failing-item-in-document-order",
            "names-empty-tests",
            "names-letter-outside-ascii-in-the-name",
            "names-fn-joined-to-the-name",
            "names-fn-joined-ahead-of-the-function",
        ],
    ),
    (
        "the_word_class_is_that_of_python_3_9",
        &[
            "names-letter-ahead-of-fn-outside-ascii",
            "names-letter-of-unicode-14-ahead-of-fn",
            "names-letter-of-unicode-14-in-the-name",
            "map-module-name-outside-ascii",
            "map-module-name-with-a-letter-of-unicode-14",
            "map-words-that-only-hold-path-and-cfg",
            "map-combining-mark-behind-a-condition-word",
            "map-letter-of-unicode-14-behind-a-condition-word",
            "map-connector-behind-an-inner-condition-word",
            "names-combining-mark-ahead-of-fn",
            "names-superscript-two-ahead-of-fn",
            "map-combining-mark-in-a-module-name",
            "map-superscript-two-in-a-module-name",
            "names-name-starting-outside-ascii",
            "names-name-starting-with-a-letter-of-unicode-14",
            "map-later-letter-ahead-of-a-raw-prefix",
            "map-later-letter-ahead-of-a-raw-identifier",
        ],
    ),
    (
        "white_space_is_that_of_python",
        &[
            "map-no-break-space-between-pub-and-mod",
            "names-no-break-space-after-fn",
            "names-tab-ahead-of-the-bracket",
            "map-white-space-around-the-path-attribute",
            "map-file-separator-between-pub-and-mod",
            "names-group-separator-after-fn",
            "map-record-separator-around-the-path-attribute",
            "map-unit-separator-behind-the-last-item",
            "map-separator-ahead-of-an-item",
            "map-stray-item-behind-a-separator-line",
            "names-file-separator-ahead-of-the-bracket",
            "map-white-space-before-the-semicolon",
        ],
    ),
];

fn held(rule: &str) {
    let (_, names) = RULES
        .iter()
        .find(|(name, _)| *name == rule)
        .unwrap_or_else(|| panic!("the rule map names {rule}"));
    let failed: Vec<String> = names
        .iter()
        .filter_map(|name| mismatch(row(name)))
        .collect();
    assert!(failed.is_empty(), "{} rows fail: {failed:#?}", failed.len());
}

#[test]
fn a_credited_name_needs_its_module_a_scanned_file_and_a_function() {
    held("a_credited_name_needs_its_module_a_scanned_file_and_a_function");
}

#[test]
fn a_credited_name_is_a_whole_function_name() {
    held("a_credited_name_is_a_whole_function_name");
}

#[test]
fn the_package_root_maps_each_module_to_one_file() {
    held("the_package_root_maps_each_module_to_one_file");
}

#[test]
fn a_missing_package_root_is_refused_by_name() {
    held("a_missing_package_root_is_refused_by_name");
}

#[test]
fn a_looping_root_is_an_error_of_its_own_class() {
    held("a_looping_root_is_an_error_of_its_own_class");
}

#[test]
fn the_root_is_read_item_by_item_with_its_literals_masked() {
    held("the_root_is_read_item_by_item_with_its_literals_masked");
}

#[test]
fn a_quote_or_an_inner_condition_refuses_the_root() {
    held("a_quote_or_an_inner_condition_refuses_the_root");
}

#[test]
fn a_module_attribute_is_one_path_or_names_no_condition() {
    held("a_module_attribute_is_one_path_or_names_no_condition");
}

#[test]
fn a_module_name_maps_to_one_file() {
    held("a_module_name_maps_to_one_file");
}

#[test]
fn a_module_s_file_is_its_candidate_among_the_sources() {
    held("a_module_s_file_is_its_candidate_among_the_sources");
}

#[test]
fn the_root_ends_behind_its_last_module() {
    held("the_root_ends_behind_its_last_module");
}

#[test]
fn a_credited_name_names_a_module_of_the_map() {
    held("a_credited_name_names_a_module_of_the_map");
}

#[test]
fn a_credited_module_s_file_is_a_scanned_source() {
    held("a_credited_module_s_file_is_a_scanned_source");
}

#[test]
fn a_credited_name_is_a_function_of_its_module_s_file() {
    held("a_credited_name_is_a_function_of_its_module_s_file");
}

#[test]
fn the_word_class_is_that_of_python_3_9() {
    held("the_word_class_is_that_of_python_3_9");
}

#[test]
fn white_space_is_that_of_python() {
    held("white_space_is_that_of_python");
}

#[test]
fn every_row_stands_in_a_rule_and_every_rule_has_a_case() {
    let names: BTreeSet<&str> = rows().map(|row| utf8(at(row, "name"))).collect();
    assert_eq!(
        names.len(),
        rows().count(),
        "each row has a name of its own"
    );
    let ruled: BTreeSet<&str> = RULES
        .iter()
        .flat_map(|(_, rows)| rows.iter().copied())
        .collect();
    assert_eq!(ruled, names);
    let source = include_str!("modules_tests.rs");
    for (rule, _) in RULES {
        assert!(
            source.contains(&format!("#[test]\nfn {rule}() {{\n    held(\"{rule}\");")),
            "{rule} has a case"
        );
    }
}

#[test]
fn a_stated_difference_cuts_the_interpreter_s_words_alone() {
    let refused = |words: &str| Seen::Refused(words.to_owned());
    let ours = "module a names a path that does not resolve: symlink loop from /x/looped";
    let script = "module a names a path that does not resolve: Symlink loop from '/x/looped'";
    let other = "module b names a path that does not resolve: Symlink loop from '/x/looped'";
    let r = Some("r");
    assert_eq!(stated(refused(ours), r), stated(refused(script), r));
    assert_ne!(stated(refused(ours), r), stated(refused(other), r));
    assert_ne!(stated(refused(ours), None), stated(refused(script), None));
}

#[test]
fn the_document_names_its_recording_and_each_stated_difference() {
    let head = head();
    assert_eq!(utf8(at(head, "commit")), RECORDED_AT);
    assert_eq!(utf8(at(head, "release")), "3.9.25");
    let scripts: Vec<&str> = members(at(head, "scripts"))
        .iter()
        .map(|(script, _)| script.to_str().expect("UTF-8"))
        .collect();
    assert_eq!(scripts, SCRIPTS);
    assert!(utf8(at(head, "recorder")).contains("--no-replace-objects"));
    let letters: Vec<&str> = members(at(head, "differs"))
        .iter()
        .map(|(letter, _)| letter.to_str().expect("UTF-8"))
        .collect();
    assert_eq!(letters, ["r", "t", "u", "s", "e"]);
    let marked: Vec<(&str, &str)> = rows()
        .filter_map(|row| Some((utf8(at(row, "name")), utf8(row.get("differs")?))))
        .collect();
    assert_eq!(
        marked,
        [
            ("names-surrogate-in-the-module", "s"),
            ("names-surrogate-in-the-function", "s"),
            ("map-looping-root", "t"),
            ("map-looping-path", "r"),
            ("map-second-default-candidate-does-not-resolve", "r"),
            ("map-later-letter-ahead-of-a-raw-prefix", "u"),
            ("map-later-letter-ahead-of-a-raw-identifier", "u"),
        ]
    );
}

/// `script_blob` returns the blob id of the regular file `script` under `top`, read through the one
/// descriptor it checks, or `None` where no entry stands at that name.
fn script_blob(top: &Path, script: &str) -> Result<Option<String>, String> {
    let path = top.join(script);
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path);
    let mut file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let status = file.metadata().map_err(|error| error.to_string())?;
    if !status.is_file() {
        return Err(format!("{} is no regular file", path.display()));
    }
    let mut content = Vec::new();
    file.read_to_end(&mut content)
        .map_err(|error| error.to_string())?;
    Ok(Some(blob_id::<Sha1>(&content)))
}

#[test]
fn each_recorded_script_is_the_checkout_s_script_while_it_stands() {
    let scripts = members(at(head(), "scripts"));
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(top.join("scripts").is_dir());
    for script in SCRIPTS {
        let committed = committed_blob(utf8(at(head(), "commit")), script);
        assert_eq!(committed, utf8(at(scripts, script)), "{script}");
    }
    let [verus, rc11] = SCRIPTS.map(|script| {
        let blob = script_blob(&top, script).unwrap_or_else(|error| panic!("{script}: {error}"));
        if let Some(blob) = blob.as_ref().filter(|_| script != CUT) {
            assert_eq!(blob, utf8(at(scripts, script)), "{script}");
        }
        blob.is_some()
    });
    assert!(!verus || rc11, "{SCRIPTS:?}: {verus} {rc11}");
}
