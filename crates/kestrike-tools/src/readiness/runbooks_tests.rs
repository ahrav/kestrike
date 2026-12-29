//! The cases hold [`check_alarms`], [`monitors`], [`check_runbooks`] and [`entry_digest`] to the
//! results that `runbooks_recorded.json` records for each arrangement. A row of the runbook check or
//! of the digest runs over a scratch tree of the recorded sources, tracked with git, with the row's
//! documents written beside them, and builds its `Sources` with stand-ins for Cargo and the lister.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::{
    check_alarms, check_runbooks, entry_digest, monitors, reasons, runbooks_with, unstaged,
};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{Object, Value};
use crate::measurement_frame::Sources;
use crate::measurement_frame::tracked_tree::{self, starts};
use crate::paths::tests::Scratch;
use crate::python;
use crate::readiness::documents_support::{self, text_of};
use crate::readiness::sources::tests::{ModuleStandIns, built, module_stand_ins, respelled};
use crate::readiness::{
    Cited, Context, INPUT_LIMIT, Seen, check_pins, check_sections, cited_anchors, readme_text,
    record_support,
};
use crate::text::{Text, text};

const RECORDED: &str = include_str!("runbooks_recorded.json");

static VALUES: std::sync::LazyLock<Object> = std::sync::LazyLock::new(|| {
    documents_support::admitted(RECORDED).unwrap_or_else(|why| panic!("{why}"))
});

pub(crate) struct Row {
    pub(crate) name: &'static str,
    pub(crate) used: &'static str,
    pub(crate) case: Option<&'static str>,
    files: Option<&'static Object>,
    pub(crate) args: &'static Object,
    pair: Option<&'static str>,
    result: &'static Value,
    differs: Option<&'static Value>,
}

const KEYS: [&str; 8] = [
    "name", "use", "case", "files", "args", "pair", "result", "differs",
];

fn object<'v>(value: Option<&'v Value>, what: &str) -> &'v Object {
    match value {
        Some(Value::Object(object)) => object,
        other => panic!("{what} is an object, not {other:?}"),
    }
}

fn word<'v>(value: Option<&'v Value>, what: &str) -> &'v str {
    text_of(value).unwrap_or_else(|| panic!("{what} is a text"))
}

pub(crate) fn rows() -> Vec<Row> {
    let Some(Value::Array(rows)) = VALUES.get("rows") else {
        panic!("the values file holds an array rows");
    };
    let rows: Vec<Row> = rows
        .iter()
        .map(|row| {
            let row = object(Some(row), "a row");
            for (key, _) in row.iter() {
                assert!(KEYS.iter().any(|name| key == name), "the key {key:?}");
            }
            let name = word(row.get("name"), "a row's name");
            Row {
                name,
                used: word(row.get("use"), name),
                case: row.get("case").map(|case| word(Some(case), name)),
                files: row.get("files").map(|files| object(Some(files), name)),
                args: object(row.get("args"), name),
                pair: row.get("pair").map(|pair| word(Some(pair), name)),
                result: row
                    .get("result")
                    .unwrap_or_else(|| panic!("{name} holds a result")),
                differs: row.get("differs"),
            }
        })
        .collect();
    let names: BTreeSet<&str> = rows.iter().map(|row| row.name).collect();
    assert_eq!(names.len(), rows.len(), "each row has a name of its own");
    rows
}

fn tree() -> &'static Object {
    object(VALUES.get("tree"), "the tree")
}

/// `latin` decodes recorded file bytes and panics on any code point above U+00FF.
fn latin(text: &str) -> Vec<u8> {
    text.chars()
        .map(|code| {
            u8::try_from(u32::from(code)).expect("each code point of a file's text is a byte")
        })
        .collect()
}

fn unbodied(text: &str) -> String {
    match text.strip_prefix("<body>") {
        Some(rest) => format!("{}{rest}", word(tree().get("body"), "the body")),
        None => text.to_owned(),
    }
}

fn fifo(at: &Path) {
    let name = std::ffi::CString::new(at.as_os_str().as_encoded_bytes())
        .expect("a scratch path holds no NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives the call, which reads it alone.
    assert_eq!(
        unsafe { libc::mkfifo(name.as_ptr(), 0o600) },
        0,
        "the FIFO is made"
    );
}

/// `written` makes the recorded entry `content` at `path` under `root`: a directory for `<dir>`, a FIFO
/// for `<fifo>`, a symbolic link for `<link:target>`, whose target `@/` places under `root`, and
/// otherwise a regular file. `written` expands a leading `<body>` to the recorded body before `latin`
/// converts the text to bytes.
fn written(root: &Path, path: &Text, content: &Value) {
    let at = root.join(path.to_os().expect("a recorded path has an encoding"));
    assert!(
        Path::new(&path.to_os().expect("a recorded path has an encoding"))
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_))),
        "the recorded path {path:?} names a place under the root"
    );
    let content = word(Some(content), "a recorded file");
    if content == "<dir>" {
        fs::create_dir_all(&at).expect("the directory is made");
        return;
    }
    fs::create_dir_all(at.parent().expect("a file has a directory"))
        .expect("the file's directory is made");
    if content == "<fifo>" {
        fifo(&at);
    } else if content == "<unreadable>" {
        std::os::unix::fs::OpenOptionsExt::mode(
            fs::OpenOptions::new().write(true).create_new(true),
            0o000,
        )
        .open(&at)
        .expect("the unreadable file is made");
    } else if let Some(target) = content
        .strip_prefix("<link:")
        .and_then(|rest| rest.strip_suffix('>'))
    {
        let target = match target.strip_prefix("@/") {
            Some(below) => root.join(below),
            None => PathBuf::from(target),
        };
        std::os::unix::fs::symlink(target, &at).expect("the link is made");
    } else {
        fs::write(&at, padded(content)).expect("the file is written");
    }
}

/// For `<padded:N>`, `padded` truncates longer data to N bytes or pads shorter data with line feeds.
fn padded(content: &str) -> Vec<u8> {
    let Some(rest) = content.strip_prefix("<padded:") else {
        return latin(&unbodied(content));
    };
    let (size, rest) = rest.split_once('>').expect("a padded file names its size");
    let size: usize = size.parse().expect("a padded size is a count");
    assert!(
        u64::try_from(size).is_ok_and(|size| size <= INPUT_LIMIT + 1),
        "a padded size of {size} bytes passes the input limit by more than one byte"
    );
    let mut data = latin(&unbodied(rest));
    data.resize(size, b'\n');
    data
}

const EXTRA_DOC: &str = "elsewhere.json";

pub(crate) struct Planted {
    pub(crate) scratch: Scratch,
    pub(crate) root: PathBuf,
    pub(crate) tools: ModuleStandIns,
}

