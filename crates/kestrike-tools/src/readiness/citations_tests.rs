use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use super::{
    BLOCK, CLOSER_BYTES, CLOSER_SEARCHES, COMMENT_SEARCHES, Citations, DEFINED, DELIMITER,
    EXTENSION, LOCAL, MARKS_READ, OPENED, PARTS_WALKED, PATH_BYTES, PATHS_TAKEN, QUOTING,
    QUOTING_AT, RAW, READINGS, RUN, Reading, SOURCE, SPANNING, SPANNING_AT, SPANNING_TAG,
    SPANNING_TAG_AT, SPELLED, STARTS_BUILT, STOPS_BUILT, Stops, TABLE_SCANS, TAG, TAG_ONLY,
    TAIL_BYTES, TAILS_COPIED, TAILS_READ, Tails, cells, cited_readings, cited_sources, crossed,
    decoded, hidden, line_ends, linked, linked_source, matched, named, named_sources, production,
    rendered_source, source_citations, source_files, sourced, strip_str, table_rows,
    unopened_ahead, untagged, urlsplit,
};
use crate::environ;
use crate::fixtures::tests::script;
use crate::hit_gate::{Kind, Refusal};
use crate::json::{Object, Value};
use crate::measurement_frame::Sources;
use crate::measurement_frame::test_support::shell_word;
use crate::measurement_frame::tracked_tree::{self, git, starts};
use crate::paths::tests::Scratch;
use crate::readiness::INPUT_LIMIT;
use crate::readiness::documents_support::{self, text, text_of};
use crate::readiness::scan::lines;
use crate::text::{Text, is_line_break};

const RECORDED: &str = include_str!("citations_recorded.json");
const FOLDER: &str = "docs/runbooks/failover";

static VALUES: LazyLock<Object> =
    LazyLock::new(|| documents_support::admitted(RECORDED).unwrap_or_else(|why| panic!("{why}")));

fn member(name: &str) -> &'static Value {
    VALUES
        .get(name)
        .unwrap_or_else(|| panic!("the values file holds {name}"))
}

fn texts(paths: &[Text]) -> Value {
    Value::Array(paths.iter().cloned().map(Value::String).collect())
}

fn optional(path: Option<String>) -> Value {
    path.map_or(Value::Null, |path| text(&path))
}

fn listing(value: &Value) -> BTreeMap<Text, Vec<Text>> {
    let Value::Object(listed) = value else {
        panic!("a listing is an object, not {value:?}");
    };
    listed
        .iter()
        .map(|(name, paths)| (name.clone(), strings(paths)))
        .collect()
}

fn strings(value: &Value) -> Vec<Text> {
    let Value::Array(items) = value else {
        panic!("a list of texts is an array, not {value:?}");
    };
    items
        .iter()
        .map(|item| match item {
            Value::String(text) => text.clone(),
            other => panic!("a listed path is a text, not {other:?}"),
        })
        .collect()
}

fn pair(value: &Value) -> (&Value, &Value) {
    match value {
        Value::Array(items) if items.len() == 2 => (&items[0], &items[1]),
        other => panic!("a pair is an array of two, not {other:?}"),
    }
}

#[test]
fn each_form_compiles() {
    for form in [
        &TAG,
        &TAG_ONLY,
        &SPANNING,
        &SPANNING_TAG,
        &QUOTING,
        &SPANNING_AT,
        &SPANNING_TAG_AT,
        &QUOTING_AT,
        &EXTENSION,
        &SPELLED,
        &DEFINED,
        &LOCAL,
        &OPENED,
        &SOURCE,
        &RUN,
        &BLOCK,
        &DELIMITER,
    ] {
        LazyLock::force(form);
    }
    LazyLock::force(&RAW);
}

fn optional_text(found: Option<regex::Match<'_>>) -> Value {
    found.map_or(Value::Null, |found| text(found.as_str()))
}

/// `continued` reads a logical line from `content` at byte offset `start`, removing matched comments
/// and tags, and searches the text again on every call. At the first `<` before a line ending it
/// selects the first of `readings` that matches there, copies the text before `<`, skips the match,
/// and resumes after it, even if the match spans a line ending. At a `<` that no reading matches, it
/// copies the remaining text up to the line ending or end of input and returns. `last` is
/// `content.rfind("-->")`. The tests compare the output of [`Tails::continued`] with the output of
/// `continued`.
fn continued(
    content: &str,
    mut start: usize,
    readings: [Reading; 2],
    last: Option<usize>,
) -> String {
    let mut kept = String::new();
    loop {
        let Some(at) = content[start..]
            .find(['<', '\r', '\n'])
            .map(|found| start + found)
        else {
            kept.push_str(&content[start..]);
            return kept;
        };
        let length = (content.as_bytes()[at] == b'<').then(|| {
            readings
                .iter()
                .find_map(|reading| reading.at(content, at, last))
        });
        let Some(Some(length)) = length else {
            let stop = content[at..]
                .find(['\r', '\n'])
                .map_or(content.len(), |end| at + end);
            kept.push_str(&content[start..stop]);
            return kept;
        };
        kept.push_str(&content[start..at]);
        start = at + length;
    }
}

fn kept(content: &str, start: usize, readings: [Reading; 2]) -> String {
    Tails::new(content, readings, content.rfind("-->")).continued(&Stops::of(content), start)
}

fn found_of(citations: &Citations) -> Value {
    Value::Array(
        citations
            .found
            .iter()
            .map(|(cite, (path, held))| {
                Value::Array(vec![
                    text(cite),
                    Value::String(path.clone()),
                    Value::Array(held.iter().copied().map(number).collect()),
                ])
            })
            .collect(),
    )
}

fn listed_citations(citations: Citations) -> Value {
    five(found_of(&citations), citations)
}

/// `evaluated` applies the function a row's `use` names to its input, the listing of
/// `named_sources` rows being the values file's member `listing`.
fn evaluated(used: &str, input: &str, sources: &mut Sources) -> Value {
    match used {
        "urlsplit" => optional(urlsplit(input)),
        "linked_source" => optional(linked_source(input, FOLDER).expect("the row's input decodes")),
        "named" => Value::Bool(named(input)),
        "tag" => text(&untagged(input)),
        "extension" => Value::Bool(EXTENSION.is_match(input)),
        "named_sources" => texts(&named_sources(input, &listing(member("listing")))),
        "spanning" => documents_support::spanned(
            input,
            matched(input, &SPANNING, &SPANNING_TAG, input.rfind("-->")),
        ),
        "quoting" => documents_support::spanned(
            input,
            QUOTING
                .find_iter(input)
                .filter(|found| found.as_str() != "<!--")
                .map(|found| found.range())
                .collect(),
        ),
        "local" => Value::Array(
            LOCAL
                .captures_iter(input)
                .map(|found| {
                    Value::Array(vec![
                        optional_text(found.get(1)),
                        optional_text(found.get(2)),
                    ])
                })
                .collect(),
        ),
        "defined" => Value::Bool(DEFINED.is_match(input)),
        "opened" => Value::Bool(OPENED.is_match(input)),
        "source" => {
            let mut held = Vec::new();
            sourced(input, &mut held);
            strings_of(&held)
        }
        "run" => Value::Bool(RUN.is_match(input)),
        "continued" => Value::Array(
            READINGS
                .into_iter()
                .map(|readings| text(&kept(input, 0, readings)))
                .collect(),
        ),
        "source_citations" => listed_citations(
            source_citations(input, &[], FOLDER, sources).expect("the row's input is read"),
        ),
        other => panic!("no row uses {other}"),
    }
}

#[test]
fn each_recorded_row_gives_the_recorded_result_and_each_pair_differs_in_one_character() {
    let scratch = Scratch::new("citations-rows");
    let root = scratch_tree(&scratch);
    let tools = stand_ins(&scratch.0);
    let mut sources = built(&root, &tools);
    let rows = documents_support::rows(&VALUES);
    assert_eq!(rows.len(), 297);
    for row in &rows {
        assert_eq!(
            &evaluated(row.used, row.input, &mut sources),
            row.result,
            "{} ({}) over {:?}",
            row.name,
            row.used,
            row.input
        );
    }
    assert_eq!(documents_support::pairs_hold(&rows), 101);
    assert!(starts(&tools.log).iter().all(|start| start != "python"));
}

#[test]
fn each_document_gives_the_recorded_named_lines_and_their_citations() {
    let Value::Array(recorded) = member("documents") else {
        panic!("the documents are an array");
    };
    let documents: Vec<_> = documents_support::documents().collect();
    assert_eq!(documents.len(), 29);
    assert_eq!(recorded.len(), documents.len());
    for ((path, document), entry) in documents.into_iter().zip(recorded) {
        let Value::Object(entry) = entry else {
            panic!("a document's entry is an object");
        };
        assert_eq!(text_of(entry.get("path")), Some(path));
        let found = Value::Array(
            lines(document)
                .into_iter()
                .enumerate()
                .filter(|(_, line)| named(line))
                .map(|(at, line)| {
                    let mut held = Vec::new();
                    sourced(line, &mut held);
                    Value::Array(vec![number(at), strings_of(&held)])
                })
                .collect(),
        );
        assert_eq!(Some(&found), entry.get("named"), "{path}");
    }
}

/// `cargo` and `python` are the commands a `Sources` names, and `cargo` reports the path of `lister`.
/// All three append their names to `log` as they start. `lister` prints a `module` row for each input
/// line that matches `mod [a-z_]*;` exactly, with an optional `#[cfg(test)] ` prefix: the prefix
/// selects `gated` and a bare declaration selects `production`. `python` exits 1.
struct StandIns {
    cargo: OsString,
    python: OsString,
    log: std::path::PathBuf,
}

/// `stand_ins` writes the three scripts into `directory`. Each script holds the log's path as a
/// [`shell_word`], so an apostrophe or a space in `directory` reaches the shell as
/// written. The Cargo stand-in embeds the lister's path verbatim in JSON, so `stand_ins` panics
/// with `the stand-ins' paths need no escape` if `directory` contains `"`, `\`, a control
/// character or a line break.
fn stand_ins(directory: &Path) -> StandIns {
    let (cargo, lister, python) = (
        directory.join("cargo"),
        directory.join("lister"),
        directory.join("python"),
    );
    let log = directory.join("starts.log");
    let (shown, logged) = (
        lister.to_str().expect("a scratch path is UTF-8"),
        log.to_str().expect("a scratch path is UTF-8"),
    );
    assert!(
        !format!("{shown}{logged}").contains(|c: char| {
            matches!(c, '"' | '\\') || c.is_control() || is_line_break(u32::from(c))
        }),
        "the stand-ins' paths need no escape"
    );
    let logged = shell_word(logged);
    let artifact = shell_word(format!(
        "{{\"reason\":\"compiler-artifact\",\"target\":{{\"name\":\"source-anchors\"}},\"executable\":\"{shown}\"}}"
    ));
    script(
        &cargo,
        &format!("#!/bin/sh\necho cargo >> {logged}\necho {artifact}\n"),
    );
    script(
        &lister,
        &format!(
            "#!/bin/sh\necho lister >> {logged}\n/usr/bin/sed -n -e 's/^#\\[cfg(test)\\] mod \\([a-z_]*\\);$/gated\\tmodule\\tmod \\1/p' -e 's/^mod \\([a-z_]*\\);$/production\\tmodule\\tmod \\1/p'\n"
        ),
    );
    script(
        &python,
        &format!("#!/bin/sh\necho python >> {logged}\nexit 1\n"),
    );
    StandIns {
        cargo: cargo.into_os_string(),
        python: python.into_os_string(),
        log,
    }
}

fn built(root: &Path, tools: &StandIns) -> Sources {
    with_stand_ins(tracked_tree::sources(root), tools)
}

fn with_stand_ins(sources: Sources, tools: &StandIns) -> Sources {
    sources
        .with_cargo(tools.cargo.clone())
        .with_python(tools.python.clone())
}

fn tree(scratch: &Scratch, files: &[(&str, &str)]) -> std::path::PathBuf {
    let root = scratch.0.join("tree");
    for (path, content) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the file's directory is made");
        fs::write(&path, content).expect("the file is written");
    }
    root
}

/// The inventory matches the recorded listing under the default, glob, literal and case-insensitive
/// pathspec modes, and each recorded citation names the recorded files. An untracked file that ends in
/// a cited tail changes no citation's reading.
#[test]
fn the_source_inventory_holds_the_files_git_tracks() {
    let Value::Object(inventory) = member("inventory") else {
        panic!("the inventory is an object");
    };
    let field = |name: &str| {
        inventory
            .get(name)
            .unwrap_or_else(|| panic!("the inventory holds {name}"))
    };
    let scratch = Scratch::new("citations-inventory");
    let files: Vec<Text> = strings(field("files"));
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|path| (path.to_str().expect("a recorded path is UTF-8"), ""))
        .collect();
    let root = tree(&scratch, &files);
    git(&root, &["init", "--quiet"]);
    let added = strings(field("added"));
    let mut args = vec!["add", "--"];
    args.extend(
        added
            .iter()
            .map(|path| path.to_str().expect("a pathspec is UTF-8")),
    );
    git(&root, &args);
    let tools = stand_ins(&scratch.0);
    let listed = listing(field("listed"));
    assert!(root.join("crates/x/src/pkg/tool.py").is_file());
    for mode in [
        None,
        Some("GIT_GLOB_PATHSPECS"),
        Some("GIT_LITERAL_PATHSPECS"),
        Some("GIT_ICASE_PATHSPECS"),
    ] {
        let mut environ = tracked_tree::environ();
        if let Some(mode) = mode {
            environ::set(&mut environ, mode, "1".into());
        }
        let mut sources = with_stand_ins(Sources::new(root.clone(), root.clone(), environ), &tools);
        assert_eq!(
            source_files(&mut sources).expect("the tree lists"),
            listed,
            "{mode:?}"
        );
    }
    let Value::Array(named) = field("named") else {
        panic!("the named lists are an array");
    };
    for row in named {
        let (cite, expected) = pair(row);
        let cite = text_of(Some(cite)).expect("a citation is a text");
        assert_eq!(&texts(&named_sources(cite, &listed)), expected, "{cite}");
    }
    let Value::Array(both) = field("both") else {
        panic!("the lists over both are an array");
    };
    for row in both {
        let Value::Array(parts) = row else {
            panic!("a row over both is an array");
        };
        let [paths, cite, expected] = &parts[..] else {
            panic!("a row over both holds a listing, a citation and a list");
        };
        let listed = BTreeMap::from([(Text::from("readiness.py"), strings(paths))]);
        let cite = text_of(Some(cite)).expect("a citation is a text");
        assert_eq!(&texts(&named_sources(cite, &listed)), expected, "{cite}");
    }
    assert_eq!(named.len() + both.len(), 30);
    let Value::Array(source) = field("source") else {
        panic!("the lists of SOURCE are an array");
    };
    assert_eq!(source.len(), 2);
    for row in source {
        let (input, expected) = pair(row);
        let input = text_of(Some(input)).expect("an input is a text");
        let mut held = Vec::new();
        sourced(input, &mut held);
        assert_eq!(&strings_of(&held), expected, "{input}");
    }
    assert_eq!(starts(&tools.log), Vec::<String>::new());
}

const PLACED: &[(&str, &str)] = &[
    ("crates/x/Cargo.toml", "[package]\nname = \"x\"\n"),
    (
        "crates/x/src/lib.rs",
        "mod placed;\n#[cfg(test)] mod gated;\n",
    ),
    ("crates/x/src/placed.rs", ""),
    ("crates/x/src/gated.rs", ""),
    ("crates/x/src/placed_tests.rs", ""),
    ("crates/x/native/loose.rs", ""),
    ("scripts/tool.py", ""),
];

