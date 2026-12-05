//! Each case writes a Markdown document and checks how the cuts, the keys and the walk handle a
//! comment block, an inline comment and a fenced block.

use kestrike_tools::json;

use super::controls::{Tree, failed, words};
use super::held::without_comments;
use super::walking::Kind;
use super::{Region, cut, table_lines};

const NONE: [String; 0] = [];

/// Each of the six comment blocks holds one line that a cut reads once `unmarked` removes the
/// block's marker lines.
const BLOCKS: &str = "# RB-x

| Status | VERIFIED |
<!--
| Verification | hidden row |
-->
<!--
Outcome: hidden line
-->

## The proof

Capacity holds.
<!--
hidden section
-->
### Step 7: Abandon
- **Precondition:** the gate holds it
<!--
  hidden field
-->
- **Action:** send
<!--
hidden step
-->
## Next

| `shown` | page | late | report | none |
<!--
| `hidden-row` | page | late | report | hidden cell |
-->
";

fn unmarked(text: &str, blocks: usize) -> String {
    assert_eq!(text.matches("<!--\n").count(), blocks);
    assert_eq!(text.matches("-->\n").count(), blocks);
    text.replace("<!--\n", "").replace("-->\n", "")
}

fn absent(mark: &str) -> String {
    format!("key in {mark:?}: absent from the region")
}

fn quoted(text: &str) -> String {
    json::line(&json::Value::String(text.into()))
}

