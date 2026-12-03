//! Control cases of the cuts, the keys and the walk over tables and documents that each case writes.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::PathBuf;

use kestrike_tools::json::{self, Value};
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::text::Text;

use super::cuts::cut_all;
use super::held::held_in;
use super::read::{Form, read_text};
use super::walking::{Kind, walk};
use super::{Cut, Region, Step, Table, cut, document, held, table, top};
use crate::scratch_support::scratch_root;

/// A directory of mode 0700 that the case made under a fresh name in the scratch root; drop removes it.
pub(super) struct Tree(PathBuf);

impl Tree {
    pub(super) fn new() -> Self {
        Self(
            make_temp_dir("readiness-words-", scratch_root())
                .expect("the scratch directory is made"),
        )
    }

    pub(super) fn write(&self, path: &str, bytes: &[u8]) -> PathBuf {
        let at = self.0.join(path);
        let parent = at.parent().expect("a written path has a parent");
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .expect("the parent is made");
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&at)
            .and_then(|mut file| file.write_all(bytes))
            .unwrap_or_else(|error| panic!("{}: {error}", at.display()));
        at
    }

    fn walk(&self, kind: Kind) -> Vec<String> {
        walk(&self.0.join("tables"), &self.0, kind)
    }

    fn row(&self, row: &str) -> Vec<String> {
        let table = read_text("tables/t.json", &format!("{{\"rows\": [{row}]}}"))
            .unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
        held_in(&self.0, &table.rows()[0])
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.0);
        if !std::thread::panicking() {
            removed.expect("the case's directory is removed");
        }
    }
}