/// `planted` writes the recorded sources under a fresh scratch directory, tracks them with git and
/// writes the stand-ins beside the tree; each row then writes its documents.
pub(crate) fn planted() -> Planted {
    let scratch = Scratch::new("runbooks");
    let root = scratch.0.join("tree");
    for (path, content) in object(tree().get("sources"), "the sources").iter() {
        written(&root, path, content);
    }
    tracked_tree::tracked_tree(&root);
    let tools = module_stand_ins(&scratch.0);
    Planted {
        scratch,
        root,
        tools,
    }
}

fn removed(at: &Path) {
    let gone = match fs::symlink_metadata(at) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(at),
        Ok(_) => fs::remove_file(at),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    };
    gone.unwrap_or_else(|error| panic!("{}: {error}", at.display()));
}

/// `laid` replaces the documents with the recorded ones and the row's overrides, a null override
/// removing a recorded document. `laid` panics on a `.rs` or `.py` document path or a path of the
/// recorded sources, so the tracked tree's source listing stays the one git made.
pub(crate) fn laid(planted: &Planted, row: &Row) {
    let root = &planted.root;
    let mut documents: BTreeMap<Text, &Value> = object(tree().get("docs"), "the documents")
        .iter()
        .map(|(path, content)| (path.clone(), content))
        .collect();
    for (path, content) in row.files.into_iter().flat_map(Object::iter) {
        match content {
            Value::Null => documents.remove(path),
            content => documents.insert(path.clone(), content),
        };
    }
    removed(&root.join("docs"));
    removed(&root.join(EXTRA_DOC));
    let links: Vec<Text> = documents
        .iter()
        .filter(|(_, content)| {
            text_of(Some(content)).is_some_and(|text| text.starts_with("<link:"))
        })
        .map(|(path, _)| text!(path, "/"))
        .collect();
    for path in documents.keys() {
        assert!(
            !links.iter().any(|link| path.starts_with(link)),
            "{}: the document {path:?} stands below a recorded link",
            row.name
        );
    }
    let sources = object(tree().get("sources"), "the sources");
    for (path, content) in documents {
        assert!(
            sources.get_text(&path).is_none()
                && !path.ends_with(&Text::from(".rs"))
                && !path.ends_with(&Text::from(".py"))
                && (path.starts_with(&Text::from("docs/")) || path == EXTRA_DOC),
            "{}: the document {path:?}",
            row.name
        );
        written(root, &path, content);
    }
}

fn member<'a>(args: &'a Object, key: &str) -> &'a Value {
    args.get(key)
        .unwrap_or_else(|| panic!("the arguments hold {key}"))
}

fn bytes_of(value: &Value, what: &str) -> Option<Vec<u8>> {
    match value {
        Value::Null => None,
        Value::String(_) => Some(latin(word(Some(value), what))),
        other => panic!("{what}: the bytes are a text or null, not {other:?}"),
    }
}

/// `context` holds the pinned files a row names, each under its key, and `root`; the members the
/// runbook check leaves unread hold empty values.
pub(crate) fn context(row: &Row, root: &Path) -> Context {
    let files = object(row.args.get("files"), row.name)
        .iter()
        .map(|(key, data)| {
            let key = match key.to_str() {
                Some("runbooks_sha256") => "runbooks_sha256",
                Some("alarms_sha256") => "alarms_sha256",
                other => panic!("{}: the pin {other:?}", row.name),
            };
            (key, bytes_of(data, row.name))
        })
        .collect();
    Context {
        files,
        acceptance: Value::Null,
        acceptance_cited: Cited {
            sources: BTreeSet::new(),
            ids: BTreeSet::new(),
        },
        catalog: Object::new(),
        fis: Value::Null,
        gamedays: None,
        packages: None,
        root: root.to_path_buf(),
    }
}

fn texts(reasons: Vec<Text>) -> Value {
    Value::Array(reasons.into_iter().map(Value::String).collect())
}

fn rows_of(value: &Value, what: &str) -> Option<Object> {
    match value {
        Value::Null => None,
        Value::Object(rows) => Some(rows.clone()),
        other => panic!("{what}: the rows are an object or null, not {other:?}"),
    }
}

/// `checked_index` uses `row.args["rows"]` when present and calls `check_alarms` otherwise. It then
/// calls `check_runbooks` and `monitors` over those rows.
pub(crate) fn checked_index(
    row: &Row,
    root: &Path,
    sources: &mut Sources,
) -> Result<Value, Refusal> {
    let ctx = context(row, root);
    let alarms = match row.args.get("rows") {
        Some(rows) => rows_of(rows, row.name),
        None => check_alarms(&ctx)?,
    };
    let record = object(row.args.get("record"), row.name);
    let checked = check_runbooks(record, &ctx, alarms.as_ref(), sources)?;
    valued(row, alarms.as_ref(), checked)
}

/// `valued` puts what a runbook check of `row` returned into the form the rows record: the
/// statuses, the cross-check's state and the runbooks gate's reasons of `checked`, and the reasons
/// of `monitors` over `alarms`.
fn valued(
    row: &Row,
    alarms: Option<&Object>,
    (statuses, cross_check, open): (Object, Text, Object),
) -> Result<Value, Refusal> {
    assert_eq!(
        open.len(),
        1,
        "{}: the reasons stand under one gate",
        row.name
    );
    let reasons = monitors(alarms)?;
    let mut got = Object::new();
    got.insert("statuses", Value::Object(statuses));
    got.insert("cross_check", Value::String(cross_check));
    got.insert(
        "runbooks",
        open.get("runbooks")
            .cloned()
            .expect("the reasons stand under runbooks"),
    );
    got.insert("monitors", texts(reasons));
    Ok(Value::Object(got))
}

/// `check_alarms` uses this sentinel root when it reads its inputs from `ctx.files`.
const NO_ROOT: &str = "/nonexistent/runbooks-root";

/// `rooted` substitutes `<root>` for `root` in a refusal's sentence, the form the rows record a
/// scratch path in. [`respelled`] writes a path's repr anew under `<root>`.
fn rooted(got: Result<Value, Refusal>, root: &Path) -> Result<Value, Refusal> {
    got.map_err(|refusal| {
        let sentence = respelled(
            refusal.sentence(),
            &Text::from_os(root.as_os_str()),
            &Text::from("<root>"),
        );
        match refusal.kind() {
            Kind::Refused => Refusal::refused(sentence),
            Kind::Fault => Refusal::fault(sentence),
        }
    })
}

