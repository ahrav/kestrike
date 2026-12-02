//! The cases hold [`check_alarms`], [`monitors`], [`check_runbooks`] and [`entry_digest`] to the
//! results that `runbooks_recorded.json` records for each arrangement. A row of the runbook check or
//! of the digest runs over a scratch tree of the recorded sources, tracked with git, with the row's
//! documents written beside them, and builds its `Sources` with stand-ins for Cargo, the lister and
//! the Python command.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::{check_alarms, check_runbooks, entry_digest, monitors};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{Object, Value};
use crate::measurement_frame::Sources;
use crate::measurement_frame::tracked_tree::{self, starts};
use crate::paths::tests::Scratch;
use crate::readiness::documents_support::{self, text_of};
use crate::readiness::sources::tests::{ModuleStandIns, built, module_stand_ins, python};
use crate::readiness::{Cited, Context};
use crate::text::Text;

const RECORDED: &str = include_str!("runbooks_recorded.json");

static VALUES: std::sync::LazyLock<Object> = std::sync::LazyLock::new(|| {
    documents_support::admitted(RECORDED).unwrap_or_else(|why| panic!("{why}"))
});

struct Row {
    name: &'static str,
    used: &'static str,
    case: Option<&'static str>,
    files: Option<&'static Object>,
    args: &'static Object,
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

fn rows() -> Vec<Row> {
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
    let content = word(Some(content), "a recorded file");
    if content == "<dir>" {
        fs::create_dir_all(&at).expect("the directory is made");
        return;
    }
    fs::create_dir_all(at.parent().expect("a file has a directory"))
        .expect("the file's directory is made");
    if content == "<fifo>" {
        fifo(&at);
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
        fs::write(&at, latin(&unbodied(content))).expect("the file is written");
    }
}

struct Planted {
    scratch: Scratch,
    root: PathBuf,
    tools: ModuleStandIns,
    extra: std::cell::RefCell<Vec<PathBuf>>,
}

/// The stand-ins write these names to the start log.
const STAND_INS: [&str; 3] = ["python", "cargo", "lister"];

/// `planted` writes the recorded sources under a fresh scratch directory, tracks them with git and
/// writes the stand-ins beside the tree; each row then writes its documents.
fn planted() -> Planted {
    let scratch = Scratch::new("runbooks");
    let root = scratch.0.join("tree");
    for (path, content) in object(tree().get("sources"), "the sources").iter() {
        written(&root, path, content);
    }
    tracked_tree::tracked_tree(&root);
    let Some(Value::Array(declared)) = tree().get("declared") else {
        panic!("the tree declares a list");
    };
    let declared: Vec<&str> = declared
        .iter()
        .map(|line| word(Some(line), "a declaration"))
        .collect();
    let tools = module_stand_ins(&scratch.0, &declared);
    Planted {
        scratch,
        root,
        tools,
        extra: std::cell::RefCell::new(Vec::new()),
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
fn laid(planted: &Planted, row: &Row) {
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
    for at in planted.extra.borrow_mut().drain(..) {
        removed(&at);
    }
    let sources = object(tree().get("sources"), "the sources");
    for (path, content) in documents {
        assert!(
            sources.get_text(&path).is_none()
                && !path.ends_with(&Text::from(".rs"))
                && !path.ends_with(&Text::from(".py")),
            "{}: the document {path:?}",
            row.name
        );
        if !path.starts_with(&Text::from("docs/")) {
            let at = root.join(path.to_os().expect("a recorded path has an encoding"));
            planted.extra.borrow_mut().push(at);
        }
        written(root, &path, content);
    }
}

fn sourced(planted: &Planted, python: std::ffi::OsString) -> Sources {
    let tools = ModuleStandIns {
        cargo: planted.tools.cargo.clone(),
        python,
        log: planted.tools.log.clone(),
    };
    built(&planted.root, &tools)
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
fn context(row: &Row, root: &Path) -> Context {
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
fn checked_index(row: &Row, root: &Path, sources: &mut Sources) -> Result<Value, Refusal> {
    let ctx = context(row, root);
    let alarms = match row.args.get("rows") {
        Some(rows) => rows_of(rows, row.name),
        None => check_alarms(&ctx)?,
    };
    let record = object(row.args.get("record"), row.name);
    let (statuses, cross_check, open) = check_runbooks(record, &ctx, alarms.as_ref(), sources)?;
    let reasons = monitors(alarms.as_ref())?;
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

fn ran(row: &Row, planted: Option<&Planted>) -> Result<Value, Refusal> {
    let tree = || {
        let planted = planted.expect("a row of the runbook check or the digest runs over a tree");
        laid(planted, row);
        let sources = sourced(planted, planted.tools.python.clone());
        assert_eq!(sources.python(), planted.tools.python.as_os_str());
        assert_eq!(sources.cargo(), planted.tools.cargo.as_os_str());
        (planted, sources)
    };
    match row.used {
        "check" => {
            let (planted, mut sources) = tree();
            checked_index(row, &planted.root, &mut sources)
        }
        "entry_digest" => {
            let (planted, mut sources) = tree();
            let Value::String(path) = member(row.args, "path") else {
                panic!("{}: the path is a text", row.name);
            };
            entry_digest(path, &planted.root, &mut sources)
                .map(|digest| Value::String(digest.into()))
        }
        "check_alarms" => check_alarms(&context(row, Path::new(".")))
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

fn expected(row: &Row) -> (&'static str, &'static Value) {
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
            let named = raised
                .strip_prefix("KeyError ")
                .or_else(|| raised.strip_prefix("fault "));
            if let Some(key) = named {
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

fn checked(rows: &[&Row]) {
    let planted = rows
        .iter()
        .any(|row| matches!(row.used, "check" | "entry_digest"))
        .then(planted);
    for row in rows {
        holds(row, &ran(row, planted.as_ref()));
    }
    if let Some(planted) = planted {
        let logged = starts(&planted.tools.log);
        assert!(
            logged
                .iter()
                .all(|start| STAND_INS.contains(&start.as_str())),
            "{logged:?}"
        );
    }
}

fn named<'r>(rows: &'r [Row], name: &str) -> &'r Row {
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

/// The separate logs distinguish two executables that both record `python`, so the start the first
/// log holds is the stand-in's that the `Sources` names.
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
    assert!(logged.iter().any(|start| start == "python"), "{logged:?}");
    assert!(
        logged
            .iter()
            .all(|start| STAND_INS.contains(&start.as_str())),
        "{logged:?}"
    );
    let other = planted.scratch.0.join("other");
    fs::create_dir(&other).expect("the other stand-in's directory is made");
    let other_log = other.join("starts.log");
    python(&other.join("python"), &other_log, &["def check"]);
    let mut elsewhere = sourced(&planted, other.join("python").into_os_string());
    holds(row, &checked_index(row, &planted.root, &mut elsewhere));
    assert_eq!(starts(&other_log), ["python"]);
    assert_eq!(starts(&planted.tools.log), logged);
    let placed = named(
        &rows,
        "a_source_a_readme_section_cites_is_anchored_in_the_sections_list_and_bound_by_a_linking_entry 1",
    );
    holds(placed, &ran(placed, Some(&planted)));
    let placing = starts(&planted.tools.log);
    for tool in ["cargo", "lister"] {
        assert!(placing.iter().any(|start| start == tool), "{placing:?}");
    }
    assert!(
        placing
            .iter()
            .all(|start| STAND_INS.contains(&start.as_str())),
        "{placing:?}"
    );
}

#[test]
fn a_pin_held_twice_in_the_files_is_a_fault_beside_a_pin_held_once() {
    let rows = rows();
    let row = named(&rows, "no catalog bytes give none");
    let mut ctx = context(row, Path::new("."));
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
    case_rows(
        "a_source_a_readme_section_cites_is_anchored_in_the_sections_list_and_bound_by_a_linking_entry",
        15,
    );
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
    assert_eq!(rows.len(), 437);
    assert_eq!(rows.iter().filter(|row| row.differs.is_some()).count(), 5);
}

#[test]
fn each_row_of_no_carried_case_gives_the_script_s_result_or_its_stated_difference() {
    let rows = rows();
    let held: Vec<&Row> = rows.iter().filter(|row| row.case.is_none()).collect();
    assert_eq!(held.len(), 153);
    checked(&held);
}

/// Each control's recorded outcome differs from its row's, so a row whose rule the library skips
/// reads its control's outcome and fails.
#[test]
fn each_row_holds_another_outcome_than_its_control() {
    let rows = rows();
    let mut pairs = 0;
    for row in &rows {
        let Some(pair) = row.pair else {
            continue;
        };
        assert_ne!(row.result, named(&rows, pair).result, "{}", row.name);
        pairs += 1;
    }
    assert_eq!(pairs, 115);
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

const FAULTS: [&str; 16] = [
    "files without the catalog's key are a fault",
    "files without the index's key are a fault",
    "files without the catalog's key are a fault in the catalog's check",
    "a record without pins is a fault beside a catalog",
    "pins without the catalog's pin are a fault beside a catalog",
    "alarm rows handed in without a runbook are a fault",
    "alarm rows handed in without a severity are a fault where the runbook has no entry",
    "alarm rows handed in without a severity are a fault where the runbook has an entry",
    "a record without pins is a fault ahead of a page row without an entry",
    "a fault of the live rungs' read stands ahead of a repeated id",
    "a basis that is a list of labels is a fault",
    "a basis that is a text is a fault",
    "a basis label that is a number is a fault",
    "a row that is no object is a fault",
    "a decimal reference of 4,301 digits is a fault the check passes on",
    "a decimal reference of 4,301 digits is a fault the digest passes on",
];

#[test]
fn each_fault_fires_beside_its_control() {
    let rows = rows();
    let planted = planted();
    for name in FAULTS {
        let row = named(&rows, name);
        let got = ran(row, Some(&planted));
        holds(row, &got);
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
