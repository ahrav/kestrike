use std::collections::BTreeSet;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;

use super::{Sources, check_items, module_files};
use crate::genmc::refusal::{Code, Error};
use crate::json::{self, Object, Value};
use crate::paths::resolve;
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::rust_text::{code_text, source_text};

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
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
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

/// `relative` checks that `name` holds normal path components alone, so the path joined to a row's
/// top stays lexically under it.
fn relative(name: &str) -> &Path {
    let path = Path::new(name);
    assert!(
        path.components()
            .all(|part| matches!(part, Component::Normal(_))),
        "{name} is a relative path of plain names"
    );
    path
}

fn place(path: &Path, spec: &Value) {
    let parent = path.parent().expect("a placed file has a parent");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .expect("the parents are made");
    if let Value::Object(link) = spec {
        symlink(utf8(at(link, "link")), path).expect("the link is made");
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
/// whose own type is a directory. Where `read_dir(directory)` fails, `listed` leaves `found` unchanged.
fn listed(directory: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries {
        let entry = entry.expect("the package lists");
        let path = entry.path();
        if entry.file_name().as_encoded_bytes().ends_with(b".rs") {
            found.push(path.clone());
        }
        if entry.file_type().expect("the entry has a type").is_dir() {
            listed(&path, found);
        }
    }
}

/// `sources` reads the package's sources under `top` and the row's declared sources, each keyed by
/// its resolved path with its comment-blanked text.
fn sources(top: &Path, row: &Object) -> Sources {
    let mut paths = Vec::new();
    listed(&top.join(PACKAGE), &mut paths);
    paths.sort();
    let Value::Array(declared) = at(row, "sources") else {
        panic!("the declared sources are an array");
    };
    let mut declared: Vec<&str> = declared.iter().map(utf8).collect();
    declared.sort_unstable();
    paths.extend(declared.iter().map(|name| top.join(relative(name))));
    paths
        .into_iter()
        .map(|path| {
            let text = source_text(&path).unwrap_or_else(|error| panic!("{error}"));
            let code = code_text(&text, &path).unwrap_or_else(|error| panic!("{error}"));
            (resolve(&path).expect("a source resolves"), code)
        })
        .collect()
}

#[derive(Debug, PartialEq)]
enum Seen {
    Map(Vec<(String, String)>),
    Passed,
    Refused(String),
    Raised(String),
}

const UNRESOLVED: &str = " does not resolve: ";

/// Where `cut` holds, `stated` keeps a refusal's text through the first [`UNRESOLVED`], since the
/// interpreter supplies the rest of the script's words.
fn stated(seen: Seen, cut: bool) -> Seen {
    match seen {
        Seen::Refused(words) if cut => Seen::Refused(match words.find(UNRESOLVED) {
            Some(at) => words[..at + UNRESOLVED.len()].to_owned(),
            None => words,
        }),
        other => other,
    }
}

fn recorded(observation: &Value) -> Seen {
    let observation = members(observation);
    if let Some(map) = observation.get("map") {
        let pairs = members(map).iter();
        return Seen::Map(
            pairs
                .map(|(name, file)| (name.to_string(), utf8(file).to_owned()))
                .collect(),
        );
    }
    if observation.get("passed").is_some() {
        return Seen::Passed;
    }
    if let Some(Value::String(words)) = observation.get("refused") {
        assert_eq!(*at(observation, "code"), Value::Integer(2_u64.into()));
        return Seen::Refused(words.to_string());
    }
    Seen::Raised(utf8(at(observation, "raised")).to_owned())
}

/// `seen` reads a tool failure by its reason, [`Error::Runtime`] as `RuntimeError`, and every other
/// error by its `Debug` text.
fn seen<T>(result: Result<T, Error>, value: impl FnOnce(T) -> Seen) -> Seen {
    match result {
        Ok(found) => value(found),
        Err(Error::Refusal(refusal)) if refusal.code() == Code::ToolFailure => {
            Seen::Refused(refusal.reason().to_owned())
        }
        Err(Error::Runtime(_)) => Seen::Raised("RuntimeError".to_owned()),
        Err(other) => Seen::Raised(format!("{other:?}")),
    }
}

/// `mismatch` places the row's files under a fresh top, calls `module_files` and `check_items` once
/// each on the sources [`sources`] reads there, and returns the row's name with each observation that
/// differs from the recorded one, or `None` where both agree.
fn mismatch(row: &Object) -> Option<String> {
    let scratch = Scratch::new("verus-modules");
    let top = scratch.0.join("top");
    for (name, spec) in members(at(row, "files")).iter() {
        let name = name.to_str().expect("a file name is UTF-8");
        place(&top.join(relative(name)), spec);
    }
    let (shown_top, shown_parent) = (top.display().to_string(), scratch.0.display().to_string());
    // The top's path starts with the parent's, so `{top}` replaces first.
    let placed = |text: String| {
        text.replace(&shown_top, "{top}")
            .replace(&shown_parent, "{parent}")
    };
    let sources = sources(&top, row);
    let mapped = seen(module_files(&top, &sources), |modules| {
        Seen::Map(
            modules
                .iter()
                .map(|(name, file)| (name.clone(), placed(file.display().to_string())))
                .collect(),
        )
    });
    let checked = seen(
        check_items(&top, members(at(row, "tests")), &sources),
        |()| Seen::Passed,
    );
    let cut = row.get("differs").map(utf8) == Some("r");
    let mut found = Vec::new();
    for (function, ours) in [("module_files", mapped), ("check_items", checked)] {
        let ours = match ours {
            Seen::Refused(words) => Seen::Refused(placed(words)),
            other => other,
        };
        let ours = stated(ours, cut);
        let script = stated(recorded(at(row, function)), cut);
        if ours != script {
            found.push(format!(
                "{function}: {ours:?} where the script gives {script:?}"
            ));
        }
    }
    (!found.is_empty()).then(|| format!("{}: {}", utf8(at(row, "name")), found.join("; ")))
}

/// `RULES` pairs each rule's case name with its row names. A case named for a self-test case holds
/// the rows of that case's assertions.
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
        &["map-missing-root"],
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
        ],
    ),
    (
        "a_module_name_maps_to_one_file",
        &[
            "map-change-05",
            "map-change-12",
            "map-two-modules-of-one-name",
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
            "map-candidate-outside-the-package-undeclared",
            "map-candidate-outside-the-package-and-the-top",
            "names-module-with-neither-file",
            "names-base-package-passes",
            "map-path-through-a-regular-file",
            "map-path-with-a-long-component",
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
            "map-candidate-outside-the-package-undeclared",
            "map-candidate-outside-the-package-and-the-top",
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
    let ours = "module a names a path that does not resolve: the path holds a NUL";
    let script = "module a names a path that does not resolve: embedded null byte";
    let other = "module b names a path that does not resolve: embedded null byte";
    assert_eq!(stated(refused(ours), true), stated(refused(script), true));
    assert_ne!(stated(refused(ours), true), stated(refused(other), true));
    assert_ne!(stated(refused(ours), false), stated(refused(script), false));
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
    assert_eq!(letters, ["r", "t"]);
    let marked: Vec<(&str, &str)> = rows()
        .filter_map(|row| Some((utf8(at(row, "name")), utf8(row.get("differs")?))))
        .collect();
    assert_eq!(
        marked,
        [
            ("map-change-08", "r"),
            ("map-looping-root", "t"),
            ("map-looping-path", "r")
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
    let mut present = Vec::new();
    for script in SCRIPTS {
        let blob = script_blob(&top, script).unwrap_or_else(|error| panic!("{script}: {error}"));
        if let Some(blob) = &blob {
            assert_eq!(blob, utf8(at(scripts, script)), "{script}");
        }
        present.push(blob.is_some());
    }
    assert!(!present[0] || present[1], "{SCRIPTS:?}: {present:?}");
}