/// For `check` and `entry_digest` rows, `ran` overlays the row's documents on `planted` and builds
/// `Sources` from the stand-ins; it returns the outcome of the row's function.
pub(crate) fn ran(row: &Row, planted: Option<&Planted>) -> Result<Value, Refusal> {
    let tree = || {
        let planted = planted.expect("a row of the runbook check or the digest runs over a tree");
        laid(planted, row);
        let sources = built(&planted.root, &planted.tools);
        assert_eq!(sources.cargo(), planted.tools.cargo.as_os_str());
        (planted, sources)
    };
    match row.used {
        "check" => {
            let (planted, mut sources) = tree();
            rooted(
                checked_index(row, &planted.root, &mut sources),
                &planted.root,
            )
        }
        "entry_digest" => {
            let (planted, mut sources) = tree();
            let Value::String(path) = member(row.args, "path") else {
                panic!("{}: the path is a text", row.name);
            };
            let got = entry_digest(path, &planted.root, &mut sources)
                .map(|digest| Value::String(digest.into()));
            rooted(got, &planted.root)
        }
        "check_alarms" => check_alarms(&context(row, Path::new(NO_ROOT)))
            .map(|rows| rows.map_or(Value::Null, Value::Object)),
        "monitors" => {
            let rows = rows_of(member(row.args, "rows"), row.name);
            monitors(rows.as_ref()).map(texts)
        }
        "read_index" => {
            let data = bytes_of(member(row.args, "data"), row.name);
            crate::readiness::read_index(data.as_deref()).map(|(entries, sections)| {
                Value::Array(vec![Value::Array(entries), Value::Array(sections)])
            })
        }
        other => panic!("{}: the function {other}", row.name),
    }
}

pub(crate) fn expected(row: &Row) -> (&'static str, &'static Value) {
    outcome(row.differs.unwrap_or(row.result), row.name)
}

fn outcome(value: &'static Value, name: &str) -> (&'static str, &'static Value) {
    let outcome = object(Some(value), name);
    let mut members = outcome.iter();
    let (Some((key, value)), None) = (members.next(), members.next()) else {
        panic!("{name}: an outcome holds one member");
    };
    let key = match key.to_str() {
        Some("value") => "value",
        Some("refused") => "refused",
        Some("raised") => "raised",
        other => panic!("{name}: the outcome {other:?}"),
    };
    (key, value)
}

fn holds(row: &Row, got: &Result<Value, Refusal>) {
    let (key, value) = expected(row);
    match (key, got) {
        ("value", Ok(got)) => assert_eq!(got, value, "{}", row.name),
        ("refused", Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Refused, "{}", row.name);
            assert_eq!(
                &Value::String(refusal.sentence().clone()),
                value,
                "{}",
                row.name
            );
        }
        ("raised", Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Fault, "{}: {refusal:?}", row.name);
            let raised = word(Some(value), row.name);
            if let Some(sentence) = raised.strip_prefix("fault ") {
                assert_eq!(refusal.sentence(), &Text::from(sentence), "{}", row.name);
            } else if let Some(key) = raised.strip_prefix("KeyError ") {
                assert!(
                    refusal.sentence().contains(&Text::from(key)),
                    "{}: {refusal:?} names {key}",
                    row.name
                );
            }
        }
        (key, got) => panic!("{}: {got:?} where the outcome is {key} {value:?}", row.name),
    }
}

/// `opened` probes each `<unreadable>` document of `row` under the scratch tree: it returns `true` where
/// one opens for reading, as under credentials that pass file modes, and panics on an error other than
/// a denied permission.
pub(crate) fn opened(row: &Row, planted: Option<&Planted>) -> bool {
    let unreadable = row
        .files
        .into_iter()
        .flat_map(Object::iter)
        .filter(|(_, content)| text_of(Some(content)) == Some("<unreadable>"));
    let mut opened = false;
    for (path, _) in unreadable {
        let planted = planted.expect("a row of an unreadable file runs over a tree");
        let at = planted
            .root
            .join(path.to_os().expect("a recorded path has an encoding"));
        match fs::File::open(&at) {
            Ok(_) => opened = true,
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {}
            Err(error) => panic!("{}: {}: {error}", row.name, at.display()),
        }
    }
    opened
}

fn checked(rows: &[&Row]) {
    let planted = rows
        .iter()
        .any(|row| matches!(row.used, "check" | "entry_digest"))
        .then(planted);
    for row in rows {
        let got = ran(row, planted.as_ref());
        if opened(row, planted.as_ref()) {
            eprintln!(
                "{}: skipped, since this process opens a file of mode 0",
                row.name
            );
            continue;
        }
        holds(row, &got);
    }
}

pub(crate) fn named<'r>(rows: &'r [Row], name: &str) -> &'r Row {
    rows.iter()
        .find(|row| row.name == name)
        .unwrap_or_else(|| panic!("the values file holds the row {name}"))
}

fn case_rows(case: &str, count: usize) {
    let rows = rows();
    let held: Vec<&Row> = rows.iter().filter(|row| row.case == Some(case)).collect();
    assert_eq!(held.len(), count, "{case}");
    checked(&held);
}

/// The separate logs distinguish two executables that both record `cargo`, so the starts the first
/// log holds are the stand-ins' that the `Sources` names.
#[test]
fn the_stand_ins_start_where_the_sources_name_the_commands() {
    let rows = rows();
    let row = named(
        &rows,
        "a DRAFT entry reads its reason and the absent catalog's",
    );
    let planted = planted();
    holds(row, &ran(row, Some(&planted)));
    let logged = starts(&planted.tools.log);
    for tool in ["cargo", "lister"] {
        assert!(logged.iter().any(|start| start == tool), "{logged:?}");
    }
    let other = planted.scratch.0.join("other");
    fs::create_dir(&other).expect("the other stand-in's directory is made");
    let others = module_stand_ins(&other);
    let mut elsewhere = built(&planted.root, &others);
    holds(row, &checked_index(row, &planted.root, &mut elsewhere));
    assert_eq!(starts(&others.log), logged);
    assert_eq!(starts(&planted.tools.log), logged);
    let placed = named(
        &rows,
        "a_source_a_readme_section_cites_is_anchored_in_the_sections_list_and_bound_by_a_linking_entry 1",
    );
    holds(placed, &ran(placed, Some(&planted)));
    // The log is cumulative, so the placement is held to the starts it adds to the first arm's.
    let placing = starts(&planted.tools.log);
    let added = &placing[logged.len()..];
    for tool in ["cargo", "lister"] {
        assert!(added.iter().any(|start| start == tool), "{added:?}");
    }
}

#[test]
fn a_pin_held_twice_in_the_files_is_a_fault_beside_a_pin_held_once() {
    let rows = rows();
    let row = named(&rows, "no catalog bytes give none");
    let mut ctx = context(row, Path::new(NO_ROOT));
    assert_eq!(check_alarms(&ctx), Ok(None));
    ctx.files.push(("alarms_sha256", None));
    let refusal = check_alarms(&ctx).expect_err("a pin held twice");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert!(
        refusal.sentence().contains(&Text::from("alarms_sha256")),
        "{refusal:?}"
    );
}

