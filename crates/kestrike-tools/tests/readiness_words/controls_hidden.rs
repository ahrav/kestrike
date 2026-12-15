//! The Markdown reader reports the offending line and form when a visibility or delimiter check
//! fails.

use super::controls::{Tree, failed_on, row_on};
use super::cuts::Cut;
use super::markdown::{
    ADDRESS, BEHIND, CELLS, DEFINITION, DIAGRAM, HTML, IMAGE, INDENT, LEFT, SEPARATOR, TITLE,
    UNPAIRED,
};
use super::read::{Form, Row, read_file};
use super::{table, top};

const NONE: [String; 0] = [];
const ACTIVATION: &str = "docs/runbooks/failover/RB-activation.md";
const SHOWN: &str = "Activation goes ahead when the operator on duty";
const ANCHOR: &str =
    "#step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake";

fn within(mark: &str) -> String {
    format!(r#", "in": ["{mark}"]"#)
}

fn without(mark: &str) -> String {
    format!(r#", "out": ["{mark}"]"#)
}

fn refusal(line: usize, form: &str) -> String {
    format!("line {line} holds {form}")
}

fn refused(tree: &Tree, name: &str, text: &str, mark: &str, line: usize, form: &str) {
    tree.write(name, text.as_bytes());
    assert_eq!(tree.document(name), Err(refusal(line, form)), "{name}");
    for keys in [within(mark), without(mark)] {
        failed_on(
            name,
            tree.row(&row_on(name, "[]", &keys)),
            &[&refusal(line, form)],
        );
    }
}

fn read(tree: &Tree, name: &str, text: &str, mark: &str) {
    tree.write(name, text.as_bytes());
    assert_eq!(tree.document(name).as_deref(), Ok(text), "{name}");
    assert_eq!(tree.row(&row_on(name, "[]", &within(mark))), NONE, "{name}");
    failed_on(
        name,
        tree.row(&row_on(name, "[]", &without(mark))),
        &[&format!("key out \"{mark}\": present in the region")],
    );
}

fn outcome_rows(rows: &[Row]) -> Vec<&Row> {
    let outcome = [Cut::Row("Outcome".to_owned())];
    rows.iter()
        .filter(|row| {
            matches!(&row.form, Form::Words { document, region, .. }
                if document == ACTIVATION && *region == outcome)
        })
        .collect()
}

/// The rewrites preserve the original `Outcome` text in the Markdown source while changing what
/// the page displays: the text stands in an attribute of an empty inline element, or in the title
/// of an inline link. Each check on `Outcome` passes on the committed runbook and reports the
/// offending line and form on each rewrite.
#[test]
fn a_committed_row_fails_on_a_runbook_that_keeps_its_sentence_in_an_attribute_or_a_link_s_title() {
    let committed = read_file(&top().join(ACTIVATION)).expect("the runbook reads");
    let table = table("RB-activation").unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
    let rows = outcome_rows(table.rows());
    for case in [
        "a_committed_activation_waits_for_a_retirement_that_proves_its_volume_is_its_shards",
        "a_committed_activation_states_the_open_gate_end_of_a_failed_per_release_entry",
    ] {
        assert!(rows.iter().any(|row| row.case == case), "{case}");
    }
    let (index, line) = committed
        .split('\n')
        .enumerate()
        .find(|(_, line)| line.starts_with("| Outcome | "))
        .expect("the runbook holds the row Outcome");
    let cell = &line["| Outcome | ".len()..line.len() - " |".len()];
    let clean = Tree::new();
    clean.write(ACTIVATION, committed.as_bytes());
    for row in &rows {
        assert_eq!(clean.held(row), NONE, "{}", row.case);
    }
    let attribute = cell.replace('"', "&quot;");
    let title = cell.replace('\\', "\\\\").replace('"', "\\\"");
    for (rewrite, form) in [
        (
            format!("| Outcome | {SHOWN} sees fit.<span data-kept=\"{attribute}\"></span> |"),
            HTML,
        ),
        (
            format!("| Outcome | {SHOWN} [sees fit]({ANCHOR} \"{title}\"). |"),
            TITLE,
        ),
    ] {
        let tree = Tree::new();
        tree.write(ACTIVATION, committed.replacen(line, &rewrite, 1).as_bytes());
        for row in &rows {
            let asked = format!(
                "{} row {} case {}: document {ACTIVATION}: {}",
                row.table,
                row.index,
                row.case,
                refusal(index + 1, form)
            );
            assert_eq!(tree.held(row), [asked], "{}", row.case);
        }
    }
}

const MARK: &str = "The gate holds.";

/// Each text keeps `MARK` where a page shows another text or none: in an element's attribute, in
/// a hidden element, in a link's title or angle-bracket destination, in an image, in a link
/// reference definition, in a table cell past the delimiter row's cells, and in a diagram block.
#[test]
fn a_mark_that_a_page_keeps_off_the_page_refuses_its_document() {
    let tree = Tree::new();
    for (name, text, line, form) in [
        (
            "attribute.md",
            "The gate opens.<span title=\"The gate holds.\"></span>\n",
            1,
            HTML,
        ),
        (
            "hidden.md",
            "Shown.\n\n<span hidden>The gate holds.</span>\n",
            3,
            HTML,
        ),
        (
            "block.md",
            "<div\ntitle=\"The gate holds.\">\n</div>\n",
            1,
            HTML,
        ),
        ("instruction.md", "Shown. <?x The gate holds. ?>\n", 1, HTML),
        (
            "address.md",
            "See <https://a.example/The gate holds.>\n",
            1,
            HTML,
        ),
        (
            "title.md",
            "The gate [opens](#a \"The gate holds.\").\n",
            1,
            TITLE,
        ),
        (
            "single.md",
            "The gate [opens](#a 'The gate holds.').\n",
            1,
            TITLE,
        ),
        (
            "round.md",
            "The gate [opens](#a (The gate holds.)).\n",
            1,
            TITLE,
        ),
        (
            "below.md",
            "intro\nThe gate [opens](#a\n\"The gate holds.\").\n",
            2,
            TITLE,
        ),
        (
            "angle.md",
            "The gate [opens](<The gate holds.>).\n",
            1,
            TITLE,
        ),
        ("image.md", "Shown. ![The gate holds.](a.png)\n", 1, IMAGE),
        (
            "definition.md",
            "Shown.\n\n[The gate holds.]: #a\n",
            3,
            DEFINITION,
        ),
        ("titled.md", "> [a]: #a 'The gate holds.'\n", 1, DEFINITION),
        ("label.md", "[The gate holds.\nShown.]: #a\n", 1, DEFINITION),
        (
            "cells.md",
            "| Row | Content |\n| --- | --- |\n| Outcome | The gate opens. | The gate holds. |\n",
            3,
            CELLS,
        ),
        (
            "column.md",
            "Outcome\n:-:\nThe gate opens. | The gate holds.\n",
            3,
            CELLS,
        ),
        (
            "diagram.md",
            "```mermaid\ngraph TD\n%% The gate holds.\n```\n",
            1,
            DIAGRAM,
        ),
    ] {
        refused(&tree, name, text, MARK, line, form);
    }
}

/// Each text holds `MARK` where a page shows it: in a code span, in a fenced block of text, as a
/// link's text, in a cell within the delimiter row's cells, and beside a `<` that white space or
/// the line's end follows.
#[test]
fn a_mark_that_a_page_shows_is_read_beside_the_forms_the_reader_refuses() {
    let tree = Tree::new();
    for (name, text) in [
        (
            "span.md",
            "The gate opens. `<span title=\"The gate holds.\"></span>`\n",
        ),
        (
            "fenced.md",
            "```html\n<span title=\"The gate holds.\"></span>\n```\n",
        ),
        (
            "link.md",
            "See [The gate holds.](#a) and `[a](#a \"b\")`.\n",
        ),
        ("bracket.md", "[The gate holds.] and [a] b: c\n"),
        (
            "table.md",
            "| Row | Content |\n| --- | --- |\n| Outcome | `a \\| b` The gate holds. |\n| Short |\n",
        ),
        ("less.md", "The gate holds. a < b and a <\n"),
        ("text.md", "  ~~~text\n  %% The gate holds.\n\n  ~~~\n"),
        ("runs.md", "``a ` b`` The gate holds. \\` ```c```\n"),
        ("apart.md", "See http://a.example/ `b` The gate holds.\n"),
    ] {
        read(&tree, name, text, MARK);
    }
}

/// Each text sets an element that keeps `MARK` in an attribute where the reader pairs a code span
/// or a fence around it and a page ends the span or the block ahead of it.
#[test]
fn a_span_or_a_fence_that_a_page_pairs_otherwise_than_the_reader_refuses_its_document() {
    let hidden = "<span title=\"The gate holds.\"></span>";
    let tree = Tree::new();
    for (name, text, line, form) in [
        (
            "lines.md",
            format!("Run `a\n{hidden} b` now.\n"),
            1,
            UNPAIRED,
        ),
        ("lone.md", format!("a ` b\n\n` {hidden} `\n"), 1, UNPAIRED),
        (
            "address.md",
            format!("http://a.example/` {hidden} `\n"),
            1,
            ADDRESS,
        ),
        (
            "www.md",
            format!("(WWW.a.example/` {hidden} `\n"),
            1,
            ADDRESS,
        ),
        (
            "behind.md",
            format!("`a`ftp://a.example/` {hidden} `\n"),
            1,
            ADDRESS,
        ),
        (
            "separator.md",
            format!("| Row | Content |\n| --- | --- |\n| ` | {hidden} ` |\n"),
            3,
            SEPARATOR,
        ),
        (
            "header.md",
            format!("| ` | {hidden} ` |\n| --- | --- |\n"),
            1,
            SEPARATOR,
        ),
        (
            "listed.md",
            format!("- ```\n  code\n  ```\n{hidden}\n"),
            1,
            BEHIND,
        ),
        ("quoted.md", format!("> ~~~\n{hidden}\n"), 1, BEHIND),
        (
            "deep.md",
            format!("    ```\n{hidden}\n    ```\n"),
            1,
            BEHIND,
        ),
        ("tab.md", format!("\t```\n{hidden}\n"), 1, BEHIND),
        (
            "closer.md",
            format!("1. item\n\n   ```\n   code\n     ```\n{hidden}\n"),
            5,
            INDENT,
        ),
        (
            "left.md",
            format!("- item\n\n  ```\n  code\n{hidden}\n  ```\n"),
            5,
            LEFT,
        ),
    ] {
        refused(&tree, name, &text, MARK, line, form);
    }
}

const VEILED: &str = "stands in the region only inside a literal's content or a link's destination";
const ANCHORED: &str = "the-gate-holds";

/// Each text holds `ANCHORED` inside a link's destination alone. An `in` row reports that the
/// mark stands inside a destination alone, a `count` row counts 0 places, a cut at the mark finds
/// no place, and an `out` row reports the mark as present. A field's joined region keeps the
/// destination veiled behind a character of several bytes.
#[test]
fn a_mark_inside_a_link_s_destination_alone_holds_no_place_of_a_row() {
    let tree = Tree::new();
    let field = r#"[{"step": "1", "field": "Action"}]"#;
    for (name, text, region) in [
        (
            "plain.md",
            "See [the step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        ("nested.md", "See [a](b(the-gate-holds)c) d.\n", "[]"),
        ("empty.md", "See [](#the-gate-holds).\n", "[]"),
        (
            "joined.md",
            "### Step 1: A\n- **Action:** see é\n  [the step](RB-x.md#the-gate-holds)\n  now\n",
            field,
        ),
    ] {
        tree.write(name, text.as_bytes());
        failed_on(
            name,
            tree.row(&row_on(name, region, &within(ANCHORED))),
            &[&format!("key in {ANCHORED:?}: {VEILED}")],
        );
        failed_on(
            name,
            tree.row(&row_on(
                name,
                region,
                &format!(r#", "count": {{"{ANCHORED}": 1}}"#),
            )),
            &[&format!(
                "key count {ANCHORED:?}: stands 0 times, and 1 are asked"
            )],
        );
        failed_on(
            name,
            tree.row(&row_on(
                name,
                &region
                    .replacen(']', r#", {"after": "the-gate"}]"#, 1)
                    .replacen("[, ", "[", 1),
                &within("holds"),
            )),
            &["cut after \"the-gate\": the mark is absent"],
        );
        failed_on(
            name,
            tree.row(&row_on(name, region, &without(ANCHORED))),
            &[&format!("key out {ANCHORED:?}: present in the region")],
        );
    }
}

/// A mark that holds a character of a link's text or of its brackets beside the destination
/// holds, and so does a mark in a destination-shaped text of a code span or a fenced block.
#[test]
fn a_mark_that_holds_a_shown_character_beside_a_link_s_destination_holds_its_place() {
    let tree = Tree::new();
    let field = r#"[{"step": "1", "field": "Action"}]"#;
    for (name, text, region, mark) in [
        (
            "link.md",
            "See [the step](RB-x.md#the-gate-holds).\n",
            "[]",
            "[the step](RB-x.md#the-gate-holds)",
        ),
        (
            "edge.md",
            "See [the step](RB-x.md#the-gate-holds).\n",
            "[]",
            "(RB-x.md#the-gate-holds",
        ),
        (
            "close.md",
            "See [the step](RB-x.md#the-gate-holds).\n",
            "[]",
            "the-gate-holds)",
        ),
        (
            "span.md",
            "Write `[a](#the-gate-holds)` so.\n",
            "[]",
            ANCHORED,
        ),
        (
            "fenced.md",
            "```text\n[a](#the-gate-holds)\n```\n",
            "[]",
            ANCHORED,
        ),
        (
            "joined.md",
            "### Step 1: A\n- **Action:** see é\n  [the step](RB-x.md#the-gate-holds)\n  now\n",
            field,
            "see é [the step](RB-x.md#the-gate-holds) now",
        ),
    ] {
        tree.write(name, text.as_bytes());
        assert_eq!(
            tree.row(&row_on(name, region, &within(mark))),
            NONE,
            "{name}"
        );
        assert_eq!(
            tree.row(&row_on(
                name,
                region,
                &format!(r#", "count": {{"{mark}": 1}}"#)
            )),
            NONE,
            "{name}"
        );
    }
}
