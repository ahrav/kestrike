//! The Markdown reader reports the offending line and form when a visibility or delimiter check
//! fails.

use super::controls::{NONE, Tree, VEILED, VEILED_WHOLE, failed_on, row_on, within, without};
use super::cuts::Cut;
use super::markdown::{
    ADDRESS, BEHIND, BOM, CARRIED, CELLS, CODED, DEEP, DEFINITION, DIAGRAM, DIVIDED, HTML, IMAGE,
    INDENT, INFO, LEFT, LONG, MATH, OPENER, REFERENCE, REOPENED, SEPARATOR, SWALLOWED, TICK, TITLE,
    UNPAIRED,
};
use super::read::{Form, Row, read_file};
use super::{table, top};

const ACTIVATION: &str = "docs/runbooks/failover/RB-activation.md";
const SHOWN: &str = "Activation goes ahead when the operator on duty";
const ANCHOR: &str =
    "#step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake";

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
        &[&format!("key out {mark:?}: present in the region")],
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
    let committed = read_file(&top(), ACTIVATION.as_ref()).expect("the runbook reads");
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

/// Each text holds `MARK` in a form the reader refuses: in an element's attribute, in a hidden
/// element, in a link's title or angle-bracket destination, in an image, in a link reference
/// definition, in a table cell past the delimiter row's cells, in a diagram block, between dollar
/// signs and behind a byte order mark that hides the first line's form. A page shows the address
/// of `address.md` as text; the reader refuses it with the elements.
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
            "anchor.md",
            "<a id=\"the-gate\"></a> The gate holds.\n",
            1,
            HTML,
        ),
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
        (
            "reference.md",
            "```&#109;ermaid\ngraph TD\n%% The gate holds.\n```\n",
            1,
            INFO,
        ),
        (
            "escape.md",
            "~~~m\\ermaid\ngraph TD\n%% The gate holds.\n~~~\n",
            1,
            INFO,
        ),
        (
            "wider.md",
            "| a | b |\n| - | - |\n| - | - | - |\n| x | y | The gate holds. |\n",
            3,
            CELLS,
        ),
        (
            "escaped.md",
            "The gate [opens](#a\\ \"x) The gate holds. (y\").\n",
            1,
            TITLE,
        ),
        (
            "ending.md",
            "The gate [opens](#a\\\nThe gate holds.\n",
            1,
            TITLE,
        ),
        (
            "angled.md",
            "The gate [opens](<a)The gate holds.>).\n",
            1,
            HTML,
        ),
        ("unlinked.md", "x](<?)The gate holds. ?>\n", 1, HTML),
        (
            "marked-definition.md",
            "\u{feff}[The gate holds.]: #a\n",
            1,
            BOM,
        ),
        (
            "marked-fence.md",
            "\u{feff}~~~\ncode\n~~~\n<span title=\"The gate holds.\"></span>\n",
            1,
            BOM,
        ),
        ("entity.md", "The gate holds. &amp; more\n", 1, REFERENCE),
        (
            "entity-decimal.md",
            "| a |\n| - |\n| The gate holds. &#38; |\n",
            3,
            REFERENCE,
        ),
        (
            "entity-hex.md",
            "See [The gate holds. &#x26;](#a)\n",
            1,
            REFERENCE,
        ),
        (
            "geojson.md",
            "```geojson\n{\"note\": \"The gate holds.\"}\n```\n",
            1,
            DIAGRAM,
        ),
        (
            "topojson.md",
            "~~~TopoJSON\nThe gate holds.\n~~~\n",
            1,
            DIAGRAM,
        ),
        ("stl.md", "```stl x\nThe gate holds.\n```\n", 1, DIAGRAM),
        ("math.md", "``` math\nThe gate holds.\n```\n", 1, DIAGRAM),
        (
            "behind-fence.md",
            "```text\ncode\n```\n<span title=\"The gate holds.\"></span>\n",
            4,
            HTML,
        ),
        (
            "fed-row.md",
            "| a | b |\n| - | - |\n\x0c| x | The gate holds. |\n",
            3,
            CELLS,
        ),
        (
            "tabbed-row.md",
            "| a | b |\n| - | - |\n \x0b| x | The gate holds. |\n",
            3,
            CELLS,
        ),
        (
            "fed-rule.md",
            "Outcome\n-\x0c\nThe gate opens. | The gate holds.\n",
            3,
            CELLS,
        ),
        (
            "tabbed-rule.md",
            "Outcome\n \x0b--\nThe gate opens. | The gate holds.\n",
            3,
            CELLS,
        ),
        (
            "fed-quote.md",
            "> Outcome\n> -\x0c\n> The gate opens. | The gate holds.\n",
            3,
            CELLS,
        ),
        (
            "narrowed.md",
            "| a | b |\n| - | - |\n| - |\n| x | The gate holds. |\n",
            4,
            CELLS,
        ),
    ] {
        refused(&tree, name, text, MARK, line, form);
    }
    let anchor = tree.document("anchor.md");
    let anchor = anchor.expect_err("the reader refuses the closed anchor");
    assert!(anchor.contains("the closed anchor `<a id>`"), "{anchor}");
    tree.write("underlined.md", b"a [\n=\n](s) bad s ok\n");
    failed_on(
        "underlined.md",
        tree.row(&row_on(
            "underlined.md",
            r#"[{"after": "s"}]"#,
            &without("bad"),
        )),
        &[&refusal(3, CARRIED)],
    );
    assert_eq!(tree.document("underlined.md"), Err(refusal(3, CARRIED)));
    for (name, text, line, form) in [
        (
            "headed-above.md",
            "> # Title\nSee [label\n> end](needle) bad needle ok\n",
            3,
            CARRIED,
        ),
        (
            "ruled-above.md",
            "> ***\nSee [label\n> end](needle) bad needle ok\n",
            3,
            CARRIED,
        ),
        (
            "underlined-above.md",
            "> H\n> ===\nSee [the\n> end](needle) bad needle ok\n",
            4,
            CARRIED,
        ),
        (
            "empty-item.md",
            "> 2.\nSee [the\n> end](needle) bad needle ok\n",
            3,
            CARRIED,
        ),
        (
            "headed-deeper.md",
            "> > Old\n> # Heading\n> See [x\n> > y](needle) bad needle ok\n",
            4,
            CARRIED,
        ),
        (
            "item-under.md",
            "> > Old\n> - See [x\n> > y](needle) bad needle ok\n",
            3,
            CARRIED,
        ),
        (
            "numbered-under.md",
            "1. > intro\n2. See [a\n   > b](needle) bad needle ok\n",
            3,
            CARRIED,
        ),
        (
            "quoted-item.md",
            "Shown.\n2. > See [the\n   > end](needle) bad needle ok\n",
            3,
            CARRIED,
        ),
        (
            "autolinked.md",
            "http://a.example/[x](needle) bad needle ok\n",
            1,
            SWALLOWED,
        ),
        (
            "autolinked-www.md",
            "See www.a.example/[the step](needle) bad needle ok\n",
            1,
            SWALLOWED,
        ),
        (
            "autolinked-round.md",
            "See (ftp://a.example/)[x](needle) bad needle ok\n",
            1,
            SWALLOWED,
        ),
        (
            "nested-quote.md",
            "- See [the\n    > step](needle) bad needle ok\n",
            2,
            CARRIED,
        ),
        (
            "deep-quotes.md",
            "    > See [the\n    > end](needle) bad needle ok\n",
            2,
            CARRIED,
        ),
        (
            "ruled-quote-item.md",
            "> =\n> 2. > See [the\n>    > end](needle) bad needle ok\n",
            3,
            CARRIED,
        ),
        (
            "ruled-item.md",
            "=\n2. > See [the\n   > end](needle) bad needle ok\n",
            3,
            CARRIED,
        ),
        (
            "arrow.md",
            "-> See [the\n > end](needle) bad needle ok\n",
            2,
            CARRIED,
        ),
        (
            "bare-quote.md",
            "> - >\nSee [the\n> end](needle) bad needle ok\n",
            3,
            CARRIED,
        ),
        (
            "bare-quotes.md",
            "> 1. > >\nSee [the\n> end](needle) bad needle ok\n",
            3,
            CARRIED,
        ),
        (
            "inner-moved.md",
            "> - item\n>\n>   > See [the\n> > end](needle) bad needle ok\n",
            4,
            CARRIED,
        ),
        (
            "inner-third.md",
            "> > - item\n> >\n> >   > See [the\n> > > end](needle) bad needle ok\n",
            4,
            CARRIED,
        ),
        (
            "divided.md",
            "| A | B |\n| - | - |\n| [x](needle|z) bad needle ok |\n",
            3,
            DIVIDED,
        ),
        (
            "divided-bare.md",
            "a | b\n--- | ---\n[x](needle|v) bad needle ok\n",
            3,
            DIVIDED,
        ),
        (
            "divided-header.md",
            "[x](needle|z) bad needle ok\n--- | ---\na | b\n",
            1,
            DIVIDED,
        ),
    ] {
        tree.write(name, text.as_bytes());
        failed_on(
            name,
            tree.row(&row_on(name, r#"[{"after": "needle"}]"#, &without("bad"))),
            &[&refusal(line, form)],
        );
        assert_eq!(tree.document(name), Err(refusal(line, form)), "{name}");
    }
    for (name, text, line, form) in [
        ("pictured.md", "x](![the-gate-holds](a.png))\n", 1, IMAGE),
        ("framed.md", "[x](![the-gate-holds](a.png))\n", 1, IMAGE),
        ("priced.md", "[x](a$the-gate-holds$b)\n", 1, MATH),
        (
            "reopened.md",
            "See [a [b](c) [d] e](the-gate-holds).\n",
            1,
            REOPENED,
        ),
        (
            "reopened-twice.md",
            "See [x [a [b](c) [d] e] f](the-gate-holds).\n",
            1,
            REOPENED,
        ),
        (
            "reopened-below.md",
            "See [a [b](c)\nand [d] e](the-gate-holds).\n",
            2,
            REOPENED,
        ),
        (
            "carried.md",
            "2. See [the\n3. step](a[b) c](the-gate-holds)\n",
            2,
            CARRIED,
        ),
        (
            "carried-cell.md",
            "| a | b |\n| --- | --- |\n| See [the | step](a[b) c](the-gate-holds) |\n",
            3,
            CARRIED,
        ),
        ("opened.md", "See [x](a\\\\[the-gate-holds) d.\n", 1, OPENER),
        (
            "opened-plain.md",
            "See [x](a[the-gate-holds) d.\n",
            1,
            OPENER,
        ),
        (
            "reopened-next.md",
            "See [a [b](c) [d]\ne](the-gate-holds)\n",
            2,
            REOPENED,
        ),
        (
            "carried-twice.md",
            "a [b [c\n===\nd] e](the-gate-holds)\n",
            3,
            CARRIED,
        ),
        (
            "body.md",
            "| a | b |\n| - | - |\n| c | See [the\nstep](the-gate-holds) | d\n",
            4,
            CARRIED,
        ),
        (
            "underlined-lazy.md",
            "> See [the\nstep, which a quote's\n===\nparagraph keeps\n> to its end](the-gate-holds).\n",
            5,
            CARRIED,
        ),
        (
            "indented.md",
            "> See [the\n>     >\n> step](the-gate-holds).\n",
            3,
            CARRIED,
        ),
        (
            "tabbed.md",
            "> See [the\n>\t   >\n> step](the-gate-holds).\n",
            3,
            CARRIED,
        ),
        (
            "tab.md",
            "See [the\n\t***\nstep](the-gate-holds).\n",
            3,
            CARRIED,
        ),
        (
            "tab-column.md",
            "See [the\n  \t- - -\nstep](the-gate-holds).\n",
            3,
            CARRIED,
        ),
        (
            "deeper.md",
            "> See [the\n> > step](the-gate-holds).\n",
            2,
            CARRIED,
        ),
        (
            "nested-item.md",
            "- See [the\n    - step](the-gate-holds).\n",
            2,
            CARRIED,
        ),
        (
            "headed.md",
            "> # See [the\n> step](the-gate-holds).\n",
            2,
            CARRIED,
        ),
        (
            "column-moved.md",
            "- > See [the\n> step](the-gate-holds).\n",
            2,
            CARRIED,
        ),
        (
            "titled-in-item.md",
            "> - > # Title\nSee [the\n> step](the-gate-holds).\n",
            3,
            CARRIED,
        ),
        (
            "hashtag-coded.md",
            ">     #tag\nSee [the\n> end](the-gate-holds).\n",
            3,
            CARRIED,
        ),
        (
            "lone-hash.md",
            "> #\nSee [the\n> step](the-gate-holds).\n",
            3,
            CARRIED,
        ),
        (
            "hash-tabbed.md",
            "> #\tTitle [the\n> end](the-gate-holds).\n",
            2,
            CARRIED,
        ),
        (
            "broken.md",
            "> ***\nSee [the\n> end](the-gate-holds).\n",
            3,
            CARRIED,
        ),
        (
            "broken-spaced.md",
            "> _ _ _\nSee [the\n> end](the-gate-holds).\n",
            3,
            CARRIED,
        ),
        (
            "header.md",
            "See [the\na](the-gate-holds) | b\n--- | ---\n",
            2,
            CARRIED,
        ),
    ] {
        refused(&tree, name, text, ANCHORED, line, form);
    }
    refused(&tree, "deep.md", &nested(33), ANCHORED, 1, DEEP);
    for (name, text, line) in [
        (
            "inline.md",
            "The gate opens $\\frac{gate}{holds}$ now.\n",
            1,
        ),
        ("display.md", "Shown.\n\n$$\n\\frac{gate}{holds}\n$$\n", 3),
        (
            "ticked.md",
            "The gate opens $`\\frac{gate}{holds}`$ now.\n",
            1,
        ),
    ] {
        refused(&tree, name, text, COMMAND, line, MATH);
    }
}

#[test]
fn a_link_on_a_line_that_a_page_can_read_as_indented_code_refuses_its_document() {
    let tree = Tree::new();
    for (name, text, line) in [
        ("coded.md", "Intro.\n\n    See [x](the-gate-holds).\n", 3),
        (
            "coded-quote.md",
            "> Intro.\n>\n>     See [x](the-gate-holds).\n",
            3,
        ),
        (
            "coded-item.md",
            "- Item.\n\n      See [x](the-gate-holds).\n",
            3,
        ),
        ("coded-mark.md", "-     See [x](the-gate-holds).\n", 1),
        ("coded-tab.md", "Intro.\n\n\tSee [x](the-gate-holds).\n", 3),
        (
            "coded-second.md",
            "Intro.\n2. item\n\n      See [x](the-gate-holds).\n",
            4,
        ),
        (
            "coded-chain.md",
            "Intro.\n2. - item\n\n     See [x](the-gate-holds).\n",
            4,
        ),
        (
            "coded-break.md",
            "- - -\n\n    See [x](the-gate-holds).\n",
            3,
        ),
        ("coded-empty.md", "- \n\n     See [x](the-gate-holds).\n", 3),
        ("coded-dash.md", "-foo\n\n    See [x](the-gate-holds).\n", 3),
        (
            "coded-second-line.md",
            "Intro.\n\n    code\n    See [x](the-gate-holds).\n",
            4,
        ),
        (
            "coded-fenced.md",
            "Intro.\n```text\ncode\n```\n    See [x](the-gate-holds).\n",
            5,
        ),
        (
            "coded-left.md",
            "- Item.\n\nOut.\n\n     See [x](the-gate-holds).\n",
            5,
        ),
        (
            "coded-requote.md",
            "> - Item.\n\n>     See [x](the-gate-holds).\n",
            3,
        ),
        (
            "coded-fence.md",
            "- Item.\n\n```text\ncode\n```\n\n     See [x](the-gate-holds).\n",
            7,
        ),
        (
            "coded-table.md",
            "| a | b |\n| - | - |\n| c | d |\n    See [x](the-gate-holds).\n",
            4,
        ),
        (
            "coded-break-item.md",
            "- * **\n        See [x](the-gate-holds).\n",
            2,
        ),
        (
            "coded-break-nested.md",
            "- a\n    - * **\n            See [x](the-gate-holds).\n",
            3,
        ),
        (
            "coded-heading.md",
            "> # Title\n>     See [x](the-gate-holds).\n",
            2,
        ),
        (
            "coded-marked.md",
            "Intro.\n>     See [x](the-gate-holds).\n",
            2,
        ),
        (
            "coded-inner.md",
            "Intro.\n- >     See [x](the-gate-holds).\n",
            2,
        ),
        (
            "coded-inner-item.md",
            "- > 2. item\n\n       See [x](the-gate-holds).\n",
            3,
        ),
        (
            "coded-lazy.md",
            "10. Item.\nlazy\n    -     See [x](the-gate-holds).\n",
            3,
        ),
        (
            "coded-lazy-quote.md",
            "10. Item.\nlazy\n    >     See [x](the-gate-holds).\n",
            3,
        ),
    ] {
        refused(&tree, name, text, ANCHORED, line, CODED);
    }
    let below = "Intro.\n\n    See [the\nstep](the-gate-holds).\n";
    refused(&tree, "coded-below.md", below, ANCHORED, 4, CARRIED);
    let span = "Intro.\n\n    `[x](the-gate-holds)` and [y] (z).\n";
    read(&tree, "coded-span.md", span, ANCHORED);
}

/// A TeX command, which a page draws as a fraction between dollar signs and shows as written in
/// a code span.
const COMMAND: &str = "\\frac{gate}{holds}";

/// Each text holds `MARK` where a page shows it: in a code span, in a fenced block of text, as a
/// link's text, in a cell within the delimiter row's cells, and beside a `<` that white space or
/// the line's end follows. A dollar sign stands in a code span and in a fenced block, a table
/// below a blank line takes its own width, a delimiter-shaped row of its table's width narrows
/// nothing, a pipe behind two backslashes stays in its cell, inside a code span and outside one,
/// and a run of 80 backticks opens a code span.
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
        (
            "dollars.md",
            "Run `echo $HOME` and `$\\phantom{The gate holds.}$`.\n",
        ),
        ("shell.md", "```sh\necho $HOME The gate holds.\n```\n"),
        (
            "tables.md",
            "| a | b |\n| - | - |\n| x | y |\n\n| a | b | c |\n| - | - | - |\n| x | y | The gate holds. |\n",
        ),
        (
            "ruled.md",
            "| a | b |\n| - | - |\n| - | - |\n| x | The gate holds. |\n",
        ),
        (
            "slashes.md",
            "| a | b |\n| - | - |\n| `x \\\\| y` | The gate holds. |\n",
        ),
        (
            "slashed.md",
            "| a | b |\n| - | - |\n| x \\\\| y | The gate holds. |\n",
        ),
        ("after.md", "See [a](#a) and `The gate holds.`\n"),
        (
            "entity-span.md",
            "The gate holds. `&amp;` and `&#38;` and `&#x26;`\n",
        ),
        (
            "ampersand.md",
            "The gate holds. a & b, R&D and \\&amp; stay; &#; and &#x; too\n",
        ),
        (
            "quoted-tables.md",
            "> | a |\n> | - |\n> | x |\n>\n> | a | b |\n> | - | - |\n> | x | The gate holds. |\n",
        ),
        (
            "quoted-fed-tables.md",
            "> a\n> -\x0c\n> x\n>\n> | a | b |\n> | - | - |\n> | x | The gate holds. |\n",
        ),
        (
            "fed-end.md",
            "| a | b |\n| - | - |\n| x | The gate holds. |\x0c\n",
        ),
        (
            "fed-cell.md",
            "| a | b |\n| - | - |\n\x0cx | The gate holds.\n",
        ),
        (
            "underline.md",
            "Outcome\n-\nThe gate opens. | The gate holds.\n",
        ),
    ] {
        read(&tree, name, text, MARK);
    }
    let run = "`".repeat(80);
    let text = format!("a {run} <span title=\"The gate holds.\"></span> {run}\n");
    read(&tree, "eighty.md", &text, MARK);
    read(
        &tree,
        "command.md",
        "Run `\\frac{gate}{holds}` here.\n",
        COMMAND,
    );
}