#[test]
fn the_index_is_judged_from_the_bytes_its_pin_covers() {
    case_rows("the_index_is_judged_from_the_bytes_its_pin_covers", 7);
}

#[test]
fn an_absent_index_reads_empty_and_a_pin_of_an_absent_index_is_refused() {
    case_rows(
        "an_absent_index_reads_empty_and_a_pin_of_an_absent_index_is_refused",
        2,
    );
}

#[test]
fn an_absent_alarm_catalog_lists_monitors_open_and_skips_the_cross_check() {
    case_rows(
        "an_absent_alarm_catalog_lists_monitors_open_and_skips_the_cross_check",
        1,
    );
}

#[test]
fn a_paging_slug_with_no_index_entry_is_refused() {
    case_rows("a_paging_slug_with_no_index_entry_is_refused", 2);
}

#[test]
fn an_unpinned_alarm_catalog_keeps_the_runbooks_gate_open() {
    case_rows("an_unpinned_alarm_catalog_keeps_the_runbooks_gate_open", 2);
}

#[test]
fn an_entry_naming_an_unknown_alarm_is_refused() {
    case_rows("an_entry_naming_an_unknown_alarm_is_refused", 1);
}

#[test]
fn a_runbook_edited_after_verification_reads_stale_and_exits_clean() {
    case_rows(
        "a_runbook_edited_after_verification_reads_stale_and_exits_clean",
        2,
    );
}

#[test]
fn a_lift_with_every_alarm_runbook_verified_is_left_to_the_judge_until_a_runbook_reads_stale() {
    case_rows(
        "a_lift_with_every_alarm_runbook_verified_is_left_to_the_judge_until_a_runbook_reads_stale",
        2,
    );
}

#[test]
fn a_limited_entry_keeps_the_runbooks_gate_open_with_its_limitations() {
    case_rows(
        "a_limited_entry_keeps_the_runbooks_gate_open_with_its_limitations",
        1,
    );
}

#[test]
fn entries_sharing_a_file_agree_on_verification_and_rehearsal() {
    case_rows(
        "entries_sharing_a_file_agree_on_verification_and_rehearsal",
        13,
    );
}

#[test]
fn a_pinned_alarm_catalog_lists_its_assumed_and_unstated_bases_under_monitors() {
    case_rows(
        "a_pinned_alarm_catalog_lists_its_assumed_and_unstated_bases_under_monitors",
        5,
    );
}

#[test]
fn a_draft_entry_and_an_empty_catalog_keep_the_runbooks_gate_open() {
    case_rows(
        "a_draft_entry_and_an_empty_catalog_keep_the_runbooks_gate_open",
        2,
    );
}

#[test]
fn every_ticket_row_without_an_entry_is_listed() {
    case_rows("every_ticket_row_without_an_entry_is_listed", 1);
}

#[test]
fn an_entry_and_the_catalog_rows_that_link_it_name_each_other() {
    case_rows(
        "an_entry_and_the_catalog_rows_that_link_it_name_each_other",
        6,
    );
}

#[test]
fn one_runbook_file_serves_several_slugs_and_any_slug_form_reads_as_an_id() {
    case_rows(
        "one_runbook_file_serves_several_slugs_and_any_slug_form_reads_as_an_id",
        1,
    );
}

#[test]
fn entries_sharing_a_file_name_the_same_actions() {
    case_rows("entries_sharing_a_file_name_the_same_actions", 5);
}

#[test]
fn an_edit_of_a_readme_section_a_runbook_links_reads_its_entry_stale() {
    case_rows(
        "an_edit_of_a_readme_section_a_runbook_links_reads_its_entry_stale",
        4,
    );
}

#[test]
fn a_link_to_a_readme_anchor_resolves_only_while_the_readme_keeps_its_form() {
    case_rows(
        "a_link_to_a_readme_anchor_resolves_only_while_the_readme_keeps_its_form",
        153,
    );
}

#[test]
fn bytes_moved_between_a_runbook_and_a_readme_section_it_links_read_its_entry_stale() {
    case_rows(
        "bytes_moved_between_a_runbook_and_a_readme_section_it_links_read_its_entry_stale",
        2,
    );
}

#[test]
fn a_readme_link_in_any_spelling_cites_what_its_destination_names() {
    case_rows(
        "a_readme_link_in_any_spelling_cites_what_its_destination_names",
        5,
    );
}

#[test]
fn an_explicit_readme_anchor_above_a_heading_cites_the_section_of_that_heading() {
    case_rows(
        "an_explicit_readme_anchor_above_a_heading_cites_the_section_of_that_heading",
        3,
    );
}

#[test]
fn a_paging_runbook_verified_at_the_tabletop_alone_holds_the_runbooks_gate() {
    case_rows(
        "a_paging_runbook_verified_at_the_tabletop_alone_holds_the_runbooks_gate",
        3,
    );
}

#[test]
fn a_runbook_with_an_irreversible_or_high_blast_radius_step_needs_a_live_rung() {
    case_rows(
        "a_runbook_with_an_irreversible_or_high_blast_radius_step_needs_a_live_rung",
        2,
    );
}

#[test]
fn a_mild_effect_is_read_from_the_header_table_alone_and_a_risky_one_on_any_line() {
    case_rows(
        "a_mild_effect_is_read_from_the_header_table_alone_and_a_risky_one_on_any_line",
        5,
    );
}

#[test]
fn a_procedure_a_paging_row_reaches_through_its_guide_needs_a_live_rung() {
    case_rows(
        "a_procedure_a_paging_row_reaches_through_its_guide_needs_a_live_rung",
        10,
    );
}

#[test]
fn a_source_a_readme_section_cites_is_anchored_in_the_sections_list_and_bound_by_a_linking_entry() {
    let case = "a_source_a_readme_section_cites_is_anchored_in_the_sections_list_and_bound_by_a_linking_entry";
    case_rows(case, 17);
    let verified = Value::String(Text::from("VERIFIED"));
    let reads_verified = rows().iter().any(|row| {
        row.case == Some(case)
            && row.used == "check"
            && matches!(outcome(row.result, row.name), ("value", Value::Object(got))
                if matches!(got.get("statuses"), Some(Value::Object(statuses))
                    if statuses.iter().any(|(_, status)| *status == verified)))
    });
    assert!(reads_verified, "a check row of {case} reads VERIFIED");
}

#[test]
fn an_action_source_changed_after_its_digest_reads_stale() {
    case_rows("an_action_source_changed_after_its_digest_reads_stale", 3);
}