fn words(region: &str, keys: &str) -> String {
    format!(r#"{{"case": "c", "document": "doc.md", "region": {region}{keys}}}"#)
}

fn text(region: Result<Region, String>) -> String {
    match region {
        Ok(Region::Text(text)) => text,
        other => panic!("a text region: {other:?}"),
    }
}

fn refused(region: Result<Region, String>) -> String {
    region.expect_err("the cut fails")
}

const RUNBOOK: &str = "# RB-x

| Status | VERIFIED |
| Verification | read on   main |
| Verification log | kept |
| Bare | open
| Outcome | the run held |

## The capacity proof of step 4

Capacity holds  at
four.
### Step 70: Other
- **Action:** wait
### Step 7: Abandon
- **Precondition:** the gate holds it
- **Target proof:** the retry's   operation id
  and more.
- **Action:** send `Abandon`
## Next
### Step G1: Deviate
- **Deviation:** the hold
  stays.
- **Effect:** none
- **Effect:** twice

| `handoff-due` | page | the handoff is late | the report | [RB-x](RB-x.md) |
| `short-row` | page | three |
| `twice` | a | b | c | d |
| `twice` | a | b | c | d |
";

fn step(name: &str) -> Cut {
    Cut::Step(name.to_owned())
}

fn field(step: &str, field: &str) -> Cut {
    Cut::Field {
        step: step.to_owned(),
        field: field.to_owned(),
    }
}

#[test]
fn a_step_runs_from_its_heading_to_the_next_line_that_opens_with_a_hash_joined() {
    assert_eq!(
        text(cut_all(RUNBOOK, &[step("7")])),
        "### Step 7: Abandon - **Precondition:** the gate holds it - **Target proof:** the retry's \
         operation id and more. - **Action:** send `Abandon`"
    );
    assert_eq!(
        text(cut_all(RUNBOOK, &[step("70")])),
        "### Step 70: Other - **Action:** wait"
    );
    assert_eq!(
        refused(cut_all(RUNBOOK, &[step("8")])),
        "cut step \"8\": no line opens with it"
    );
    let twice = format!("{RUNBOOK}### Step 7: again\n");
    assert_eq!(
        refused(cut_all(&twice, &[step("7")])),
        "cut step \"7\": 2 lines open with it"
    );
}

#[test]
fn a_field_runs_to_the_next_field_of_its_step_or_the_step_s_end_joined() {
    assert_eq!(
        text(cut_all(RUNBOOK, &[field("7", "Target proof")])),
        "the retry's operation id and more."
    );
    assert_eq!(
        text(cut_all(RUNBOOK, &[field("7", "Action")])),
        "send `Abandon`"
    );
    assert_eq!(
        text(cut_all(RUNBOOK, &[field("G1", "Deviation")])),
        "the hold stays."
    );
    assert_eq!(
        refused(cut_all(RUNBOOK, &[field("G1", "Effect")])),
        "cut step \"G1\" field \"Effect\": 2 lines open with it"
    );
    assert_eq!(
        refused(cut_all(RUNBOOK, &[field("G1", "Precondition")])),
        "cut step \"G1\" field \"Precondition\": no line opens with it"
    );
    assert_eq!(
        refused(cut_all(RUNBOOK, &[field("9", "Action")])),
        "cut step \"9\" field \"Action\": no line opens with it"
    );
}

#[test]
fn a_section_runs_from_its_heading_line_to_the_next_line_that_opens_with_two_hashes() {
    let section = |heading: &str| Cut::Section(heading.to_owned());
    let text_of = "## A b\nq\n## A\nx  y\n### c\n## B\nz\n## C\n## D\n";
    assert_eq!(text(cut_all(text_of, &[section("## A")])), "## A x y ### c");
    assert_eq!(text(cut_all(text_of, &[section("## C")])), "## C");
    assert_eq!(text(cut_all(text_of, &[section("## D")])), "## D");
    assert_eq!(
        refused(cut_all(text_of, &[section("## E")])),
        "cut section \"## E\": no line opens with it"
    );
    assert_eq!(
        refused(cut_all("## A\n", &[section("## A"), section("## A")])),
        "cut section \"## A\": no line opens with it"
    );
    assert_eq!(
        refused(cut_all(
            &format!("{text_of}## A\nagain\n"),
            &[section("## A")]
        )),
        "cut section \"## A\": 2 lines open with it"
    );
}

#[test]
fn a_row_is_the_text_between_its_name_s_cell_and_the_closing_pipe() {
    let row = |name: &str| Cut::Row(name.to_owned());
    assert_eq!(
        text(cut_all(RUNBOOK, &[row("Verification")])),
        "read on   main"
    );
    assert_eq!(text(cut_all(RUNBOOK, &[row("Status")])), "VERIFIED");
    assert_eq!(
        refused(cut_all(RUNBOOK, &[row("Bare")])),
        "cut row \"Bare\": its line has no closing \" |\""
    );
    assert_eq!(
        refused(cut_all(RUNBOOK, &[row("Owner")])),
        "cut row \"Owner\": no line opens with it"
    );
    assert_eq!(
        refused(cut_all(
            &format!("{RUNBOOK}| Status | again |\n"),
            &[row("Status")]
        )),
        "cut row \"Status\": 2 lines open with it"
    );
    assert_eq!(
        refused(cut_all("| Empty |  |\n", &[row("Empty")])),
        "cut row \"Empty\": the cut leaves an empty text"
    );
}

#[test]
fn a_line_is_the_whole_line_that_opens_with_its_text() {
    let line = |lead: &str| Cut::Line(lead.to_owned());
    assert_eq!(
        text(cut_all(RUNBOOK, &[line("| Outcome |")])),
        "| Outcome | the run held |"
    );
    assert_eq!(
        refused(cut_all(RUNBOOK, &[line("| Owner |")])),
        "cut line \"| Owner |\": no line opens with it"
    );
    assert_eq!(
        refused(cut_all(RUNBOOK, &[line("| Verification")])),
        "cut line \"| Verification\": 2 lines open with it"
    );
}

#[test]
fn a_decision_row_gives_one_of_its_five_stripped_cells() {
    let cells = |id: &str, cell| Cut::Cells {
        id: id.to_owned(),
        cell,
    };
    assert_eq!(
        text(cut_all(RUNBOOK, &[cells("handoff-due", 0)])),
        "`handoff-due`"
    );
    assert_eq!(
        text(cut_all(RUNBOOK, &[cells("handoff-due", 2)])),
        "the handoff is late"
    );
    assert_eq!(
        text(cut_all(RUNBOOK, &[cells("handoff-due", 4)])),
        "[RB-x](RB-x.md)"
    );
    assert_eq!(
        refused(cut_all(RUNBOOK, &[cells("handoff-due", 5)])),
        "cut cells \"handoff-due\" cell 5: cell 5 lies beyond the row's five cells"
    );
    assert_eq!(
        refused(cut_all(RUNBOOK, &[cells("short-row", 1)])),
        "cut cells \"short-row\" cell 1: its row holds 3 cells, and five are asked"
    );
    assert_eq!(
        refused(cut_all(RUNBOOK, &[cells("twice", 1)])),
        "cut cells \"twice\" cell 1: 2 decision rows lead with it"
    );
    assert_eq!(
        refused(cut_all(RUNBOOK, &[cells("absent", 1)])),
        "cut cells \"absent\" cell 1: 0 decision rows lead with it"
    );
    let fenced = "```\n| `handoff-due` | a | b | c | d |\n```\n";
    assert_eq!(
        refused(cut_all(fenced, &[cells("handoff-due", 1)])),
        "cut cells \"handoff-due\" cell 1: 0 decision rows lead with it"
    );
}

const RECORD: &str = r#"{"entries": [{"id": "A", "steps": "one", "list": ["p", "q"]},
    {"id": "B", "steps": ""}, {"id": "B", "steps": "x"}], "n": 1}"#;

fn member(path: &[Step]) -> Cut {
    Cut::Member(path.to_vec())
}