/// The reader pairs code spans and fences by its own rules, and each text holds a form under
/// which a page can pair otherwise. In `lines.md` and `lone.md` a page pairs the backticks around
/// an element that keeps `MARK` in an attribute and shows it as code; the reader refuses the
/// unpaired run. In `bare.md` a page splits the row inside the code span, so `MARK` stands in a
/// third cell that it drops. In each other text the reader pairs runs around the element, and a
/// page ends the span or the block ahead of it, opens no span, or reads a link's destination
/// through the backtick.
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
            "mailto.md",
            format!("mailto:a@b.example` {hidden} `\n"),
            1,
            ADDRESS,
        ),
        (
            "xmpp.md",
            format!("xmpp:a@b.example/c` {hidden} `\n"),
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
        ("linked.md", format!("[a](b`c) {hidden} ` x\n"), 1, TICK),
        (
            "bare.md",
            "| a | b |\n| - | - |\n| `x | y` | The gate holds. |\n".to_owned(),
            3,
            SEPARATOR,
        ),
        (
            "long.md",
            format!("a {0} {hidden} {0}\n", "`".repeat(81)),
            1,
            LONG,
        ),
        (
            "tall.md",
            format!("{}\ncode\n{}\n{hidden}\n", "`".repeat(300), "`".repeat(255)),
            1,
            LONG,
        ),
        (
            "waved.md",
            format!("{}\ncode\n{}\n{hidden}\n", "~".repeat(300), "~".repeat(255)),
            1,
            LONG,
        ),
    ] {
        refused(&tree, name, &text, MARK, line, form);
    }
}