#[test]
fn the_anchor_and_the_digest_judge_the_one_read_of_the_action_source() {
    case_rows(
        "the_anchor_and_the_digest_judge_the_one_read_of_the_action_source",
        1,
    );
}

#[test]
fn an_entry_takes_each_kind_rung_and_rehearsal_result_the_index_names() {
    case_rows(
        "an_entry_takes_each_kind_rung_and_rehearsal_result_the_index_names",
        1,
    );
}

#[test]
fn a_verified_entry_names_a_rehearsed_path_and_each_path_is_an_anchor_of_its_file() {
    case_rows(
        "a_verified_entry_names_a_rehearsed_path_and_each_path_is_an_anchor_of_its_file",
        1,
    );
}

#[test]
fn a_verified_entry_needs_a_met_tabletop_rehearsal_with_its_paths() {
    case_rows(
        "a_verified_entry_needs_a_met_tabletop_rehearsal_with_its_paths",
        2,
    );
}

#[test]
fn a_rehearsal_path_names_an_anchor_the_index_sees_rendered() {
    case_rows(
        "a_rehearsal_path_names_an_anchor_the_index_sees_rendered",
        1,
    );
}

#[test]
fn a_rehearsal_path_the_file_lacks_is_refused() {
    case_rows("a_rehearsal_path_the_file_lacks_is_refused", 1);
}

#[test]
fn a_production_source_a_runbook_cites_by_path_is_anchored_by_its_entry() {
    case_rows(
        "a_production_source_a_runbook_cites_by_path_is_anchored_by_its_entry",
        1,
    );
}

#[test]
fn a_runbook_item_cites_an_index_entry() {
    case_rows("a_runbook_item_cites_an_index_entry", 1);
}

#[test]
fn an_entry_shape_outside_the_index_contract_is_refused() {
    case_rows("an_entry_shape_outside_the_index_contract_is_refused", 16);
}

#[test]
fn a_missing_anchor_the_digest_command_case_names_is_refused() {
    case_rows(
        "the_digest_command_prints_the_digest_check_accepts_for_a_runbook",
        1,
    );
}

#[test]
fn the_values_are_recorded_by_the_release_at_the_documents_commit() {
    let head = object(VALUES.get("recorded"), "the head");
    assert_eq!(text_of(head.get("python")), Some("3.9.25"));
    assert_eq!(
        text_of(head.get("commit")),
        Some(documents_support::head("commit"))
    );
    let rows = rows();
    assert_eq!(rows.len(), 488);
    let stated: BTreeSet<(&str, &str, &str)> = rows
        .iter()
        .filter_map(|row| {
            let differs = row.differs?;
            Some((
                row.name,
                outcome(row.result, row.name).0,
                outcome(differs, row.name).0,
            ))
        })
        .collect();
    assert_eq!(stated, BTreeSet::from(STATED));
}

/// For each row where the outcomes differ, `STATED` lists the row name, the script's outcome kind,
/// and the library's outcome kind, in that order.
const STATED: [(&str, &str, &str); 9] = [
    ("bytes that are no JSON are refused", "refused", "refused"),
    (
        "a catalog in UTF-16 is read by the script",
        "value",
        "refused",
    ),
    (
        "a catalog nested past the script's recursion limit is refused by the script",
        "refused",
        "value",
    ),
    (
        "an entry in a folder whose name holds an escaped byte",
        "value",
        "raised",
    ),
    (
        "index bytes that are no JSON are refused",
        "refused",
        "refused",
    ),
    (
        "a severity list of an unassigned code point is written as the script writes it, but for the escape",
        "value",
        "value",
    ),
    (
        "a severity nested past the script's recursion limit is written by the library",
        "raised",
        "value",
    ),
    (
        "an index nested past the script's recursion limit is refused by the script",
        "refused",
        "refused",
    ),
    (
        "an index at its path nested past the script's recursion limit is refused by the script",
        "refused",
        "refused",
    ),
];

const RUNBOOK: &str = "docs/runbooks/failover/hold-device.md";
const PAIRS: usize = 144;

#[test]
fn each_row_of_no_carried_case_gives_the_script_s_result_or_its_stated_difference() {
    let rows = rows();
    let held: Vec<&Row> = rows.iter().filter(|row| row.case.is_none()).collect();
    assert_eq!(held.len(), 202);
    checked(&held);
}

/// Each paired row differs from its control in the script's recorded outcome or in the library's
/// expected outcome.
#[test]
fn each_row_holds_another_outcome_than_its_control() {
    let rows = rows();
    let mut pairs = 0;
    for row in &rows {
        let Some(pair) = row.pair else {
            continue;
        };
        let control = named(&rows, pair);
        assert!(
            row.result != control.result || expected(row) != expected(control),
            "{}",
            row.name
        );
        pairs += 1;
    }
    assert_eq!(pairs, PAIRS);
}

const SITES: [(&str, &str); 7] = [
    (
        "a catalog that is a list is refused",
        "malformed alarm catalog: it holds no rows list of",
    ),
    (
        "two rows of one id are refused",
        "malformed alarm catalog: an alarm id repeats",
    ),
    (
        "a basis that is a list is refused",
        "malformed alarm catalog: a row's basis is neither null nor an object of labels",
    ),
    (
        "a runbook id repeats",
        "malformed runbook index: a runbook id repeats",
    ),
    (
        "two entries of one file that differ in rungs are refused",
        "malformed runbook index: runbook entries ",
    ),
    (
        "a page row whose runbook has no entry is refused",
        "malformed runbook index: page alarm ",
    ),
    (
        "a link to an anchor the README lacks is refused",
        "runbook docs/runbooks/failover/hold-device.md links ",
    ),
];

#[test]
fn each_rule_site_fires_alone_in_a_row_beside_its_control() {
    let rows = rows();
    let planted = planted();
    for (name, words) in SITES {
        let row = named(&rows, name);
        let got = ran(row, Some(&planted));
        holds(row, &got);
        let sentence = got.expect_err(name).sentence().clone();
        assert!(
            sentence.starts_with(&Text::from(words)),
            "{name}: {sentence:?}"
        );
        for (other, others) in SITES {
            assert_eq!(
                sentence.starts_with(&Text::from(others)),
                other == name,
                "{name}: {sentence:?} against the words of {other}"
            );
        }
        let control = named(
            &rows,
            row.pair.expect("a rule site's row names its control"),
        );
        let passed = ran(control, Some(&planted));
        holds(control, &passed);
        assert!(passed.is_ok(), "{}: {passed:?}", control.name);
    }
}