fn key(name: &str) -> Step {
    Step::Key(name.to_owned())
}

fn texts(items: &[&str]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|item| Value::String(Text::from(*item)))
            .collect(),
    )
}

#[test]
fn a_member_path_walks_keys_indexes_ids_and_every_element() {
    let entries = key("entries");
    let id = |name: &str| Step::Id(name.to_owned());
    let walked = |path: &[Step]| cut_all(RECORD, &[member(path)]);
    assert_eq!(
        text(walked(&[entries.clone(), Step::Index(0), key("steps")])),
        "one"
    );
    assert_eq!(
        text(walked(&[entries.clone(), Step::Index(-3), key("id")])),
        "A"
    );
    assert_eq!(
        walked(&[entries.clone(), id("A"), key("list")]),
        Ok(Region::Value(texts(&["p", "q"])))
    );
    assert_eq!(
        walked(&[entries.clone(), Step::Every, key("id")]),
        Ok(Region::Value(texts(&["A", "B", "B"])))
    );
    for (path, reason) in [
        (
            vec![entries.clone(), Step::Index(3)],
            "the index 3 lies beyond a list of 3",
        ),
        (
            vec![entries.clone(), Step::Index(-4)],
            "the index -4 lies beyond a list of 3",
        ),
        (
            vec![entries.clone(), id("B")],
            "2 elements have the id \"B\"",
        ),
        (
            vec![entries.clone(), id("C")],
            "0 elements have the id \"C\"",
        ),
        (vec![key("missing")], "the key \"missing\" is absent"),
        (
            vec![key("n"), key("x")],
            "the step \"x\" names a key of no object",
        ),
        (
            vec![key("n"), Step::Index(0)],
            "the step 0 names an element of no list",
        ),
        (
            vec![entries.clone(), Step::Index(1), key("steps")],
            "the cut leaves an empty text",
        ),
    ] {
        let shown = member(&path).to_string();
        assert_eq!(refused(walked(&path)), format!("{shown}: {reason}"));
    }
    assert!(
        refused(cut_all("{\"a\": 1, \"a\": 2}", &[member(&[])]))
            .contains("the document is no JSON")
    );
    assert!(refused(cut_all("# text", &[member(&[])])).contains("the document is no JSON"));
    assert_eq!(
        refused(cut_all(
            RECORD,
            &[member(&[entries]), Cut::After("x".to_owned())]
        )),
        "cut after \"x\": the region is no text"
    );
}

#[test]
fn after_before_and_after_last_cut_at_the_first_or_last_place_of_their_mark() {
    let cuts = |each: Cut| cut_all("a|b|c", &[each]);
    assert_eq!(text(cuts(Cut::After("|".to_owned()))), "b|c");
    assert_eq!(text(cuts(Cut::Before("|".to_owned()))), "a");
    assert_eq!(text(cuts(Cut::AfterLast("|".to_owned()))), "c");
    for each in [
        Cut::After("#".to_owned()),
        Cut::Before("#".to_owned()),
        Cut::AfterLast("#".to_owned()),
    ] {
        let shown = each.to_string();
        assert_eq!(refused(cuts(each)), format!("{shown}: the mark is absent"));
    }
    assert_eq!(
        refused(cuts(Cut::After("c".to_owned()))),
        "cut after \"c\": the cut leaves an empty text"
    );
    assert_eq!(
        refused(cuts(Cut::Before("a".to_owned()))),
        "cut before \"a\": the cut leaves an empty text"
    );
}

#[test]
fn flat_joins_a_text_or_a_list_of_texts_with_one_blank() {
    assert_eq!(text(cut_all(" a \n\u{1f} b  ", &[Cut::Flat])), "a b");
    let list = r#"{"x": ["a  b", "c\n"], "y": ["a", 1], "z": {"a": "b"}, "e": []}"#;
    let flat = |name: &str| cut_all(list, &[member(&[key(name)]), Cut::Flat]);
    assert_eq!(text(flat("x")), "a b c");
    assert_eq!(
        refused(flat("y")),
        "cut flat: the region is a list that holds no text"
    );
    assert_eq!(refused(flat("z")), "cut flat: the region is no text");
    assert_eq!(refused(flat("e")), "cut flat: the cut leaves an empty text");
}

