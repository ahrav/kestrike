use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use regex::Regex;

use super::{
    Citations, DEFINED, EXTENSION, LOCAL, OPENED, QUOTING, QUOTING_AT, RUN, Reading, SOURCE,
    SPANNING, SPANNING_AT, SPANNING_TAG, SPANNING_TAG_AT, SPELLED, TAG, TAG_ONLY, cited_sources,
    continued, hidden, linked_source, matched, named, named_sources, production, source_citations,
    source_files, sourced, untagged, urlsplit,
};
use crate::environ;
use crate::fixtures::tests::script;
use crate::hit_gate::Kind;
use crate::json::{Object, Value};
use crate::measurement_frame::Sources;
use crate::measurement_frame::tracked_tree::{self, git, starts};
use crate::paths::tests::Scratch;
use crate::readiness::documents_support::{self, text, text_of};
use crate::readiness::scan::lines;
use crate::text::Text;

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
    ] {
        LazyLock::force(form);
    }
}

fn spans_of(pattern: &Regex, input: &str) -> Value {
    let ranges = if pattern.as_str() == SPANNING.as_str() {
        matched(input, &SPANNING, &SPANNING_TAG)
    } else {
        pattern
            .find_iter(input)
            .filter(|found| found.as_str() != "<!--")
            .map(|found| found.range())
            .collect()
    };
    documents_support::spanned(input, ranges)
}

fn optional_text(found: Option<regex::Match<'_>>) -> Value {
    found.map_or(Value::Null, |found| text(found.as_str()))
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
        "spanning" => spans_of(&SPANNING, input),
        "quoting" => spans_of(&QUOTING, input),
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
            [
                [Reading::Spanning, Reading::Quoting],
                [Reading::Quoting, Reading::Spanning],
            ]
            .into_iter()
            .map(|readings| text(&continued(input, 0, readings)))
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
    assert_eq!(rows.len(), 265);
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
    assert_eq!(documents_support::pairs_hold(&rows), 87);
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
        !format!("{shown}{logged}")
            .contains(|c: char| matches!(c, '"' | '\\' | '\'') || c.is_control()),
        "the stand-ins' paths need no escape"
    );
    script(
        &cargo,
        &format!(
            "#!/bin/sh\necho cargo >> '{logged}'\necho '{{\"reason\":\"compiler-artifact\",\"target\":{{\"name\":\"source-anchors\"}},\"executable\":\"{shown}\"}}'\n"
        ),
    );
    script(
        &lister,
        &format!(
            "#!/bin/sh\necho lister >> '{logged}'\n/usr/bin/sed -n -e 's/^#\\[cfg(test)\\] mod \\([a-z_]*\\);$/gated\\tmodule\\tmod \\1/p' -e 's/^mod \\([a-z_]*\\);$/production\\tmodule\\tmod \\1/p'\n"
        ),
    );
    script(
        &python,
        &format!("#!/bin/sh\necho python >> '{logged}'\nexit 1\n"),
    );
    StandIns {
        cargo: cargo.into_os_string(),
        python: python.into_os_string(),
        log,
    }
}