const FAULTS: [&str; 18] = [
    "files without the catalog's key are a fault",
    "files without the index's key are a fault",
    "files without the catalog's key are a fault in the catalog's check",
    "a record without pins is a fault beside a catalog",
    "pins without the catalog's pin are a fault beside a catalog",
    "alarm rows handed in without a runbook are a fault",
    "alarm rows handed in with a runbook that is a list are a fault",
    "a missing severity in rows handed in faults in the live rungs' read where the runbook has no entry",
    "a missing severity in rows handed in faults in the live rungs' read beside an entry",
    "a record without pins is a fault ahead of a page row without an entry",
    "a fault of the live rungs' read stands ahead of a repeated id",
    "a basis that is a list of labels is a fault",
    "a basis that is a text is a fault",
    "a basis label that is a number is a fault",
    "a row that is no object is a fault",
    "a decimal reference of 4,301 digits is a fault the check passes on",
    "a decimal reference of 4,301 digits is a fault the digest passes on",
    "an alarm row handed in that is no object is a fault ahead of the entries",
];

const DECODED: [&str; 2] = [
    "a decimal reference of 4,301 digits is a fault the check passes on",
    "a decimal reference of 4,301 digits is a fault the digest passes on",
];

#[test]
fn each_fault_fires_beside_its_control() {
    let rows = rows();
    let planted = planted();
    assert!(DECODED.iter().all(|name| FAULTS.contains(name)));
    for name in FAULTS {
        let row = named(&rows, name);
        let got = ran(row, Some(&planted));
        holds(row, &got);
        if DECODED.contains(&name) {
            let runbook = row
                .files
                .and_then(|files| text_of(files.get(RUNBOOK)))
                .unwrap_or_else(|| panic!("{name}: the row writes the runbook"));
            let content = String::from_utf8(padded(runbook)).expect("the runbook is UTF-8");
            let decoded = cited_anchors(&content).expect_err("the decoding faults");
            assert_eq!(got.as_ref().err(), Some(&decoded), "{name}");
        }
        assert_eq!(
            got.map_err(|refusal| refusal.kind()),
            Err(Kind::Fault),
            "{name}"
        );
        let control = named(&rows, row.pair.expect("a fault's row names its control"));
        let passed = ran(control, Some(&planted));
        holds(control, &passed);
        assert!(
            passed
                .as_ref()
                .map_err(Refusal::kind)
                .err()
                .is_none_or(|kind| kind == Kind::Refused),
            "{}: {passed:?}",
            control.name
        );
    }
}

#[test]
fn a_label_that_folds_to_assumed_counts_as_assumed() {
    let rows = rows();
    let row = named(
        &rows,
        "a label that folds to assumed from a sharp s reads assumed",
    );
    let control = named(
        &rows,
        "a label of another letter beside a sharp s reads no reason",
    );
    checked(&[row, control]);
    assert_eq!(
        ran(row, None).expect("the gate's reasons"),
        Value::Array(vec![Value::String(Text::from(
            "alarm rows ['a1'] carry basis assumed"
        ))])
    );
}

fn pin_of<'v>(row: &'v Row, key: &str) -> &'v Value {
    let pins = object(
        object(row.args.get("record"), row.name).get("pins"),
        row.name,
    );
    pins.get(key)
        .unwrap_or_else(|| panic!("{}: the pin {key}", row.name))
}

#[test]
fn the_index_case_s_pin_arm_is_refused_by_the_pins_check_beside_its_first_call() {
    let rows = rows();
    let case = "the_index_is_judged_from_the_bytes_its_pin_covers";
    let (first, moved) = (
        named(&rows, &format!("{case} 1")),
        named(&rows, &format!("{case} 2")),
    );
    assert_eq!(
        pin_of(first, "runbooks_sha256"),
        pin_of(moved, "runbooks_sha256")
    );
    let mut record = record_support::record();
    let Some(Value::Object(pins)) = record.get_mut("pins") else {
        panic!("the recorded record holds pins");
    };
    pins.insert("runbooks_sha256", pin_of(moved, "runbooks_sha256").clone());
    let index = |row: &Row| {
        bytes_of(
            member(object(row.args.get("files"), row.name), "runbooks_sha256"),
            row.name,
        )
    };
    let mut ctx = record_support::context(PathBuf::from(NO_ROOT));
    for (key, data) in &mut ctx.files {
        if *key == "runbooks_sha256" {
            *data = index(first);
        }
    }
    assert_eq!(check_pins(&record, &ctx), Ok(()));
    for (key, data) in &mut ctx.files {
        if *key == "runbooks_sha256" {
            *data = index(moved);
        }
    }
    let refusal = check_pins(&record, &ctx).expect_err("the pin covers the first index");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(
        refusal.sentence(),
        &Text::from(
            "malformed readiness record: pin runbooks_sha256 is not the SHA-256 of docs/runbooks/failover/index.json"
        )
    );
}

/// The one row whose pin covers other bytes than its own index's: the index case's second call
/// keeps the first call's pin over a changed index.
const MOVED_PIN: &str = "the_index_is_judged_from_the_bytes_its_pin_covers 2";

/// The one row whose catalog pin is a text and no digest of its catalog's bytes: the empty text,
/// beside the row of a null pin, which alone reads the null pin's reason.
const EMPTY_PIN: &str = "an empty catalog pin reads no null pin's reason";

/// Each row that holds an index's text and a pin of it holds the SHA-256 of that text as the pin,
/// but the row [`MOVED_PIN`], and each row that holds the alarm catalog's bytes and a text as its
/// pin holds the SHA-256 of those bytes as the pin, but the row [`EMPTY_PIN`]. The runbook check
/// reads the index and the catalog from the row's files and compares
/// no pin, so a row's replay gives the row's recorded outcome, a refusal or a fault for some rows,
/// whatever its pins hold: no replay fails for a pin of other bytes, as one that a change of the
/// index's text or of the catalog's bytes left behind.
#[test]
fn each_row_s_pins_are_the_digests_of_its_index_and_its_catalog_but_two_stated_pins() {
    let rows = rows();
    for (key, count, stated) in [
        ("runbooks_sha256", 240, MOVED_PIN),
        ("alarms_sha256", 101, EMPTY_PIN),
    ] {
        let pinned: Vec<(&str, Vec<u8>, &str)> = rows
            .iter()
            .filter_map(|row| {
                let data = object(Some(row.args.get("files")?), row.name).get(key)?;
                let pins = object(Some(row.args.get("record")?), row.name).get("pins")?;
                let pin = text_of(object(Some(pins), row.name).get(key))?;
                Some((row.name, bytes_of(data, row.name)?, pin))
            })
            .collect();
        assert_eq!(pinned.len(), count, "the rows of a file and its pin {key}");
        let moved: Vec<&str> = pinned
            .iter()
            .filter(|(_, data, pin)| python::hexdigest(data) != *pin)
            .map(|(name, ..)| *name)
            .collect();
        assert_eq!(moved, [stated], "the rows whose {key} pins other bytes");
    }
}