fn placed(path: &str) -> (Result<bool, (Kind, String)>, Vec<String>) {
    let scratch = Scratch::new("citations-production");
    let root = tree(&scratch, PLACED);
    tracked_tree::tracked_tree(&root);
    let tools = stand_ins(&scratch.0);
    let mut sources = built(&root, &tools);
    let found = production(&Text::from(path), &mut sources)
        .map_err(|refusal| (refusal.kind(), refusal.sentence().to_string()));
    (found, starts(&tools.log))
}

/// A Rust file is production code where an ungated `mod` line of a crate root places it; a file with
/// a `_tests.rs` suffix or a `#[cfg(test)]` module declaration counts as test code. The stand-ins for
/// Cargo and the lister start, in that order, for both `placed.rs` and `gated.rs`. Every other case
/// leaves the start log empty.
#[test]
fn production_reads_the_path_and_then_the_module_tree() {
    let lister = vec!["cargo".to_owned(), "lister".to_owned()];
    assert_eq!(placed("crates/x/src/placed.rs"), (Ok(true), lister.clone()));
    assert_eq!(placed("crates/x/src/gated.rs"), (Ok(false), lister.clone()));
    assert_eq!(placed("crates/x/src/lib.rs"), (Ok(true), Vec::new()));
    assert_eq!(
        placed("crates/x/src/placed_tests.rs"),
        (Ok(false), Vec::new())
    );
    assert_eq!(placed("scripts/tool.py"), (Ok(true), Vec::new()));
    assert_eq!(placed("scripts/test-tool.py"), (Ok(false), Vec::new()));
    assert_eq!(
        placed("crates/x/native/loose.rs"),
        (
            Err((
                Kind::Refused,
                "no file above crates/x/native/loose.rs declares it, and it is no crate root"
                    .to_owned()
            )),
            Vec::new()
        )
    );
    assert_eq!(
        placed(""),
        (
            Err((
                Kind::Fault,
                "a path of no component names no file".to_owned()
            )),
            Vec::new()
        )
    );
}