const ANCHORED: &str = "the-gate-holds";

fn nested(pairs: usize) -> String {
    format!(
        "See [a [b](x{}y{}) c](the-gate-holds).\n",
        "(".repeat(pairs),
        ")".repeat(pairs)
    )
}

/// Each text holds `ANCHORED` inside a link's destination or a fence's info string alone. An `in`
/// row reports that the mark stands veiled alone, a `count` row counts 0 places, a cut at the
/// mark finds no place, and an `out` row reports the mark as present. A field's joined region
/// keeps the destination veiled behind a character of several bytes, a link's text can open on
/// the line above its destination, in a list item, in a quote that a list item holds and in a
/// quote's paragraph that runs on through lines without its mark, and an escaped parenthesis
/// stays inside its destination.
#[test]
fn a_mark_inside_a_link_s_destination_or_a_fence_s_info_string_alone_holds_no_place_of_a_row() {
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
            "above.md",
            "See [the\nstep](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "item.md",
            "- See [the\n  step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "lazy.md",
            "> See [the\nstep, which a quote's\nparagraph keeps\n> to its end](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "listed.md",
            "- > See [the\n  > step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "second.md",
            "2. > See [the\n   > step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "address-link.md",
            "See [a](http://a.example/x)[the step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "address-apart.md",
            "See http://a.example/ [the step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "address-span.md",
            "See `http://a.example/`[the step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "ruled-second.md",
            "***\n2. > See [the\n   > step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "underlined-second.md",
            "Title\n---\n2. > See [the\n   > step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "quoted-in-item.md",
            "> - > x\nSee [the\n> step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "hashtag.md",
            "> - > #tag\nSee [the\n> step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "numbered-hash.md",
            "1# Read [the\nstep](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "bare-closed.md",
            "a [b\n===\nc] [the step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "pairs.md",
            "See [a](x()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()()the-gate-holds).\n",
            "[]",
        ),
        (
            "hashtag-first.md",
            "#tag See [the\nstep](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "hashtag-second.md",
            "See [the\n#tag step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "hashtag-quoted.md",
            "> #tag See [the\n> step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "seven.md",
            "> ####### x\nSee [the\n> step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "starred.md",
            "> **\nSee [the\n> end](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "scored.md",
            "> _ _\nSee [the\n> end](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "inner.md",
            "> - item\n>\n>   > See [the\n>   > step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "inner-lazy.md",
            "> > See [the\n> lazy\n> > step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "formfeed.md",
            "> See [the\n>\x0c\n> step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "vertical.md",
            "> See [the\n> \x0b \n> step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "numbered.md",
            "2. Do x.\n3. See [the\n   step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "celled.md",
            "| a | b |\n| - | - |\n| x | [the step](RB-x.md#the-gate-holds) |\n",
            "[]",
        ),
        (
            "piped.md",
            "| a | b |\n| - | - |\n| x | [the step](RB-x.md\\|the-gate-holds) |\n",
            "[]",
        ),
        (
            "item-below.md",
            "- Outer item.\n  - Inner item.\n\n    See [the step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "first-item.md",
            "1. Item.\n\n    See [the step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "tenth.md",
            "10. Item.\n\n    See [the step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "quoted-tenth.md",
            "> 10. Item.\n>\n>     See [the step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "padded.md",
            "-   Item.\n\n    See [the step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "popped.md",
            "1. One.\n10. Ten.\n\n    See [the step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "nested-line.md",
            "Intro.\n- 10. Item.\n\n      See [the step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "interrupting.md",
            "Intro.\n   - Item.\n\n     See [the step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "fenced-item.md",
            "1. Item.\n\n   ```text\n   code\n   ```\n\n   - Sub.\n\n     See [the step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "deep-line.md",
            "Intro\n      see [the step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        (
            "after-code.md",
            "Intro.\n\n    code\nSee [the step](RB-x.md#the-gate-holds).\n",
            "[]",
        ),
        ("bar.md", "See [the step](RB-x.md|the-gate-holds).\n", "[]"),
        ("escapes.md", "See [a](b\\)the-gate-holds\\(c) d.\n", "[]"),
        ("pair.md", "See [[a](b)[c](the-gate-holds).\n", "[]"),
        ("bracket.md", "See [x](a\\[the-gate-holds) d.\n", "[]"),
        ("ticks.md", "```text the-gate-holds\ncode\n```\n", "[]"),
        ("waves.md", "~~~text the-gate-holds\ncode\n~~~\n", "[]"),
        ("language.md", "```the-gate-holds\ncode\n```\n", "[]"),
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
/// holds, and so does a mark in a destination-shaped text of a code span or a fenced block, a
/// mark that opens at a fence's run and a mark in a fenced block's body.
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
            "opener.md",
            "```text the-gate-holds\ncode\n```\n",
            "[]",
            "```text the-gate-holds",
        ),
        ("body.md", "~~~text\nthe-gate-holds\n~~~\n", "[]", ANCHORED),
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