/// `counted` runs the runbook check of `row` over `planted` with a README reader and a sections
/// check that count their calls, and returns the outcome with both counts.
fn counted(row: &Row, planted: &Planted) -> (Result<(), Refusal>, usize, usize) {
    laid(planted, row);
    let ctx = context(row, &planted.root);
    let mut sources = built(&planted.root, &planted.tools);
    let (mut reads, mut checks) = (0, 0);
    let got = check_alarms(&ctx).and_then(|alarms| {
        runbooks_with(
            object(row.args.get("record"), row.name),
            &ctx,
            alarms.as_ref(),
            &mut sources,
            || {
                reads += 1;
                readme_text(&ctx.root, INPUT_LIMIT)
            },
            |listed: &Value, text: Option<&str>, seen: &mut Seen, sources: &mut Sources| {
                checks += 1;
                check_sections(listed, text, seen, sources)
            },
        )
        .map(|_| ())
    });
    (got, reads, checks)
}

#[test]
fn one_check_reads_the_readme_once_and_checks_the_sections_list_once() {
    let rows = rows();
    let planted = planted();
    for (name, calls) in [
        (
            "a second entry that links the README reads the kept sections list",
            (1, 1),
        ),
        (
            "an entry that links the README reads the sections list at its own use",
            (1, 1),
        ),
        (
            "a DRAFT entry reads its reason and the absent catalog's",
            (1, 1),
        ),
        (
            "an index of no entry and no section reads no README",
            (0, 0),
        ),
        ("an entry is checked ahead of the README's read", (0, 0)),
        (
            "a verified entry whose linked anchor the README lacks reads the README once",
            (1, 1),
        ),
        (
            "a verified entry whose linked anchor stands beside an absent README reads the README once",
            (1, 1),
        ),
    ] {
        let row = named(&rows, name);
        let (got, reads, checks) = counted(row, &planted);
        assert_eq!((reads, checks), calls, "{name}: {got:?}");
        assert_eq!(
            got.is_ok(),
            outcome(row.result, name).0 == "value",
            "{name}"
        );
    }
}

#[test]
fn the_absent_index_case_s_pin_is_refused_by_the_pins_check_beside_a_null_pin() {
    let rows = rows();
    let case = "an_absent_index_reads_empty_and_a_pin_of_an_absent_index_is_refused";
    let (unpinned, pinned) = (
        named(&rows, &format!("{case} 1")),
        named(&rows, &format!("{case} 2")),
    );
    let mut ctx = record_support::context(PathBuf::from(NO_ROOT));
    for (key, data) in &mut ctx.files {
        if *key == "runbooks_sha256" {
            *data = None;
        }
    }
    let mut record = record_support::record();
    for (row, refused) in [(unpinned, false), (pinned, true)] {
        let Some(Value::Object(pins)) = record.get_mut("pins") else {
            panic!("the recorded record holds pins");
        };
        pins.insert("runbooks_sha256", pin_of(row, "runbooks_sha256").clone());
        let got = check_pins(&record, &ctx);
        if refused {
            let refusal = got.expect_err("a pin of an absent index");
            assert_eq!(refusal.kind(), Kind::Refused);
            assert_eq!(
                refusal.sentence(),
                &Text::from(
                    "malformed readiness record: pin runbooks_sha256 names docs/runbooks/failover/index.json, which is absent"
                )
            );
        } else {
            assert_eq!(got, Ok(()), "{}", row.name);
        }
    }
}

/// Two entries of one index anchor one declaration, and each links the README. The README's reader
/// here, which the check calls behind the first entry's actions, gates the anchored source out of
/// a production build in the line of its parent that declares it. The second entry's action takes
/// the anchor the first resolved, so the check returns what the row records, with both entries
/// verified. A second check, whose `Seen` is its own, walks the changed parent and refuses the
/// first entry's anchor as test code. A check that kept one read of the source's bytes and resolved
/// the anchor again for each entry would refuse the second entry in the first check.
#[test]
fn the_entries_of_one_check_resolve_one_anchor_once() {
    let rows = rows();
    let row = named(
        &rows,
        "a second entry that links the README reads the kept sections list",
    );
    let planted = planted();
    laid(&planted, row);
    let ctx = context(row, &planted.root);
    let mut sources = built(&planted.root, &planted.tools);
    let parent = planted.root.join("crates/kestrike/src/lib.rs");
    let mut reads = 0;
    let got = check_alarms(&ctx).and_then(|alarms| {
        let checked = runbooks_with(
            object(row.args.get("record"), row.name),
            &ctx,
            alarms.as_ref(),
            &mut sources,
            || {
                reads += 1;
                let declared = fs::read_to_string(&parent).expect("the parent reads");
                let gated = declared.replacen("\nmod config;\n", "\n#[cfg(test)] mod config;\n", 1);
                assert_ne!(gated, declared, "the parent declares the module");
                fs::write(&parent, gated).expect("the parent is rewritten");
                readme_text(&ctx.root, INPUT_LIMIT)
            },
            check_sections,
        )?;
        valued(row, alarms.as_ref(), checked)
    });
    assert_eq!(reads, 1);
    holds(row, &got);
    let refusal = checked_index(row, &planted.root, &mut sources)
        .expect_err("a second check walks the changed parent");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(
        refusal.sentence(),
        &Text::from(
            "malformed runbook index: runbook RB-hold-device is STALE: its action anchor crates/kestrike/src/config.rs 'pub fn load' does not resolve as production code: producer crates/kestrike/src/config.rs is test code"
        )
    );
}

