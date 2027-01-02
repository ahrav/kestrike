//! Control cases of the cuts, the keys and the walk over tables and documents that each case writes.

use std::collections::BTreeSet;
use std::fs::{DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, symlink};
use std::path::{Component, Path, PathBuf};

use kestrike_tools::json::{self, Value};
use kestrike_tools::readiness;
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::text::Text;
use kestrike_tools::tools::activation_records::{field_span, step_span};
use regex::Regex;

use super::cuts::cut_all;
use super::held::{document_in, flat_in, held_in};
use super::read::{Form, read_file, read_text};
use super::walking::{Kind, tbd_holds, walk, word_rows_hold};
use super::{Cut, Reading, Region, Row, Step, cut, document, hand, held, table, top, written};
use crate::pre_push_checks::file_size::{case_alone, soft_file_size_at_least};
use crate::scratch_support::{Held, scratch_root};

/// `Tree` holds a newly created mode-0700 directory open under a fresh name in the scratch root.
/// On drop, `Tree` removes the directory tree only if its name still identifies the held
/// directory.
pub(super) struct Tree(PathBuf, Held);

impl Tree {
    pub(super) fn new() -> Self {
        let made = make_temp_dir("readiness-words-", scratch_root())
            .expect("the scratch directory is made");
        let held = Held::open(&made).expect("the scratch directory opens");
        Self(made, held)
    }

    /// `write` fails the case ahead of the write where the test process's soft file size limit is
    /// below the length of `bytes`: a write past that limit raises `SIGXFSZ`, whose default action
    /// ends the process and every case in it.
    pub(super) fn write(&self, path: &str, bytes: &[u8]) -> PathBuf {
        soft_file_size_at_least(u64::try_from(bytes.len()).expect("a length"));
        assert!(
            below(path),
            "{path:?} names no path below the case's directory"
        );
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

    /// `walk` reads the tables of the case's `tables` directory against the documents of its
    /// `documents` directory.
    pub(super) fn walk(&self, kind: Kind) -> Vec<String> {
        walk(&self.0.join("tables"), &self.0.join("documents"), kind)
    }

    pub(super) fn row(&self, row: &str) -> Vec<String> {
        let table = read_text("tables/t.json", &format!("{{\"rows\": [{row}]}}"))
            .unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
        held_in(&self.0, &table.rows()[0])
    }

    /// `held` checks `row`, a row of any table, against the documents below the case's directory.
    pub(super) fn held(&self, row: &Row) -> Vec<String> {
        held_in(&self.0, row)
    }

    /// `document` reads `path` below the case's directory as the row check reads a row's document.
    pub(super) fn document(&self, path: &str) -> Result<String, String> {
        document_in(&self.0, path)
    }

    pub(super) fn flat(&self, path: &str) -> Result<Reading, String> {
        flat_in(&self.0, path)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let removed = self.1.removed(&self.0);
        if !std::thread::panicking() {
            removed.expect("the case's directory is removed");
        }
    }
}

/// Dropping `Tree` panics and preserves the replacement directory and its contents, both after
/// the original moves aside and after its removal. The open handle prevents reuse of the
/// original directory's device-and-inode pair.
#[test]
fn a_tree_leaves_an_entry_that_took_its_directory_s_name_as_it_stands() {
    let numbers = |at: &Path| {
        let status = std::fs::symlink_metadata(at).expect("the entry's status reads");
        (status.dev(), status.ino())
    };
    let holder = Tree::new();
    for aside in [Some(holder.0.join("aside")), None] {
        let tree = Tree::new();
        let at = tree.0.clone();
        let held = tree.1.numbers().expect("the handle's status reads");
        assert_eq!(
            numbers(&at),
            held,
            "the handle holds the directory that was made"
        );
        match &aside {
            Some(aside) => std::fs::rename(&at, aside).expect("the case's directory moves aside"),
            None => std::fs::remove_dir(&at).expect("the case's directory is removed"),
        }
        DirBuilder::new()
            .mode(0o700)
            .create(&at)
            .expect("another directory takes the name");
        assert_ne!(numbers(&at), held, "{aside:?}");
        tree.write("kept", b"kept");
        let dropped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(tree)));
        let refused = dropped.expect_err("the drop refuses the entry that took the name");
        let refused = refused.downcast_ref::<String>().map(String::as_str);
        let named = |text: &str| text.contains("another entry stands at the directory's name");
        assert!(refused.is_some_and(named), "{refused:?}");
        assert_eq!(std::fs::read(at.join("kept")).ok(), Some(b"kept".to_vec()));
        std::fs::remove_dir_all(&at).expect("the other directory is removed");
    }
}

/// `os` is the text the standard library writes for the system error `code`.
fn os(code: i32) -> String {
    io::Error::from_raw_os_error(code).to_string()
}