/// A rendered Markdown document shows no line of a comment block, so a mark inside one satisfies no
/// row through any cut. The second document differs from the first in the blocks' marker lines
/// alone, so each failure on the first comes from a block.
#[test]
fn a_mark_in_a_comment_block_alone_is_absent_from_each_cut_and_present_without_the_block_s_markers()
{
    let rows = [
        (r#"[{"step": "7"}]"#, "hidden step", absent("hidden step")),
        (
            r#"[{"step": "7", "field": "Precondition"}]"#,
            "hidden field",
            absent("hidden field"),
        ),
        (
            r###"[{"section": "## The proof"}]"###,
            "hidden section",
            absent("hidden section"),
        ),
        (
            r#"[{"row": "Verification"}]"#,
            "hidden row",
            "cut row \"Verification\": no line opens with it".to_owned(),
        ),
        (
            r#"[{"line": "Outcome:"}]"#,
            "hidden line",
            "cut line \"Outcome:\": no line opens with it".to_owned(),
        ),
        (
            r#"[{"cells": "hidden-row", "cell": 4}]"#,
            "hidden cell",
            "cut cells \"hidden-row\" cell 4: 0 decision rows lead with it".to_owned(),
        ),
        (
            r###"[{"after": "## Next"}]"###,
            "hidden cell",
            absent("hidden cell"),
        ),
        (
            r#"[{"after": "hidden step"}]"#,
            "## Next",
            "cut after \"hidden step\": the mark is absent".to_owned(),
        ),
        (
            r###"[{"before": "## Next"}]"###,
            "hidden step",
            absent("hidden step"),
        ),
        (
            r#"[{"after_last": "- **"}]"#,
            "hidden step",
            absent("hidden step"),
        ),
        (
            r#"[{"flat": true}]"#,
            "Capacity holds. hidden section ### Step 7",
            absent("Capacity holds. hidden section ### Step 7"),
        ),
        (
            "[]",
            "Outcome: hidden line\n",
            absent("Outcome: hidden line\n"),
        ),
    ];
    let (commented, plain) = (Tree::new(), Tree::new());
    commented.write("doc.md", BLOCKS.as_bytes());
    plain.write("doc.md", unmarked(BLOCKS, 6).as_bytes());
    for (region, mark, reason) in &rows {
        let row = words(region, &format!(r#", "in": [{}]"#, quoted(mark)));
        failed(commented.row(&row), &[reason]);
        assert_eq!(plain.row(&row), NONE, "{region}");
    }
}

const FENCED: &str = "### Step 3: Detach
- **Action:** run the command:

```sh
aws ec2 detach-volume --volume-id <volume-id> # <!-- kept -->
```

```text
<!--
between marker lines
-->
```

~~~
<!-- inside a tilde fence -->
~~~
";

/// A rendered Markdown document shows a fenced block's lines as written, so a row finds a mark
/// there, comment markers included. Without the fences' marker lines the reader strips those
/// comments, so the first three marks are absent, and the `after` cut finds no `~~~`.
#[test]
fn a_mark_in_a_fenced_block_is_found_with_the_comment_markers_the_fence_holds() {
    let rows = [
        (
            r#"[{"step": "3"}]"#,
            "aws ec2 detach-volume --volume-id <volume-id> # <!-- kept -->",
        ),
        (r#"[{"step": "3"}]"#, "<!-- between marker lines -->"),
        (r#"[]"#, "<!--\nbetween marker lines\n-->\n"),
        (
            r#"[{"after": "~~~"}, {"before": "~~~"}]"#,
            "<!-- inside a tilde fence -->",
        ),
    ];
    let unfenced: String = FENCED
        .split_inclusive('\n')
        .filter(|line| !line.starts_with("```") && !line.starts_with("~~~"))
        .collect();
    assert_eq!(FENCED.lines().count() - unfenced.lines().count(), 6);
    let (fenced, plain) = (Tree::new(), Tree::new());
    fenced.write("doc.md", FENCED.as_bytes());
    plain.write("doc.md", unfenced.as_bytes());
    for (region, mark) in rows {
        let row = words(region, &format!(r#", "in": [{}]"#, quoted(mark)));
        assert_eq!(fenced.row(&row), NONE, "{mark}");
        let reason = if region.contains("~~~") {
            "cut after \"~~~\": the mark is absent".to_owned()
        } else {
            absent(mark)
        };
        failed(plain.row(&row), &[&reason]);
    }
}

const INLINE: &str = "## Notes

<!-- alone on its line -->
   <!-- indented and alone -->
The gate holds. <!-- a note --> It stays.
Run `detach <volume-id>` <!-- a note --> and wait for <state>.
A span `<!--` opens what the next `-->` closes, here.
";

fn row_of(document: &str, region: &str, keys: &str) -> String {
    format!(r#"{{"case": "c", "document": "{document}", "region": {region}, {keys}}}"#)
}

fn reported(document: &str, reason: &str) -> Vec<String> {
    vec![format!(
        "tables/t.json row 0 case c: document {document}: {reason}"
    )]
}

/// For an `in` mark found only inside a comment on one line, the reader reports the mark absent
/// with the table, row index, case and document. The reader preserves the text beside a comment,
/// including `<volume-id>` and `<state>`. A `<!--` inside a code span opens a comment where a `-->`
/// follows on its line, as `readiness::untagged` reads it. The same bytes under a name that ends in
/// `.txt` retain their comments, and in `shown.md` the first two marks match as ordinary text.
#[test]
fn a_comment_inside_a_line_is_left_out_and_the_rest_of_the_line_is_read() {
    let tree = Tree::new();
    tree.write("doc.md", INLINE.as_bytes());
    tree.write("doc.txt", INLINE.as_bytes());
    let shown = INLINE
        .replace("<!-- alone on its line -->", "alone on its line")
        .replace("<!-- indented and alone -->", "indented and alone");
    tree.write("shown.md", shown.as_bytes());
    for mark in ["alone on its line", "indented and alone"] {
        let keys = format!(r#""in": ["{mark}"]"#);
        assert_eq!(
            tree.row(&row_of("doc.md", "[]", &keys)),
            reported("doc.md", &absent(mark))
        );
        assert_eq!(tree.row(&row_of("doc.txt", "[]", &keys)), NONE);
        assert_eq!(tree.row(&row_of("shown.md", "[]", &keys)), NONE);
    }
    let note = r#""out": ["a note"]"#;
    assert_eq!(tree.row(&row_of("doc.md", "[]", note)), NONE);
    assert_eq!(
        tree.row(&row_of("doc.txt", "[]", note)),
        reported("doc.txt", "key out \"a note\": present in the region")
    );
    for (lead, whole) in [
        ("The gate", "The gate holds.  It stays."),
        ("Run", "Run `detach <volume-id>`  and wait for <state>."),
        ("A span `` closes", "A span `` closes, here."),
    ] {
        let region = format!(r#"[{{"line": {}}}]"#, quoted(lead));
        let keys = format!(r#""equals": {}"#, quoted(whole));
        assert_eq!(tree.row(&row_of("doc.md", &region, &keys)), NONE, "{lead}");
    }
    let marks = r#""in": ["<volume-id>", "<state>", "The gate holds.", "It stays."]"#;
    assert_eq!(tree.row(&row_of("doc.md", "[]", marks)), NONE);
}

const HEADINGS: &str = "### Step 7: Shown
- **Action:** act
<!--
### Step 9: Hidden
- **Action:** hidden act
## Hidden section
hidden words
### Step 7: Hidden twin
-->
the step's last line
## Shown section
shown words
";

/// A cut that names a heading inside the block fails with `no line opens with it`, the same reason
/// as an absent heading. Step 7 continues through the block, and the `### Step 7: ` inside the
/// block leaves that heading single. Without the block's marker lines, cuts can select step 9 and
/// `## Hidden section`, and two headings match step 7.
#[test]
fn a_heading_in_a_comment_block_opens_no_step_and_no_section() {
    let (commented, plain) = (Tree::new(), Tree::new());
    commented.write("doc.md", HEADINGS.as_bytes());
    plain.write("doc.md", unmarked(HEADINGS, 1).as_bytes());
    let any = r#", "nonempty": true"#;
    for (region, reason) in [
        (r#"[{"step": "9"}]"#, "cut step \"9\""),
        (r#"[{"step": "8"}]"#, "cut step \"8\""),
        (
            r###"[{"section": "## Hidden section"}]"###,
            "cut section \"## Hidden section\"",
        ),
        (
            r###"[{"section": "## Absent section"}]"###,
            "cut section \"## Absent section\"",
        ),
    ] {
        let reason = format!("{reason}: no line opens with it");
        failed(commented.row(&words(region, any)), &[&reason]);
    }
    let equals = |region: &str, whole: &str| words(region, &format!(r#", "equals": "{whole}""#));
    for (region, whole) in [
        (
            r#"[{"step": "7"}]"#,
            "### Step 7: Shown - **Action:** act the step's last line",
        ),
        (
            r###"[{"section": "## Shown section"}]"###,
            "## Shown section shown words",
        ),
    ] {
        assert_eq!(commented.row(&equals(region, whole)), NONE, "{region}");
    }
    for (region, whole) in [
        (
            r#"[{"step": "9"}]"#,
            "### Step 9: Hidden - **Action:** hidden act",
        ),
        (
            r###"[{"section": "## Hidden section"}]"###,
            "## Hidden section hidden words ### Step 7: Hidden twin the step's last line",
        ),
    ] {
        assert_eq!(plain.row(&equals(region, whole)), NONE, "{region}");
    }
    failed(
        plain.row(&words(r#"[{"step": "7"}]"#, any)),
        &["cut step \"7\": 2 lines open with it"],
    );
}

/// The `.md` suffix alone triggers comment removal, ahead of member selection: the record's member
/// keeps its comment under `record.json` and loses it under `record.md`.
#[test]
fn a_document_whose_name_does_not_end_in_md_is_cut_from_its_raw_text() {
    let tree = Tree::new();
    let source = "// <!-- a note --> kept\n<!--\nhidden\n-->\nlast\n";
    let marks = r#""in": ["<!-- a note --> kept", "<!--\nhidden\n-->\n"]"#;
    for name in ["doc.rs", "doc.MD", "doc.md.txt", "md"] {
        tree.write(name, source.as_bytes());
        assert_eq!(tree.document(name).as_deref(), Ok(source), "{name}");
        assert_eq!(tree.row(&row_of(name, "[]", marks)), NONE, "{name}");
    }
    tree.write("doc.md", source.as_bytes());
    assert_eq!(tree.document("doc.md").as_deref(), Ok("//  kept\nlast\n"));
    let record = br#"{"note": "a <!-- kept --> b"}"#;
    let note = r#"[{"member": ["note"]}]"#;
    for (name, whole) in [("record.json", "a <!-- kept --> b"), ("record.md", "a  b")] {
        tree.write(name, record);
        let keys = format!(r#""equals": "{whole}""#);
        assert_eq!(tree.row(&row_of(name, note, &keys)), NONE, "{name}");
    }
}

/// If a mark appears only inside a comment block, `walk` reports `absent from the region` for the
/// row. The same table over the document without the blocks' marker lines reports nothing.
#[test]
fn the_walk_fails_a_row_whose_mark_stands_in_a_comment_block_alone_with_the_row_s_line() {
    let table = r#"{"rows": [{"case": "c", "document": "doc.md", "region": [{"step": "7"}],
        "in": ["hidden step"]}]}"#;
    let (commented, plain) = (Tree::new(), Tree::new());
    for (tree, text) in [
        (&commented, BLOCKS.to_owned()),
        (&plain, unmarked(BLOCKS, 6)),
    ] {
        tree.write("tables/t.json", table.as_bytes());
        tree.write("documents/doc.md", text.as_bytes());
    }
    assert_eq!(
        commented.walk(Kind::Words),
        [
            "tables/t.json row 0 case c: document doc.md: key in \"hidden step\": absent from the region"
        ]
    );
    assert_eq!(plain.walk(Kind::Words), NONE);
}

/// A hand case cuts the text that `document` returns, so its `cut` and `table_lines` read the
/// filtered text: the step 7 cut retains `Precondition` and `Action`, and `table_lines` yields one
/// ID, `shown`.
#[test]
fn a_hand_case_s_read_gives_cut_and_table_lines_the_text_without_the_comment_blocks() {
    let tree = Tree::new();
    tree.write("doc.md", BLOCKS.as_bytes());
    let text = tree.document("doc.md").expect("the document reads");
    assert_eq!(
        text,
        "# RB-x\n\n| Status | VERIFIED |\n\n## The proof\n\nCapacity holds.\n### Step 7: Abandon\n\
         - **Precondition:** the gate holds it\n- **Action:** send\n## Next\n\n\
         | `shown` | page | late | report | none |\n"
    );
    let cuts = json::parse_unique(r#"[{"step": "7"}]"#).expect("the cuts read as JSON");
    assert_eq!(
        cut(&text, &cuts),
        Ok(Region::Text(
            "### Step 7: Abandon - **Precondition:** the gate holds it - **Action:** send"
                .to_owned()
        ))
    );
    let ids: Vec<String> = table_lines(&text).into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids, ["shown"]);
}

/// For `doc.md`, `without_comments` drops a multiline block's entire closing line and treats a
/// block with no closing line as running to the document's end. A `-->` on a line outside a block
/// stays as text.
#[test]
fn the_reader_drops_each_line_of_a_comment_block_and_keeps_the_lines_outside_one() {
    for (text, shown) in [
        ("a\n<!--\nb\n--> c\nd\n", "a\nd\n"),
        ("a\n<!-- b\nc\n", "a"),
        ("<!--\na\n-->", ""),
        ("<!-- a --> b\n", " b\n"),
        ("a --> b\n", "a --> b\n"),
    ] {
        assert_eq!(
            without_comments("doc.md", text.to_owned()).as_deref(),
            Ok(shown),
            "{text:?}"
        );
        assert_eq!(
            without_comments("doc.rs", text.to_owned()).as_deref(),
            Ok(text),
            "{text:?}"
        );
    }
}

const SPANNING: &str = "## Notes

The gate holds. <!-- opens after text
a hidden sentence
closes here --> It stays.
";

fn refusal(line: usize) -> String {
    format!(
        "line {line} opens a comment that does not close on that line; the reader takes a comment \
         block that starts its line and a comment inside one line"
    )
}

/// A comment that opens after other text and closes on a later line is hidden text that
/// `readiness::blocked` and `readiness::uncommented` leave in place, so the reader refuses the
/// document and each row of it fails with the line's number, whether its mark stands inside the
/// comment or outside. Where the same comment opens at the start of a line of its own, the mark
/// outside holds and the mark inside is absent. Inside a fenced block the three lines hold their
/// marks as written.
#[test]
fn a_comment_that_opens_after_text_and_closes_on_a_later_line_refuses_its_document() {
    let block = SPANNING
        .replace(
            "holds. <!-- opens after text",
            "holds.\n<!-- opens its line",
        )
        .replace("closes here --> It stays.", "closes here -->\nIt stays.");
    assert_eq!(block.lines().count(), SPANNING.lines().count() + 2);
    let tree = Tree::new();
    tree.write("doc.md", SPANNING.as_bytes());
    tree.write("block.md", block.as_bytes());
    tree.write("fenced.md", format!("```text\n{SPANNING}```\n").as_bytes());
    let within = |mark: &str| format!(r#""in": ["{mark}"]"#);
    for mark in ["a hidden sentence", "The gate holds."] {
        assert_eq!(
            tree.row(&row_of("doc.md", "[]", &within(mark))),
            reported("doc.md", &refusal(3)),
            "{mark}"
        );
    }
    assert_eq!(tree.document("doc.md"), Err(refusal(3)));
    for mark in ["The gate holds.", "It stays."] {
        assert_eq!(tree.row(&row_of("block.md", "[]", &within(mark))), NONE);
    }
    assert_eq!(
        tree.row(&row_of("block.md", "[]", &within("a hidden sentence"))),
        reported("block.md", &absent("a hidden sentence"))
    );
    for mark in [
        "a hidden sentence",
        "The gate holds. <!-- opens after text",
        "closes here --> It stays.",
    ] {
        assert_eq!(tree.row(&row_of("fenced.md", "[]", &within(mark))), NONE);
    }
}

/// The reader rejects the Markdown document when `<!--` remains outside a fenced block after
/// comment stripping and reports the opener's 1-based line number, counting dropped lines: an
/// opener in a code span with no `-->` on its line, marker lines indented by four spaces, an opener
/// immediately followed by `>`, an opener inside a tag's quoted value, and an opener after a comment
/// that closes. The same lines under `doc.rs`, and inside a fenced block of `doc.md`, read as
/// written.
#[test]
fn an_opener_that_no_rule_takes_refuses_its_document_with_the_line_s_number() {
    for (text, number) in [
        ("a\nA span `<!--` with no closer on its line.\n", 2),
        ("a\nb\n    <!--\n    c\n    -->\n", 3),
        ("<!-->\n", 1),
        ("<a title=\"<!--\">x</a>\n", 1),
        ("<!-- a --> b <!-- c\n", 1),
        ("a\n<!--\nb\n-->\nc <!-- d\n", 5),
    ] {
        assert_eq!(
            without_comments("doc.md", text.to_owned()),
            Err(refusal(number)),
            "{text:?}"
        );
        assert_eq!(
            without_comments("doc.rs", text.to_owned()).as_deref(),
            Ok(text),
            "{text:?}"
        );
        let fenced = format!("~~~\n{text}~~~\n");
        assert_eq!(
            without_comments("doc.md", fenced.clone()),
            Ok(fenced),
            "{text:?}"
        );
    }
}