/// A `](` whose `]` meets no `[` that opens a link is text a page shows, so a mark in its
/// parentheses holds: behind a `]` with no `[` ahead of it, behind an escaped `[`, behind a `[`
/// of the paragraph above a blank line or a fenced block, of a heading above, of the list item
/// above, of the text above a thematic break or above a quote's first line, or of a quote's
/// paragraph above a line of its mark alone, and behind the `]` of a `[` that stands ahead of a
/// link. In one line that holds two such forms and a link, the two shown places count and the
/// link's destination stays veiled.
#[test]
fn a_mark_in_parentheses_that_close_no_link_holds_its_place() {
    let tree = Tree::new();
    for (name, text) in [
        ("closer.md", "See ](the-gate-holds).\n"),
        ("escaped.md", "See \\[name](the-gate-holds).\n"),
        ("apart.md", "See [the\n\nstep](the-gate-holds).\n"),
        (
            "fenced.md",
            "See [the\n```text\ncode\n```\nstep](the-gate-holds).\n",
        ),
        ("outer.md", "See [[a](#x)](the-gate-holds).\n"),
        ("closed.md", "See [x [a](b) [c](d) e](the-gate-holds).\n"),
        ("gap.md", "See [a [b](c) [d] e] (the-gate-holds).\n"),
        ("heading.md", "# See [name\n](the-gate-holds) here.\n"),
        ("bullets.md", "- See [name\n- b](the-gate-holds).\n"),
        ("numbered.md", "1. See [name\n01) b](the-gate-holds).\n"),
        ("ruled.md", "See [name\n***\nb](the-gate-holds).\n"),
        ("spaces.md", "See [name\n   ***\nb](the-gate-holds).\n"),
        ("quoted.md", "See [name\n> b](the-gate-holds).\n"),
        ("parted.md", "> See [name\n>\n> b](the-gate-holds).\n"),
        ("spaced.md", "> See [name\n> \n> b](the-gate-holds).\n"),
        ("twice.md", "> See [name\n> >\n> b](the-gate-holds).\n"),
        ("wide.md", "> See [name\n>    > \t\n> b](the-gate-holds).\n"),
    ] {
        tree.write(name, text.as_bytes());
        assert_eq!(
            tree.row(&row_on(name, "[]", &within(ANCHORED))),
            NONE,
            "{name}"
        );
    }
    let level = nested(32);
    tree.write("level.md", level.as_bytes());
    assert_eq!(tree.row(&row_on("level.md", "[]", &within(ANCHORED))), NONE);
    failed_on(
        "level.md",
        tree.row(&row_on("level.md", "[]", &within("y"))),
        &[&format!("key in \"y\": {VEILED}")],
    );
    let escaped = format!("See [a](x{}the-gate-holds).\n", "\\(".repeat(33));
    tree.write("escaped-deep.md", escaped.as_bytes());
    failed_on(
        "escaped-deep.md",
        tree.row(&row_on("escaped-deep.md", "[]", &within(ANCHORED))),
        &[&format!("key in {ANCHORED:?}: {VEILED}")],
    );
    let text = "See ](the-gate-holds). See \\[name](the-gate-holds). See [a](the-gate-holds).\n";
    tree.write("three.md", text.as_bytes());
    let counted = |places: usize| format!(r#", "count": {{"{ANCHORED}": {places}}}"#);
    assert_eq!(tree.row(&row_on("three.md", "[]", &counted(2))), NONE);
    let last = r#"[{"after_last": "See "}]"#;
    failed_on(
        "three.md",
        tree.row(&row_on("three.md", last, &within(ANCHORED))),
        &[&format!("key in {ANCHORED:?}: {VEILED}")],
    );
}

const DECISIONS: &str = "| Id | A | B | C | D |
| --- | --- | --- | --- | --- |
| `one` | a \\| b | c | The gate holds. | e |
| `two` | `a \\| b` | c | d | |
| `short` | a \\| b | c | d |
| `even` | a \\\\| b | c | d | e |
";

/// A `cells` cut splits a decision row where the Markdown reader splits it: a `|` behind a
/// backslash stays in its cell, inside a code span and outside one, and one `|` at the row's end
/// closes no cell. The cut gives the cell behind an escaped pipe by its index, keeps an empty
/// last cell as the fifth, and counts four cells in a row that a split at every `|` reads as
/// five.
#[test]
fn a_cells_cut_keeps_an_escaped_pipe_inside_its_cell() {
    let tree = Tree::new();
    tree.write("doc.md", DECISIONS.as_bytes());
    let cell = |id: &str, cell: usize| format!(r#"[{{"cells": "{id}", "cell": {cell}}}]"#);
    for (region, equal) in [
        (cell("one", 3), "The gate holds."),
        (cell("one", 1), "a | b"),
        (cell("two", 1), "`a | b`"),
        (cell("two", 3), "d"),
        (cell("even", 1), r"a \\| b"),
        (cell("even", 4), "e"),
    ] {
        let keys = format!(r#", "equals": "{equal}""#);
        assert_eq!(
            tree.row(&row_on("doc.md", &region, &keys)),
            NONE,
            "{region}"
        );
    }
    for id in ["one", "two"] {
        let read = tree.row(&row_on("doc.md", &cell(id, 1), &within("a | b")));
        assert_eq!(read, NONE, "{id}");
        failed_on(
            "doc.md",
            tree.row(&row_on("doc.md", &cell(id, 1), &without("a | b"))),
            &["key out \"a | b\": present in the region"],
        );
    }
    tree.write("doc.rs", format!("/*\n{DECISIONS}*/\n").as_bytes());
    let written = r#"[{"written": true}, {"cells": "one", "cell": 1}]"#;
    let keys = r#", "equals": "a \\| b""#;
    assert_eq!(tree.row(&row_on("doc.rs", written, keys)), NONE);
    failed_on(
        "doc.md",
        tree.row(&row_on("doc.md", &cell("two", 4), &within("d"))),
        &["cut cells \"two\" cell 4: the cut leaves an empty text"],
    );
    failed_on(
        "doc.md",
        tree.row(&row_on("doc.md", &cell("short", 4), &within("d"))),
        &["cut cells \"short\" cell 4: its row holds 4 cells, and five are asked"],
    );
}

const MASKED: &str = "the region holds a literal's content, a link's destination or a fence's info \
                      string, which a member cut reads as no JSON";
const SPELLED: &str = "the region of a Markdown document holds a backslash, which a member cut reads \
                       as no JSON: a page shows an escape as the document spells it";
const RECORD: &str = r##"{"a": "[n](#the-gate-holds)", "list": [{"id": "x", "b": "[n](#the-gate-holds)"}]}
"##;

/// A `member` cut refuses a region that holds a veiled character: its values would hold the
/// destination's text with no mask. Over a Markdown document whose JSON text holds `ANCHORED` in
/// a link's destination alone, a row on the whole text reports the mark as veiled, and a row
/// behind a first `member` cut, a row behind a `member` cut that follows a text cut and an
/// entries row each fail with the cut's refusal.
#[test]
fn a_member_cut_refuses_a_region_that_holds_a_link_s_destination() {
    let tree = Tree::new();
    tree.write("record.md", RECORD.as_bytes());
    failed_on(
        "record.md",
        tree.row(&row_on("record.md", "[]", &within(ANCHORED))),
        &[&format!("key in {ANCHORED:?}: {VEILED}")],
    );
    for region in [
        r#"[{"member": ["a"]}]"#,
        r#"[{"line": "{"}, {"member": ["a"]}]"#,
    ] {
        failed_on(
            "record.md",
            tree.row(&row_on("record.md", region, &within(ANCHORED))),
            &[&format!("cut member [\"a\"]: {MASKED}")],
        );
    }
    let entries = format!(
        r#"{{"case": "c", "document": "record.md", "each": ["list"], "ids": ["x"], "in": ["{ANCHORED}"], "region": [{{"member": ["b"]}}]}}"#
    );
    failed_on(
        "record.md",
        tree.row(&entries),
        &[&format!("each cut member [\"list\"]: {MASKED}")],
    );
}

const ESCAPE: &str = r#"{"a": "caf\u00e9", "list": [{"id": "x", "b": "caf\u00e9"}]}
"#;

/// A page shows the six characters of `\u00e9` in `escape.md`, where a JSON parse gives one
/// character.
#[test]
fn a_member_cut_refuses_a_markdown_region_that_holds_a_backslash() {
    let tree = Tree::new();
    tree.write("escape.md", ESCAPE.as_bytes());
    tree.write("escape.json", ESCAPE.as_bytes());
    let entries = |name: &str| {
        format!(
            r#"{{"case": "c", "document": "{name}", "each": ["list"], "ids": ["x"], "in": ["café"], "region": [{{"member": ["b"]}}]}}"#
        )
    };
    for region in [
        r#"[{"member": ["a"]}]"#,
        r#"[{"line": "{"}, {"member": ["a"]}]"#,
    ] {
        for keys in [within("café"), r#", "equals": "café""#.to_owned()] {
            failed_on(
                "escape.md",
                tree.row(&row_on("escape.md", region, &keys)),
                &[&format!("cut member [\"a\"]: {SPELLED}")],
            );
            let read = tree.row(&row_on("escape.json", region, &keys));
            assert_eq!(read, NONE, "{region} {keys}");
        }
    }
    failed_on(
        "escape.md",
        tree.row(&entries("escape.md")),
        &[&format!("each cut member [\"list\"]: {SPELLED}")],
    );
    assert_eq!(tree.row(&entries("escape.json")), NONE);
}

#[test]
fn an_equals_key_fails_on_a_text_region_that_stands_veiled_whole() {
    let tree = Tree::new();
    tree.write("link.md", b"See [x](the-gate-holds).\n");
    tree.write("literal.rs", b"const A: &str = \"The gate holds.\";\n");
    let equals = |equal: &str| format!(r#", "equals": "{equal}""#);
    for (name, region, equal) in [
        (
            "link.md",
            r#"[{"after": "]("}, {"before": ")"}]"#,
            "the-gate-holds",
        ),
        (
            "literal.rs",
            r#"[{"after": "= \""}, {"before": "\";"}]"#,
            "The gate holds.",
        ),
    ] {
        failed_on(
            name,
            tree.row(&row_on(name, region, &equals(equal))),
            &[&format!("key equals \"{equal}\": {VEILED_WHOLE}")],
        );
    }
    for (name, region, equal) in [
        (
            "link.md",
            r#"[{"after": "See "}, {"before": "."}]"#,
            "[x](the-gate-holds)",
        ),
        (
            "literal.rs",
            r#"[{"after": "= "}, {"before": ";"}]"#,
            r#"\"The gate holds.\""#,
        ),
        (
            "literal.rs",
            r#"[{"written": true}, {"after": "= \""}, {"before": "\";"}]"#,
            "The gate holds.",
        ),
        ("link.md", r#"[{"after": "See"}, {"before": "["}]"#, " "),
    ] {
        let read = tree.row(&row_on(name, region, &equals(equal)));
        assert_eq!(read, NONE, "{name} {region}");
    }
}

#[test]
fn a_mark_veiled_then_held_then_veiled_holds_at_its_middle_place_alone() {
    let tree = Tree::new();
    tree.write("thrice.md", b"See [a](k-z) w k-z y [b](k-z)\n");
    for (region, keys) in [
        ("[]", r#", "count": {"k-z": 1}"#),
        ("[]", r#", "order": ["w", "k-z", "y"]"#),
        (r#"[{"after_last": "k-z"}]"#, r#", "starts": " y""#),
        (r#"[{"after": "k-z"}]"#, r#", "starts": " y""#),
        (r#"[{"before": "k-z"}]"#, r#", "ends": " w ""#),
        (r#"[{"before": " y"}]"#, r#", "ends": "k-z""#),
    ] {
        let read = tree.row(&row_on("thrice.md", region, keys));
        assert_eq!(read, NONE, "{region} {keys}");
    }
    failed_on(
        "thrice.md",
        tree.row(&row_on(
            "thrice.md",
            r#"[{"before": ")\n"}]"#,
            r#", "ends": "k-z""#,
        )),
        &["key ends \"k-z\": the region is \"See [a](k-z) w k-z y [b](k-z\""],
    );
    failed_on(
        "thrice.md",
        tree.row(&row_on(
            "thrice.md",
            r#"[{"after": "See [a]("}]"#,
            r#", "starts": "k-z""#,
        )),
        &["key starts \"k-z\": the region is \"k-z) w k-z y [b](k-z)\\n\""],
    );
}