fn built(root: &Path, tools: &StandIns) -> Sources {
    tracked_tree::sources(root)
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
        let mut sources = Sources::new(root.clone(), root.clone(), environ)
            .with_cargo(tools.cargo.clone())
            .with_python(tools.python.clone());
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
    assert_eq!(sources.python(), tools.python.as_os_str());
    let status = Command::new(sources.python())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("the stand-in starts");
    assert_eq!(status.code(), Some(1));
    assert_eq!(starts(&tools.log), ["python"]);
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

#[test]
fn a_citation_longer_than_every_listed_path_names_none() {
    let long = format!("{}/tool.py", "d".repeat(100_000));
    let listed = |path: &str| BTreeMap::from([(Text::from("tool.py"), vec![Text::from(path)])]);
    assert_eq!(
        named_sources(&long, &listed("scripts/tool.py")),
        Vec::<Text>::new()
    );
    assert_eq!(
        named_sources(&long, &listed(&long)),
        vec![Text::from(long.as_str())]
    );
}

/// A component of 350,000 bytes takes a pattern past the engine's default size limit. A listed path as
/// long matches it whole, a path of the same length with other letters does not, and a short path
/// leaves the long wildcard citation unbuilt.
#[test]
fn a_citation_past_the_pattern_size_limit_names_the_path_it_spells() {
    let listed = |path: &str| BTreeMap::from([(Text::from("tool.py"), vec![Text::from(path)])]);
    let name = |letter: &str| letter.repeat(350_000);
    let exact = format!("scripts/{}/tool.py", name("d"));
    let other = format!("scripts/{}/tool.py", name("e"));
    assert_eq!(
        named_sources(&exact, &listed(&exact)),
        vec![Text::from(exact.as_str())]
    );
    assert_eq!(named_sources(&exact, &listed(&other)), Vec::<Text>::new());
    let wild = format!("scripts/.../{}/tool.py", name("d"));
    let deep = format!("scripts/x/{}/tool.py", name("d"));
    let near = format!("scripts/x/{}/tool.py", name("e"));
    assert_eq!(
        named_sources(&wild, &listed(&deep)),
        vec![Text::from(deep.as_str())]
    );
    assert_eq!(named_sources(&wild, &listed(&near)), Vec::<Text>::new());
    assert_eq!(
        named_sources(&wild, &listed("scripts/x/tool.py")),
        Vec::<Text>::new()
    );
}

/// The citation has 100,003 components: 100,000 `a` components followed by `x/a/tool.py`.
/// `named_sources` returns no path for an untracked file name or for a short listed path that no tail
/// spells, and returns `x/a/tool.py`, which the citation's last three components spell.
#[test]
fn a_citation_of_many_components_reads_its_tails_in_linear_time() {
    let many = format!("{}x/a/tool.py", "a/".repeat(100_000));
    let listed = |path: &str| BTreeMap::from([(Text::from("tool.py"), vec![Text::from(path)])]);
    assert_eq!(
        named_sources(&many, &listed("scripts/tool.py")),
        Vec::<Text>::new()
    );
    assert_eq!(
        named_sources(&many.replace("tool.py", "note.py"), &listed("x/a/tool.py")),
        Vec::<Text>::new()
    );
    assert_eq!(
        named_sources(&many, &listed("x/a/tool.py")),
        vec![Text::from("x/a/tool.py")]
    );
}

#[test]
fn unclosed_comment_openers_are_read_in_linear_time() {
    let openers = "<!--x>".repeat(100_000);
    assert!(named(&format!("a.{openers}rs")));
    assert_eq!(untagged(&format!("a{openers}b")), "ab");
    assert_eq!(untagged(&format!("a{openers}-->b")), "ab");
    let mut unread = BTreeSet::new();
    hidden(&format!("See scripts/hit-gate.p{openers}\n"), &mut unread).expect("no decoding faults");
    assert!(unread.is_empty());
    for readings in [
        [Reading::Spanning, Reading::Quoting],
        [Reading::Quoting, Reading::Spanning],
    ] {
        assert_eq!(continued(&format!("a{openers}b"), 0, readings), "ab");
        assert_eq!(continued(&format!("a{openers}\n-->b"), 0, readings), "ab");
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
    let logged = tools.log.to_str().expect("a scratch path is UTF-8");
    script(
        &directory.join("lister"),
        &format!(
            "#!/bin/sh\necho lister >> '{logged}'\necho 'the lister did not run' >&2\nexit 1\n"
        ),
    );
    tools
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
        let Value::Array(parts) = row else {
            panic!("a cited row is an array");
        };
        let [suffix, anchored, refuses, expected] = &parts[..] else {
            panic!("a cited row holds a text, the anchored paths, the lister's kind and a result");
        };
        let content = format!("{body}{}", text_of(Some(suffix)).expect("a text"));
        let sources = match refuses {
            Value::Bool(true) => &mut refusing_sources,
            Value::Bool(false) => &mut sources,
            other => panic!("the lister's kind is a boolean, not {other:?}"),
        };
        let (loose, citations) = cited_sources(&content, &strings(anchored), FOLDER, sources)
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
    assert_eq!(rows.len(), 4);
    let mut started = Vec::new();
    for (at, row) in rows.iter().enumerate() {
        let Value::Array(parts) = row else {
            panic!("an anchored row is an array");
        };
        let [input, anchored, refuses, expected] = &parts[..] else {
            panic!(
                "an anchored row holds a text, the anchored paths, the lister's kind and a result"
            );
        };
        let directory = scratch.0.join(format!("tools-{at}"));
        fs::create_dir(&directory).expect("the stand-ins' directory is made");
        let tools = match refuses {
            Value::Bool(true) => refusing(&directory),
            Value::Bool(false) => stand_ins(&directory),
            other => panic!("the lister's kind is a boolean, not {other:?}"),
        };
        let mut sources = built(&root, &tools);
        let input = text_of(Some(input)).expect("an input is a text");
        let found = source_citations(input, &strings(anchored), FOLDER, &mut sources)
            .unwrap_or_else(|refusal| panic!("{input:?}: {refusal:?}"));
        assert_eq!(
            &listed_citations(found),
            expected,
            "{input:?} with {anchored:?}"
        );
        started.push(starts(&tools.log));
    }
    let lister = vec!["cargo".to_owned(), "lister".to_owned()];
    assert_eq!(started, [Vec::new(), Vec::new(), Vec::new(), lister]);
}

/// A decimal reference of 4,300 digits decodes and one of 4,301 faults: on a plain line, across a tag
/// over a line end where only the joined text holds the long reference, and on a line that `hidden`
/// already holds unread. A lister row of two fields is a fault, and a root Git cannot list is a
/// refusal; both reach the caller.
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
        let fault =
            cited_sources(&text, &[], FOLDER, &mut sources).expect_err("4,301 digits fault");
        assert_eq!(fault.kind(), Kind::Fault);
    }
    let lister = scratch.0.join("lister");
    let logged = tools.log.to_str().expect("a scratch path is UTF-8");
    script(
        &lister,
        &format!("#!/bin/sh\necho lister >> '{logged}'\nprintf 'production\\tmodule\\n'\n"),
    );
    let cited = "See `crates/kestrike/src/storage/store/dynamo.rs`.\n";
    let mut faulting = built(&root, &tools);
    let fault = source_citations(cited, &[], FOLDER, &mut faulting).expect_err("two fields fault");
    assert_eq!(fault.kind(), Kind::Fault, "{fault:?}");
    let fault = cited_sources(cited, &[], FOLDER, &mut faulting).expect_err("two fields fault");
    assert_eq!(fault.kind(), Kind::Fault, "{fault:?}");
    let unlisted = scratch.0.join("unlisted");
    fs::create_dir(&unlisted).expect("the directory outside the tree is made");
    let mut refusing = built(&unlisted, &tools);
    let refusal = cited_sources("x", &[], FOLDER, &mut refusing).expect_err("no listing");
    assert_eq!(refusal.kind(), Kind::Refused, "{refusal:?}");
    assert!(starts(&tools.log).iter().all(|start| start != "python"));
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