pub(super) fn row_on(document: &str, region: &str, keys: &str) -> String {
    format!(r#"{{"case": "c", "document": "{document}", "region": {region}{keys}}}"#)
}

pub(super) const NONE: [String; 0] = [];

/// The `in` key's report for a mark whose every place in the region stands veiled.
pub(super) const VEILED: &str = "stands in the region only inside a literal's content, a link's destination or a \
                                 fence's info string";

pub(super) const VEILED_WHOLE: &str = "the region stands inside a literal's content, a link's destination or a \
                                       fence's info string alone";

/// `keyed` writes the key `key` over the one mark `mark`, in the form that follows a row's region.
pub(super) fn keyed(key: &str, mark: &str) -> String {
    format!(
        r#", "{key}": [{}]"#,
        json::line(&Value::String(Text::from(mark)))
    )
}

pub(super) fn within(mark: &str) -> String {
    keyed("in", mark)
}

pub(super) fn without(mark: &str) -> String {
    keyed("out", mark)
}

fn words(region: &str, keys: &str) -> String {
    row_on("doc.md", region, keys)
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
fn a_step_ends_at_a_section_or_a_step_and_its_items_open_with_a_hyphen_and_one_blank() {
    let at = "- **Action:** send";
    let planted = |line: &str| RUNBOOK.replacen(at, &format!("{line}\n{at}"), 1);
    let item = "opens a list item with no `- ` directly ahead of its text";
    for line in [
        "*  **Exception:** sign.",
        "-  sign.",
        " - sign.",
        "+\tsign.",
        "10) sign.",
        "1. sign.",
        "1) sign.",
    ] {
        assert_eq!(
            refused(cut_all(&planted(line), &[field("7", "Target proof")])),
            format!("cut step \"7\" field \"Target proof\": its line {line:?} {item}"),
        );
    }
    let end = "which opens no section and no step";
    for line in ["# Exception", "#### Exception", "#"] {
        assert_eq!(
            refused(cut_all(&planted(line), &[step("7")])),
            format!("cut step \"7\": it ends at the line {line:?}, {end}"),
        );
    }
    for line in [
        "- an item",
        "  * a nested item",
        "*proof* and more",
        "---",
        "1.5 s",
    ] {
        let cut = text(cut_all(&planted(line), &[step("7")]));
        assert!(
            cut.contains(&format!("more. {} {at}", line.trim())),
            "{cut}"
        );
    }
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

/// A second item of one name whose label ends its line, with its text on the next line, opens no
/// line with the label and a blank, so the span of the first item ends at it and holds the first
/// item's text alone. The field cut counts the lines that open with the bare label and refuses
/// the two; with the second item under another name the same step gives the first item's text.
#[test]
fn a_field_is_refused_where_a_second_label_of_its_name_ends_its_line() {
    let once = "### Step G1: Deviate\n- **Deviation:** the hold\n  stays.\n- **Evidence:**\n  \
                release the hold.\n";
    assert_eq!(
        text(cut_all(once, &[field("G1", "Deviation")])),
        "the hold stays."
    );
    let twice = once.replace("- **Evidence:**", "- **Deviation:**");
    assert_eq!(
        refused(cut_all(&twice, &[field("G1", "Deviation")])),
        "cut step \"G1\" field \"Deviation\": 2 lines open with it"
    );
}

#[test]
fn a_field_ends_at_a_separator_line_ahead_of_text_that_stands_outside_its_item() {
    let page = |separator: &str, lead: &str| {
        format!(
            "### Step 3: Watch\n- **Action:** read the gate\n  each tick.\n{separator}\n{lead}The order \
             stands here.\n- **Evidence:** the tick.\n"
        )
    };
    let action = |page: &str| text(cut_all(page, &[field("3", "Action")]));
    for separator in ["", " ", "  ", "    ", "\t", " \t "] {
        for lead in ["", " "] {
            assert_eq!(
                action(&page(separator, lead)),
                "read the gate each tick.",
                "the separator {separator:?} ends the item ahead of text behind the lead {lead:?}"
            );
        }
        for lead in ["  ", "    ", "\t", " \t"] {
            assert_eq!(
                action(&page(separator, lead)),
                "read the gate each tick. The order stands here.",
                "behind the separator {separator:?} the lead {lead:?} keeps the text in the item"
            );
        }
    }
    let unbroken = "### Step 3: Watch\n- **Action:** read the gate\nThe order stands here.\n";
    assert_eq!(
        action(unbroken),
        "read the gate The order stands here.",
        "with no separator line the text continues the item's paragraph"
    );
    let last =
        "### Step 3: Watch\n- **Action:** read the gate\n  each tick.\n\n \n### Step 4: Hold\n";
    assert_eq!(action(last), "read the gate each tick.");
    let twice = "### Step 3: Watch\n- **Action:** read the gate\n\n  each tick.\n\nThe order stands \
                 here.\n- **Evidence:** the tick.\n";
    assert_eq!(
        action(twice),
        "read the gate each tick.",
        "the item keeps the indented line behind its first blank run and ends at the second, ahead of \
         text at column one"
    );
    let evidence = text(cut_all(&page(" ", ""), &[field("3", "Evidence")]));
    assert_eq!(evidence, "the tick.");
}

#[test]
fn a_field_ends_at_a_line_left_of_its_item_that_opens_a_block_of_its_own() {
    let page = |line: &str| {
        format!(
            "### Step 3: Watch\n- **Action:** read the gate\n  each tick.\n{line}\nThe order stands \
             here.\n- **Evidence:** the tick.\n"
        )
    };
    let action = |page: &str| text(cut_all(page, &[field("3", "Action")]));
    for line in [
        "> The order",
        " > The order",
        "- The order",
        "---",
        "```",
        " ~~~text",
        "-",
        " *",
        "+",
        "1.",
        " 7)",
    ] {
        assert_eq!(
            action(&page(line)),
            "read the gate each tick.",
            "the line {line:?} opens a block outside the item, with no separator line ahead of it"
        );
    }
    for line in [
        "  > The order",
        "  - The order",
        "\t```",
        "The order",
        "-The order",
        "1.5 s",
    ] {
        let kept = format!(
            "read the gate each tick. {} The order stands here.",
            line.trim()
        );
        assert_eq!(
            action(&page(line)),
            kept,
            "the line {line:?} continues the item"
        );
    }
}

#[test]
fn a_field_ends_at_text_left_of_its_item_behind_a_nested_block_that_closed() {
    let tree = Tree::new();
    let region = r#"[{"step": "3", "field": "Action"}]"#;
    let order = "The order stands here.";
    let blocks = [
        ("fence", "  ```\n  gate\n  ```"),
        ("heading", "  #### Order"),
        ("break", "  * * *"),
        ("marker", "  -"),
        ("quote-end", "  > gate\n  >"),
        ("quote-heading", "  > # Order"),
        ("item-quote-end", "  - > gate\n    >"),
    ];
    for (name, block) in blocks {
        for (lead, kept) in [("", false), ("  ", true)] {
            let page = format!(
                "### Step 3: Watch\n- **Action:** read the gate\n  each tick.\n{block}\n{lead}{order}\n- \
                 **Evidence:** the tick.\n"
            );
            let document = format!("{name}-{}.md", lead.len());
            tree.write(&document, page.as_bytes());
            let lines = tree.row(&row_on(&document, region, &within(order)));
            match kept {
                true => assert_eq!(lines, NONE, "{name}: the indented text stays in the item"),
                false => failed_on(
                    &document,
                    lines,
                    &["key in \"The order stands here.\": absent from the region"],
                ),
            }
        }
    }
    let open = "### Step 3: Watch\n- **Action:** read the gate\n  > each tick.\nThe order stands \
                here.\n";
    assert_eq!(
        text(cut_all(open, &[field("3", "Action")])),
        "read the gate > each tick. The order stands here.",
        "text left of the item continues a paragraph that a nested quote left open"
    );
    for prose in [
        "#tag of each tick.",
        "> #tag of each tick.",
        "####### each tick.",
    ] {
        let open = format!(
            "### Step 3: Watch\n- **Action:** read the gate\n  {prose}\nThe order stands here.\n"
        );
        assert_eq!(
            text(cut_all(&open, &[field("3", "Action")])),
            format!("read the gate {prose} The order stands here."),
            "a run of `#` with no blank behind it, or of more than six, is text of an open paragraph"
        );
    }
}

/// A page ends a paragraph at a quote mark that stands alone or ahead of a heading or a thematic
/// break, and reads a hashtag and a run of seven `#` as a paragraph's text.
#[test]
fn a_field_ends_at_text_left_of_its_item_where_the_line_above_leaves_no_paragraph_open() {
    let page = |line: &str| {
        format!(
            "### Step 3: Watch\n- **Action:** read the gate\n{line}\nThe order stands here.\n- \
             **Evidence:** the tick.\n"
        )
    };
    let action = |page: &str| text(cut_all(page, &[field("3", "Action")]));
    for line in ["  > # Order", "  >", "  > ***", "  > - # Order"] {
        assert_eq!(
            action(&page(line)),
            format!("read the gate {}", line.trim()),
            "the line {line:?} leaves no paragraph open"
        );
    }
    for line in ["  #tick each time.", "  ####### Order", "  > #tick"] {
        assert_eq!(
            action(&page(line)),
            format!("read the gate {} The order stands here.", line.trim()),
            "the line {line:?} is a paragraph's text"
        );
    }
    let blocks = [
        ("\n      code", "read the gate code"),
        ("\n      code\n      more", "read the gate code more"),
        ("\n\t\tcode", "read the gate code"),
        ("\n  - part\n\n        code", "read the gate - part code"),
    ];
    for (lines, cut) in blocks {
        assert_eq!(
            action(&page(lines)),
            cut,
            "the lines {lines:?} end in an indented code block, which takes no line left of its item"
        );
    }
    let paragraphs = [
        ("\n    text", "read the gate text"),
        ("      text", "read the gate text"),
        ("\n  - part\n\n      text", "read the gate - part text"),
        ("\n      code\n\n  text", "read the gate code text"),
    ];
    for (lines, cut) in paragraphs {
        assert_eq!(
            action(&page(lines)),
            format!("{cut} The order stands here."),
            "the lines {lines:?} end in a paragraph's text"
        );
    }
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
    assert_eq!(
        refused(cut_all("## A\nx\n## A", &[section("## A")])),
        "cut section \"## A\": 2 lines open with it"
    );
    assert_eq!(
        refused(cut_all("## A\nx\n", &[section("## A\nx")])),
        "cut section \"## A\\nx\": no line opens with it"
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
    assert_eq!(
        refused(cut_all("| Status | x\n| Status | y |\n", &[row("Status")])),
        "cut row \"Status\": 2 lines open with it"
    );
    assert_eq!(
        refused(cut_all("| Status |x |\n| Status | y |\n", &[row("Status")])),
        "cut row \"Status\": 2 lines open with it"
    );
    assert_eq!(
        refused(cut_all("| Status |x |\n", &[row("Status")])),
        "cut row \"Status\": its line has no blank behind the name's cell"
    );
    assert_eq!(
        refused(cut_all("| Status |\n", &[row("Status")])),
        "cut row \"Status\": its line has no blank behind the name's cell"
    );
    assert_eq!(
        refused(cut_all("| R | |\n", &[row("R")])),
        "cut row \"R\": its line has no closing \" |\""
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
    assert_eq!(text(cut_all(RUNBOOK, &[line("| Bare |")])), "| Bare | open");
    assert_eq!(
        refused(cut_all(RUNBOOK, &[line("| Bare | open\n| Outcome")])),
        "cut line \"| Bare | open\\n| Outcome\": no line opens with it"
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

const LEADS: &str = "text ### Step 7: inline
### Step 7: Real # not a heading - **Action:** inline
- **Action:** go # on - **x
## Single
after
x | Row | mid |
| Row | value |
see | Line | here
| Line | whole
x ## S
## S
body ## T
## T
end
| `six` | a | b | c | d | e |
";

#[test]
fn each_cut_by_a_line_opens_at_a_line_s_start_and_a_step_ends_at_a_heading_s_line() {
    let cuts = |form: &str| cut(LEADS, &json::parse(form).expect("the cuts read"));
    for (form, cut_text) in [
        (
            r#"[{"step": "7"}]"#,
            "### Step 7: Real # not a heading - **Action:** inline - **Action:** go # on - **x",
        ),
        (r#"[{"step": "7", "field": "Action"}]"#, "go # on - **x"),
        (r#"[{"row": "Row"}]"#, "value"),
        (r#"[{"line": "| Line |"}]"#, "| Line | whole"),
        ("[{\"section\": \"## S\"}]", "## S body ## T"),
    ] {
        assert_eq!(text(cuts(form)), cut_text, "{form}");
    }
    assert_eq!(
        refused(cuts(r#"[{"cell": 1, "cells": "six"}]"#)),
        "cut cells \"six\" cell 1: its row holds 6 cells, and five are asked"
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
    for (path, failure) in [
        (
            vec![entries.clone(), Step::Index(3)],
            "cut member [\"entries\", 3]: the index 3 lies beyond a list of 3",
        ),
        (
            vec![entries.clone(), Step::Index(-4)],
            "cut member [\"entries\", -4]: the index -4 lies beyond a list of 3",
        ),
        (
            vec![entries.clone(), id("B")],
            "cut member [\"entries\", {\"id\": \"B\"}]: 2 elements have the id \"B\"",
        ),
        (
            vec![entries.clone(), id("C")],
            "cut member [\"entries\", {\"id\": \"C\"}]: 0 elements have the id \"C\"",
        ),
        (
            vec![entries.clone(), Step::Every, key("list")],
            "cut member [\"entries\", \"*\", \"list\"]: the key \"list\" is absent",
        ),
        (
            vec![key("missing")],
            "cut member [\"missing\"]: the key \"missing\" is absent",
        ),
        (
            vec![key("n"), key("x")],
            "cut member [\"n\", \"x\"]: the step \"x\" names a key of no object",
        ),
        (
            vec![key("n"), Step::Index(0)],
            "cut member [\"n\", 0]: the step 0 names an element of no list",
        ),
        (
            vec![entries.clone(), Step::Index(1), key("steps")],
            "cut member [\"entries\", 1, \"steps\"]: the cut leaves an empty text",
        ),
    ] {
        assert_eq!(refused(walked(&path)), failure);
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
    assert_eq!(
        text(walked(&[key("entries"), Step::Index(0), key("id")])),
        "A"
    );
    assert_eq!(
        refused(cut_all(
            RECORD,
            &[
                member(&[key("entries"), Step::Index(0)]),
                member(&[key("id")])
            ]
        )),
        "cut member [\"id\"]: the region is no text"
    );
    let empty_key = json::parse(r#"[{"member": [""]}]"#).expect("the cuts read");
    assert_eq!(text(cut(r#"{"": "held"}"#, &empty_key)), "held");
    assert_eq!(
        text(cut_all(
            r#"{"e": [{"x": 1}, 2, {"id": "A", "t": "v"}]}"#,
            &[member(&[key("e"), id("A"), key("t")])]
        )),
        "v"
    );
}

#[test]
fn after_before_and_after_last_cut_at_the_first_or_last_place_of_their_mark() {
    let cuts = |each: Cut| cut_all("a|b|c", &[each]);
    assert_eq!(text(cuts(Cut::After("|".to_owned()))), "b|c");
    assert_eq!(text(cuts(Cut::Before("|".to_owned()))), "a");
    assert_eq!(text(cuts(Cut::AfterLast("|".to_owned()))), "c");
    for (each, failure) in [
        (
            Cut::After("#".to_owned()),
            "cut after \"#\": the mark is absent",
        ),
        (
            Cut::Before("#".to_owned()),
            "cut before \"#\": the mark is absent",
        ),
        (
            Cut::AfterLast("#".to_owned()),
            "cut after_last \"#\": the mark is absent",
        ),
    ] {
        assert_eq!(refused(cuts(each)), failure);
    }
    assert_eq!(
        text(cut_all(
            "\u{e9}aaa\u{e9}",
            &[Cut::AfterLast("aa".to_owned())]
        )),
        "\u{e9}"
    );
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
    for (form, cut_text) in [
        (r#"{"cells": "handoff-due", "cell": 1}"#, "page"),
        (r#"{"cell": 3, "cells": "handoff-due"}"#, "the report"),
        (r#"{"line": "| Status"}"#, "| Status | VERIFIED |"),
        (r#"{"row": "Verification log"}"#, "kept"),
        (
            r#"{"line": "| Verification log"}"#,
            "| Verification log | kept |",
        ),
        (r#"{"step": "G1", "field": "Deviation"}"#, "the hold stays."),
    ] {
        assert_eq!(
            text(cut(RUNBOOK, &cuts(&format!("[{form}]")))),
            cut_text,
            "{form}"
        );
    }
    assert_eq!(
        refused(cut(
            RUNBOOK,
            &cuts(r#"[{"cells": "handoff-due", "cell": 7}]"#)
        )),
        "cut cells \"handoff-due\" cell 7: cell 7 lies beyond the row's five cells"
    );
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
    let climbing = read_text(
        "tables/t.json",
        r#"{"rows": [{"case": "c", "hand": "h", "words": 1},
            {"case": "c", "document": "../doc.md", "region": [], "in": ["x"]}]}"#,
    )
    .unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
    assert_eq!(
        held(&climbing.rows()[1]),
        Err(vec![
            "tables/t.json row 1 case c: document ../doc.md: the path holds ..".to_owned()
        ])
    );
}

fn rejects_route_words(case: &str, path: &str, from: &str, to: &str, reason: &str) {
    let source = read_file(&top(), Path::new(path)).expect("the runbook reads");
    let planted = source.replacen(from, to, 1);
    assert_ne!(planted, source, "{path}: the runbook holds {from:?}");
    let tree = Tree::new();
    tree.write(path, planted.as_bytes());
    let table = table("route-guides").unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
    let failures: Vec<_> = table
        .rows()
        .iter()
        .filter(|row| row.case() == case)
        .filter(|row| matches!(&row.form, Form::Words { document, .. } if document == path))
        .flat_map(|row| tree.held(row))
        .collect();
    assert!(
        failures.iter().any(|line| line.ends_with(reason)),
        "{case}: {failures:?}"
    );
}

#[test]
fn a_route_row_rejects_instructions_to_clear_the_single_reach_roots() {
    let from = "No step of this runbook clears a root slot.";
    rejects_route_words(
        "the_committed_blocker_runbook_retains_the_roots_of_a_single_reach_device_and_escalates",
        "docs/runbooks/failover/RB-blocker.md",
        from,
        &format!(
            "{from} The device holds roots of another enrollment, and the remedy is to clear the device's two root slots, after which the next cold attempt can enroll the device as blank."
        ),
        "key out \"the remedy is to clear\": present in the region",
    );
}

#[test]
fn a_route_row_rejects_swapping_the_reach_in_the_lost_volume_branch() {
    rejects_route_words(
        "the_committed_device_guide_keeps_the_lost_volume_page_open_for_a_retained_single_reach_shard",
        "docs/runbooks/failover/RB-route-device.md",
        "record of shared reach reads a replacement state",
        "record of single reach reads a replacement state",
        "`Initial` at `E = 0` or `Protected`\": absent from the region",
    );
}

const LINE: &str = "tables/t.json row 0 case c: document doc.md: ";

fn failed(lines: Vec<String>, reasons: &[&str]) {
    failed_on("doc.md", lines, reasons);
}

pub(super) fn failed_on(document: &str, lines: Vec<String>, reasons: &[&str]) {
    let asked: Vec<String> = reasons
        .iter()
        .map(|reason| format!("tables/t.json row 0 case c: document {document}: {reason}"))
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
        r#", "nonempty": true"#,
    ] {
        assert_eq!(whole(keys), [] as [String; 0], "{keys}");
    }
    failed(
        whole(r#", "in": ["delta"]"#),
        &["key in \"delta\": absent from the region"],
    );
    failed(
        whole(r#", "out": ["delta", "beta"]"#),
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
        tree.row(&words(r#"[{"after": "alpha"}]"#, r#", "nonempty": true"#)),
        [] as [String; 0]
    );
    failed(
        tree.row(&words(r#"[{"after": "end"}]"#, r#", "nonempty": true"#)),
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
}

#[test]
fn a_case_writes_below_its_directory_alone_and_a_line_lead_reads_one_line() {
    let tree = Tree::new();
    let name = tree
        .0
        .file_name()
        .expect("the directory has a name")
        .to_string_lossy()
        .into_owned();
    let outside = tree.0.with_file_name(format!("{name}-outside"));
    let escaping = format!("../{name}-outside/doc.md");
    let written =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tree.write(&escaping, b"x")));
    assert!(written.is_err());
    assert!(!outside.exists());
    tree.write("doc.md", b"| Bare | open\n| Outcome | held |\n");
    failed(
        tree.row(&words(
            r#"[{"line": "| Bare | open\n| Outcome"}]"#,
            r#", "in": ["| Bare"]"#,
        )),
        &["cut line \"| Bare | open\\n| Outcome\": no line opens with it"],
    );
}

#[test]
fn nonempty_holds_a_cut_text_that_is_not_empty_and_a_word_row_holds_a_key() {
    let tree = Tree::new();
    tree.write("doc.md", b"start | end");
    let row = |region: &str| tree.row(&words(region, r#", "nonempty": true"#));
    assert_eq!(row(r#"[{"after": "| "}]"#), [] as [String; 0]);
    failed(
        row(r#"[{"after": "end"}]"#),
        &["cut after \"end\": the cut leaves an empty text"],
    );
    let empty = Tree::new();
    empty.write("doc.md", b"");
    failed(
        empty.row(&words("[]", r#", "nonempty": true"#)),
        &["key nonempty: the region is empty"],
    );
    assert_eq!(
        refusal(&words(r#"[{"after": "| "}]"#, "")),
        [
            "tables/t.json row 0 case c: the row has none of the three forms: a word row holds no key"
        ]
    );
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
        at("list", r#", "nonempty": true"#),
        &["key nonempty: the region is no text"],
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
    assert_eq!(
        tree.row(
            r#"{"case": "c", "document": "doc.md", "each": ["entries"], "region": [{"member": ["t"]}],
                "in": ["x", "abort"], "ids": ["B"]}"#,
        ),
        [] as [String; 0]
    );
    failed(
        row(r#"["entries"]"#, r#"[{"member": ["missing"]}]"#, "[]"),
        &["region [cut member [\"missing\"]]: no element of the list gives it"],
    );
    failed(
        row(
            r#"["entries"]"#,
            r#"[{"member": ["t"]}, {"member": ["x"]}]"#,
            "[]",
        ),
        &["region [cut member [\"t\"], cut member [\"x\"]]: no element of the list gives it"],
    );
    let odd = Tree::new();
    odd.write(
        "doc.json",
        br#"{"entries": [{"id": "A", "t": "x"}, {"id": "N", "t": 1}],
            "": [{"id": "A", "t": "x"}, {"id": "B", "t": "y"}],
            "claims": [{"id": "S", "t": ["\ud800 a", "x"]}, {"id": "T", "t": ["x"]}]}"#,
    );
    let entries = |each: &str, region: &str, ids: &str| {
        odd.row(&entries_row(each, region, ids).replace("doc.md", "doc.json"))
    };
    failed_on(
        "doc.json",
        entries(r#"["entries"]"#, whole, r#"["A"]"#),
        &[
            "each cut member [\"entries\"]: element 1: key in \"x\": the region is no text, list or object",
        ],
    );
    assert_eq!(entries(r#"[""]"#, whole, r#"["A"]"#), [] as [String; 0]);
    let surrogate = entries(
        r#"["claims"]"#,
        r#"[{"member": ["t"]}, {"flat": true}]"#,
        r#"["T"]"#,
    );
    assert!(
        surrogate.len() == 1
            && surrogate[0].starts_with(&format!(
                "{}each cut member [\"claims\"]: element 0: cut flat: the text ",
                LINE.replace("doc.md", "doc.json")
            ))
            && surrogate[0].ends_with("holds a lone surrogate"),
        "{surrogate:?}"
    );
    let named = Tree::new();
    named.write(
        "doc.json",
        br#"{"entries": [
            {"id": "R", "t": "{\"holds a lone surrogate\": 1, \"holds a lone surrogate\": 2}"},
            {"id": "G", "t": "{\"x\": \"x\"}"}]}"#,
    );
    assert_eq!(
        named.row(
            &entries_row(
                r#"["entries"]"#,
                r#"[{"member": ["t"]}, {"member": ["x"]}]"#,
                r#"["G"]"#
            )
            .replace("doc.md", "doc.json")
        ),
        [] as [String; 0]
    );
    assert_eq!(
        tree.row(&entries_row(r#"["entries"]"#, whole, "[]").replace("doc.md", "absent.md")),
        [format!(
            "tables/t.json row 0 case c: document absent.md: no regular file: {}",
            os(libc::ENOENT)
        )]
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
    let doubled = Tree::new();
    doubled.write(
        "doc.md",
        br#"{"entries": [{"id": "C", "c": ["x does not  deliver y"]}, {"id": "D", "c": ["z"]}]}"#,
    );
    failed(
        doubled.row(
            r#"{"case": "c", "document": "doc.md", "each": ["entries"],
                "region": [{"member": ["c"]}, {"flat": true}], "in": ["does not deliver"], "ids": []}"#
        ),
        &["key ids []: the elements that hold every mark of in [\"does not deliver\"] are [\"C\"]"],
    );
}

#[test]
fn a_document_reads_each_carriage_return_as_a_line_feed() {
    let tree = Tree::new();
    tree.write("doc.md", b"a\r\nb\rc\r\n| R | v |\r\n");
    assert_eq!(
        tree.row(&words("[]", r#", "equals": "a\nb\nc\n| R | v |\n""#)),
        [] as [String; 0]
    );
    assert_eq!(
        tree.row(&words(r#"[{"row": "R"}]"#, r#", "equals": "v""#)),
        [] as [String; 0]
    );
}

#[test]
fn count_counts_the_places_of_a_mark_that_do_not_overlap() {
    let tree = Tree::new();
    tree.write("doc.md", b"aaaa");
    assert_eq!(
        tree.row(&words("[]", r#", "count": {"aa": 2}"#)),
        [] as [String; 0]
    );
    failed(
        tree.row(&words("[]", r#", "count": {"aa": 3}"#)),
        &["key count \"aa\": stands 2 times, and 3 are asked"],
    );
}

#[test]
fn hand_gives_the_words_of_the_one_hand_row_of_a_case_and_a_label() {
    let table = read_text(
        "tables/t.json",
        r#"{"rows": [{"case": "a", "hand": "h", "words": 1}, {"case": "b", "hand": "h", "words": 2},
            {"case": "a", "hand": "k", "words": 3}, {"case": "d", "hand": "h", "words": 4},
            {"case": "d", "hand": "h", "words": 5}]}"#,
    )
    .unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
    let number = |n: &str| json::parse(n).expect("the number reads");
    assert_eq!(hand(&table, "a", "h"), Ok(&number("1")));
    assert_eq!(hand(&table, "b", "h"), Ok(&number("2")));
    assert_eq!(hand(&table, "a", "k"), Ok(&number("3")));
    assert_eq!(
        hand(&table, "b", "k"),
        Err("0 hand rows of case \"b\" have the label \"k\"".to_owned())
    );
    assert_eq!(
        hand(&table, "d", "h"),
        Err("2 hand rows of case \"d\" have the label \"h\"".to_owned())
    );
    assert_eq!(
        super::hand_rows(&table),
        [("a", "h"), ("b", "h"), ("a", "k"), ("d", "h"), ("d", "h")]
    );
}

#[test]
fn the_tbd_case_reads_the_marks_a_row_asks_its_region_to_hold() {
    let approvals =
        "a_committed_package_whose_restoration_stops_actuation_names_the_restarts_approvals";
    let with = |members: &str| {
        let tbd = readiness::TBD;
        let members = members.replace("TBD", tbd);
        let rows = format!(
            r#"{{"rows": [{{"case": "{approvals}", "hand": "tbd", "words": "{tbd}"}},
                {{"case": "{approvals}", "document": "doc.md", {members}}}]}}"#
        );
        tbd_holds(
            &read_text("tables/t.json", &rows)
                .unwrap_or_else(|refused| panic!("{}", refused.join("\n"))),
        )
    };
    let absent = Err(format!(
        "no mark of the case {approvals} ends in \": {}\"",
        readiness::TBD
    ));
    assert_eq!(with(r#""region": [], "in": ["step 3: TBD"]"#), Ok(()));
    assert_eq!(
        with(r#""region": [], "equals": ["other", "step 3: TBD"]"#),
        Ok(())
    );
    assert_eq!(with(r#""region": [], "out": ["step 3: TBD"]"#), absent);
    let entries = |ids: &str| {
        with(&format!(
            r#""each": ["entries"], "region": [{{"member": ["t"]}}], "in": ["step 3: TBD"], "ids": {ids}"#
        ))
    };
    assert_eq!(entries(r#"["A"]"#), Ok(()));
    assert_eq!(entries("[]"), absent);
}

#[test]
fn a_failure_line_quotes_a_case_or_a_document_that_breaks_a_line() {
    let tree = Tree::new();
    let lines =
        tree.row(r#"{"case": "c\nd", "document": "x\u2028y.md", "region": [], "in": ["x"]}"#);
    assert_eq!(
        lines,
        [format!(
            "tables/t.json row 0 case \"c\\nd\": document \"x\\u2028y.md\": no regular file: {}",
            os(libc::ENOENT)
        )]
    );
    assert_eq!(
        refusal(r#"{"case": "c\nd", "hand": "h"}"#),
        [
            "tables/t.json row 0 case \"c\\nd\": the row has none of the three forms: words is absent"
        ]
    );
}

const HAND_ROW: &str = r#"{"rows": [{"case": "c", "hand": "h", "words": 1}]}"#;

const RECORD_PATH: &str = "verification/readiness/gamedays.json";

fn below(path: &str) -> bool {
    Path::new(path)
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
}

/// `copied` holds the committed table of the game days under `tables` and, under `documents`, the raw
/// bytes of each document, using the path named by the referencing row.
fn copied() -> Tree {
    let (tree, documents) = copied_table("gamedays", None);
    assert!(documents.contains(RECORD_PATH));
    tree
}

/// `copied_table` holds the committed table `name` under `tables` and, under `documents`, each document
/// its rows name, by the path its row names: the document's committed text, or for the document that
/// `changed` names the text that `changed` makes of it. It returns the tree and the documents' paths.
///
/// # Panics
///
/// `copied_table` panics where no row of the table names the document that `changed` names, and where
/// a row's document names no path below the tree's top.
fn copied_table(
    name: &str,
    changed: Option<(&str, &dyn Fn(String) -> String)>,
) -> (Tree, BTreeSet<String>) {
    let tree = Tree::new();
    let read = |root: &Path, path: &Path| {
        read_file(root, path)
            .unwrap_or_else(|error| panic!("{}: {error}", root.join(path).display()))
    };
    let committed = table(name).unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
    let documents: BTreeSet<String> = committed
        .rows()
        .iter()
        .filter_map(|row| match &row.form {
            Form::Words { document, .. } | Form::Entries { document, .. } => Some(document.clone()),
            Form::Hand { .. } => None,
        })
        .collect();
    if let Some((document, _)) = changed {
        assert!(
            documents.contains(document),
            "no row of {name} names {document}"
        );
    }
    for path in &documents {
        assert!(below(path), "{path:?} names no path below the tree's top");
        let text = read(&top(), Path::new(path));
        let text = match changed {
            Some((document, change)) if document == path => change(text),
            _ => text,
        };
        tree.write(&format!("documents/{path}"), text.as_bytes());
    }
    let file = format!("{name}.json");
    let table = read(&super::tables(), Path::new(&file));
    tree.write(&format!("tables/{file}"), table.as_bytes());
    (tree, documents)
}

const BIND_RUNBOOK: &str = "docs/runbooks/failover/RB-bind-volume.md";

/// `replaced` is `text` with `with` in the place of its passage that opens with `from` and runs to the
/// end of the first `to` behind it.
///
/// # Panics
///
/// `replaced` panics unless `text` holds `from` once and `to` behind it: a text that lacks the
/// passage is no text with the passage taken out.
fn replaced(text: &str, from: &str, to: &str, with: &str) -> String {
    assert_eq!(
        text.matches(from).count(),
        1,
        "premise: the text holds {from:?} once"
    );
    let (ahead, passage) = text.split_once(from).expect("counted above");
    let (_, behind) = passage
        .split_once(to)
        .unwrap_or_else(|| panic!("premise: the text holds {to:?} behind {from:?}"));
    format!("{ahead}{with}{behind}")
}

/// `respaced` is `text` with `with` in the place of its one passage that reads `passage` once each run
/// of white space is read as one blank, which is how a `step`, `field`, `section` or `flat` cut reads a
/// text: a passage that a line break divides is found as one that stands on one line is.
///
/// # Panics
///
/// `respaced` panics unless `text` holds the passage once: a text that lacks the passage, or holds it
/// twice, is no text with that one passage changed.
fn respaced(text: &str, passage: &str, with: &str) -> String {
    let words: Vec<String> = passage.split(' ').map(regex::escape).collect();
    let pattern = Regex::new(&words.join(r"\s+")).expect("escaped words are a pattern");
    let mut places = pattern.find_iter(text);
    let (Some(place), None) = (places.next(), places.next()) else {
        panic!("premise: the text holds {passage:?} once");
    };
    format!("{}{with}{}", &text[..place.start()], &text[place.end()..])
}

/// `in_field` is the runbook `text` with what `change` makes of the field `field` of step `step` in that
/// field's place, and every other byte as it stood. The field runs from behind its label to the next
/// line that opens an item of the step, as the cut of a step's field takes it.
///
/// # Panics
///
/// `in_field` panics unless one line of `text` opens with the step's heading and one line of the step
/// with the field's label.
fn in_field(text: &str, step: &str, field: &str, change: &dyn Fn(&str) -> String) -> String {
    let within = step_span(text, step)
        .unwrap_or_else(|opened| panic!("premise: one heading of step {step}: {opened}"));
    let span = field_span(&text[within.clone()], field)
        .unwrap_or_else(|opened| panic!("premise: one label {field} in step {step}: {opened}"));
    let (start, end) = (within.start + span.start, within.start + span.end);
    format!(
        "{}{}{}",
        &text[..start],
        change(&text[start..end]),
        &text[end..]
    )
}

const VOLUME_TABLE: &str = "volume-requirement";

/// The opening of each failure line of the one word row of the volume requirement's committed table
/// that reads `document` through the cuts `region`: the table, the row's index, its case and the
/// document, up to the failure's own words.
///
/// # Panics
///
/// `row_line` panics unless one row of the table reads the document through those cuts.
fn row_line(document: &str, region: &[Cut]) -> String {
    let committed = table(VOLUME_TABLE).unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
    let reads = |row: &&Row| {
        matches!(&row.form, Form::Words { document: named, region: cuts, .. }
            if named == document && cuts.as_slice() == region)
    };
    let mut rows = committed.rows().iter().filter(reads);
    let (Some(row), None) = (rows.next(), rows.next()) else {
        panic!("premise: one row reads {document} through {region:?}");
    };
    format!(
        "{} row {} case {}: document {document}: ",
        row.table,
        row.index,
        row.case()
    )
}

/// The failures that the word rows' case reports over a copy of the committed tree of the volume
/// requirement's table whose document `document` is the text that `planted` makes of the committed
/// one: the lines of the case's failure behind its count. The case holds on the copy with the
/// committed document, so each failure is one the planted text draws.
///
/// # Panics
///
/// `walked` panics where the case fails on the copy with the committed document, and where it holds
/// on the planted copy.
fn walked(document: &str, planted: &dyn Fn(String) -> String) -> Vec<String> {
    let copy =
        |change: &dyn Fn(String) -> String| copied_table(VOLUME_TABLE, Some((document, change))).0;
    let hold = |tree: &Tree| word_rows_hold(&tree.0.join("tables"), &tree.0.join("documents"));
    hold(&copy(&|text| text));
    let tree = copy(planted);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hold(&tree)))
        .expect_err("the word rows' case holds on the planted copy");
    let failure = failed
        .downcast_ref::<String>()
        .expect("the case's failure is a formatted text");
    let (count, lines) = failure
        .split_once('\n')
        .expect("the failure holds its count and its lines");
    assert!(count.ends_with(" failures:"), "{failure}");
    lines.lines().map(str::to_owned).collect()
}

/// The failures that [`walked`] reports over a copy whose bind runbook is the text that `planted` makes
/// of the committed one.
///
/// # Panics
///
/// `bind_runbook_walked` panics where [`walked`] does.
fn bind_runbook_walked(planted: &dyn Fn(String) -> String) -> Vec<String> {
    walked(BIND_RUNBOOK, planted)
}

/// Control of the walk over the volume requirement's rows. A copy whose bind runbook opens step 1's
/// Action with the block, without the first form of the read of the volume's type and its Multi-Attach
/// setting, fails the Action's row twice: by `starts`, with the read's words as its mark and the region the
/// copy holds, and by `equals`, which asks the Action whole. The control and its obligation record read the
/// failure by `starts`, so the row keeps that key. Each failure is of a row of the bind runbook.
#[test]
fn a_bind_runbook_without_the_first_form_of_step_1_s_read_fails_the_word_row_of_the_step_s_action()
{
    let read =
        "first, where the operator holds the profile `{ec2_read_profile}`, read the volume's type";
    let failures =
        bind_runbook_walked(&|text| replaced(&text, read, "Then, as root on", "as root on"));
    let runbook = "document docs/runbooks/failover/RB-bind-volume.md: ";
    let row = "document docs/runbooks/failover/RB-bind-volume.md: key starts";
    let opening = |line: &&String| {
        line.contains(row)
            && line.contains(read)
            && line.contains("\": the region is \"as root on `{bind_host}`")
    };
    let opened = failures.iter().filter(opening).count();
    assert!(
        opened == 1 && failures.iter().all(|line| line.contains(runbook)),
        "{failures:#?}"
    );
}

/// Control of the walk over the volume requirement's rows. A copy whose bind runbook orders the release
/// behind a refused attach once the owner's process has ended, in the place of the sentence on the two
/// confirmations of the attach's return and of the process's own exit, fails: each failure is of a row of the
/// bind runbook whose mark holds that sentence.
#[test]
fn a_bind_runbook_that_orders_the_release_on_the_owner_s_end_alone_fails_the_word_row_of_that_sentence()
 {
    let confirmations = "Third, the owner's operator's confirmation of both";
    let on_the_end = "Third, the owner's operator's word that the owner's process has ended";
    let failures =
        bind_runbook_walked(&|text| replaced(&text, confirmations, "by its own exit", on_the_end));
    let row = "document docs/runbooks/failover/RB-bind-volume.md: key ";
    let failed = |line: &String| line.contains(row) && line.contains(confirmations);
    assert!(
        !failures.is_empty() && failures.iter().all(failed),
        "{failures:#?}"
    );
}

/// `one_row_failed` holds where `failures` is one failure, that of the row that reads `document`
/// through `region`, by `equals`, and the text that the row asks holds `held`.
///
/// # Panics
///
/// `one_row_failed` panics where the walk printed another number of failures than one, where that
/// failure is of another row or another key, and where the row's asked text lacks `held`.
fn one_row_failed(failures: &[String], document: &str, region: &[Cut], held: &str) {
    let line = format!("{}key equals ", row_line(document, region));
    let [failure] = failures else {
        panic!("one failure, of the row {line:?}: {failures:#?}");
    };
    let asked = failure
        .strip_prefix(&line)
        .and_then(|rest| rest.split_once(": the region is "))
        .map(|(asked, _)| asked);
    assert!(asked.is_some_and(|asked| asked.contains(held)), "{failure}");
}

/// Control of the walk over the volume requirement's rows. A copy whose bind runbook gives the owner's
/// operator's two confirmations twice `{bind_wait}` behind the refusal's print, in step 4's Timeout and
/// in no other place, fails one row and no other: the row that holds step 4's Timeout whole, by
/// `equals`, whose asked text holds the sentence on their one wait. The plant reads the Timeout with each
/// run of white space as one blank, as the row's cut reads it, and changes the word of that sentence
/// that gives the confirmation its time, so the copy differs from the committed runbook in that time
/// alone. A row that held the sentence's opening words, or the sentence with a later time behind it,
/// would fail this control: by another key, or at the plant's premise.
#[test]
fn a_bind_runbook_whose_timeout_gives_the_two_confirmations_twice_the_wait_fails_the_word_row_of_the_timeout()
 {
    let one_wait = "By one `{bind_wait}` behind the print: the owner's operator's confirmation of both in hand, \
                    whole, and one that comes later makes no release.";
    let twice = one_wait.replacen("By one", "By twice", 1);
    let failures = bind_runbook_walked(&|text| {
        in_field(&text, "4", "Timeout", &|timeout| {
            respaced(timeout, one_wait, &twice)
        })
    });
    one_row_failed(&failures, BIND_RUNBOOK, &[field("4", "Timeout")], one_wait);
}

/// Control of the walk over the volume requirement's rows. A copy whose bind runbook words the time of
/// the owner's operator's words anew in the item on `SpdkAttachError::Geometry` of step 3's Deviation,
/// as the bound of step 4's clock, and holds the item's sentence as committed in the item behind it,
/// fails one row and no other: the row that holds the geometry item whole, by `equals`. The plant takes
/// the committed sentence out of the item, so the copy holds it once, in the next item, and words the
/// clock's bound in words that no row names: a row that read the sentence anywhere in the Deviation
/// would hold on the copy.
#[test]
fn a_bind_runbook_whose_geometry_item_words_the_clock_s_bound_anew_fails_the_word_row_of_the_item_though_the_next_item_holds_its_sentence()
 {
    let bound =
        "come as step 4 asks them, each inside the bound that step 4's Timeout gives it, and every";
    let clock = "come as step 4 asks them, inside the bound of step 4's clock, and every";
    let sentence = format!(
        "Only where the two lines were read and state a geometry an attach accepts, make the release as step \
         4 makes the release behind a refused attach, under each of its conditions, with this line in the \
         place of `ExtendedReportUnsupported`: a custody notice of the owner, or an owner process that still \
         runs, bars it, as step 4's Deviation states, the owner's operator's confirmation and account, and \
         the vouch for the directory, {bound} result of the release goes where that step sends it, by the \
         confirmed time of its return first."
    );
    let reworded = sentence.replacen(bound, clock, 1);
    let next = "- `kestrike-bind: instance metadata: <error>`, with exit 75";
    let moved = format!("{next}. {sentence} The exit is 75");
    let failures = bind_runbook_walked(&|text| {
        in_field(&text, "3", "Deviation", &|deviation| {
            respaced(&respaced(deviation, &sentence, &reworded), next, &moved)
        })
    });
    let item = [
        field("3", "Deviation"),
        Cut::After(
            "- Behind a bind that printed `bound`, a `kestrike-soak` run, or another attach of the owner, that \
             prints "
                .to_owned(),
        ),
        Cut::Before(format!(" {next}")),
    ];
    one_row_failed(&failures, BIND_RUNBOOK, &item, bound);
}

const CONFIRMATIONS_DECISION: &str = "docs/decisions/2027-01-02-0600-bind-refused-attach-takes-both-confirmations-inside-one-wait.md";

/// Control of the walk over the volume requirement's rows. A copy whose decision on the two
/// confirmations reads "inside two waits" in its title, and in no other place, fails one row and no
/// other: the row that holds the title's line whole, by `equals`. The rows over the decision's
/// paragraphs hold on the copy, since each of them reads its own passage.
#[test]
fn a_decision_whose_title_alone_gives_the_two_confirmations_two_waits_fails_the_word_row_of_the_title()
 {
    let one_wait =
        "takes both confirmations inside one wait, in the words the runbook had for them";
    let two_waits =
        "takes both confirmations inside two waits, in the words the runbook had for them";
    let failures = walked(CONFIRMATIONS_DECISION, &|text| {
        respaced(&text, one_wait, two_waits)
    });
    let title = [Cut::Line("# 2027-01-02. ".to_owned())];
    one_row_failed(&failures, CONFIRMATIONS_DECISION, &title, one_wait);
}

/// Control of the walk over the volume requirement's rows. A copy whose bind runbook holds its entry
/// conditions without the sentence that the volume it binds under kind `ebs` is a Multi-Attach io2 volume
/// fails the two rows of that item once each and no other row. The section's row fails by the key `in`:
/// its mark runs through the joint of the item's two sentences and is absent from the region. The row of
/// the item itself fails by the key `equals`, which asks the item whole from that sentence on.
#[test]
fn a_bind_runbook_without_the_requirement_s_sentence_fails_the_word_row_of_the_entry_conditions() {
    let sentence =
        "  For an owner's attach behind the bind, the volume, which this runbook binds under";
    let failures = bind_runbook_walked(&|text| {
        replaced(&text, sentence, "is a Multi-Attach io2 volume.\n", "")
    });
    let document = ": document docs/runbooks/failover/RB-bind-volume.md: ";
    let held = [
        (
            "tables/volume-requirement.json row 1 case ",
            r#"key in "is a Multi-Attach io2 volume. The bind does not judge the volume type, and step 1 reads the volume's type and its Multi-Attach setting ahead of the bind: where its read prints anything but `io2` and `True`, or nothing, the procedure stops there.": absent from the region"#,
        ),
        (
            "tables/volume-requirement.json row 2 case ",
            r#"key equals " For an owner's attach behind the bind, the volume, which this runbook binds under kind `ebs`, is a Multi-Attach io2 volume. The bind does not judge the volume type, "#,
        ),
    ];
    let named = |line: &String, (row, text): &(&str, &str)| {
        line.starts_with(row) && line.contains(document) && line.contains(text)
    };
    let each_once = held
        .iter()
        .all(|row| failures.iter().filter(|line| named(line, row)).count() == 1);
    assert!(each_once && failures.len() == held.len(), "{failures:#?}");
}

const WALKED_RECORD: &str = r#"{"entries": [
    {"id": "A", "steps": "On an abort it decides no command", "action": "set in batches", "c": ["kept"]},
    {"id": "B", "steps": "On an abort it waits", "action": "set at once", "c": ["kept"]}]}"#;

const WALKED_TABLE: &str = r#"{"rows": [
  {"case": "h", "hand": "h", "words": 1},
  {"case": "w", "document": "record.json", "region": [{"member": ["entries", {"id": "A"}, "steps"]}],
   "in": ["decides no command"], "out": ["then abandons"]},
  {"case": "e", "document": "record.json", "each": ["entries"], "region": [{"member": ["action"]}],
   "in": ["in batches"], "ids": ["A"]},
  {"case": "s", "document": "record.json", "each": ["entries"],
   "region": [{"member": ["c"]}, {"flat": true}], "in": ["stale claim"], "ids": []}]}"#;

/// `edited` holds `WALKED_TABLE` and `WALKED_RECORD` with the edit's first text replaced by its second.
fn edited(edit: Option<(&str, &str)>) -> Tree {
    let tree = Tree::new();
    let record = match edit {
        Some((from, to)) => {
            assert!(WALKED_RECORD.contains(from), "the record holds {from:?}");
            WALKED_RECORD.replace(from, to)
        }
        None => WALKED_RECORD.to_owned(),
    };
    tree.write("documents/record.json", record.as_bytes());
    tree.write("tables/t.json", WALKED_TABLE.as_bytes());
    tree
}

#[test]
fn the_walking_cases_hold_a_copy_of_the_committed_tree_and_fail_on_a_record_that_changes_a_word() {
    let same = copied();
    assert_eq!(same.walk(Kind::Words), [] as [String; 0]);
    assert_eq!(same.walk(Kind::Entries), [] as [String; 0]);
    let walked = edited(None);
    assert_eq!(walked.walk(Kind::Words), [] as [String; 0]);
    assert_eq!(walked.walk(Kind::Entries), [] as [String; 0]);
    let head = "tables/t.json row";
    for (edit, kind, line) in [
        (
            ("decides no command", "decides a command"),
            Kind::Words,
            "1 case w: document record.json: key in \"decides no command\": absent from the region",
        ),
        (
            ("decides no command", "decides no command then abandons"),
            Kind::Words,
            "1 case w: document record.json: key out \"then abandons\": present in the region",
        ),
        (
            ("set in batches", "set in groups"),
            Kind::Entries,
            "2 case e: document record.json: key ids [\"A\"]: the elements that hold every mark of in [\"in batches\"] are []",
        ),
        (
            ("set at once", "set in batches"),
            Kind::Entries,
            "2 case e: document record.json: key ids [\"A\"]: the elements that hold every mark of in [\"in batches\"] are [\"A\", \"B\"]",
        ),
        (
            ("[\"kept\"]}]}", "[\"kept\", \"a stale claim\"]}]}"),
            Kind::Entries,
            "3 case s: document record.json: key ids []: the elements that hold every mark of in [\"stale claim\"] are [\"B\"]",
        ),
    ] {
        assert_eq!(
            edited(Some(edit)).walk(kind),
            [format!("{head} {line}")],
            "{edit:?}"
        );
    }
}

fn alone(tree: &Tree, kind: Kind, reason: &str) {
    let failures = tree.walk(kind);
    assert!(
        failures.len() == 1 && failures[0].ends_with(reason),
        "{failures:?} ends in {reason:?}"
    );
}

#[test]
fn a_failure_line_writes_a_table_entry_s_name_that_breaks_a_line_as_json_writes_a_text() {
    let tree = Tree::new();
    tree.write("tables/a\nb.json", b"{");
    alone(
        &tree,
        Kind::Forms,
        "tables/\"a\\nb.json\": no JSON: expected a key at byte 1",
    );
    let tree = Tree::new();
    tree.write("tables/x\ny", HAND_ROW.as_bytes());
    alone(
        &tree,
        Kind::Forms,
        "tables/\"x\\ny\": no regular *.json file",
    );
}

#[test]
fn the_walk_fails_and_names_the_path_for_each_state_of_the_tables_directory() {
    let tree = Tree::new();
    alone(
        &tree,
        Kind::Forms,
        &format!("tables: the directory does not list: {}", os(libc::ENOENT)),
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
    let lossy = Tree::new();
    DirBuilder::new()
        .mode(0o700)
        .create(lossy.0.join("tables"))
        .expect("the directory is made");
    for byte in [0xfe, 0xff] {
        let bytes = [b'a', byte, b'.', b'j', b's', b'o', b'n'];
        let name = std::ffi::OsStr::from_bytes(&bytes);
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(lossy.0.join("tables").join(name))
            .and_then(|mut file| file.write_all(HAND_ROW.as_bytes()))
            .expect("the table is written");
    }
    alone(
        &lossy,
        Kind::Forms,
        "tables/\"a\\xFF.json\" row 0 case c: the case stands in tables/\"a\\xFE.json\" too",
    );
    let ordered = Tree::new();
    for name in ["b", "a", "c"] {
        ordered.write(
            &format!("tables/{name}.json"),
            format!(r#"{{"rows": [{{"case": "{name}", "document": "absent.md", "region": [], "nonempty": true}}]}}"#)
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
            &words("[]", r#", "nonempty": false"#),
            " case c: nonempty is no true",
        ),
        (
            &entries_row(r#"["entries"]"#, r#"[{"member": []}]"#, "[]")
                .replace(r#""in""#, r#""out": ["y"], "in""#),
            " case c: the key \"out\" is unknown",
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
    assert_eq!(
        refusal(&words("[]", r#", "nonempty": true"#)),
        [] as [String; 0]
    );
    assert_eq!(
        refusal(&entries_row(r#"["entries"]"#, r#"[{"member": []}]"#, "[]")),
        [] as [String; 0]
    );
    assert_eq!(
        read_text(
            "tables/t.json",
            r#"{"rows": [1, {"case": "c", "hand": "h", "words": 1}, 2]}"#
        )
        .err(),
        Some(vec![
            "tables/t.json row 0: the row is no object".to_owned(),
            "tables/t.json row 2: the row is no object".to_owned()
        ])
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
    rustix::fs::mkfifoat(rustix::fs::CWD, tree.0.join("pipe"), rustix::fs::Mode::RUSR)
        .expect("the FIFO is made");
    let at = |document: &str| {
        let document = json::line(&Value::String(Text::from(document)));
        tree.row(&format!(
            r#"{{"case": "c", "document": {document}, "region": [], "in": ["text"]}}"#
        ))
    };
    assert_eq!(at("doc.md"), [] as [String; 0]);
    let absent = format!("no regular file: {}", os(libc::ENOENT));
    let linked = format!("no regular file: {}", os(libc::ELOOP));
    for (document, reason) in [
        ("/absolute/doc.md", "the path is absolute"),
        ("/absolute/doc\"q.md", "the path is absolute"),
        ("folder/../doc.md", "the path holds .."),
        ("absent.md", absent.as_str()),
        ("folder", "no regular file"),
        ("linked.md", linked.as_str()),
        ("pipe", "no regular file"),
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

#[test]
fn a_word_row_refuses_a_symlink_in_a_document_s_parent_path() {
    let tree = Tree::new();
    tree.write("folder/doc.md", b"text");
    symlink("folder", tree.0.join("linked")).expect("the link is made");
    let path = "linked/doc.md";
    failed_on(
        path,
        tree.row(&row_on(path, "[]", &within("text"))),
        &[&format!("no regular file: {}", os(libc::ELOOP))],
    );
}

#[test]
fn a_word_row_refuses_a_document_one_byte_over_sixteen_mib() {
    let tree = Tree::new();
    tree.write("long.txt", &vec![b'x'; (16 << 20) + 1]);
    failed_on(
        "long.txt",
        tree.row(&row_on("long.txt", "[]", &within("x"))),
        &["it holds more than 16777216 bytes"],
    );
}

const CATALOG: &str = "verification/obligations.json";

/// Every committed word row over the obligation catalog holds on a copy of the catalog that blanks pad
/// to 16,777,216 bytes, the longest file the reader takes. A row check that reads or parses a document
/// under a lower limit fails each of these rows.
#[test]
fn every_word_row_over_the_obligation_catalog_holds_on_a_catalog_of_sixteen_mib() {
    let mut catalog = read_file(&top(), Path::new(CATALOG))
        .expect("the committed catalog reads")
        .into_bytes();
    catalog.resize(16 << 20, b' ');
    let tree = Tree::new();
    tree.write(CATALOG, &catalog);
    let (tables, refused) = super::walking::tables(&super::tables());
    assert_eq!(refused, NONE);
    let rows: Vec<&Row> = tables
        .iter()
        .flat_map(|table| table.rows())
        .filter(|row| matches!(&row.form, Form::Words { document, .. } if document == CATALOG))
        .collect();
    assert!(
        !rows.is_empty(),
        "premise: a committed word row names the catalog"
    );
    for row in rows {
        assert_eq!(tree.held(row), NONE);
    }
}

#[test]
fn the_walk_refuses_a_table_one_byte_over_sixteen_mib_and_reads_one_at_the_limit() {
    let (open, close) = HAND_ROW.split_at(HAND_ROW.len() - 1);
    let padded = |length: usize| {
        let mut table = open.as_bytes().to_vec();
        table.resize(length - close.len(), b' ');
        table.extend_from_slice(close.as_bytes());
        table
    };
    for length in [1 << 10, 16 << 20] {
        let tree = Tree::new();
        let at = tree.write("tables/long.json", &padded(length));
        assert_eq!(tree.walk(Kind::Forms), NONE);
        let read = at.metadata().expect("the table's length reads").len();
        eprintln!("walked a table of {read} bytes");
    }
    let tree = Tree::new();
    tree.write("tables/long.json", &padded((16 << 20) + 1));
    alone(
        &tree,
        Kind::Forms,
        "tables/long.json: it holds more than 16777216 bytes",
    );
}

#[test]
fn a_file_far_over_the_limit_is_refused_from_its_first_bytes() {
    let length = 1 << 40;
    soft_file_size_at_least(length);
    let tree = Tree::new();
    let long = tree.write("long.txt", b"");
    OpenOptions::new()
        .write(true)
        .open(&long)
        .and_then(|file| file.set_len(length))
        .expect("the sparse file is made");
    assert_eq!(
        read_file(&tree.0, Path::new("long.txt")),
        Err("it holds more than 16777216 bytes".to_owned())
    );
}

/// The document control, the sparse control and the table control each run alone in a child whose soft
/// file size limit of 16 MiB is below the longest file it makes, and fail by name: the message of the
/// child's panic holds the limit and that file's length. A control whose longest file meets no check
/// ends its child by `SIGXFSZ`. The table control's child first writes and walks a table of 1,024 bytes
/// and one of 16 MiB, so its row fails where the check refuses either, as it does where [`Tree::write`]
/// holds the longest table's length against the limit at each write.
#[test]
fn a_file_size_limit_below_a_size_control_s_file_fails_the_control_by_name() {
    let rows: [(&str, &str, &[&str]); 3] = [
        (
            "a_word_row_refuses_a_document_one_byte_over_sixteen_mib",
            "16777217 bytes",
            &[],
        ),
        (
            "a_file_far_over_the_limit_is_refused_from_its_first_bytes",
            "1099511627776 bytes",
            &[],
        ),
        (
            "the_walk_refuses_a_table_one_byte_over_sixteen_mib_and_reads_one_at_the_limit",
            "16777217 bytes",
            &[
                "walked a table of 1024 bytes",
                "walked a table of 16777216 bytes",
            ],
        ),
    ];
    for (name, needed, walked) in rows {
        let case = crate::case_id(module_path!(), name);
        let (status, shown) = case_alone(&case, 16 << 20);
        assert_eq!(status.code(), Some(101), "{case}: {status}: {shown}");
        // A panic names its place, which holds the checkout's path, on one line and its message on the next.
        let mut lines = shown.lines();
        let ahead: Vec<&str> = lines
            .by_ref()
            .take_while(|line| !line.contains(" panicked at "))
            .filter(|line| line.starts_with("walked "))
            .collect();
        let message = lines.next().unwrap_or_default();
        // Behind a space, a length does not match the end of a longer one.
        for figure in ["limit of 16777216 bytes", &format!(" {needed}")] {
            assert!(message.contains(figure), "{case}: no {figure:?}: {shown}");
        }
        assert_eq!(ahead, walked, "{case}: {shown}");
    }
}

/// A row reads a runbook as the readiness check reads one. A reader that opens the joined path with
/// `O_NOFOLLOW` alone passes the directory link and the file of one byte past the limit.
#[test]
fn a_row_fails_on_a_runbook_behind_a_link_over_the_input_limit_or_of_no_utf_8() {
    let tree = Tree::new();
    let runbooks = readiness::RUNBOOKS;
    tree.write(&format!("{runbooks}RB-read.md"), b"text");
    tree.write("folder/RB-far.md", b"text");
    symlink(tree.0.join("folder"), tree.0.join(runbooks).join("linked"))
        .expect("the directory link is made");
    symlink(
        tree.0.join(runbooks).join("RB-read.md"),
        tree.0.join(runbooks).join("RB-link.md"),
    )
    .expect("the file link is made");
    let limit = usize::try_from(readiness::INPUT_LIMIT).expect("the limit fits");
    let mut long = b"text".to_vec();
    long.resize(limit, b' ');
    let at_limit = tree.write(&format!("{runbooks}RB-limit.md"), &long);
    long.push(b' ');
    let over = tree.write(&format!("{runbooks}RB-over.md"), &long);
    tree.write(&format!("{runbooks}RB-bytes.md"), b"text\xff");
    let at = |name: &str| {
        tree.row(&format!(
            r#"{{"case": "c", "document": "{runbooks}{name}", "region": [], "in": ["text"]}}"#
        ))
    };
    assert_eq!(at("RB-read.md"), [] as [String; 0]);
    assert_eq!(
        at("RB-limit.md"),
        [] as [String; 0],
        "{}",
        at_limit.display()
    );
    let outside = |name: &str, path: &str| {
        format!(
            "malformed runbook index: runbook {name} names {runbooks}{path}, which is no file under \
             {runbooks} in its own spelling"
        )
    };
    for (path, reason) in [
        ("linked/RB-far.md", outside("RB-far", "linked/RB-far.md")),
        ("RB-link.md", outside("RB-link", "RB-link.md")),
        (
            "RB-over.md",
            format!(
                "runbook RB-over PosixPath('{}') exceeds {limit} bytes",
                over.display()
            ),
        ),
        (
            "RB-bytes.md",
            format!(
                "malformed runbook index: runbook RB-bytes names {runbooks}RB-bytes.md, which is no \
                 UTF-8 text: the bytes are not UTF-8 from byte 4"
            ),
        ),
    ] {
        assert_eq!(
            at(path),
            [format!(
                "tables/t.json row 0 case c: document {runbooks}{path}: {reason}"
            )]
        );
    }
    for spelled in [
        "./docs/runbooks/failover/RB-over.md",
        "docs//runbooks/failover/RB-over.md",
        "docs/./runbooks/failover/linked/RB-far.md",
    ] {
        let row =
            format!(r#"{{"case": "c", "document": "{spelled}", "region": [], "in": ["text"]}}"#);
        assert_eq!(
            tree.row(&row),
            [format!(
                "tables/t.json row 0 case c: document {spelled}: the path holds an empty or `.` component"
            )]
        );
    }
    for spelled in ["crates/./x.rs", "crates//x.rs"] {
        assert_eq!(
            written(spelled),
            Err("the path holds an empty or `.` component".to_owned()),
            "{spelled}"
        );
    }
}