/// The Python stand-in logs its start when it runs, so the empty logs of the other cases show that
/// the Python command did not start.
#[test]
fn the_python_stand_in_logs_its_start() {
    let scratch = Scratch::new("citations-python");
    let root = tree(&scratch, &[]);
    let tools = stand_ins(&scratch.0);
    let sources = built(&root, &tools);
    assert_eq!(sources.python(), Some(tools.python.as_os_str()));
    let status = Command::new(sources.python().expect("the sources name a stand-in"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("the stand-in starts");
    assert_eq!(status.code(), Some(1));
    assert_eq!(starts(&tools.log), ["python"]);
}

#[test]
fn stand_ins_under_a_name_with_an_apostrophe_and_a_space_start_and_log() {
    let scratch = Scratch::new("citations-apostrophe");
    let root = tree(&scratch, PLACED);
    tracked_tree::tracked_tree(&root);
    let directory = scratch.0.join("it's a dir");
    fs::create_dir(&directory).expect("the stand-ins' directory is made");
    let tools = stand_ins(&directory);
    assert!(tools.log.starts_with(&directory));
    let mut sources = built(&root, &tools);
    let placed = production(&Text::from("crates/x/src/placed.rs"), &mut sources)
        .map_err(|refusal| (refusal.kind(), refusal.sentence().to_string()));
    assert_eq!(placed, Ok(true));
    let status = Command::new(sources.python().expect("the sources name a stand-in"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("the stand-in starts");
    assert_eq!(status.code(), Some(1));
    assert_eq!(starts(&tools.log), ["cargo", "lister", "python"]);
    let refused = refusing(&directory);
    let placed = Text::from("crates/x/src/placed.rs");
    let refusal = production(&placed, &mut built(&root, &refused)).expect_err("the lister refuses");
    assert_eq!(
        (refusal.kind(), refusal.sentence().to_string().as_str()),
        (
            Kind::Refused,
            "its parent module crates/x/src/lib.rs: the lister did not run"
        )
    );
    let twice = ["cargo", "lister", "python", "cargo", "lister"];
    assert_eq!(starts(&refused.log), twice);
    two_fields(&directory, &refused);
    let fault = production(&placed, &mut built(&root, &refused)).expect_err("two fields fault");
    assert_eq!(fault.kind(), Kind::Fault, "{fault:?}");
    assert_eq!(starts(&refused.log)[twice.len()..], ["cargo", "lister"]);
}

#[test]
fn linked_source_passes_on_the_fault_of_a_decimal_reference_past_the_digits_limit() {
    let reference = |digits: usize| format!("x&#{}46;py", "0".repeat(digits - 2));
    assert_eq!(
        linked_source(&reference(4300), FOLDER).expect("4,300 digits decode"),
        Some(format!("{FOLDER}/x.py"))
    );
    let fault = linked_source(&reference(4301), FOLDER).expect_err("4,301 digits fault");
    assert_eq!(fault.kind(), Kind::Fault);
}

/// Each row holds a destination and the path [`rendered_source`] resolves it to from the folder, or
/// `None` where it resolves none. A numeric reference of one to eight digits in either radix decodes
/// with its `;`: to U+FFFD for the number 0, a surrogate and a number above U+10FFFF, and to its own
/// character for every other number, so `&#150;` is U+0096, `&#1;` is U+0001 and `&#xFDD0;` is
/// U+FDD0. A reference of nine digits, one with no digit behind its prefix and one with a letter
/// outside its radix ahead of the `;` stay as written, and their `#` ends the path ahead of its
/// suffix. A name decodes with its `;` where the table holds it, the longest name among them; a name
/// without its `;` and a name that only leads with a table's name stay as written. A decoded
/// reference contributes literal text: `&amp;#46;` gives `&#46;`. A tab that a reference writes
/// inside or after the suffix makes `rendered_source` return `None`; a tab before the suffix stays
/// in the path. A decimal reference of 4,301 digits stays as written.
#[test]
fn rendered_source_reads_each_character_reference_by_the_renderer_s_rules() {
    let rows: [(&str, Option<&str>); 44] = [
        ("&#32x;notes.py", None),
        ("x&#46py;", None),
        ("a&#x41g;.py", None),
        ("a&#x;.py", None),
        ("a&#X;.py", None),
        ("a&#;.py", None),
        ("x&#0000046;py", Some("x.py")),
        ("x&#00000046;py", Some("x.py")),
        ("&#00000032;notes.py", Some(" notes.py")),
        ("x&#000000046;py", None),
        ("&#000000032;notes.py", None),
        ("x&#x00002E;py", Some("x.py")),
        ("x&#x000002E;py", Some("x.py")),
        ("x&#X0000002e;py", Some("x.py")),
        ("x&#x00000002E;py", None),
        ("&#x000000020;notes.py", None),
        ("a&#0;.py", Some("a\u{FFFD}.py")),
        ("a&#x0;.py", Some("a\u{FFFD}.py")),
        ("a&#xD800;.py", Some("a\u{FFFD}.py")),
        ("a&#57343;.py", Some("a\u{FFFD}.py")),
        ("a&#x10FFFF;.py", Some("a\u{10FFFF}.py")),
        ("a&#x110000;.py", Some("a\u{FFFD}.py")),
        ("a&#99999999;.py", Some("a\u{FFFD}.py")),
        ("a&#xFFFFFFFF;.py", Some("a\u{FFFD}.py")),
        ("a&#150;.py", Some("a\u{96}.py")),
        ("a&#x80;.py", Some("a\u{80}.py")),
        ("a&#1;.py", Some("a\u{1}.py")),
        ("a&#127;.py", Some("a\u{7f}.py")),
        ("a&#xFDD0;.py", Some("a\u{FDD0}.py")),
        ("a&copy;.py", Some("a\u{a9}.py")),
        (
            "a&CounterClockwiseContourIntegral;.py",
            Some("a\u{2233}.py"),
        ),
        ("a&copy.py", Some("a&copy.py")),
        ("a&copyx;.py", Some("a&copyx;.py")),
        ("a&notit;.py", Some("a&notit;.py")),
        ("a&ampx;.py", Some("a&ampx;.py")),
        ("x&amp;#46;py", None),
        ("x&amp;amp;.py", Some("x&amp;.py")),
        ("x&#92;.py", Some("x\\.py")),
        ("a%23&#98;%3F.py", Some("a#b?.py")),
        ("x\\.py", Some("x.py")),
        ("scripts/gone&#9;.py", Some("scripts/gone\t.py")),
        ("scripts/gone.p&#9;y", None),
        ("scripts/gone.py&#9;", None),
        ("scripts/gone.py&#1;", None),
    ];
    for (destination, path) in rows {
        assert_eq!(
            rendered_source(destination, FOLDER).expect("the rendered reading is no fault"),
            path.map(|path| format!("{FOLDER}/{path}")),
            "{destination:?}"
        );
    }
    let long = format!("x&#{}46;py", "0".repeat(4299));
    assert_eq!(
        rendered_source(&long, FOLDER).expect("4,301 digits are no fault"),
        None
    );
    let mixed = "a%23&#98;%3F.py";
    assert_eq!(
        linked_source(mixed, FOLDER).expect("the destination is read"),
        Some(format!("{FOLDER}/a#b?.py"))
    );
}

/// When [`linked_source`] and [`rendered_source`] disagree on a definition's destination, the reader
/// records only the line number in `unread`. When the readings agree, the reader cites a tracked
/// file at the definition line or records an untracked path in `links`. A disagreement applies to
/// the entire line, including subsequent tracked and untracked links.
#[test]
fn a_line_whose_destination_the_two_readings_resolve_differently_is_unread() {
    let scratch = Scratch::new("citations-readings");
    let (notes, helper) = (
        format!("{FOLDER}/ notes.py"),
        format!("{FOLDER}/ helper.py"),
    );
    let files = [
        (notes.as_str(), ""),
        (helper.as_str(), ""),
        ("scripts/hit-gate.py", ""),
        ("scripts/gone.py", ""),
    ];
    let root = tree(&scratch, &files);
    tracked_tree::tracked_tree(&root);
    let tools = stand_ins(&scratch.0);
    let mut sources = built(&root, &tools);
    let cited = |path: &str, line: usize| {
        let found = BTreeMap::from([(path.to_owned(), (Text::from(path), vec![line]))]);
        let citations = Citations {
            found,
            ..Citations::default()
        };
        (vec![path.to_owned()], citations)
    };
    let untracked = |path: &str| {
        let citations = Citations {
            links: vec![path.to_owned()],
            ..Citations::default()
        };
        (Vec::new(), citations)
    };
    let unread = |line: usize| {
        let citations = Citations {
            unread: vec![line],
            ..Citations::default()
        };
        (Vec::new(), citations)
    };
    let mut read = |content: &str| {
        cited_readings(content, &[], FOLDER, &mut sources)
            .unwrap_or_else(|refusal| panic!("{content:?}: {refusal:?}"))
    };
    let rows = [
        ("&#1;&#32;notes.py", "&#32;notes.py", cited(&notes, 2)),
        (
            "&#000000032;helper.py",
            "&#00000032;helper.py",
            cited(&helper, 2),
        ),
        (
            "../../../absent/scripts/hit-gate&#000000046;py",
            "../../../absent/scripts/hit-gate&#46;py",
            untracked("absent/scripts/hit-gate.py"),
        ),
        (
            "../../../scripts/gone.p&#1;y",
            "../../../scripts/gone.p&#9;y",
            (Vec::new(), Citations::default()),
        ),
        (
            "https&#1;:guide%2Epy",
            "https&#9;:guide%2Epy",
            untracked(&format!("{FOLDER}/https\t:guide.py")),
        ),
    ];
    for (destination, control, expected) in rows {
        let content = format!("Read [r].\n\n[r]: {destination}\n");
        assert_eq!(read(&content), [unread(3)], "{destination:?}");
        let content = format!("Read [r].\n\n[r]: {control}\n");
        assert_eq!(read(&content), [expected], "{control:?}");
    }
    let others = "[a](../../../scripts/hit-gate.py) and [c](../../../absent/x.py).\n";
    assert_eq!(
        read(&format!("Read [b](&#1;&#32;notes.py), {others}")),
        [unread(1)]
    );
    let (loose, mut both) = cited("scripts/hit-gate.py", 0);
    both.links = vec!["absent/x.py".to_owned()];
    assert_eq!(read(&format!("Read {others}")), [(loose, both)]);
    let title = "\"[a](../../../scripts/hit-gate.py) and [c](../../../absent/x.py)\"";
    let differing = format!("[r]: &#1;&#32;notes.py {title}");
    let agreeing = format!("[r]: &#32;notes.py {title}");
    assert_eq!(read(&format!("Read [r].\n\n{differing}\n")), [unread(3)]);
    let (mut loose, mut all) = cited(&notes, 2);
    loose.push("scripts/hit-gate.py".to_owned());
    let gate = (Text::from("scripts/hit-gate.py"), vec![2]);
    all.found.insert("scripts/hit-gate.py".to_owned(), gate);
    all.links = vec!["absent/x.py".to_owned()];
    assert_eq!(read(&format!("Read [r].\n\n{agreeing}\n")), [(loose, all)]);
    let listing = source_files(&mut sources).expect("the tree lists");
    let seeded = || {
        (
            vec!["held".to_owned()],
            BTreeSet::from(["linked".to_owned()]),
        )
    };
    let (mut held, mut links) = seeded();
    let cut = linked(&differing, FOLDER, &listing, &mut held, &mut links).expect("no fault");
    assert_eq!((cut, held, links), (None, seeded().0, seeded().1));
    let (mut held, mut links) = seeded();
    let cut = linked(&agreeing, FOLDER, &listing, &mut held, &mut links).expect("no fault");
    assert_eq!(cut.as_deref(), Some("[r]:  \"[a]() and [c]()\""));
    assert_eq!(held, ["held", "scripts/hit-gate.py", notes.as_str()]);
    let both = ["absent/x.py", "linked"].map(str::to_owned);
    assert_eq!(links, BTreeSet::from(both));
    assert_eq!(starts(&tools.log), Vec::<String>::new());
}

#[test]
fn a_tab_inside_or_after_the_suffix_resolves_to_none_under_both_readings() {
    let rows = [
        ("scripts/gone.p&#9;y", None),
        ("scripts/gone.py&#9;", None),
        ("scripts/gone.p%09y", None),
        ("scripts/gone.py%09", None),
        ("scripts/gone&#9;.py", Some("scripts/gone\t.py")),
    ];
    for (destination, path) in rows {
        let path = path.map(|path| format!("{FOLDER}/{path}"));
        let prose = linked_source(destination, FOLDER).expect("the destination is read");
        let page = rendered_source(destination, FOLDER).expect("the destination is read");
        assert_eq!((&prose, &page), (&path, &path), "{destination:?}");
    }
}

fn bucket(name: &str, paths: &[&str]) -> BTreeMap<Text, Vec<Text>> {
    BTreeMap::from([(
        Text::from(name),
        paths.iter().map(|path| Text::from(*path)).collect(),
    )])
}

fn tool(path: &str) -> BTreeMap<Text, Vec<Text>> {
    bucket("tool.py", &[path])
}

/// A component of 350,000 bytes takes a pattern past the engine's default size limit. A listed path as
/// long matches it whole, and a path of the same length with other letters does not.
#[test]
fn a_citation_past_the_pattern_size_limit_names_the_path_it_spells() {
    let name = |letter: &str| letter.repeat(350_000);
    let exact = format!("scripts/{}/tool.py", name("d"));
    let other = format!("scripts/{}/tool.py", name("e"));
    assert_eq!(
        named_sources(&exact, &tool(&exact)),
        vec![Text::from(exact.as_str())]
    );
    assert_eq!(named_sources(&exact, &tool(&other)), Vec::<Text>::new());
    let wild = format!("scripts/.../{}/tool.py", name("d"));
    let deep = format!("scripts/x/{}/tool.py", name("d"));
    let near = format!("scripts/x/{}/tool.py", name("e"));
    assert_eq!(
        named_sources(&wild, &tool(&deep)),
        vec![Text::from(deep.as_str())]
    );
    assert_eq!(named_sources(&wild, &tool(&near)), Vec::<Text>::new());
    assert_eq!(
        named_sources(&wild, &tool("scripts/x/tool.py")),
        Vec::<Text>::new()
    );
}

/// The citation has 100,003 components: 100,000 `a` components followed by `x/a/tool.py`.
/// `named_sources` returns no path for an untracked file name, for a short listed path that no tail
/// spells, or for a listed path as long as the citation that no tail spells, and returns the listed
/// path the citation's last three components spell and one the last 50,003 spell. Each of the four
/// calls whose citation ends in the listed `tool.py` takes the one listed path four times: for the
/// whole citation from the root, for the citation below a lead, for the longest listed path, and
/// once for all the shorter tails.
/// Each such call walks the citation's components six times and one component more: twice for each
/// of the first two readings, once for the width of the whole citation ahead of the shorter tails,
/// and for the two offsets that bound the shorter tails. It builds the citation's literal text
/// twice. It compares a listed path from the root where the path is at least as long as the
/// citation, below a lead where the path is at least two bytes longer, and as a shorter tail where
/// the path is shorter. Each listed path here is at most as long as the citation, so it is compared
/// once, and the bytes charged stay within three times the citation's. The counts hold the work
/// charged inside `width`, `fits`, `named_sources` and `suffixed`. The last call takes a bucket of
/// 1,000 listed paths of eleven bytes, each a tail's length and none a tail: it takes each path
/// four times, walks the same count of components, and compares each path once.
#[test]
fn a_citation_of_many_components_reads_its_tails_in_linear_time() {
    let many = format!("{}x/a/tool.py", "a/".repeat(100_000));
    let (long, half) = (
        format!("{}x/a/tool.py", "b/".repeat(100_000)),
        format!("{}x/a/tool.py", "a/".repeat(50_000)),
    );
    let (found, work) = counted(|| {
        [
            named_sources(&many, &tool("scripts/tool.py")),
            named_sources(&many.replace("tool.py", "note.py"), &tool("x/a/tool.py")),
            named_sources(&many, &tool(&long)),
            named_sources(&many, &tool("x/a/tool.py")),
            named_sources(&many, &tool(&half)),
        ]
    });
    assert_eq!(
        found,
        [
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![Text::from("x/a/tool.py")],
            vec![Text::from(half.as_str())],
        ]
    );
    assert_eq!(work.paths, 4 * 4);
    let (parts, bytes) = (size(many.split('/').count()), size(many.len()));
    assert_eq!(work.walked, 4 * (6 * parts + 1));
    assert!(
        2 * 4 * bytes <= work.compared && work.compared <= 3 * 4 * bytes,
        "{work:?}"
    );
    let short: Vec<String> = (0..1_000).map(|at| format!("{at:03}/tool.py")).collect();
    let short: Vec<&str> = short.iter().map(String::as_str).collect();
    let (found, work) = counted(|| named_sources(&many, &bucket("tool.py", &short)));
    assert_eq!(found, Vec::<Text>::new());
    let expected = Work {
        paths: 4 * 1_000,
        walked: 6 * parts + 1,
        compared: 2 * bytes + 11 * 1_000,
        ..Work::default()
    };
    assert_eq!(work, expected);
}

/// The citation holds 100,000 components `a`, a component `...` and `x/tool.py`, and the two listed
/// paths are `x/tool.py` and `y/tool.py`. `named_sources` takes the width of the whole citation
/// three times, once in each of the first two readings and once ahead of the shorter tails, steps
/// over one component for each of the 100,000 tails that start ahead of the last `...`, each too long
/// for a listed path, and walks two components for each of the two offsets of the one tail behind
/// it. It takes the two listed paths four times: in each of the first two readings, once for the
/// longest of them, and once for the tail behind the `...`, with which it compares each.
#[test]
fn many_components_ahead_of_a_late_pattern_are_passed_over_in_linear_time() {
    let ahead = 100_000;
    let cite = format!("{}.../x/tool.py", "a/".repeat(ahead));
    let listed = bucket("tool.py", &["x/tool.py", "y/tool.py"]);
    let (found, work) = counted(|| named_sources(&cite, &listed));
    assert_eq!(found, vec![Text::from("x/tool.py")]);
    let parts = size(cite.split('/').count());
    let expected = Work {
        paths: 4 * 2,
        walked: 3 * parts + size(ahead) + 4,
        compared: 2 * 9,
        ..Work::default()
    };
    assert_eq!(work, expected);
}

/// The tail `scripts/.../tool.py` requires at least 17 bytes in a candidate path. `fits` takes the
/// four listed paths, walks the tail's three components for its width, and charges the bytes of the
/// three paths long enough to match, including `scriptt/a/tool.py`. For the literal tail
/// `scripts/a/tool.py` it walks the three components twice, for the width and for the literal text,
/// and charges the 17 bytes of that text and the bytes of the same three paths.
#[test]
fn fits_charges_the_bytes_of_each_path_long_enough_to_match() {
    let listed = bucket(
        "tool.py",
        &[
            "docs/tool.py",
            "scripts/a/tool.py",
            "scripts/bb/tool.py",
            "scriptt/a/tool.py",
        ],
    );
    let (found, work) = counted(|| named_sources("scripts/.../tool.py", &listed));
    assert_eq!(
        found,
        [
            Text::from("scripts/a/tool.py"),
            Text::from("scripts/bb/tool.py")
        ]
    );
    let expected = Work {
        paths: 4,
        walked: 3,
        compared: 17 + 18 + 17,
        ..Work::default()
    };
    assert_eq!(work, expected);
    let (found, work) = counted(|| named_sources("scripts/a/tool.py", &listed));
    assert_eq!(found, [Text::from("scripts/a/tool.py")]);
    let expected = Work {
        paths: 4,
        walked: 2 * 3,
        compared: 17 + 17 + 18 + 17,
        ..Work::default()
    };
    assert_eq!(work, expected);
}

/// Each of the 1,000 lines holds a tag and a comment. `untagged` searches each line, and the empty
/// text behind the last line feed, for its last comment closer, so the bytes searched are the
/// text's without its line feeds. Two searches of each line use the pattern with the comment
/// alternative: the one that finds the tag and the one that finds the comment. The two lines of the
/// second text are twelve bytes each, and the second alone holds a closer, so `untagged` removes
/// its entire comment, including the nested `<b>` tag.
#[test]
fn untagged_searches_each_line_for_its_last_comment_closer() {
    let lines = 1_000;
    let content = "a<b>c<!--x-->\n".repeat(lines);
    let (kept, work) = counted(|| untagged(&content));
    assert_eq!(kept, "ac\n".repeat(lines));
    let expected = Work {
        comments: 2 * size(lines),
        closers: size(lines) + 1,
        searched: size(content.len() - lines),
        ..Work::default()
    };
    assert_eq!(work, expected);
    let (kept, work) = counted(|| untagged("a<b>cdefghij\na<!--<b>-->c"));
    assert_eq!(kept, "acdefghij\nac");
    let expected = Work {
        comments: 1,
        closers: 2,
        searched: 2 * 12,
        ..Work::default()
    };
    assert_eq!(work, expected);
}

/// A literal tail read below `crates/` or `scripts/` takes a lead with no line feed; a component of a
/// wildcard tail matches its own bytes, a dot among them; a wildcard tail matches a listed path from
/// its first byte; and a tail behind a component `...` names a path from the root.
#[test]
fn each_branch_of_fits_reads_its_lead_its_escapes_and_its_start() {
    let found = |cite: &str, paths: &[&str]| {
        let name = cite.rsplit('/').next().expect("a split yields one part");
        named_sources(cite, &bucket(name, paths))
    };
    let one = |path: &str| vec![Text::from(path)];
    assert_eq!(
        found(
            "x/tool.py",
            &["scripts/a\nb/x/tool.py", "scripts/ab/x/tool.py"]
        ),
        one("scripts/ab/x/tool.py")
    );
    assert_eq!(
        found(
            "scripts/.../a.b/tool.py",
            &["scripts/q/a.b/tool.py", "scripts/q/axb/tool.py"]
        ),
        one("scripts/q/a.b/tool.py")
    );
    assert_eq!(
        found("scripts/.../b/tool.py", &["xscripts/q/b/tool.py"]),
        Vec::<Text>::new()
    );
    assert_eq!(
        found("scripts/.../b/tool.py", &["scripts/q/b/tool.py"]),
        one("scripts/q/b/tool.py")
    );
    assert_eq!(
        found("opt/.../scripts/readiness.py", &["scripts/readiness.py"]),
        one("scripts/readiness.py")
    );
}

/// The run of 100,000 copies of `<!--x>` holds no `-->`. A search uses a pattern with the comment
/// alternative three times: once in `untagged` and once for each order of `Tails`, each on a text
/// where a `-->` follows the run. Every other search uses a tag pattern, whose match ends at the
/// opener's own `>`. `Tails` tries one reading at an opener under the first order and two under the
/// second, and copies the one kept range behind the run, which it reaches in two reads of a tail:
/// the one at the first opener and the one that keeps text. The four searches for a text's last
/// comment closer in the first block are one of `named`, whose text holds a `<` and one line, one of
/// each call of `untagged`, and one of `hidden`, and each searches its whole text. There `hidden`
/// builds the line starts and reads each opener once, to its own `>`: one search finds that no
/// `-->` follows, and no reading holds a line end. In the second block `hidden` builds the line
/// starts and the `Stops` once. It reads the tag that holds the line feed twice and tests the tag's
/// own text of three bytes, which holds a `<`, with one more search for a last comment closer. It
/// reads each opener once more than `Tails` does.
#[test]
fn unclosed_comment_openers_are_read_in_linear_time() {
    let count = 100_000;
    let openers = "<!--x>".repeat(count);
    let texts = [
        format!("a.{openers}rs"),
        format!("a{openers}b"),
        format!("a{openers}-->b"),
        format!("See scripts/hit-gate.p{openers}\n"),
    ];
    let ((), work) = counted(|| {
        assert!(named(&texts[0]));
        assert_eq!(untagged(&texts[1]), "ab");
        assert_eq!(untagged(&texts[2]), "ab");
        let mut unread = BTreeSet::new();
        hidden(&texts[3], &[], &mut unread).expect("no decoding faults");
        assert!(unread.is_empty());
    });
    assert_eq!(
        work,
        Work {
            readings: size(count),
            comments: 1,
            closers: 4,
            searched: texts.iter().map(|text| size(text.len())).sum(),
            starts: 1,
            ..Work::default()
        }
    );
    let content = format!("See scripts/hit-gate.p<b\n>{openers}y\n");
    let mut unread = BTreeSet::new();
    let (read, work) = counted(|| hidden(&content, &[], &mut unread));
    read.expect("no decoding faults");
    assert_eq!(unread, BTreeSet::from([1]));
    let marks = size(count);
    let once = Work {
        readings: 4 * marks + 2,
        closers: 2,
        searched: size(content.len()) + 3,
        starts: 1,
        stops: 1,
        reads: 4,
        tails: 2,
        bytes: 2,
        ..Work::default()
    };
    assert_eq!(work, once);
    for (tried, readings) in [(1, READINGS[0]), (2, READINGS[1])] {
        let ((), work) = counted(|| assert_eq!(kept(&format!("a{openers}b"), 0, readings), "ab"));
        let open = Work {
            readings: tried * marks,
            stops: 1,
            reads: 2,
            tails: 1,
            bytes: 2,
            ..Work::default()
        };
        assert_eq!(work, open);
        let ((), work) =
            counted(|| assert_eq!(kept(&format!("a{openers}\n-->b"), 0, readings), "ab"));
        let closed = Work {
            readings: tried,
            comments: 1,
            stops: 1,
            reads: 2,
            tails: 1,
            bytes: 2,
            ..Work::default()
        };
        assert_eq!(work, closed);
    }
}

/// Each of the 20,000 repeated line pairs opens a tag on its first line and closes it on its second
/// ahead of a comment, and the last line of 1,000,000 bytes holds no `-->`. `hidden` holds the first
/// line unread, whose tag joins `p` and `y`. It reads each of the 20,001 tags twice at the tag's own
/// `<`, and the two readings end at one byte. One search for `-->` serves each comment, which takes
/// no reading. For each tag it tries three readings at
/// the comment behind it, one under the first order and two under the second, and builds two
/// suffixes of one byte from the text ahead of that comment; the comment's tail keeps nothing, and
/// each order reads it once. Three
/// searches for each tag use a pattern with the comment alternative: the first reading at the tag
/// and one of each order at the comment. `Work::closers` counts the calls
/// of `last_closer`: `hidden` makes one for the text, `named` makes one for each tag's own text of
/// three bytes, which holds a `<`, and each joined text is plain text, which
/// `named` tests as written. `hidden` builds the line starts and the `Stops` once for the call.
#[test]
fn many_comments_ahead_of_a_long_tail_are_read_in_linear_time() {
    let pairs = 20_000;
    let content = format!(
        "See scripts/hit-gate.p<b\n>y<!--x-->\n{}{}\n",
        "a<b\n>c<!--x-->\n".repeat(pairs),
        "z".repeat(1_000_000)
    );
    let mut unread = BTreeSet::new();
    let (read, work) = counted(|| hidden(&content, &[], &mut unread));
    read.expect("no decoding faults");
    assert_eq!(unread, BTreeSet::from([1]));
    let tags = size(pairs + 1);
    let expected = Work {
        readings: 5 * tags,
        comments: 3 * tags,
        closers: 1 + tags,
        searched: size(content.len()) + 3 * tags,
        starts: 1,
        stops: 1,
        reads: 2 * tags,
        bytes: 2 * tags,
        ..Work::default()
    };
    assert_eq!(work, expected);
}

/// `reread_in` returns the lines [`hidden`] leaves unread, read with a fresh search at every step.
/// It reads each `<`: a comment opener with a `-->` at four bytes behind it or later through the first
/// such `-->`, and any other `<` by [`SPANNING_AT`] over the text up to the next `<` and by
/// [`QUOTING_AT`]. For a reading that holds a line end on a line still unmarked, it reads the
/// reading's own text decoded with its line feeds dropped, and then, where the prefix on the line is
/// nonblank, each suffix from `continued`, which rescans the suffix in both reading orders. It tries
/// the distinct suffixes in code point order, or in the reverse of that order where `reversed` holds.
fn reread_in(content: &str, reversed: bool) -> Result<BTreeSet<usize>, Refusal> {
    let mut unread = BTreeSet::new();
    let starts: Vec<usize> = std::iter::once(0)
        .chain(line_ends(content).into_iter().map(|end| end.end))
        .collect();
    let last = content.rfind("-->");
    let marks: Vec<usize> = content.match_indices('<').map(|(at, _)| at).collect();
    for (index, &opened) in marks.iter().enumerate() {
        let behind = marks.get(index + 1).copied().unwrap_or(content.len());
        let shut = content[opened..]
            .starts_with("<!--")
            .then(|| content[opened + 4..].find("-->"))
            .flatten();
        let ends: Vec<usize> = match shut {
            Some(shut) => vec![opened + 4 + shut + 3],
            None => [
                SPANNING_AT.find(&content[opened..behind]),
                QUOTING_AT
                    .find(&content[opened..])
                    .filter(|found| found.as_str() != "<!--"),
            ]
            .into_iter()
            .flatten()
            .map(|found| opened + found.end())
            .collect(),
        };
        let at = starts.partition_point(|&start| start <= opened) - 1;
        for end in ends {
            if starts.get(at + 1).is_none_or(|&next| next > end) || unread.contains(&(at + 1)) {
                continue;
            }
            let before = &content[starts[at]..opened];
            if named(&decoded(&content[opened..end], false)?.replace('\n', "")) {
                unread.insert(at + 1);
                continue;
            }
            if strip_str(before).is_empty() {
                continue;
            }
            let afters: BTreeSet<String> = READINGS
                .into_iter()
                .map(|readings| continued(content, end, readings, last))
                .collect();
            let mut afters: Vec<String> = afters.into_iter().collect();
            if reversed {
                afters.reverse();
            }
            for after in afters {
                if strip_str(&after).is_empty() {
                    continue;
                }
                let joined = format!("{before}{after}");
                if named(&joined) || named(&decoded(&joined, true)?) {
                    unread.insert(at + 1);
                    break;
                }
            }
        }
    }
    Ok(unread)
}

/// `agrees` asserts, for both orders of the readings, that one [`Tails`] asked at each of `offsets`
/// in the supplied order and another asked in reverse order return what `continued` returns there,
/// so a tail linked to one read earlier and a tail read first both give the text of a fresh search.
/// It then runs [`hidden`] once, asserts that it gives the unread lines, or the fault, of
/// `reread_in` in code point order, and returns that result.
fn agrees(content: &str, offsets: &[usize]) -> Result<BTreeSet<usize>, Refusal> {
    let (last, stops) = (content.rfind("-->"), Stops::of(content));
    for readings in READINGS {
        let expected: Vec<String> = offsets
            .iter()
            .map(|&start| continued(content, start, readings, last))
            .collect();
        let mut forward = Tails::new(content, readings, last);
        for (&start, expected) in offsets.iter().zip(&expected) {
            assert_eq!(
                &forward.continued(&stops, start),
                expected,
                "{content:?} from {start}, in order"
            );
        }
        let mut backward = Tails::new(content, readings, last);
        for (&start, expected) in offsets.iter().zip(&expected).rev() {
            assert_eq!(
                &backward.continued(&stops, start),
                expected,
                "{content:?} from {start}, in reverse"
            );
        }
    }
    let mut unread = BTreeSet::new();
    let read = hidden(content, &[], &mut unread).map(|()| unread);
    assert_eq!(read, reread_in(content, false), "{content:?}");
    read
}

/// The offsets [`hidden`] resumes at, with the start of the text: for each `<`, the end of its
/// comment where it opens one that a `-->` closes, and else the end of each reading that matches
/// there.
fn resumes(content: &str) -> Vec<usize> {
    let last = content.rfind("-->");
    let mut ends = BTreeSet::from([0]);
    for (opened, _) in content.match_indices('<') {
        let shut = content[opened..]
            .starts_with("<!--")
            .then(|| content[opened + 4..].find("-->"))
            .flatten();
        match shut {
            Some(shut) => {
                ends.insert(opened + 4 + shut + 3);
            }
            None => ends.extend(
                [Reading::Spanning, Reading::Quoting]
                    .into_iter()
                    .filter_map(|reading| reading.at(content, opened, last))
                    .map(|length| opened + length),
            ),
        }
    }
    ends.into_iter().collect()
}

/// The two readings end the multiline tag with a quoted `>` at different bytes, and two adjacent
/// fragments can complete the path `scripts/hit-gate.py`.
const FRAGMENTS: [&str; 14] = [
    "<b\n>",
    "<!--x\n-->",
    "<i>",
    "<!--x-->",
    "<!--",
    "<b t=\">\"\n>",
    "<",
    "See scripts/hit-gate.p",
    "y",
    " ",
    "\n",
    "\r",
    "-->",
    "\"",
];

/// `sequences` returns each text of one to `most` of `fragments` in a row.
fn sequences(fragments: &[&str], most: u32) -> Vec<String> {
    let mut texts = Vec::new();
    for count in 1..=most {
        for mut pick in 0..fragments.len().pow(count) {
            let mut text = String::new();
            for _ in 0..count {
                text.push_str(fragments[pick % fragments.len()]);
                pick /= fragments.len();
            }
            texts.push(text);
        }
    }
    texts
}

/// 176 of the texts hold an unread line, and in 6,621 the order of the readings changes the suffix
/// kept from offset zero.
#[test]
fn tails_keep_from_every_offset_of_a_built_text_what_a_fresh_search_keeps() {
    let texts = sequences(&FRAGMENTS, 4);
    assert_eq!(texts.len(), 14 + 196 + 2744 + 38416);
    let (mut unread, mut read, mut differing) = (0, 0, 0);
    for content in &texts {
        let offsets: Vec<usize> = content
            .char_indices()
            .map(|(at, _)| at)
            .chain([content.len()])
            .collect();
        match agrees(content, &offsets) {
            Ok(lines) if lines.is_empty() => read += 1,
            Ok(_) => unread += 1,
            Err(fault) => panic!("{content:?}: {fault:?}"),
        }
        let [first, second] = READINGS.map(|readings| kept(content, 0, readings));
        differing += usize::from(first != second);
    }
    assert_eq!((unread, read, differing), (176, 41194, 6621));
}

/// A 4,301-digit decimal reference triggers a decoding fault.
#[test]
fn tails_and_a_fresh_search_give_one_fault_or_one_set_of_unread_lines() {
    let reference = format!("&#{}121;", "0".repeat(4298));
    let fragments = [
        "See scripts/hit-gate.p",
        "<b\n>",
        "<b t=\">\"\n>",
        "y",
        "\n",
        reference.as_str(),
    ];
    let texts = sequences(&fragments, 3);
    let (mut faults, mut lists) = (0, 0);
    for content in &texts {
        match agrees(content, &resumes(content)) {
            Ok(_) => lists += 1,
            Err(fault) => {
                assert_eq!(fault.kind(), Kind::Fault);
                faults += 1;
            }
        }
    }
    assert_eq!((faults, lists), (16, 242));
}

#[test]
fn tails_keep_over_each_recorded_text_what_a_fresh_search_keeps() {
    let body = text_of(Some(member("body"))).expect("the body is a text");
    let mut texts: Vec<String> = documents_support::rows(&VALUES)
        .iter()
        .map(|row| row.input.to_owned())
        .collect();
    for (name, lead) in [("cited", body), ("anchored", "")] {
        let Value::Array(rows) = member(name) else {
            panic!("the rows of {name} are an array");
        };
        texts.extend(rows.iter().map(|row| format!("{lead}{}", carried(row).0)));
    }
    texts.extend(documents_support::documents().map(|(_, document)| document.to_owned()));
    assert_eq!(texts.len(), 297 + 337 + 5 + 29);
    let mut marked = 0;
    for content in &texts {
        let read = agrees(content, &resumes(content));
        marked += usize::from(read.is_ok_and(|lines| !lines.is_empty()));
    }
    assert_eq!(marked, 41);
}

/// Each text contains exactly one multiline [`QUOTING`] match whose start differs from every
/// [`SPANNING`] match start: a tag inside a comment, a tag that ends where its comment ends, and a
/// tag whose quoted `<` starts the [`SPANNING`] match that ends where the tag ends. `hidden` reads
/// the `<` of that match for itself, and the text on both sides of the match names the source on
/// line 1. The tag inside a comment spans LF, CR, or CRLF because either character ends a line. A
/// check for LF misses the lone CR.
#[test]
fn a_quoting_match_at_a_start_of_its_own_is_read_at_its_own_mark() {
    for content in [
        "<!--See scripts/hit-gate.p<b\n>y-->",
        "<!--See scripts/hit-gate.p<\n-->y",
        "See scripts/hit-gate.p<a t=\"<\"\n>y\n",
        "<!--See scripts/hit-gate.p<b\r>y-->",
        "<!--See scripts/hit-gate.p<b\r\n>y-->",
    ] {
        let spanning = matched(content, &SPANNING, &SPANNING_TAG, content.rfind("-->"));
        let alone: Vec<_> = QUOTING
            .find_iter(content)
            .filter(|found| {
                found.as_str().contains(['\n', '\r'])
                    && spanning.iter().all(|range| range.start != found.start())
            })
            .collect();
        assert_eq!(alone.len(), 1, "{content:?}");
        assert_eq!(
            agrees(content, &resumes(content)),
            Ok(BTreeSet::from([1])),
            "{content:?}"
        );
    }
}

/// Each `orders` row holds a name, an input text, and two recorded outcomes for that text, with the
/// two suffixes of a tag over a line end tried in code point order and then in the reverse order.
/// An outcome is the five lists, or the name of the exception that the decoding of a decimal
/// reference of more than 4,300 digits raises. In the first two texts one suffix completes the name
/// of a source and the other completes such a reference, so the order decides the outcome, and the
/// naming suffix sorts first in one text and last in the other. In the third text the joined text
/// names a source as written and its decoding raises. In the fourth text the suffix that sorts first
/// names no source as written and its decoding raises, and the second names a source as written, so
/// the fault shows that the first suffix is decoded ahead of the second's reading as written. The
/// two suffixes of the fifth text and of the sixth share their first character and differ in their
/// second. `source_citations` gives the outcome of the code point order. For the reverse order the
/// case reads `reread_in`: a fault there is the recorded exception; unread lines equal to those of
/// the code point order give the recorded outcome of that order whole; and unread lines that differ
/// are the unread-line list in the recorded outcome, whose four other lists are empty. In each text
/// the opening line of the tag is the one line that names a source, and no line holds a local link,
/// so with that line unread the line scan behind `hidden` adds to none of the five lists.
#[test]
fn the_two_suffixes_are_tried_in_code_point_order_and_as_written_first() {
    let Value::Array(rows) = member("orders") else {
        panic!("the orders are an array");
    };
    assert_eq!(rows.len(), 6);
    let scratch = Scratch::new("citations-orders");
    let root = scratch_tree(&scratch);
    let tools = stand_ins(&scratch.0);
    let mut sources = built(&root, &tools);
    let (mut decided, mut faulted, mut shared) = (Vec::new(), Vec::new(), Vec::new());
    for row in rows {
        let Value::Array(parts) = row else {
            panic!("a row of orders is an array, not {row:?}");
        };
        let [name, content, sorted, reversed] = &parts[..] else {
            panic!("a row of orders holds a name, a text and two outcomes");
        };
        let content = text_of(Some(content)).expect("a row's input is a text");
        let read = agrees(content, &resumes(content));
        let outcome = match source_citations(content, &[], FOLDER, &mut sources) {
            Ok(citations) => listed_citations(citations),
            Err(fault) => {
                assert_eq!(fault.kind(), Kind::Fault, "{name:?}");
                assert_eq!(read.as_ref().err(), Some(&fault), "{name:?}");
                text("ValueError")
            }
        };
        assert_eq!(&outcome, sorted, "{name:?}");
        decided.push(sorted != reversed);
        faulted.push(outcome == text("ValueError"));
        assert_eq!(read.is_err(), outcome == text("ValueError"), "{name:?}");
        match reread_in(content, true) {
            Err(fault) => {
                assert_eq!(fault.kind(), Kind::Fault, "{name:?}");
                assert_eq!(reversed, &text("ValueError"), "{name:?}");
            }
            Ok(lines) if read.as_ref() == Ok(&lines) => assert_eq!(reversed, &outcome, "{name:?}"),
            Ok(lines) => {
                let marked = Citations {
                    unread: lines.into_iter().collect(),
                    ..Citations::default()
                };
                assert_eq!(reversed, &listed_citations(marked), "{name:?}");
            }
        }
        let [first, second] = READINGS.map(|readings| {
            let start = content.find("\n>").expect("a tag holds a line end") + 2;
            kept(content, start, readings)
        });
        shared.push(first != second && first.chars().next() == second.chars().next());
    }
    assert_eq!(decided, [true, true, false, true, true, true]);
    assert_eq!(faulted, [false, true, false, true, false, true]);
    assert_eq!(shared, [false, false, false, false, true, true]);
}

/// The counts of [`counted`]: the readings tried at a `<`, the searches with a pattern that holds the
/// comment alternative, the searches for a text's last comment closer and the bytes of the texts
/// they search, the lists of line starts and the
/// `Stops` built, the tails read and the tails copied into a suffix, the bytes of the suffixes
/// built, the listed paths taken, the components of a citation walked, and the bytes of the literal
/// texts built and of the listed paths compared or matched.
#[derive(Debug, Default, PartialEq, Eq)]
struct Work {
    readings: u64,
    comments: u64,
    closers: u64,
    searched: u64,
    starts: u64,
    stops: u64,
    reads: u64,
    tails: u64,
    bytes: u64,
    paths: u64,
    walked: u64,
    compared: u64,
}

impl Work {
    /// `read` returns the calling thread's counters.
    fn read() -> Self {
        Self {
            readings: MARKS_READ.get(),
            comments: COMMENT_SEARCHES.get(),
            closers: CLOSER_SEARCHES.get(),
            searched: CLOSER_BYTES.get(),
            starts: STARTS_BUILT.get(),
            stops: STOPS_BUILT.get(),
            reads: TAILS_READ.get(),
            tails: TAILS_COPIED.get(),
            bytes: TAIL_BYTES.get(),
            paths: PATHS_TAKEN.get(),
            walked: PARTS_WALKED.get(),
            compared: PATH_BYTES.get(),
        }
    }

    fn since(self, before: &Self) -> Self {
        Self {
            readings: self.readings - before.readings,
            comments: self.comments - before.comments,
            closers: self.closers - before.closers,
            searched: self.searched - before.searched,
            starts: self.starts - before.starts,
            stops: self.stops - before.stops,
            reads: self.reads - before.reads,
            tails: self.tails - before.tails,
            bytes: self.bytes - before.bytes,
            paths: self.paths - before.paths,
            walked: self.walked - before.walked,
            compared: self.compared - before.compared,
        }
    }
}

/// `counted` returns the result of `work` with the counts of the calling thread's work meanwhile.
fn counted<T>(work: impl FnOnce() -> T) -> (T, Work) {
    let before = Work::read();
    let result = work();
    (result, Work::read().since(&before))
}

fn size(count: usize) -> u64 {
    u64::try_from(count).expect("the count fits")
}

/// The marks of one logical line: tags that each hold a line end, with nothing between them in the
/// first text and an `x` ahead of each in the second.
///
/// Each order reads once every `<` behind the first tag that has a nonblank prefix: the second tag
/// of the first text, whose prefix is the `>` of the first, and the first tag of the second text.
/// Where nothing stands between the tags every suffix is empty, so `hidden` copies zero tails and
/// reads one tail for each suffix it asks for, the one at the next tag, which tells it that none
/// behind keeps text. Where
/// an `x` stands ahead of each tag, the suffix of tag `i` of `count` holds `count - 1 - i` bytes.
/// Each nonempty suffix starts with the `x` after tag `i` and takes one byte from each later
/// nonfinal tag's tail. `hidden` builds each suffix under both orders, so the suffix bytes are
/// `count * (count - 1)`. For the suffix of tag `i` it reads the tail at the next tag and, for each
/// of the `count - 2 - i` tails it copies, that tail and its successor, `(count - 1)` squared reads
/// under each order. Each call builds the line starts and the `Stops` once. It reads each tag twice
/// at the tag's own `<`, where the two readings end at one byte, and tests the tag's own text of two
/// bytes once, with one search for a last comment closer.
#[test]
fn hidden_reports_its_work_over_marks_that_each_hold_a_line_end() {
    const SHARES: [usize; 2] = [256, 128];
    let limit = usize::try_from(INPUT_LIMIT).expect("the limit fits a usize");
    for share in SHARES {
        for unit in ["<\n>", "x<\n>"] {
            let marks = limit / share / unit.len();
            let content = unit.repeat(marks);
            let mut unread = BTreeSet::new();
            let (read, work) = counted(|| hidden(&content, &[], &mut unread));
            read.expect("no decoding faults");
            assert!(unread.is_empty());
            let count = size(marks);
            let built = Work {
                closers: 1 + count,
                searched: size(content.len()) + 2 * count,
                starts: 1,
                stops: 1,
                ..Work::default()
            };
            let expected = if unit.starts_with('x') {
                Work {
                    readings: 2 * count + 2 * (count - 1),
                    reads: 2 * (count - 1) * (count - 1),
                    tails: (count - 1) * (count - 2),
                    bytes: count * (count - 1),
                    ..built
                }
            } else {
                Work {
                    readings: 2 * count + 2 * (count - 2),
                    reads: 2 * (count - 2),
                    ..built
                }
            };
            assert_eq!(work, expected, "{unit:?} repeated {marks} times");
        }
    }
}

fn number(number: usize) -> Value {
    Value::Integer(number.into())
}

fn strings_of(items: &[String]) -> Value {
    Value::Array(items.iter().map(|item| text(item)).collect())
}

/// The five lists a case reads: `first`, then the shared citations, the unread lines, the refusals of
/// unplaced files and the links that name no tracked file.
fn five(first: Value, citations: Citations) -> Value {
    Value::Array(vec![
        first,
        strings_of(&citations.shared),
        Value::Array(citations.unread.into_iter().map(number).collect()),
        texts(&citations.unplaced),
        strings_of(&citations.links),
    ])
}

fn scratch_tree(scratch: &Scratch) -> std::path::PathBuf {
    let Value::Object(files) = member("tree") else {
        panic!("the tree is an object");
    };
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, content)| {
            (
                path.to_str().expect("a tree path is UTF-8"),
                text_of(Some(content)).expect("a tree file holds text"),
            )
        })
        .collect();
    let root = tree(scratch, &files);
    tracked_tree::tracked_tree(&root);
    root
}

fn refusing(directory: &Path) -> StandIns {
    let tools = stand_ins(directory);
    let logged = shell_word(&tools.log);
    script(
        &directory.join("lister"),
        &format!("#!/bin/sh\necho lister >> {logged}\necho 'the lister did not run' >&2\nexit 1\n"),
    );
    tools
}

/// `two_fields` replaces the lister beside `tools` in `directory` with one that logs its start and
/// prints one row of two fields, which the frame reads as a fault.
fn two_fields(directory: &Path, tools: &StandIns) {
    let logged = shell_word(&tools.log);
    script(
        &directory.join("lister"),
        &format!("#!/bin/sh\necho lister >> {logged}\nprintf 'production\\tmodule\\n'\n"),
    );
}

/// `carried` returns the text, the anchored paths, whether the lister refuses, and the result of a row
/// of the values file's members `cited` and `anchored`.
fn carried(row: &Value) -> (&str, Vec<Text>, bool, &Value) {
    let Value::Array(parts) = row else {
        panic!("a carried row is an array, not {row:?}");
    };
    let [input, anchored, refuses, expected] = &parts[..] else {
        panic!("a carried row holds a text, the anchored paths, the lister's kind and a result");
    };
    let refuses = match refuses {
        Value::Bool(refuses) => *refuses,
        other => panic!("the lister's kind is a boolean, not {other:?}"),
    };
    let input = text_of(Some(input)).expect("a carried row's text is a text");
    (input, strings(anchored), refuses, expected)
}

#[test]
fn a_production_source_a_runbook_cites_by_path_is_anchored_by_its_entry() {
    let scratch = Scratch::new("citations-cited");
    let root = scratch_tree(&scratch);
    let (working, failing) = (scratch.0.join("working"), scratch.0.join("failing"));
    for directory in [&working, &failing] {
        fs::create_dir(directory).expect("the stand-ins' directory is made");
    }
    let (tools, refused) = (stand_ins(&working), refusing(&failing));
    let (mut sources, mut refusing_sources) = (built(&root, &tools), built(&root, &refused));
    let body = text_of(Some(member("body"))).expect("the body is a text");
    let Value::Array(rows) = member("cited") else {
        panic!("the cited rows are an array");
    };
    assert_eq!(rows.len(), 337);
    for row in rows {
        let (suffix, anchored, refuses, expected) = carried(row);
        let content = format!("{body}{suffix}");
        let sources = if refuses {
            &mut refusing_sources
        } else {
            &mut sources
        };
        let (loose, citations) = cited_sources(&content, &anchored, FOLDER, sources)
            .unwrap_or_else(|refusal| panic!("{content:?}: {refusal:?}"));
        assert_eq!(
            &five(strings_of(&loose), citations),
            expected,
            "{content:?} with {anchored:?}"
        );
    }
    assert!(starts(&tools.log).iter().all(|start| start != "python"));
    let refused_starts = starts(&refused.log);
    assert!(refused_starts.contains(&"lister".to_owned()));
    assert!(refused_starts.iter().all(|start| start != "python"));
}

/// Each row uses a separate start log so the case can attribute starts to that row. An anchored path
/// classifies the file as production code with an empty log; where the same text names an unanchored
/// file that needs placing, classification starts Cargo and then the lister.
#[test]
fn an_anchored_file_counts_as_production_without_the_module_tree() {
    let scratch = Scratch::new("citations-anchored");
    let root = scratch_tree(&scratch);
    let Value::Array(rows) = member("anchored") else {
        panic!("the anchored rows are an array");
    };
    assert_eq!(rows.len(), 5);
    let mut started = Vec::new();
    for (at, row) in rows.iter().enumerate() {
        let (input, anchored, refuses, expected) = carried(row);
        let directory = scratch.0.join(format!("tools-{at}"));
        fs::create_dir(&directory).expect("the stand-ins' directory is made");
        let tools = if refuses {
            refusing(&directory)
        } else {
            stand_ins(&directory)
        };
        let mut sources = built(&root, &tools);
        let found = source_citations(input, &anchored, FOLDER, &mut sources)
            .unwrap_or_else(|refusal| panic!("{input:?}: {refusal:?}"));
        assert_eq!(
            &listed_citations(found),
            expected,
            "{input:?} with {anchored:?}"
        );
        started.push(starts(&tools.log));
    }
    let lister = vec!["cargo".to_owned(), "lister".to_owned()];
    let walked: Vec<String> = ["cargo", "lister", "lister", "lister"]
        .map(str::to_owned)
        .into();
    assert_eq!(
        started,
        [Vec::new(), Vec::new(), Vec::new(), lister, walked]
    );
}

/// A decimal reference of 4,300 digits decodes and one of 4,301 faults: on a plain line, across a tag
/// over a line end where only the joined text holds the long reference, and on a line that `hidden`
/// already holds unread. A lister row of two fields is a fault, and a root that does not exist,
/// which Git cannot enter under any temporary directory, is a refusal of the listing; both reach
/// the caller. `store/dynamo.rs` names two files, and both are anchored, so
/// `source_citations` asks the lister about them only in its filter over several files. With the
/// working lister, `source_citations` resolves the citation; with the faulting lister, it returns
/// the filter's fault.
#[test]
fn each_fault_and_refusal_reaches_the_caller() {
    let scratch = Scratch::new("citations-faults");
    let root = scratch_tree(&scratch);
    let tools = stand_ins(&scratch.0);
    let mut sources = built(&root, &tools);
    let zeros = |count: usize| "0".repeat(count);
    let texts = |digits: usize| {
        [
            format!("See scripts/hit-gate.py &#{}46;\n", zeros(digits - 2)),
            format!(
                "See scripts/hit-gate.p&#{}<b\n>{}121;.\n",
                zeros(2200),
                zeros(digits - 2203)
            ),
            format!("&#{}46; See scripts/hit-gate.p<b\n>y.\n", zeros(digits - 2)),
        ]
    };
    let unread: Vec<Vec<usize>> = texts(4300)
        .iter()
        .map(|text| {
            source_citations(text, &[], FOLDER, &mut sources)
                .expect("4,300 digits decode")
                .unread
        })
        .collect();
    assert_eq!(unread, [Vec::new(), vec![1], vec![1]]);
    for text in texts(4301) {
        let fault =
            source_citations(&text, &[], FOLDER, &mut sources).expect_err("4,301 digits fault");
        assert_eq!(fault.kind(), Kind::Fault);
        let again =
            cited_sources(&text, &[], FOLDER, &mut sources).expect_err("4,301 digits fault");
        assert_eq!(again, fault);
    }
    let shared = "See `store/dynamo.rs`.\n";
    let both = [
        Text::from("crates/kestrike/src/storage/store/dynamo.rs"),
        Text::from("crates/kestrike/tests/storage/store/dynamo.rs"),
    ];
    let listing = source_files(&mut sources).expect("the tree lists");
    assert_eq!(named_sources("store/dynamo.rs", &listing), both);
    let read = source_citations(shared, &both, FOLDER, &mut sources)
        .expect("the working lister places the file");
    let expected = Citations {
        found: BTreeMap::from([("store/dynamo.rs".to_owned(), (both[0].clone(), vec![0]))]),
        ..Citations::default()
    };
    assert_eq!(read, expected);
    two_fields(&scratch.0, &tools);
    let cited = "See `crates/kestrike/src/storage/store/dynamo.rs`.\n";
    let mut faulting = built(&root, &tools);
    let fault = source_citations(cited, &[], FOLDER, &mut faulting).expect_err("two fields fault");
    assert_eq!(fault.kind(), Kind::Fault, "{fault:?}");
    let fault = cited_sources(cited, &[], FOLDER, &mut faulting).expect_err("two fields fault");
    assert_eq!(fault.kind(), Kind::Fault, "{fault:?}");
    let placed = Text::from("crates/kestrike/src/storage/store/dynamo.rs");
    let direct = production(&placed, &mut built(&root, &tools)).expect_err("two fields fault");
    for fault in [
        source_citations(shared, &both, FOLDER, &mut built(&root, &tools)).map(|_| ()),
        cited_sources(shared, &both, FOLDER, &mut built(&root, &tools)).map(|_| ()),
    ] {
        let fault = fault.expect_err("two fields fault");
        assert_eq!(
            (fault.kind(), fault.sentence()),
            (direct.kind(), direct.sentence())
        );
    }
    let unlisted = scratch.0.join("unlisted");
    let mut refusing = built(&unlisted, &tools);
    let refusal = cited_sources("x", &[], FOLDER, &mut refusing).expect_err("no listing");
    assert_eq!(refusal.kind(), Kind::Refused, "{refusal:?}");
    assert!(
        refusal
            .sentence()
            .to_string()
            .starts_with("the tracked files cannot be listed: git ls-files exited "),
        "{refusal:?}"
    );
    assert!(starts(&tools.log).iter().all(|start| start != "python"));
}

/// Each row of the member `tails` holds a name, the listed paths, a citation and the files it names.
/// Among the rows, two listed paths equal two tails of one citation, a listed path ends a citation
/// inside a component, a listed directory is named `...`, and a tail is as long as the longest
/// listed path or one byte longer.
#[test]
fn each_recorded_tail_names_the_recorded_files() {
    let Value::Array(rows) = member("tails") else {
        panic!("the tails are an array");
    };
    assert_eq!(rows.len(), 29);
    for row in rows {
        let Value::Array(parts) = row else {
            panic!("a row of tails is an array, not {row:?}");
        };
        let [name, listed, cite, expected] = &parts[..] else {
            panic!("a row of tails holds a name, a listing, a citation and a list");
        };
        let mut listing: BTreeMap<Text, Vec<Text>> = BTreeMap::new();
        for path in strings(listed) {
            let file = path
                .to_str()
                .and_then(|path| path.rsplit('/').next())
                .expect("a recorded path is UTF-8");
            listing.entry(Text::from(file)).or_default().push(path);
        }
        for paths in listing.values_mut() {
            paths.sort();
        }
        let cite = text_of(Some(cite)).expect("a citation is a text");
        assert_eq!(&texts(&named_sources(cite, &listing)), expected, "{name:?}");
    }
}

/// The surrogate that stands for the byte 0xff is one character that `...` matches, and a line feed is
/// none.
#[test]
fn a_wildcard_names_a_listed_path_that_is_no_utf8_and_passes_over_a_line_feed() {
    let odd = Text::from_os(OsStr::from_bytes(b"scripts/\xff/tool.py"));
    let listed = BTreeMap::from([(
        Text::from("tool.py"),
        vec![odd.clone(), Text::from("scripts/a\nb/tool.py")],
    )]);
    assert_eq!(named_sources("scripts/.../tool.py", &listed), vec![odd]);
}

#[test]
fn a_tracked_path_that_is_no_utf8_reaches_the_listing_and_the_module_tree() {
    let scratch = Scratch::new("citations-bytes");
    let root = scratch.0.join("tree");
    let odd = Path::new(OsStr::from_bytes(b"crates/\xff"));
    for (path, content) in [
        (odd.join("Cargo.toml"), "[package]\nname = \"odd\"\n"),
        (odd.join("src/lib.rs"), "mod placed;\n"),
        (odd.join("src/placed.rs"), ""),
        (odd.join("tool.py"), ""),
        (PathBuf::from("crates/a\nb/tool.py"), ""),
    ] {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the file's directory is made");
        fs::write(&path, content).expect("the file is written");
    }
    tracked_tree::tracked_tree(&root);
    let tools = stand_ins(&scratch.0);
    let mut sources = built(&root, &tools);
    let bytes = |path: &[u8]| Text::from_os(OsStr::from_bytes(path));
    let listing = source_files(&mut sources).expect("the tree lists");
    let mut python = vec![bytes(b"crates/\xff/tool.py"), bytes(b"crates/a\nb/tool.py")];
    python.sort();
    assert_eq!(listing.get(&Text::from("tool.py")), Some(&python));
    let placed = bytes(b"crates/\xff/src/placed.rs");
    assert_eq!(
        listing.get(&Text::from("placed.rs")),
        Some(&vec![placed.clone()])
    );
    assert_eq!(
        named_sources("crates/.../tool.py", &listing),
        vec![bytes(b"crates/\xff/tool.py")]
    );
    let judged = |path: &Text, sources: &mut Sources| {
        production(path, sources)
            .map_err(|refusal| (refusal.kind(), refusal.sentence().to_string()))
    };
    assert_eq!(
        judged(&bytes(b"crates/\xff/tool.py"), &mut sources),
        Ok(true)
    );
    assert_eq!(starts(&tools.log), Vec::<String>::new());
    assert_eq!(judged(&placed, &mut sources), Ok(true));
    assert_eq!(starts(&tools.log), ["cargo", "lister"]);
}

#[test]
fn a_stand_in_path_with_a_line_separator_is_refused() {
    let scratch = Scratch::new("citations-separator");
    let directory = scratch.0.join("a\u{2028}b");
    fs::create_dir(&directory).expect("the stand-ins' directory is made");
    let refused =
        std::panic::catch_unwind(|| stand_ins(&directory).log).expect_err("the path is refused");
    let message = refused
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| refused.downcast_ref::<String>().map(String::as_str));
    assert_eq!(message, Some("the stand-ins' paths need no escape"));
}

/// The paths a runbook's entry anchors in the carried rows: the first action alone, and the first with
/// the reader's.
const ANCHORED: [&[&str]; 2] = [
    &["scripts/readiness.py"],
    &["scripts/readiness.py", "scripts/hit-gate.py"],
];

/// The five lists of a text that cites no source and shares none: its `unread` lines and the `links`
/// that name no tracked file.
fn held_back(unread: &[usize], links: &[&str]) -> Value {
    let none = || Value::Array(Vec::new());
    Value::Array(vec![
        none(),
        none(),
        Value::Array(unread.iter().copied().map(number).collect()),
        none(),
        Value::Array(links.iter().map(|link| text(link)).collect()),
    ])
}

/// `suffixed` returns the outcome of [`cited_sources`] over the recorded body with `suffix` behind it
/// in the recorded tree, once for each list of [`ANCHORED`].
fn suffixed(sources: &mut Sources, suffix: &str) -> Vec<Value> {
    let body = text_of(Some(member("body"))).expect("the body is a text");
    let content = format!("{body}{suffix}");
    ANCHORED
        .iter()
        .map(|anchored| {
            let anchored: Vec<Text> = anchored.iter().copied().map(Text::from).collect();
            let (loose, citations) = cited_sources(&content, &anchored, FOLDER, sources)
                .unwrap_or_else(|refusal| panic!("{content:?}: {refusal:?}"));
            five(strings_of(&loose), citations)
        })
        .collect()
}

/// The page writes a tab, a line feed and a carriage return that a character reference spells into a
/// link's address as a percent escape, so each stays a character of the path and opens no scheme. A
/// space and a control character at the head are characters of the first component, as written too.
/// Each definition's destination therefore names a file that Git does not track, and the link goes to
/// `links`. The last row's label and title share one code span, which leaves the head of the
/// definition as written.
#[test]
fn a_destination_keeps_a_space_and_each_control_character_as_a_character_of_its_path() {
    let scratch = Scratch::new("citations-escaped");
    let root = scratch_tree(&scratch);
    let working = scratch.0.join("working");
    fs::create_dir(&working).expect("the stand-ins' directory is made");
    let tools = stand_ins(&working);
    let mut sources = built(&root, &tools);
    let rows = [
        (
            "Read [r].\n\n[r]: ../../../scripts/hit-gate&#9;.py\n",
            "scripts/hit-gate\t.py",
        ),
        (
            "Read [r].\n\n[r]: ../../../scripts/hit-gate&Tab;.py\n",
            "scripts/hit-gate\t.py",
        ),
        (
            "Read [r].\n\n[r]: ../../../scripts/hit-gate&#10;.py\n",
            "scripts/hit-gate\n.py",
        ),
        (
            "Read [r].\n\n[r]: ../../../scripts/hit-gate&#13;.py\n",
            "scripts/hit-gate\r.py",
        ),
        (
            "Read [r].\n\n[r]: https&#9;://example.com/scripts/hit-gates.py\n",
            "docs/runbooks/failover/https\t:/example.com/scripts/hit-gates.py",
        ),
        (
            "Read [r].\n\n[r]: &#32;../../../scripts/hit-gate.py\n",
            "docs/runbooks/scripts/hit-gate.py",
        ),
        (
            "Read [r].\n\n[r]: &#12;../../../scripts/hit-gate.py\n",
            "docs/runbooks/scripts/hit-gate.py",
        ),
        (
            "Read [r].\n\n[r]: \u{1}../../../scripts/hit-gate.py\n",
            "docs/runbooks/scripts/hit-gate.py",
        ),
        (
            "See [`r].\n\n[`r]: ../../../scripts/hit-gates.py \"`\"\n",
            "scripts/hit-gates.py",
        ),
    ];
    for (suffix, missing) in rows {
        for found in suffixed(&mut sources, suffix) {
            assert_eq!(found, held_back(&[], &[missing]), "{suffix:?}");
        }
    }
}

/// The page reads a definition ahead of the code spans of its line, so a backtick in the label that
/// pairs with one in the title or the fragment takes no `]:` out of the line. A span holds its `]:` as
/// code only behind an opening bracket of its own, and a bracket behind a backslash opens no label.
/// Each text's last line names a source file and holds such a `]:` where no definition opens the line,
/// so that line is unread and gives neither a citation nor a link.
#[test]
fn a_label_end_inside_a_code_span_counts_where_the_span_opens_no_bracket_ahead_of_it() {
    let scratch = Scratch::new("citations-unopened");
    let root = scratch_tree(&scratch);
    let working = scratch.0.join("working");
    fs::create_dir(&working).expect("the stand-ins' directory is made");
    let tools = stand_ins(&working);
    let mut sources = built(&root, &tools);
    let body = text_of(Some(member("body"))).expect("the body is a text");
    let rows = [
        "See [`r].\n\n1. > [`r]: ../../../scripts/hit-gates.py \"`\"\n",
        "See [`a\\]b].\n\n[`a\\]b]: ../../../scripts/hit-gates.py \"`\"\n",
        "See [`r].\n\n1. > [`r]: hit-gate.py \"`\"\n",
        "See [the\n`reader].\n\n[the\n`reader]: ../../../scripts/hit-gates.py \"`\"\n",
        "See [`r].\n\n1. > [`r]: ../../../scripts/hit-gates.py#`\n",
        "See [the\n`a\\[b].\n\n[the\n`a\\[b]: ../../../scripts/hit-gates.py \"`\"\n",
    ];
    for suffix in rows {
        let last = body.matches('\n').count() + suffix.matches('\n').count();
        for found in suffixed(&mut sources, suffix) {
            assert_eq!(found, held_back(&[last], &[]), "{suffix:?}");
        }
    }
}

/// Each text of the first list names `scripts/hit-gate.py` on a line that is read whole, and the
/// path is cited: the lines of a fenced block count as fenced; a span that opens behind the label of
/// a definition, or inside it behind a bracket of its own, is code; and the own text of a reading
/// that opens inside a code span is left untested, so two commands on two lines with a `<` in the
/// first and a `>` in the second are read.
///
/// Each text of the second list holds the stated lines unread. A tag or a comment that holds a line
/// end is read by its own text with its line feeds dropped, so an address in an `href` behind the
/// line end, or one with the line end inside it, marks the line the tag opens on. A definition whose
/// label opens a code span is read ahead of that span, so its destination in angle brackets leaves
/// the line unread. Where no line counts as fenced, a `<` and a `>` on a later line read as one tag
/// inside a fenced block too, and a line that a fence run leads continues the run of lines above it,
/// so a span behind it still stands behind the tag or the comment that opens the block. Each `<` is
/// read by itself, so one that opens no tag hides no tag behind it, and a line that a comment and a
/// tag inside it both open on is listed once.
#[test]
fn a_tag_over_a_line_end_is_read_by_its_own_text() {
    let scratch = Scratch::new("citations-own-text");
    let root = scratch_tree(&scratch);
    let tools = stand_ins(&scratch.0);
    let mut sources = built(&root, &tools);
    let gate = Text::from("scripts/hit-gate.py");
    for text in [
        "```\ncat < in.txt\npython3 scripts/hit-gate.py > out.txt\n```\n",
        "See [r].\n\n[r]: ../../../scripts/hit-gate.py `x]: <y>`\n",
        "See [a`[b].\n\n[a`[b]: <../../../scripts/hit-gate.py> \"t`\"\n",
        "Run `cmd < in.txt` and then\n`python3 scripts/hit-gate.py > out.txt`.\n",
    ] {
        let read = source_citations(text, &[], FOLDER, &mut sources).expect("the text is read");
        assert_eq!(read.unread, Vec::<usize>::new(), "{text:?}");
        assert!(
            read.found.values().any(|(path, _)| *path == gate),
            "{text:?}"
        );
    }
    for (text, lines) in [
        (
            "See <a\nhref=\"../../../scripts/hit-gate.p&#9;y\">the reader\n</a>.\n",
            &[1][..],
        ),
        (
            "See <a\nhref=\"../../../scripts/hit-gates.py\">the reader\n</a>.\n",
            &[1][..],
        ),
        (
            "See <a href=\"../../../scripts/hit-gate.p\ny\">the reader</a>.\n",
            &[1][..],
        ),
        ("<!--\nSee scripts/hit-gate.py.\n-->\n", &[1][..]),
        (
            "See [a`b].\n\n[a`b]: <../../../scripts/hit-gates.py> \"t`\"\n",
            &[3][..],
        ),
        (
            "<!-- note -->\n```\ncat < in.txt\npython3 scripts/hit-gate.py > out.txt\n```\n",
            &[3][..],
        ),
        (
            "<div>\n~~~\nSee `scripts/hit-<b>gate</b>.py`.\n</div>\n",
            &[3][..],
        ),
        (
            "<!--\n~~~\n--> See `scripts/hit-<b>gate</b>.py`.\n",
            &[3][..],
        ),
        (
            "See `foo\nbar `x <a title=\"` y\"\nhref=\"../../../scripts/hit-gates.py\">the reader</a>.\n",
            &[2, 3][..],
        ),
        (
            "Run `cat <in` and that's\nSee <a title=\">\"\nhref=\"../../../scripts/hit-gates.py\">the reader\n</a>'>.\n",
            &[2][..],
        ),
        (
            "Run `cat <in` it's <a title='>'\nhref=\"../../../scripts/hit-gates.py\">the reader\n</a>.\n",
            &[1][..],
        ),
        (
            "If a <b it's <a title='>'\nhref=\"../../../scripts/hit-gates.py\">the reader\n</a>.\n",
            &[1][..],
        ),
        (
            "See <a title=\"<!--\">it</a> and scripts/hit-gate.p<!--\n-->y.\n",
            &[1][..],
        ),
        ("<!-- <b\nscripts/hit-gate.py> -->\n", &[1][..]),
    ] {
        let read = source_citations(text, &[], FOLDER, &mut sources).expect("the text is read");
        assert_eq!(read.unread, lines, "{text:?}");
    }
}

/// A line is unread at least where either of two readings leaves it unread: the text with the
/// letter in each span's place, with a `<` inside a code span passed over, and the text with each
/// span's two sides joined, as the check read a line before a span was read as code. Every range
/// that the scan tested then is still tested, and a `<` inside a code span is tested by the text
/// ahead of it and behind it.
///
/// The first two texts are inputs of the script's own cases that the script reads, the first by the
/// letter and the second by passing over a `<` inside a code span. Each stands unread here, a
/// difference toward a refusal.
///
/// In every other text what the scan takes for a code span is no code on the page, or stands
/// beside what the page reads otherwise: a definition's destination or title, also inside a quote
/// and a list item, behind a label with an escaped bracket and behind a label over a line end; a
/// quote's paragraph behind a definition; two cells of a table row, with one backslash or two ahead
/// of the pipe, a surplus cell that the page drops, a pipe inside real inline code; a `<pre>` block
/// that a blank line does not end, with a tag, a link or a comment opener between two backticks,
/// behind a false opener in inline code and behind a block that closed on its own line; a label
/// that a definition elsewhere makes a link; and an anchor behind a leading span.
#[test]
fn a_line_is_read_only_where_both_readings_of_its_spans_read_it() {
    let scratch = Scratch::new("citations-both");
    let root = scratch_tree(&scratch);
    let tools = stand_ins(&scratch.0);
    let mut sources = built(&root, &tools);
    for (text, lines) in [
        ("Step [2]`x`: run scripts/hit-gate.py.\n", &[1][..]),
        ("See scripts/hit-gate.py and `a <b`\n> c\n", &[1][..]),
        ("See [r].\n\n[r]: ./x]`scripts/hit-gate.py`[z\n", &[3][..]),
        (
            "[r]: guide \"Step [2]`x`[scripts/hit-gate.py]\"\n",
            &[1][..],
        ),
        (
            "| One | Two |\n| --- | --- |\n| [a]` [z](../../../scripts/hit-gate.py) | `[b] |\n",
            &[3][..],
        ),
        (
            "| A | B |\n|---|---|\n| ]` | [go](scripts/hit-gate.py) `[ |\n",
            &[3][..],
        ),
        (
            "<pre>\n\n[a]`<a href=\"../../../scripts/hit-gate.py\">z</a>`[b]\n</pre>\n",
            &[3][..],
        ),
        (
            "<pre>\n\nSee `x.p<a href=\"../../../scripts/hit-gate.py\" title=\"`\"\n>y</a>\n</pre>\n",
            &[3][..],
        ),
        (
            "<pre>\n\nSee scripts/peak-rss.py and `<!-- scripts/hit-gate.py`\n--> done\n</pre>\n",
            &[3][..],
        ),
        ("<pre>\n\n` scripts/hit-<b `\n>gate.py\n</pre>\n", &[3][..]),
        (
            "<pre>\n\nSee scripts/hit-gate.py and `<a href=\"scripts/gone.py\"`\n>the script</a>\n</pre>\n",
            &[3][..],
        ),
        (
            "<pre>\n\nSee scripts/hit-gate.py and `a <b`\n> c\n</pre>\n",
            &[3][..],
        ),
        (
            "Step [2]`x`: run scripts/hit-gate.py.\n\n[2]: #note\n",
            &[1][..],
        ),
        (
            "1. > [r]: guide\n   > \"Step [2]`x`[scripts/hit-gate.py]\"\n",
            &[2][..],
        ),
        (
            "[r\\]]: guide\n\"Step [2]`x`[scripts/hit-gate.py]\"\n",
            &[2][..],
        ),
        (
            "> [r]: guide\n>\n> Step [2]`x`: run scripts/hit-gate.py.\n",
            &[3][..],
        ),
        (
            "> | A | B |\n> | --- | --- |\n> | Step [2]`x | y\\`: run scripts/hit-gate.py. |\n",
            &[3][..],
        ),
        (
            "> | A | B |\n> | --- | --- |\n> | one | two | Step [2]`x`: run scripts/hit-gate.py. |\n",
            &[3][..],
        ),
        (
            "Example `<!D`\n\n   <PrE>\n\nSee scripts/hit-gate.py and `a <b title=\"`\"\n> c</b>\n</PrE>\n",
            &[5][..],
        ),
        (
            "   <PrE>\n\nSee scripts/hit-gate.py and `a <b title=\"`\"\n> c</b>\n</PrE>\n",
            &[3][..],
        ),
        ("Step [2]`a|b`: run scripts/hit-gate.py.\n", &[1][..]),
        (
            "<pre></pre><pre>\n\nSee scripts/hit-gate.py and `a <b title=\"`\"\n> c</b>\n</PrE>\n",
            &[3][..],
        ),
        (
            "[a\nb]: guide\n\"Step [2]`x`[scripts/hit-gate.py]\"\n",
            &[3][..],
        ),
        ("Step [2]`a | b`: run scripts/hit-gate.py.\n", &[1][..]),
        (
            "`a`<a id=\"s\"></a> see scripts/hit-gate.py or `x|y`\n",
            &[1][..],
        ),
        (
            "| A | B |\n|---|---|\n| ]`\\\\| [go](scripts/hit-gate.py) `[ |\n",
            &[3][..],
        ),
    ] {
        let read = source_citations(text, &[], FOLDER, &mut sources).expect("the text is read");
        assert_eq!(read.unread, lines, "{text:?}");
    }
}

/// Three texts that both readings read and that are unread here, each a difference toward a refusal.
/// In the first two, the scan before a span was read as code searched the text for tags from left to
/// right, each search behind the last match, so it never tried the inner `<` of a comment or of a
/// quoted value as an opening offset; the reading with the letter passes over both. The scan here
/// tries each `<` inside a code span by the text ahead of it and behind it, which names the file.
/// In the third, the visible line handles fences only with its span's sides joined, so fence
/// handling is off, and the line inside the fence is then read with the stricter of its two texts,
/// which holds `]:`; the reading before never consulted that text inside a fence. That text has a
/// second reading, with fence handling, which passes; the first is the one unread.
#[test]
fn three_texts_that_both_readings_read_are_unread() {
    let scratch = Scratch::new("citations-beyond");
    let root = scratch_tree(&scratch);
    let tools = stand_ins(&scratch.0);
    let mut sources = built(&root, &tools);
    for (text, line) in [
        ("`<!-- scripts/hit-gate.py <!--`\n--> end\n", 1),
        ("See scripts/hit-gate.py and `<a t=\"<b\">`\n\"> c\n", 1),
        (
            "`a`<a id=\"s\"></a>\n~~~\nStep [2]`q`: run scripts/hit-gate.py.\n~~~\n",
            3,
        ),
    ] {
        let read = source_citations(text, &[], FOLDER, &mut sources).expect("the text is read");
        assert_eq!(read.unread, [line], "{text:?}");
    }
}

/// Where the visible lines handle fences with each span's two sides joined and not with the letter,
/// the text has two readings, and a caller holds its rule under each: the scan with every line read
/// as plain text, and the scan with fence handling, in which a line inside a fenced block gives the
/// citations of its literal text. The first line of each text holds a code span ahead of an anchor,
/// which leads the line only with the span taken out; in the fifth a quote marker, a list marker
/// and blanks stand around the span.
///
/// In the first five texts the literal text of the fenced line names a second file that the plain
/// reading loses: a fragment and a query of a link's destination, which the link's resolution
/// drops, and the `id` of a leading anchor, which is taken out ahead of the match. With
/// `scripts/hit-gate.py` anchored the plain reading passes, and the reading with fences cites the
/// second file with no anchor, as the check did before a span took the letter. The texts are those
/// of three judges and a reader, with a file of the cases' tree in the place of their second path.
///
/// The sixth text passes the reading with fences and is unread in the plain one, by the stricter
/// text of its fenced line. In the seventh the plain reading alone cites the file, by a path
/// spelled with emphasis marks: no reading refuses, and no credit of one is added to the other. The
/// last two pass both readings with the anchored file alone.
#[test]
fn a_text_whose_fence_gate_changed_with_the_letter_is_read_both_ways() {
    let scratch = Scratch::new("citations-fences");
    let root = scratch_tree(&scratch);
    let tools = stand_ins(&scratch.0);
    let mut sources = built(&root, &tools);
    let gate = "scripts/hit-gate.py";
    let anchored = [Text::from(gate)];
    let mut read = |text: &str| {
        let readings =
            cited_readings(text, &anchored, FOLDER, &mut sources).expect("the text is read");
        let [(plain_loose, plain), (fenced_loose, fenced)] = <[_; 2]>::try_from(readings)
            .unwrap_or_else(|readings| panic!("{text:?} has {} readings", readings.len()));
        let cited = |read: &Citations| -> Vec<String> { read.found.keys().cloned().collect() };
        (
            (plain_loose, plain.unread.clone(), cited(&plain)),
            (fenced_loose, fenced.unread.clone(), cited(&fenced)),
        )
    };
    let passes = |cites: &[&str]| {
        let cites: Vec<String> = cites.iter().map(|&cite| cite.to_owned()).collect();
        (Vec::<String>::new(), Vec::<usize>::new(), cites)
    };
    let second = "scripts/acceptance.py";
    for text in [
        "`x`<a id=\"t\"></a>\n~~~\n[go](../../../scripts/hit-gate.py#scripts/acceptance.py)\n~~~\n",
        "- `--dry-run` <a id=\"dry-run\"></a>\n~~~markdown\n[example]: ../../../scripts/hit-gate.py?compare=scripts/acceptance.py\n~~~\n",
        "`x`<a id=\"t\"></a>\n~~~\n<a id=\"scripts/acceptance.py\"></a> run scripts/hit-gate.py\n~~~\n",
        "> - `x` <a id=\"t\"></a>\n~~~\n[go](../../../scripts/hit-gate.py#scripts/acceptance.py)\n~~~\n",
    ] {
        let (plain, fenced) = read(text);
        assert_eq!(plain, passes(&[gate]), "{text:?}");
        let both = vec![second.to_owned(), gate.to_owned()];
        assert_eq!(
            fenced,
            (vec![second.to_owned()], Vec::new(), both),
            "{text:?}"
        );
    }
    let (plain, fenced) =
        read("`x`<a id=\"t\"></a>\n~~~\n<a id=\"scripts/acceptance.py\"></a>\n~~~\n");
    assert_eq!(plain, passes(&[]));
    assert_eq!(
        fenced,
        (vec![second.to_owned()], Vec::new(), vec![second.to_owned()])
    );
    let (plain, fenced) =
        read("`x`<a id=\"t\"></a>\n~~~\nStep [2]`x`: run scripts/hit-gate.py.\n~~~\n");
    assert_eq!(plain, (Vec::new(), vec![3], Vec::new()));
    assert_eq!(fenced, passes(&[gate]));
    let (plain, fenced) = read("`x`<a id=\"t\"></a>\n~~~\nscripts/hit-*gate*.py\n~~~\n");
    assert_eq!(plain, passes(&[gate]));
    assert_eq!(fenced, passes(&[]));
    for text in [
        "`x`<a id=\"t\"></a>\n~~~\npython3 scripts/hit-gate.py --check\n~~~\n",
        "`x`<a id=\"t\"></a>\n~~~\n[go](../../../scripts/hit-gate.py)\n~~~\n",
    ] {
        let (plain, fenced) = read(text);
        assert_eq!(plain, passes(&[gate]), "{text:?}");
        assert_eq!(fenced, passes(&[gate]), "{text:?}");
    }
    let one = cited_readings(
        "See scripts/hit-gate.py.\n",
        &anchored,
        FOLDER,
        &mut sources,
    );
    assert_eq!(one.expect("the text is read").len(), 1);
}

/// Two texts that both readings read, so they are read: a comment that opens between two
/// backticks in a `<pre>` block and holds a path on its next line, and a line with a `<` and a pipe
/// in a code span above a quote line. On the page the first path stands inside a comment. The check
/// before a span was read as code credited it as well, since it made no test of a tag's own text,
/// and the reading with the letter passes over the `<`.
#[test]
fn a_line_that_both_readings_read_is_read() {
    let scratch = Scratch::new("citations-read");
    let root = scratch_tree(&scratch);
    let tools = stand_ins(&scratch.0);
    let mut sources = built(&root, &tools);
    let gate = Text::from("scripts/hit-gate.py");
    for text in [
        "<pre>\n\nRun `<!--`\nscripts/hit-gate.py\n-->\n</pre>\n",
        "Run `sort <in | uniq` and scripts/hit-gate.py as the next step\n> a quoted note\n",
    ] {
        let read = source_citations(text, &[], FOLDER, &mut sources).expect("the text is read");
        assert_eq!(read.unread, Vec::<usize>::new(), "{text:?}");
        assert!(
            read.found.values().any(|(path, _)| *path == gate),
            "{text:?}"
        );
    }
}

/// The suffix scan of a tag reads a `<` inside a code span as a tag. In each text the tag that opens
/// on line 1 holds a line end, and its suffix runs through a `<` inside a code span of a later line
/// to that tag's `>`, so the suffix keeps a backtick and the `y`, which complete the name of a
/// source file behind the prefix. Line 1 is unread.
#[test]
fn the_suffix_of_a_tag_reads_a_mark_inside_a_code_span_as_a_tag() {
    let scratch = Scratch::new("citations-suffix");
    let root = scratch_tree(&scratch);
    let tools = stand_ins(&scratch.0);
    let mut sources = built(&root, &tools);
    for text in [
        "See ./x.p<b\n\n>`<i`>y",
        "scripts/hit-gate.p<a\n\n>`<b`\n>y\n",
    ] {
        let read = source_citations(text, &[], FOLDER, &mut sources).expect("the text is read");
        assert_eq!(read.unread, [1], "{text:?}");
    }
}

/// An inline link whose destination names `scripts/missing.py` once the prose decoder drops its
/// character reference. The page writes the reference into the address as `%01`, so the link
/// resolves to another file.
const HIDDEN: &str = "[r](../../../scripts/missing.p&#1;y)";

const THREE: &str = "| A | B | C |\n| --- | --- | --- |\n";

/// `Outcome` is what [`cited_readings`] returns for a text with one reading.
type Outcome = Vec<(Vec<String>, Citations)>;

/// The outcome of a text that cites `scripts/missing.py` on the zero-based `line` and holds every
/// line read.
fn credited(line: usize) -> Outcome {
    let path = "scripts/missing.py";
    let found = BTreeMap::from([(path.to_owned(), (Text::from(path), vec![line]))]);
    let citations = Citations {
        found,
        ..Citations::default()
    };
    vec![(vec![path.to_owned()], citations)]
}

/// The outcome of a text whose one-based `line` is unread and which gives no citation and no link.
fn unread_alone(line: usize) -> Outcome {
    let citations = Citations {
        unread: vec![line],
        ..Citations::default()
    };
    vec![(Vec::new(), citations)]
}

/// `read_beside` returns what [`cited_readings`] gives for each text, read from [`FOLDER`] with no
/// anchored path in a made tree that tracks `scripts/missing.py` alone. A Python file is production
/// by its path, so no stand-in starts, which `read_beside` asserts from the start log.
fn read_beside(label: &str, texts: &[String]) -> Vec<Outcome> {
    let scratch = Scratch::new(label);
    let root = tree(&scratch, &[("scripts/missing.py", "")]);
    tracked_tree::tracked_tree(&root);
    let tools = stand_ins(&scratch.0);
    let mut sources = built(&root, &tools);
    let outcomes = texts
        .iter()
        .map(|text| {
            cited_readings(text, &[], FOLDER, &mut sources)
                .unwrap_or_else(|refusal| panic!("{text:?}: {refusal:?}"))
        })
        .collect();
    assert_eq!(starts(&tools.log), Vec::<String>::new());
    outcomes
}

/// The page splits a table's row into its cells ahead of the code spans, so a backtick in one cell
/// and a backtick in a later cell close no span. A link between the backticks stays live if the
/// page retains its cell. The span scan pairs the two backticks and hides the link, so [`crossed`]
/// leaves the row unread. The test expects `Citations::unread` to contain only the row's one-based
/// line number, with no citation and no link. The row remains unread even when the page and the
/// prose decoder resolve the destination alike, and when the page drops the link's cell as surplus
/// to the header's count.
#[test]
fn a_table_row_with_a_link_inside_a_span_that_crosses_a_cell_is_unread() {
    let six = "| A | B | C | D | E | F |\n| --- | --- | --- | --- | --- | --- |\n";
    let four = "| A | B | C | D |\n| --- | --- | --- | --- |\n";
    let rows = [
        (
            "a tracked name behind the decoder",
            format!("{THREE}| ` | {HIDDEN} | ` |\n"),
            3,
        ),
        (
            "an untracked destination",
            format!("{THREE}| ` | [r](../../../scripts/absent.p&#1;y) | ` |\n"),
            3,
        ),
        (
            "two crossing spans, the link in the second",
            format!("{six}| ` | a | ` | ` | {HIDDEN} | ` |\n"),
            3,
        ),
        (
            "a destination both readings resolve alike",
            format!("{THREE}| ` | [r](../../../scripts/missing.py) | ` |\n"),
            3,
        ),
        (
            "a surplus cell of a table of one column",
            format!("| A |\n| --- |\n| ` | {HIDDEN} | ` |\n"),
            3,
        ),
        (
            "a table with no outer separators",
            format!("A | B | C\n--- | --- | ---\n` | {HIDDEN} | `\n"),
            3,
        ),
        (
            "a row behind three spaces",
            format!("{THREE}   | ` | {HIDDEN} | ` |\n"),
            3,
        ),
        (
            "a row below a row of one cell",
            format!("{THREE}plain words\n| ` | {HIDDEN} | ` |\n"),
            4,
        ),
        (
            "one separator escaped and one plain",
            format!("{THREE}| ` \\| {HIDDEN} | ` |\n"),
            3,
        ),
        (
            "the header row",
            format!("| ` | {HIDDEN} | ` |\n| --- | --- | --- |\n"),
            1,
        ),
        (
            "two backslashes ahead of the closing bracket",
            format!("{THREE}| ` | [r\\\\](../../../scripts/missing.p&#1;y) | ` |\n"),
            3,
        ),
        (
            "a table below a fence with an indented tag in its body",
            format!("```\n  <b>\n```\n\n{THREE}| ` | {HIDDEN} | ` |\n"),
            7,
        ),
        (
            "the link in the cell where the crossing span closes",
            format!("{THREE}| ` | {HIDDEN} ` | c |\n"),
            3,
        ),
        (
            "an untracked link in a later cell",
            format!("{four}| ` | {HIDDEN} | ` | [u](../../../scripts/absent.py) |\n"),
            3,
        ),
        (
            "a table below a fenced block",
            format!("```\ncode\n```\n\n{THREE}| ` | {HIDDEN} | ` |\n"),
            7,
        ),
        (
            "a row below a row of two hyphens",
            format!("{THREE}--\n| ` | {HIDDEN} | ` |\n"),
            4,
        ),
        (
            "a row below a row led by a footnote reference",
            format!("{THREE}[^n] x\n| ` | {HIDDEN} | ` |\n"),
            4,
        ),
        (
            "a row below a row of a form feed",
            format!("{THREE}\x0c\n| ` | {HIDDEN} | ` |\n"),
            4,
        ),
        (
            "a delimiter row padded with a vertical tab and a form feed",
            format!("| A | B | C |\n|\x0b---\x0c| --- | --- |\n| ` | {HIDDEN} | ` |\n"),
            3,
        ),
    ];
    let texts: Vec<String> = rows.iter().map(|(_, text, _)| text.clone()).collect();
    let outcomes = read_beside("citations-crossed", &texts);
    for ((name, text, line), outcome) in rows.iter().zip(outcomes) {
        assert_eq!(outcome, unread_alone(*line), "{name}: {text:?}");
    }
}

/// The reader accepts a table row when each code span that contains `](` preceded by an even
/// number of backslashes stays within one cell. The reader also accepts lines outside the rows
/// [`table_rows`] returns. The second text's span crosses cells but contains no link, so the span
/// scan yields no citations. For each other text, the reader cites the file its decoded text or
/// its link names on the stated zero-based line, with every line read.
#[test]
fn a_span_inside_one_cell_or_outside_a_table_row_is_read() {
    let nothing = || vec![(Vec::new(), Citations::default())];
    let four = "| A | B | C | D |\n| --- | --- | --- | --- |\n";
    let rows = [
        (
            "the link in a code span of one cell",
            format!("{THREE}| a | `{HIDDEN}` | c |\n"),
            credited(2),
        ),
        (
            "a crossing span with no link",
            "| a | b |\n| --- | --- |\n| x ` y | scripts/hit-<b>gate</b>.py | v ` w |\n".to_owned(),
            nothing(),
        ),
        (
            "a crossing span with no link ahead of a link in a span of one cell",
            format!("{four}| ` | a | ` | `{HIDDEN}` |\n"),
            credited(2),
        ),
        (
            "a code span in one cell and a link in another",
            format!("{THREE}| `cmd` | [r](../../../scripts/missing.py) | c |\n"),
            credited(2),
        ),
        (
            "a link in a span of one cell behind a crossing span that shifts its pairing",
            format!("{THREE}| ` | ` x `{HIDDEN}` | c |\n"),
            credited(2),
        ),
        (
            "three backslashes ahead of the closing bracket",
            format!("{THREE}| ` | [r\\\\\\](../../../scripts/missing.p&#1;y) | ` |\n"),
            credited(2),
        ),
        (
            "each separator escaped",
            format!("{THREE}| ` \\| {HIDDEN} \\| ` | b | c |\n"),
            credited(2),
        ),
        (
            "two backslashes ahead of each separator",
            format!("{THREE}| ` \\\\| {HIDDEN} \\\\| ` | b | c |\n"),
            credited(2),
        ),
        (
            "a backslash ahead of the closing bracket",
            format!("{THREE}| ` | [r\\](../../../scripts/missing.p&#1;y) | ` |\n"),
            credited(2),
        ),
        (
            "a prose line with the link inside the span",
            format!("Run `a | b {HIDDEN} | c` now.\n"),
            credited(0),
        ),
        (
            "a prose line with a link behind the span",
            "Run `a | b` and read [r](../../../scripts/missing.py).\n".to_owned(),
            credited(0),
        ),
        (
            "no delimiter row",
            format!("| ` | {HIDDEN} | ` |\n"),
            credited(0),
        ),
        (
            "a delimiter row of another count",
            format!("| A | B |\n| --- | --- | --- |\n| ` | {HIDDEN} | ` |\n"),
            credited(2),
        ),
        (
            "a line below a blank line",
            format!("{THREE}| x | y | z |\n\n| ` | {HIDDEN} | ` |\n"),
            credited(4),
        ),
        (
            "a line behind four spaces",
            format!("{THREE}    | ` | {HIDDEN} | ` |\n"),
            credited(2),
        ),
        (
            "a line below a list item",
            format!("{THREE}- item\n| ` | {HIDDEN} | ` |\n"),
            credited(3),
        ),
        (
            "a line below a line of one separator",
            format!("{THREE}|\n| ` | {HIDDEN} | ` |\n"),
            credited(3),
        ),
        (
            "a header that continues a quote's paragraph",
            format!("> words\n{THREE}| ` | {HIDDEN} | ` |\n"),
            credited(3),
        ),
        (
            "a raw HTML block",
            format!("<pre>\n\n{THREE}| ` | {HIDDEN} | ` |\n</pre>\n"),
            credited(4),
        ),
        (
            "a fenced block",
            format!("```\n\n{THREE}| ` | {HIDDEN} | ` |\n```\n"),
            credited(4),
        ),
        (
            "a fenced block of a text with a comment",
            format!("<!-- c -->\n\n```\n\n{THREE}| ` | {HIDDEN} | ` |\n```\n"),
            credited(6),
        ),
    ];
    let texts: Vec<String> = rows.iter().map(|(_, text, _)| text.clone()).collect();
    let outcomes = read_beside("citations-uncrossed", &texts);
    for ((name, text, expected), outcome) in rows.iter().zip(outcomes) {
        assert_eq!(&outcome, expected, "{name}: {text:?}");
    }
}

/// [`table_rows`] opens a table at a header that starts at its line's first byte, first in the text
/// or below a blank line, and ends it at a line that starts with `<`. On the page the last line of
/// each text is a row of a table that this scan passes over, so the line is read and cites the file
/// its decoded text names on the stated zero-based line.
#[test]
fn a_row_of_a_table_that_the_scan_passes_over_is_read() {
    let row = format!("| ` | {HIDDEN} | ` |\n");
    let rows = [
        (
            "a table inside a block quote",
            format!("> | A | B | C |\n> | --- | --- | --- |\n> {row}"),
            2,
        ),
        (
            "a table inside a list item",
            format!("- | A | B | C |\n  | --- | --- | --- |\n  {row}"),
            2,
        ),
        (
            "a header that continues a paragraph",
            format!("Words.\n{THREE}{row}"),
            3,
        ),
        (
            "a header below a heading",
            format!("# Title\n{THREE}{row}"),
            3,
        ),
        (
            "a header below a fenced block",
            format!("```\ncode\n```\n{THREE}{row}"),
            5,
        ),
        (
            "a header behind a space",
            format!(" | A | B | C |\n| --- | --- | --- |\n{row}"),
            2,
        ),
        (
            "a row below a row led by an anchor",
            format!("{THREE}<a id=\"s\"></a> x | y | z\n{row}"),
            3,
        ),
    ];
    let texts: Vec<String> = rows.iter().map(|(_, text, _)| text.clone()).collect();
    let outcomes = read_beside("citations-passed-over", &texts);
    for ((name, text, line), outcome) in rows.iter().zip(outcomes) {
        assert_eq!(outcome, credited(*line), "{name}: {text:?}");
    }
}

/// Each reader of the span scan takes a span that crosses a table's cells as it takes a span of one
/// cell. [`unopened_ahead`] finds a label end inside the crossing span, so the row is unread.
/// [`linked`] passes over a link that starts inside the crossing span: it returns the row as
/// written and preserves `held` and `links`. The text with the crossing span's two sides joined
/// holds `][`, so the first of the last three texts is unread with no link in its span. The tag
/// that opens inside the second text's crossing span and closes on the next line contributes the
/// file citation from its `title` attribute. The third text has two readings, and its row is
/// unread in each.
#[test]
fn each_reader_of_the_span_scan_takes_a_span_across_cells_as_code() {
    let labelled = "| ` | b]: c | ` | scripts/missing.py |";
    assert!(unopened_ahead(labelled, labelled.len()));
    let texts = [format!("{THREE}{labelled}\n")];
    let outcomes = read_beside("citations-crossing-readers", &texts);
    assert_eq!(outcomes, [unread_alone(3)]);
    let row = "| ` | [r](../../../scripts/missing.py) | ` |";
    let listing = bucket("missing.py", &["scripts/missing.py"]);
    let seeded = || {
        (
            vec!["held".to_owned()],
            BTreeSet::from(["linked".to_owned()]),
        )
    };
    let (mut held, mut links) = seeded();
    let cut = linked(row, FOLDER, &listing, &mut held, &mut links).expect("no fault");
    assert_eq!(
        (cut.as_deref(), held, links),
        (Some(row), seeded().0, seeded().1)
    );
    let outside = "| a | [r](../../../scripts/missing.py) | c |";
    let (mut held, mut links) = seeded();
    let cut = linked(outside, FOLDER, &listing, &mut held, &mut links).expect("no fault");
    assert_eq!(cut.as_deref(), Some("| a | [r]() | c |"));
    assert_eq!(held, ["held", "scripts/missing.py"]);
    assert_eq!(links, seeded().1);
    let texts = [
        format!("{THREE}| [a]` scripts/missing.py | `[b] |\n"),
        format!("{THREE}| ` | <a title=\"scripts/missing.py | ` |\n\">x</a> |\n"),
        format!("`x`<a id=\"t\"></a>\n~~~\ncode\n~~~\n\n{THREE}| ` | {HIDDEN} | ` |\n"),
    ];
    let outcomes = read_beside("citations-crossing-gates", &texts);
    assert_eq!(outcomes[0], unread_alone(3));
    assert_eq!(outcomes[1], credited(2));
    let both: Outcome = unread_alone(8).into_iter().chain(unread_alone(8)).collect();
    assert_eq!(outcomes[2], both);
}

/// [`table_rows`] returns a table's header line and the lines below its delimiter row through the
/// last line before an interruption. The expected values are zero-based line indices. In the
/// interruption
/// cases, the candidate line stands between two lines `r` below one table: the first `r` is the
/// only row where the candidate interrupts the table; otherwise all three lines are rows. Each raw
/// HTML block of the last list holds a table's lines between a blank line and its closer, and the
/// one row is the `r` of the table below the block.
#[test]
fn the_table_scan_takes_the_rows_below_a_header_and_its_delimiter_row() {
    let rows = |text: &str| -> Vec<usize> { table_rows(text).into_iter().collect() };
    let wide = |cells: usize| format!("{}|\n{}|\n", "|a".repeat(cells), "|-".repeat(cells));
    for (text, expected) in [
        (format!("{THREE}r\nr\n"), &[0, 2, 3][..]),
        (format!("{THREE}r"), &[0, 2][..]),
        (THREE.to_owned(), &[0][..]),
        (format!("words\n\n{THREE}r\n"), &[2, 4][..]),
        (format!("words\n \t\n{THREE}r\n"), &[2, 4][..]),
        (format!("words\n{THREE}r\n"), &[][..]),
        (format!("words\n\x0c\n{THREE}r\n"), &[][..]),
        (format!(" {THREE}r\n"), &[][..]),
        (
            "| A | B | C |\r\n| --- | --- | --- |\r\nr\r\n".to_owned(),
            &[0, 2][..],
        ),
        ("| A | B | C |\n|:-|-:|:-:|\nr\n".to_owned(), &[0, 2][..]),
        (
            "| A | B | C |\n   | - | - | - |  \t\nr\n".to_owned(),
            &[0, 2][..],
        ),
        (
            "| A | B | C |\n|\x0b-\x0c|\x0c-\x0b| - |\x0b\nr\n".to_owned(),
            &[0, 2][..],
        ),
        ("| A | B | C |\n    | - | - | - |\nr\n".to_owned(), &[][..]),
        ("| A | B | C |\n \t| - | - | - |\nr\n".to_owned(), &[][..]),
        ("| A | B | C |\n| - | - |\nr\n".to_owned(), &[][..]),
        ("| A | B | C |\n| - |  | - |\nr\n".to_owned(), &[][..]),
        ("| A | B | C | |\n| - | - | - |\nr\n".to_owned(), &[][..]),
        ("| A \\| B | C |\n| - | - |\nr\n".to_owned(), &[0, 2][..]),
        ("| A \\| B | C |\n| - | - | - |\nr\n".to_owned(), &[][..]),
        ("A | B | C\n-|-|-\nr\n".to_owned(), &[0, 2][..]),
        ("A | B | C\n- | - | -\nr\n".to_owned(), &[][..]),
        ("A\n:--\nr\n".to_owned(), &[0, 2][..]),
        ("A\n---\nr\n".to_owned(), &[][..]),
        ("A\n--\nr\n".to_owned(), &[][..]),
        ("- A | B | C\n- | - | -\nr\n".to_owned(), &[][..]),
        ("# A | B | C\n--- | --- | ---\nr\n".to_owned(), &[][..]),
        (format!("```\n\n{THREE}r\n```\n"), &[][..]),
        (format!("<!--\n\n{THREE}r\n-->\n"), &[][..]),
        (format!("<pre>x</pre>\n\n{THREE}r\n"), &[2, 4][..]),
        (format!("<pre>\n</style>\n\n{THREE}r\n"), &[3, 5][..]),
        (format!("<pre>\n</\u{17f}tyle>\n\n{THREE}r\n"), &[][..]),
        (format!("<\u{17f}cript>\n\n{THREE}r\n"), &[2, 4][..]),
        (format!("<pre\x0c\n\n{THREE}r\n"), &[][..]),
        (format!("<pre\x0b\n\n{THREE}r\n"), &[][..]),
        (format!("words <pre>\n\n{THREE}r\n"), &[2, 4][..]),
        (format!("<!x\n\n{THREE}r\n"), &[2, 4][..]),
        (format!("<![cdata[\n\n{THREE}r\n"), &[][..]),
        (
            format!("<?x\n>\n\n{THREE}r\n?>\n\n{THREE}r\n"),
            &[8, 10][..],
        ),
        (
            format!("<![CDATA[\n>\n\n{THREE}r\n]]>\n\n{THREE}r\n"),
            &[8, 10][..],
        ),
        (format!("```\n<pre>\n```\n\n{THREE}r\n"), &[4, 6][..]),
        (format!("<pre>\n```\n</pre>\n```\n\n{THREE}r\n"), &[][..]),
        (
            format!("<pre>\n<!--\n</pre>\n```\n-->\n\n{THREE}r\n```\n"),
            &[][..],
        ),
        (format!("<div>\ntext\n</div>\n\n{THREE}r\n"), &[4, 6][..]),
        (format!("<div>\n```\n</div>\n\n```\n\n{THREE}r\n"), &[][..]),
        (format!("<div>\n<!--\n</div>\n\n-->\n\n{THREE}r\n"), &[][..]),
        (format!("<div>\n<pre>\n</div>\n\n{THREE}r\n"), &[][..]),
        (
            format!("<!-- c -->\n```\ncode\n```\n\n{THREE}r\n"),
            &[5, 7][..],
        ),
        (
            format!("- x\n  ```\n  code\n  ```\n\n{THREE}r\n"),
            &[5, 7][..],
        ),
        (
            format!("- x\n  ```\n\ntext\n<pre>\n```\n\n{THREE}r\n"),
            &[][..],
        ),
        (
            format!("- x\n  <pre>\n\ntext\n</pre>\n\n{THREE}r\n"),
            &[][..],
        ),
        (format!("\u{feff}{THREE}r\n"), &[0, 2][..]),
        (format!("\u{feff}\u{feff}{THREE}r\n"), &[][..]),
        ("\u{feff}| A | B |\n| - | - | - |\nr\n".to_owned(), &[][..]),
        (
            "\u{feff}# A | B | C\n| - | - | - |\nr\n".to_owned(),
            &[][..],
        ),
        (format!("\u{feff}<pre>\n\n{THREE}r\n"), &[][..]),
        (format!("\u{feff}```\n\n{THREE}r\n```\n"), &[][..]),
        (format!("{}r\n", wide(65_536)), &[][..]),
        (
            format!("| A |\n| - |\n{}|\nr\n", "|a".repeat(65_536)),
            &[0][..],
        ),
    ] {
        assert_eq!(rows(&text), expected, "{text:.200?}");
    }
    assert_eq!(rows(&format!("{}r\n", wide(65_535))), [0, 2]);
    let padded = rows(&format!("{}{}", wide(1_024), "x\n".repeat(515)));
    assert_eq!(
        padded,
        std::iter::once(0).chain(2..=514).collect::<Vec<_>>()
    );
    for (line, interrupts) in [
        ("", true),
        (" \t", true),
        ("# T", true),
        ("#", true),
        ("> q", true),
        ("- i", true),
        ("+", true),
        ("*\ti", true),
        ("7. i", true),
        ("7)", true),
        ("```", true),
        ("~~~", true),
        ("***", true),
        ("- - -", true),
        ("_ _ _", true),
        ("--  -", true),
        ("<div>", true),
        ("<a id=\"s\"></a> r", true),
        ("[^n]: t", true),
        ("    r", true),
        ("\tr", true),
        ("  \tr", true),
        ("|", true),
        ("   | \x0b\x0c", true),
        ("\x0c", false),
        ("\x0b", false),
        ("#T", false),
        ("####### T", false),
        ("-i", false),
        ("--", false),
        ("**", false),
        ("*-*", false),
        ("7.i", false),
        ("1234567890. i", false),
        ("===", false),
        ("``", false),
        ("``` a ` b", false),
        ("[^n] t", false),
        ("[^ n]: t", false),
        ("||", false),
        ("   r", false),
        ("| D | E | F |", false),
        ("| --- | --- | --- |", false),
    ] {
        let text = format!("{THREE}r\n{line}\nr\n");
        let expected: &[usize] = if interrupts { &[0, 2] } else { &[0, 2, 3, 4] };
        assert_eq!(rows(&text), expected, "{line:?}");
    }
    for (opener, closer) in [
        ("<pre>", "</pre>"),
        ("<PRE lang=\"x\">", "x</Pre>x"),
        ("<script>", "</style>"),
        ("<style", "</textarea>"),
        ("<textarea\t", "</script>"),
        ("<?x", "?>"),
        ("<!X", ">"),
        ("<![CDATA[", "]]>"),
        ("<![cdata[", "]]>"),
    ] {
        let text = format!("{opener}\n\n{THREE}r\n{closer}\n\n{THREE}r\n");
        assert_eq!(rows(&text), [7, 9], "{opener:?}");
    }
}

/// [`cells`] counts one cell more than the separators with no backslash directly ahead, and leaves
/// out a separator that leads the line and one that ends it.
#[test]
fn a_line_s_cells_are_counted_by_its_unescaped_separators() {
    for (line, count) in [
        ("| A | B |", 2),
        ("A | B", 2),
        ("A", 1),
        ("A |", 1),
        ("| A", 1),
        ("| A || B |", 3),
        ("| A \\| B |", 1),
        ("| A \\\\| B |", 1),
        ("| A | B \\|", 2),
        ("   | A | B |  \t", 2),
        ("| A | B |\x0b\x0c", 2),
        ("| A | B | |", 3),
        ("||", 1),
        ("|", 0),
    ] {
        assert_eq!(cells(line), count, "{line:?}");
    }
}

/// [`crossed`] reads the rows of a text on its first call that finds a link inside a span, then
/// caches them for later calls. Until the first match, `rows` remains `None`, and `TABLE_SCANS`
/// rises by one over two rows that each hold such a link.
#[test]
fn the_rows_of_a_text_are_read_once_a_line_holds_a_crossing_link() {
    let row = "| ` | [r](x.py) | ` |";
    let text = format!("{THREE}| `a` | b |\n{row}\n{row}\n");
    let held = lines(&text);
    let scans = || TABLE_SCANS.with(std::cell::Cell::get);
    let before = scans();
    let mut rows = None;
    assert!(!crossed(held[2], 2, &text, &mut rows));
    assert_eq!((&rows, scans() - before), (&None, 0));
    assert!(crossed(held[3], 3, &text, &mut rows));
    assert_eq!(rows, Some(BTreeSet::from([0, 2, 3, 4])));
    assert_eq!(scans() - before, 1);
    assert!(crossed(held[4], 4, &text, &mut rows));
    assert_eq!(scans() - before, 1);
    let prose = format!("Run `a | b [r](x.py) | c` now.\n\n{THREE}");
    let mut rows = None;
    assert!(!crossed(lines(&prose)[0], 0, &prose, &mut rows));
    assert_eq!(rows, Some(BTreeSet::from([2])));
}