#[test]
fn cut_reads_its_cuts_in_the_json_form_of_a_region() {
    let cuts = |text: &str| json::parse(text).expect("the cuts read");
    assert_eq!(
        text(cut(
            RUNBOOK,
            &cuts(r#"[{"step": "7", "field": "Target proof"}, {"before": " and"}]"#)
        )),
        "the retry's operation id"
    );
    assert_eq!(
        refused(cut(RUNBOOK, &cuts(r#"[{"step": "8"}]"#))),
        "cut step \"8\": no line opens with it"
    );
    assert_eq!(
        refused(cut(RUNBOOK, &cuts(r#"[{"steps": "7"}]"#))),
        "the cut {\"steps\": \"7\"} is unknown"
    );
    assert_eq!(
        refused(cut(RUNBOOK, &cuts(r#"{"step": "7"}"#))),
        "region is no list of cuts"
    );
    let id = |name: &str| Step::Id(name.to_owned());
    for (text_of, form, direct) in [
        (RUNBOOK, r#"{"step": "7"}"#, step("7")),
        (
            RUNBOOK,
            r#"{"field": "Action", "step": "7"}"#,
            field("7", "Action"),
        ),
        (
            RUNBOOK,
            "{\"section\": \"## The capacity proof of step 4\"}",
            Cut::Section("## The capacity proof of step 4".to_owned()),
        ),
        (
            RUNBOOK,
            r#"{"row": "Status"}"#,
            Cut::Row("Status".to_owned()),
        ),
        (
            RUNBOOK,
            r#"{"line": "| Outcome |"}"#,
            Cut::Line("| Outcome |".to_owned()),
        ),
        (
            RUNBOOK,
            r#"{"cell": 4, "cells": "handoff-due"}"#,
            Cut::Cells {
                id: "handoff-due".to_owned(),
                cell: 4,
            },
        ),
        (
            RECORD,
            r#"{"member": ["entries", "*", "id"]}"#,
            member(&[key("entries"), Step::Every, key("id")]),
        ),
        (
            RECORD,
            r#"{"member": ["entries", {"id": "A"}, "list", -1]}"#,
            member(&[key("entries"), id("A"), key("list"), Step::Index(-1)]),
        ),
        (RUNBOOK, r#"{"after": "| "}"#, Cut::After("| ".to_owned())),
        (RUNBOOK, r#"{"before": "| "}"#, Cut::Before("| ".to_owned())),
        (
            RUNBOOK,
            r#"{"after_last": "| "}"#,
            Cut::AfterLast("| ".to_owned()),
        ),
        (RUNBOOK, r#"{"flat": true}"#, Cut::Flat),
    ] {
        let read = cut(text_of, &cuts(&format!("[{form}]")));
        assert!(read.is_ok(), "{form}: {read:?}");
        assert_eq!(read, cut_all(text_of, &[direct]), "{form}");
    }
}

#[test]
fn every_row_of_the_committed_table_holds_through_held() {
    let gamedays = table("gamedays").unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
    assert!(!gamedays.rows().is_empty());
    for row in gamedays.rows() {
        assert_eq!(held(row), Ok(()), "case {}", row.case());
    }
    assert!(document("verification/readiness/gamedays.json").is_ok());
    assert_eq!(
        document(
            &top()
                .join("verification/readiness/gamedays.json")
                .display()
                .to_string()
        ),
        Err("the path is absolute".to_owned())
    );
    assert_eq!(
        document("verification/../verification/readiness/gamedays.json"),
        Err("the path holds ..".to_owned())
    );
}

const LINE: &str = "tables/t.json row 0 case c: document doc.md: ";

fn failed(lines: Vec<String>, reasons: &[&str]) {
    let asked: Vec<String> = reasons
        .iter()
        .map(|reason| format!("{LINE}{reason}"))
        .collect();
    assert_eq!(lines, asked);
}

#[test]
fn each_key_holds_on_its_marks_and_fails_with_the_table_the_row_the_document_and_the_word() {
    let tree = Tree::new();
    tree.write("doc.md", b"start alpha beta alpha end");
    let whole = |keys: &str| tree.row(&words("[]", keys));
    for keys in [
        r#", "in": ["alpha", "beta"]"#,
        r#", "out": ["delta"]"#,
        r#", "count": {"alpha": 2, "beta": 1}"#,
        r#", "equals": "start alpha beta alpha end""#,
        r#", "order": ["start", "beta", "end"]"#,
        r#", "starts": "start", "ends": "end""#,
        "",
    ] {
        assert_eq!(whole(keys), [] as [String; 0], "{keys}");
    }
    failed(
        whole(r#", "in": ["delta"]"#),
        &["key in \"delta\": absent from the region"],
    );
    failed(
        whole(r#", "out": ["beta"]"#),
        &["key out \"beta\": present in the region"],
    );
    failed(
        whole(r#", "count": {"alpha": 1}"#),
        &["key count \"alpha\": stands 2 times, and 1 are asked"],
    );
    failed(
        whole(r#", "equals": "start alpha""#),
        &["key equals \"start alpha\": the region is \"start alpha beta alpha end\""],
    );
    failed(
        whole(r#", "order": ["beta", "start"]"#),
        &["key order \"start\": stands at 0, and \"beta\" stands at 12"],
    );
    failed(
        whole(r#", "order": ["alpha", "alpha beta"]"#),
        &["key order \"alpha beta\": stands at 6, and \"alpha\" stands at 6"],
    );
    failed(
        whole(r#", "order": ["start", "delta"]"#),
        &["key order \"delta\": absent from the region"],
    );
    failed(
        whole(r#", "order": ["beta", "alpha"]"#),
        &["key order \"alpha\": stands at 6, and \"beta\" stands at 12"],
    );
    failed(
        whole(r#", "order": ["start", "end", "beta"]"#),
        &["key order \"beta\": stands at 12, and \"end\" stands at 23"],
    );
    failed(
        whole(r#", "count": {"beta": 2, "omega": 1}"#),
        &[
            "key count \"beta\": stands 1 times, and 2 are asked",
            "key count \"omega\": stands 0 times, and 1 are asked",
        ],
    );
    failed(
        whole(r#", "starts": "alpha", "ends": "alpha""#),
        &[
            "key starts \"alpha\": the region is \"start alpha beta alpha end\"",
            "key ends \"alpha\": the region is \"start alpha beta alpha end\"",
        ],
    );
    assert_eq!(
        tree.row(&words(r#"[{"after": "alpha"}]"#, "")),
        [] as [String; 0]
    );
    failed(
        tree.row(&words(r#"[{"after": "end"}]"#, "")),
        &["cut after \"end\": the cut leaves an empty text"],
    );
    failed(
        tree.row(&words(r#"[{"after": "end"}]"#, r#", "out": ["delta"]"#)),
        &["cut after \"end\": the cut leaves an empty text"],
    );
    failed(
        tree.row(&words(r#"[{"after": "omega"}]"#, r#", "out": ["delta"]"#)),
        &["cut after \"omega\": the mark is absent"],
    );
    let empty = Tree::new();
    empty.write("doc.md", b"");
    failed(empty.row(&words("[]", "")), &["the region is empty"]);
}

#[test]
fn equals_compares_the_region_whole_and_unstripped() {
    let tree = Tree::new();
    tree.write("doc.md", b"x \n");
    failed(
        tree.row(&words("[]", r#", "equals": "x""#)),
        &["key equals \"x\": the region is \"x \\n\""],
    );
    assert_eq!(
        tree.row(&words("[]", r#", "equals": "x \n""#)),
        [] as [String; 0]
    );
}

#[test]
fn the_keys_on_a_json_region_read_elements_and_keys() {
    let tree = Tree::new();
    tree.write(
        "doc.md",
        br#"{"list": ["a b", "c"], "obj": {"k": 1}, "n": 1}"#,
    );
    let at =
        |name: &str, keys: &str| tree.row(&words(&format!(r#"[{{"member": ["{name}"]}}]"#), keys));
    for (name, keys) in [
        ("list", r#", "in": ["c"], "out": ["a"]"#),
        ("list", r#", "equals": ["a b", "c"]"#),
        ("obj", r#", "in": ["k"], "out": ["v"]"#),
        ("n", r#", "equals": 1.0"#),
    ] {
        assert_eq!(at(name, keys), [] as [String; 0], "{name} {keys}");
    }
    failed(
        at("list", r#", "in": ["a"]"#),
        &["key in \"a\": absent from the region"],
    );
    failed(
        at("list", r#", "equals": ["c", "a b"]"#),
        &["key equals [\"c\", \"a b\"]: the region is [\"a b\", \"c\"]"],
    );
    failed(
        at("obj", r#", "in": ["v"]"#),
        &["key in \"v\": absent from the region"],
    );
    failed(
        at("n", r#", "in": ["1"]"#),
        &["key in \"1\": the region is no text, list or object"],
    );
    failed(
        at(
            "list",
            r#", "count": {"a": 1}, "order": ["a", "c"], "starts": "a""#,
        ),
        &[
            "key count \"a\": the region is no text",
            "key order \"a\": the region is no text",
            "key order \"c\": the region is no text",
            "key starts \"a\": the region is no text",
        ],
    );
    failed(
        at("list", ""),
        &["a row with no key asks a text, and the region is no text"],
    );
}

fn entries_row(each: &str, region: &str, ids: &str) -> String {
    format!(
        r#"{{"case": "c", "document": "doc.md", "each": {each}, "region": {region}, "in": ["x"], "ids": {ids}}}"#
    )
}

#[test]
fn an_entries_row_holds_the_ids_of_the_elements_that_hold_every_mark_in_the_list_s_order() {
    let tree = Tree::new();
    tree.write(
        "doc.md",
        br#"{"entries": [{"id": "B", "t": "On an abort x"}, {"id": "A", "t": "x"}, {"id": "C"},
            {"id": "D", "t": "On an abort y"}], "bare": [{"t": "x"}], "texts": ["x"]}"#,
    );
    let aborts = r#"[{"member": ["t"]}, {"after": "On an abort"}]"#;
    let whole = r#"[{"member": ["t"]}]"#;
    let row = |each: &str, region: &str, ids: &str| tree.row(&entries_row(each, region, ids));
    assert_eq!(row(r#"["entries"]"#, aborts, r#"["B"]"#), [] as [String; 0]);
    assert_eq!(
        row(r#"["entries"]"#, whole, r#"["B", "A"]"#),
        [] as [String; 0]
    );
    failed(
        row(r#"["entries"]"#, whole, r#"["A", "B"]"#),
        &[
            "key ids [\"A\", \"B\"]: the elements that hold every mark of in [\"x\"] are [\"B\", \"A\"]",
        ],
    );
    failed(
        row(r#"["entries"]"#, aborts, "[]"),
        &["key ids []: the elements that hold every mark of in [\"x\"] are [\"B\"]"],
    );
    failed(
        row(r#"["bare"]"#, whole, "[]"),
        &["each cut member [\"bare\"]: element 0 holds every mark and has no text id"],
    );
    failed(
        row(r#"["texts"]"#, whole, "[]"),
        &["each cut member [\"texts\"]: element 0 is no object"],
    );
    failed(
        row(r#"["entries", 0]"#, whole, "[]"),
        &["each cut member [\"entries\", 0]: the region is no list"],
    );
    failed(
        row(r#"["absent"]"#, whole, "[]"),
        &["each cut member [\"absent\"]: the key \"absent\" is absent"],
    );
    failed(
        tree.row(
            r#"{"case": "c", "document": "doc.md", "each": ["entries"], "region": [{"member": ["t"]}],
                "in": ["x", "abort"], "ids": ["B"]}"#,
        ),
        &[],
    );
    failed(
        row(r#"["entries"]"#, r#"[{"member": ["missing"]}]"#, "[]"),
        &["region [cut member [\"missing\"]]: no element of the list gives it"],
    );
    assert_eq!(
        tree.row(&entries_row(r#"["entries"]"#, whole, "[]").replace("doc.md", "absent.md")),
        [
            "tables/t.json row 0 case c: document absent.md: no regular file: No such file or directory (os error 2)"
        ]
    );
}

#[test]
fn flat_over_a_list_of_claims_holds_a_mark_that_runs_across_two_claims() {
    let tree = Tree::new();
    tree.write(
        "doc.md",
        br#"{"entries": [{"id": "A", "c": ["it does not", "deliver x"]}, {"id": "B", "c": []}]}"#,
    );
    let row = |mark: &str| {
        tree.row(&format!(
            r#"{{"case": "c", "document": "doc.md", "each": ["entries"],
                "region": [{{"member": ["c"]}}, {{"flat": true}}], "in": ["{mark}"], "ids": []}}"#
        ))
    };
    assert_eq!(row("does not  deliver"), [] as [String; 0]);
    failed(
        row("does not deliver"),
        &["key ids []: the elements that hold every mark of in [\"does not deliver\"] are [\"A\"]"],
    );
}

const HAND_ROW: &str = r#"{"rows": [{"case": "c", "hand": "h", "words": 1}]}"#;

const RECORD_PATH: &str = "verification/readiness/gamedays.json";

/// `copied` holds the committed table and the documents its rows name, with `from` replaced by `to`
/// in the game-day record.
fn copied(from: &str, to: &str) -> Tree {
    let tree = Tree::new();
    let read = |path: &str| fs::read_to_string(top().join(path)).expect("the committed file reads");
    let record = read(RECORD_PATH);
    assert!(record.contains(from), "the record holds {from:?}");
    tree.write(RECORD_PATH, record.replace(from, to).as_bytes());
    let table = read(&format!("{}/gamedays.json", super::TABLES));
    let mut documents: Vec<String> = committed()
        .rows()
        .iter()
        .filter_map(|row| match &row.form {
            Form::Words { document, .. } | Form::Entries { document, .. } => Some(document.clone()),
            Form::Hand { .. } => None,
        })
        .filter(|document| document != RECORD_PATH)
        .collect();
    documents.sort_unstable();
    documents.dedup();
    for path in &documents {
        tree.write(path, read(path).as_bytes());
    }
    tree.write("tables/gamedays.json", table.as_bytes());
    tree
}

fn committed() -> Table {
    table("gamedays").unwrap_or_else(|refused| panic!("{}", refused.join("\n")))
}

fn index_of(case: &str, mark: &str) -> usize {
    committed()
        .rows()
        .iter()
        .find(|row| row.case() == case && super::walking::marks(row).contains(&mark))
        .map(|row| row.index)
        .expect("the committed table holds the row")
}

#[test]
fn the_walking_cases_fail_on_a_copy_of_the_record_that_loses_or_gains_a_word() {
    let same = copied("", "");
    assert_eq!(same.walk(Kind::Words), [] as [String; 0]);
    assert_eq!(same.walk(Kind::Entries), [] as [String; 0]);
    let lost = copied("decides no command", "decides a command").walk(Kind::Words);
    assert_eq!(lost.len(), 3, "{lost:?}");
    assert!(
        lost.iter().all(|line| line.starts_with("tables/gamedays.json row ")
            && line.contains(" case a_committed_abort_stops_the_controllers_dispatch_first_and_accounts_for_each_command_sent: document verification/readiness/gamedays.json: key in \"decides no command\": absent from the region")),
        "{lost:?}"
    );
    let gained = copied(
        "The batch names no handoff that already verified",
        "The batch names no handoff that already verified then abandons",
    )
    .walk(Kind::Words);
    assert_eq!(gained.len(), 1, "{gained:?}");
    assert!(gained[0].ends_with("key out \"then abandons\": present in the region"));
    let reach = "a_committed_reach_observes_the_operator_hold_and_the_batches_its_injection_sets";
    let batches = copied("in batches", "in groups").walk(Kind::Entries);
    assert_eq!(
        batches,
        [format!(
            "tables/gamedays.json row {} case {reach}: document {RECORD_PATH}: key ids [\"GD-5\"]: the elements that hold every mark of in [\"in batches\"] are []",
            index_of(reach, "in batches")
        )]
    );
    let tabletop = "the_committed_unknown_write_tabletop_disclaims_no_fleet_run_the_fleet_judges";
    let stale = "does not deliver the repeated nomination";
    let disclaimed = copied(
        "a live unknown write, which staging cannot produce on purpose",
        &format!(
            "a live unknown write, which staging cannot produce on purpose; the fleet {stale}"
        ),
    )
    .walk(Kind::Entries);
    assert_eq!(
        disclaimed,
        [format!(
            "tables/gamedays.json row {} case {tabletop}: document {RECORD_PATH}: key ids []: the elements that hold every mark of in [\"{stale}\"] are [\"GD-11\"]",
            index_of(tabletop, stale)
        )]
    );
}

fn alone(tree: &Tree, kind: Kind, reason: &str) {
    let failures = tree.walk(kind);
    assert!(
        failures.len() == 1 && failures[0].ends_with(reason),
        "{failures:?} ends in {reason:?}"
    );
}

#[test]
fn the_walk_fails_and_names_the_path_for_each_state_of_the_tables_directory() {
    let tree = Tree::new();
    alone(
        &tree,
        Kind::Forms,
        "tables: the directory does not list: No such file or directory (os error 2)",
    );
    DirBuilder::new()
        .mode(0o700)
        .create(tree.0.join("tables"))
        .expect("the directory is made");
    alone(&tree, Kind::Forms, "tables: the directory is empty");
    for (name, reason) in [
        ("notes.txt", "tables/notes.txt: no regular *.json file"),
        (
            "bare.json",
            "tables/bare.json: no JSON: expected a key at byte 1",
        ),
    ] {
        let tree = Tree::new();
        tree.write(&format!("tables/{name}"), b"{");
        alone(&tree, Kind::Forms, reason);
    }
    let tree = Tree::new();
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(tree.0.join("tables/held.json"))
        .expect("the directory is made");
    alone(
        &tree,
        Kind::Forms,
        "tables/held.json: no regular *.json file",
    );
    let tree = Tree::new();
    let target = tree.write("elsewhere.json", HAND_ROW.as_bytes());
    DirBuilder::new()
        .mode(0o700)
        .create(tree.0.join("tables"))
        .expect("the directory is made");
    symlink(&target, tree.0.join("tables/linked.json")).expect("the link is made");
    alone(
        &tree,
        Kind::Forms,
        "tables/linked.json: no regular *.json file",
    );
    for (text, reason) in [
        ("{}", "tables/t.json: rows is absent or empty"),
        (r#"{"rows": []}"#, "tables/t.json: rows is absent or empty"),
        (r#"{"rows": 1}"#, "tables/t.json: rows is absent or empty"),
        ("[]", "tables/t.json: the table is no object"),
        (
            r#"{"rows": [1], "more": 1}"#,
            "tables/t.json: the key \"more\" is unknown",
        ),
        (
            r#"{"rows": [], "rows": []}"#,
            "tables/t.json: no JSON: repeated member rows",
        ),
    ] {
        let tree = Tree::new();
        tree.write("tables/t.json", text.as_bytes());
        alone(&tree, Kind::Forms, reason);
    }
    let tree = Tree::new();
    tree.write("tables/t.json", HAND_ROW.as_bytes());
    assert_eq!(tree.walk(Kind::Forms), [] as [String; 0]);
    alone(&tree, Kind::Words, "tables: no table holds a word row");
    alone(
        &tree,
        Kind::Entries,
        "tables: no table holds an entries row",
    );
    tree.write("tables/u.json", HAND_ROW.as_bytes());
    alone(
        &tree,
        Kind::Forms,
        "tables/u.json row 0 case c: the case stands in tables/t.json too",
    );
    let ordered = Tree::new();
    for name in ["b", "a", "c"] {
        ordered.write(
            &format!("tables/{name}.json"),
            format!(r#"{{"rows": [{{"case": "{name}", "document": "absent.md", "region": []}}]}}"#)
                .as_bytes(),
        );
    }
    let cases: Vec<String> = ordered
        .walk(Kind::Words)
        .iter()
        .map(|line| line.split(' ').next().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(cases, ["tables/a.json", "tables/b.json", "tables/c.json"]);
}

fn refusal(row: &str) -> Vec<String> {
    match read_text("tables/t.json", &format!("{{\"rows\": [{row}]}}")) {
        Ok(_) => Vec::new(),
        Err(refused) => refused,
    }
}

#[test]
fn the_reader_refuses_a_table_and_names_the_row_for_each_fault_of_a_row_alone() {
    for (row, reason) in [
        ("1", ": the row is no object"),
        (
            r#"{"document": "doc.md", "region": []}"#,
            ": the row has none of the three forms: case is absent",
        ),
        (
            r#"{"case": "c", "region": []}"#,
            " case c: the row has none of the three forms: document is absent",
        ),
        (
            r#"{"case": "c", "hand": "h"}"#,
            " case c: the row has none of the three forms: words is absent",
        ),
        (
            &words("[]", r#", "inn": ["x"]"#),
            " case c: the key \"inn\" is unknown",
        ),
        (
            r#"{"case": "c", "hand": "h", "words": 1, "in": ["x"]}"#,
            " case c: the key \"in\" is unknown",
        ),
        (
            &words(r#"[{"stepp": "7"}]"#, ""),
            " case c: the cut {\"stepp\": \"7\"} is unknown",
        ),
        (
            &words(r#"[{"flat": false}]"#, ""),
            " case c: the cut {\"flat\": false} is unknown",
        ),
        (
            &words(r#"[{"member": [true]}]"#, ""),
            " case c: the step true of a member path is unknown",
        ),
        (
            &words("[]", r#", "in": [""]"#),
            " case c: a mark is empty: in",
        ),
        (
            &words(r#"[{"after": ""}]"#, ""),
            " case c: a mark is empty: after",
        ),
        (
            &words("[]", r#", "in": ["x"], "out": ["x"]"#),
            " case c: the mark \"x\" stands in both in and out",
        ),
        (
            &words("[]", r#", "count": {"x": 0}"#),
            " case c: the count of \"x\" is 0",
        ),
        (
            &words("[]", r#", "count": {"x": -1}"#),
            " case c: the count of \"x\" is no integer above 0",
        ),
        (
            &words("[]", r#", "order": ["x"]"#),
            " case c: an order holds one mark",
        ),
        (
            &entries_row(r#"["entries"]"#, r#"[{"after": "x"}]"#, "[]"),
            " case c: an entries row's region opens with a member cut",
        ),
        (
            r#"{"case": "", "hand": "h", "words": 1}"#,
            ": case is empty",
        ),
        (
            &words(r#"[{"after": "x", "\udc00": 1}]"#, ""),
            " case c: the cut {\"after\": \"x\", \"\\udc00\": 1} is unknown",
        ),
    ] {
        assert_eq!(
            refusal(row),
            [format!("tables/t.json row 0{reason}")],
            "{row}"
        );
    }
    assert_eq!(refusal(&words("[]", "")), [] as [String; 0]);
    assert_eq!(
        refusal(&entries_row(r#"["entries"]"#, r#"[{"member": []}]"#, "[]")),
        [] as [String; 0]
    );
}

#[test]
fn a_row_fails_on_a_document_that_is_absolute_climbs_out_or_is_no_regular_utf_8_file() {
    let tree = Tree::new();
    let written = tree.write("doc.md", b"text");
    tree.write("bytes.md", b"\xff");
    DirBuilder::new()
        .mode(0o700)
        .create(tree.0.join("folder"))
        .expect("the directory is made");
    symlink(&written, tree.0.join("linked.md")).expect("the link is made");
    let at = |document: &str| {
        tree.row(&format!(
            r#"{{"case": "c", "document": "{document}", "region": [], "in": ["text"]}}"#
        ))
    };
    assert_eq!(at("doc.md"), [] as [String; 0]);
    let shown = written.display().to_string();
    for (document, reason) in [
        (shown.as_str(), "the path is absolute"),
        ("folder/../doc.md", "the path holds .."),
        (
            "absent.md",
            "no regular file: No such file or directory (os error 2)",
        ),
        ("folder", "no regular file"),
        (
            "linked.md",
            "no regular file: Too many levels of symbolic links (os error 40)",
        ),
        ("bytes.md", "no UTF-8"),
    ] {
        assert_eq!(
            at(document),
            [format!(
                "tables/t.json row 0 case c: document {document}: {reason}"
            )]
        );
    }
}