/// The entry's action and a listed section anchor one declaration of one source. The README's reader
/// here rewrites that source before it reads the README, which the check reads behind the entry's
/// actions, so the bytes on disk no longer declare the symbol when the sections are checked. Handed
/// the `Seen` of the entries, the sections check takes the anchor the action resolved, and the check
/// returns the statuses and the reasons the row records. Handed a fresh `Seen`, it reads the source
/// again and refuses the section's anchor. A check whose kept anchor gave the source's bytes as they
/// stand at its later use would return too, with the rehearsed entry read `STALE` by the digest over
/// the rewritten source.
#[test]
fn the_sections_check_resolves_an_entry_s_source_through_the_entries_seen() {
    let rows = rows();
    let source = "crates/kestrike/src/storage/store/dynamo.rs";
    for name in [
        "a DRAFT entry's action and a listed section anchor one source",
        "a rehearsed entry's action and the section it links anchor one source",
    ] {
        let row = named(&rows, name);
        for shared in [true, false] {
            let planted = planted();
            laid(&planted, row);
            let ctx = context(row, &planted.root);
            let mut sources = built(&planted.root, &planted.tools);
            let got = check_alarms(&ctx).and_then(|alarms| {
                let checked = runbooks_with(
                    object(row.args.get("record"), row.name),
                    &ctx,
                    alarms.as_ref(),
                    &mut sources,
                    || {
                        fs::write(planted.root.join(source), "pub fn text() {}\n")
                            .expect("the source is rewritten");
                        readme_text(&ctx.root, INPUT_LIMIT)
                    },
                    |listed: &Value, text: Option<&str>, seen: &mut Seen, sources: &mut Sources| {
                        if shared {
                            check_sections(listed, text, seen, sources)
                        } else {
                            check_sections(listed, text, &mut Seen::default(), sources)
                        }
                    },
                )?;
                valued(row, alarms.as_ref(), checked)
            });
            if shared {
                holds(row, &got);
            } else {
                let refusal = got.expect_err("a fresh Seen reads the rewritten source");
                assert!(
                    refusal
                        .sentence()
                        .contains(&Text::from("declares no 'pub fn classify'")),
                    "{name}: {refusal:?}"
                );
            }
        }
    }
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "sources is built over ctx.root")]
fn a_check_over_sources_of_another_root_panics_in_debug_builds() {
    let rows = rows();
    let row = named(
        &rows,
        "a DRAFT entry reads its reason and the absent catalog's",
    );
    let (one, other) = (planted(), planted());
    holds(row, &ran(row, Some(&one)));
    let mut sources = built(&other.root, &other.tools);
    let _ = checked_index(row, &one.root, &mut sources);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "sources is built over root")]
fn a_digest_over_sources_of_another_root_panics_in_debug_builds() {
    let rows = rows();
    let row = named(
        &rows,
        "a runbook that cites no anchor gives the digest of its bytes",
    );
    let (one, other) = (planted(), planted());
    holds(row, &ran(row, Some(&one)));
    let mut sources = built(&other.root, &other.tools);
    let _ = entry_digest(&Text::from(RUNBOOK), &one.root, &mut sources);
}

#[test]
fn an_action_source_over_the_input_limit_is_refused_before_its_read() {
    let rows = rows();
    let at = named(
        &rows,
        "an action source of the input limit reads its entry's status",
    );
    let past = named(&rows, "an action source past the input limit is refused");
    let planted = planted();
    assert!(ran(at, Some(&planted)).is_ok(), "{}", at.name);
    holds(at, &ran(at, Some(&planted)));
    let refusal = ran(past, Some(&planted)).expect_err("a source past the limit");
    holds(past, &Err(refusal.clone()));
    assert!(
        refusal
            .sentence()
            .contains(&Text::from(format!("{INPUT_LIMIT}").as_str())),
        "{refusal:?}"
    );
}

fn parsed(text: &str) -> Value {
    crate::json::parse(text).unwrap_or_else(|why| panic!("{text}: {why:?}"))
}

#[test]
fn a_game_day_rung_counts_only_beside_a_free_package_that_injects_a_fault_and_lists_the_runbook() {
    let rows = rows();
    let mut ctx = context(
        named(&rows, "no catalog bytes give none"),
        Path::new(NO_ROOT),
    );
    let both = r#"["tabletop", "game-day"]"#;
    let cases = [
        ("VERIFIED", both, "causal", "[]", "RB-a", 0),
        ("VERIFIED", both, "rehearsal", "[]", "RB-a", 0),
        ("VERIFIED", both, "tabletop", "[]", "RB-a", 1),
        (
            "VERIFIED",
            both,
            "causal",
            r#"["budget x is null"]"#,
            "RB-a",
            1,
        ),
        ("VERIFIED", both, "causal", "[]", "RB-b", 1),
        ("VERIFIED WITH LIMITATIONS", both, "causal", "[]", "RB-b", 1),
        ("STALE", both, "causal", "[]", "RB-b", 0),
        ("VERIFIED", r#"["tabletop"]"#, "causal", "[]", "RB-b", 0),
    ];
    for (status, rungs, mode, blocked, listed, count) in cases {
        let index = format!(
            r#"{{"index": "failover-runbooks", "version": 2, "sections": [],
                "entries": [{{"id": "RB-a", "rungs": {rungs}}}]}}"#
        );
        ctx.files = vec![("runbooks_sha256", Some(index.into_bytes()))];
        let of = |text: String| match parsed(&text) {
            Value::Object(object) => object,
            other => panic!("{other:?}"),
        };
        ctx.packages = Some(of(format!(r#"{{"GD-1": {{"runbooks": ["{listed}"]}}}}"#)));
        let statuses = of(format!(r#"{{"RB-a": "{status}"}}"#));
        let gamedays = of(format!(
            r#"{{"GD-1": {{"mode": "{mode}", "blocked": {blocked}}}}}"#
        ));
        let found = unstaged(&ctx, &statuses, &gamedays).expect("the documents read");
        let case = (status, rungs, mode, blocked, listed);
        assert_eq!(found.len(), count, "{case:?}: {found:?}");
        ctx.packages = None;
        let absent = unstaged(&ctx, &statuses, &Object::new()).expect("the documents read");
        let climbed = status != "STALE" && rungs == both;
        assert_eq!(absent.len(), usize::from(climbed), "{case:?}: {absent:?}");
    }
}

#[test]
fn a_live_rung_over_a_step_that_names_no_command_keeps_the_gate_open() {
    let unnamed = "### Step 1: x\n\n- **Action:** `TBD - BLOCKS EXECUTION`. The act is `retire`.\n";
    let behind = "### Step 1: x\n\n- **Action:** stop it: `TBD - BLOCKS EXECUTION` (no unit).\n";
    let named = "### Step 1: x\n\n- **Action:** run `true`. Its log's read is\n  `TBD - BLOCKS EXECUTION`.\n";
    let live = r#"["tabletop", "isolated-live"]"#;
    let cases = [
        ("VERIFIED", live, unnamed, 1),
        ("VERIFIED", live, behind, 1),
        ("VERIFIED", r#"["tabletop", "game-day"]"#, unnamed, 1),
        ("VERIFIED", r#"["tabletop"]"#, unnamed, 0),
        ("VERIFIED", live, named, 0),
    ];
    for (status, rungs, page, count) in cases {
        let entry = parsed(&format!(
            r#"{{"id": "RB-a", "file": "a.md", "status": "{status}", "rungs": {rungs}, "limitations": []}}"#
        ));
        let pages = BTreeMap::from([(Text::from("a.md"), page.to_owned())]);
        let found = reasons(&[(&entry, None)], &BTreeMap::new(), &pages).expect("the entry reads");
        assert_eq!(found.len(), count, "{status} {rungs}: {found:?}");
        let stale = [(&entry, Some(Text::from("stale")))];
        let stale = reasons(&stale, &BTreeMap::new(), &pages).expect("the entry reads");
        assert_eq!(stale, [Text::from("stale")]);
    }
}
