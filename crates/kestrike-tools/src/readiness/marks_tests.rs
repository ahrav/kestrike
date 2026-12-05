use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;

use super::{
    ADDRESS, CLOSED, DESTINATION, FOOTNOTE, UNSHOWN, bare, inset, kept_lines, outside, spans,
    tagged, unled, unlinked, unspanned, unspanned_beside,
};
use crate::classes;
use crate::json::{Object, Value};
use crate::readiness::documents_support::{self, object, spanned, text, text_of};

const VALUES: &str = include_str!("marks_recorded.json");

static RECORDED: LazyLock<Object> =
    LazyLock::new(|| object(VALUES).unwrap_or_else(|why| panic!("{why}")));

static UNSHOWN_ANY: LazyLock<Regex> = LazyLock::new(|| classes::compiled(UNSHOWN));
static UNSHOWN_ALL: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"\A(?:{UNSHOWN})*\z")));
static CLOSED_ALL: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"\A(?:{CLOSED})\z")));
static CLOSED_ANY: LazyLock<Regex> = LazyLock::new(|| classes::compiled(CLOSED));
static DESTINATION_ANY: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"\(({DESTINATION})\)")));

const LABELS: [(&str, &[&str]); 13] = [
    ("UNSHOWN", &["unshown", "unshown_all"]),
    ("LINKED", &["unlinked"]),
    ("SPAN", &["spans", "outside"]),
    ("ANCHORED", &["unled", "tagged", "bare"]),
    ("LED", &["unled"]),
    ("TAGGED", &["tagged"]),
    ("BARE", &["bare"]),
    ("CLOSED", &["closed", "closed_search"]),
    ("DESTINATION", &["destination_search"]),
    ("INSET", &["inset"]),
    ("UNSPANNED", &["unspanned"]),
    ("ADDRESS", &["address", "address_folds"]),
    ("FOOTNOTE", &["footnote"]),
];

/// The distinct inputs of each pattern's rows, where every row names a pattern of [`LABELS`] whose
/// uses hold the row's use.
fn labeled(rows: &[Value]) -> Result<BTreeMap<&str, BTreeSet<&str>>, String> {
    let mut inputs: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for row in rows {
        let Value::Object(row) = row else {
            return Err(format!("a row is an object, not {row:?}"));
        };
        let (Some(pattern), Some(used), Some(input)) = (
            text_of(row.get("pattern")),
            text_of(row.get("use")),
            text_of(row.get("input")),
        ) else {
            return Err(format!(
                "the row {row:?} holds a text pattern, use and input"
            ));
        };
        if !LABELS
            .iter()
            .any(|&(label, uses)| label == pattern && uses.contains(&used))
        {
            return Err(format!("the use {used} runs no pattern {pattern}"));
        }
        inputs.entry(pattern).or_default().insert(input);
    }
    Ok(inputs)
}

fn used(used: &str, input: &str) -> Value {
    match used {
        "unshown" => Value::Bool(UNSHOWN_ANY.is_match(input)),
        "unshown_all" => Value::Bool(UNSHOWN_ALL.is_match(input)),
        "closed" => Value::Bool(CLOSED_ALL.is_match(input)),
        "closed_search" => CLOSED_ANY
            .find(input)
            .map_or(Value::Null, |found| text(found.as_str())),
        "destination_search" => DESTINATION_ANY
            .captures(input)
            .map_or(Value::Null, |found| text(&found[1])),
        "unlinked" => text(&unlinked(input)),
        "unled" => text(&unled(input)),
        "spans" => spanned(input, spans(input)),
        "outside" => Value::Array(outside(input).into_iter().map(text).collect()),
        "unspanned" => Value::Array(
            unspanned(crate::readiness::visible(input))
                .into_iter()
                .map(|(at, rest)| {
                    let rest = rest.map_or(Value::Null, |rest| text(&rest));
                    Value::Array(vec![Value::Integer(at.into()), rest])
                })
                .collect(),
        ),
        "address" => Value::Bool(ADDRESS.is_match(input)),
        "footnote" => Value::Bool(FOOTNOTE.is_match(input)),
        "address_folds" => Value::Array(
            input
                .char_indices()
                .map(|(at, shown)| {
                    let read = ('\0'..=char::MAX).filter(|&other| {
                        let mut changed = input.to_owned();
                        changed.replace_range(
                            at..at + shown.len_utf8(),
                            other.encode_utf8(&mut [0; 4]),
                        );
                        ADDRESS.is_match(&changed)
                    });
                    Value::Array(
                        read.map(|other| Value::Integer(u64::from(u32::from(other)).into()))
                            .collect(),
                    )
                })
                .collect(),
        ),
        "tagged" => Value::Bool(tagged(input)),
        "bare" => Value::Bool(bare(input)),
        "inset" => Value::Bool(inset(input)),
        other => panic!("a row of the marks has no use {other}"),
    }
}

#[test]
fn the_table_is_recorded_at_the_documents_commit() {
    let Some(Value::Object(head)) = RECORDED.get("recorded") else {
        panic!("the table opens with an object recorded");
    };
    assert_eq!(
        text_of(head.get("commit")),
        Some(documents_support::head("commit"))
    );
    assert_eq!(
        text_of(head.get("script")),
        Some(documents_support::head("script"))
    );
    assert_eq!(text_of(head.get("python")), Some("3.9.25"));
}

/// The entries of one `unspanned` result: each line's number with its text, or `None` for an unread
/// line.
type Entries = &'static [(usize, Option<&'static str>)];

/// The recorded `unspanned` rows whose line holds a code span, by name, each with the entries the row
/// gives now: the line number and the text, which carries the letter `x` in place of each span where
/// the recorded text joined the span's two sides. The recorded file states the script's text at its
/// commit; these entries state the same lines as the script's later text reads them, taken from a
/// run of that text over the recorded inputs. Each row keeps the lines the recorded row reads and the
/// lines it leaves unread.
const MOVED: [(&str, Entries); 20] = [
    (
        "a line with one span is read without it",
        &[(0, Some("a x c"))],
    ),
    (
        "a quote outside the spans leaves every line read",
        &[
            (0, Some("a 'b")),
            (1, Some("c")),
            (2, Some("d x")),
            (3, Some("")),
            (4, Some("f")),
        ],
    ),
    (
        "the line behind a blank line is read again",
        &[(0, None), (1, Some("")), (2, Some("c x"))],
    ),
    (
        "a line of a space and a tab ends the run",
        &[(0, None), (1, Some(" \t")), (2, Some("c x"))],
    ),
    (
        "a number that does not follow the last ends the run",
        &[(0, None), (3, Some("c x"))],
    ),
    (
        "an equals sign ahead of a span is read",
        &[(0, Some("a = b x"))],
    ),
    (
        "a closed anchor leading the line ahead of a span is read",
        &[(0, Some("<a id=\"x\"></a> t x"))],
    ),
    (
        "a link to a destination ahead of a span is read",
        &[(0, Some("[t](uxv) x"))],
    ),
    (
        "a bracket and a letter ahead of a span are read",
        &[(0, Some("[t]x[u] x"))],
    ),
    (
        "a text ending in :/ ahead of a span is read",
        &[(0, Some("see http:/xx"))],
    ),
    (
        "a space behind a web address ahead of a span is read",
        &[(0, Some("see http://x x"))],
    ),
    (
        "a text ending in www and a letter ahead of a span is read",
        &[(0, Some("see wwwxx"))],
    ),
    (
        "a text ending in WWW and a comma ahead of a span is read",
        &[(0, Some("see WWW,xx"))],
    ),
    (
        "a web address behind the last span is read",
        &[(0, Some("x see http://x"))],
    ),
    (
        "a text ending inside a bracket ahead of a span is read",
        &[(0, Some("see [ax"))],
    ),
    (
        "a closed footnote label ahead of a span is read",
        &[(0, Some("see [^a]x"))],
    ),
    (
        "a span behind a plain line is read",
        &[(0, Some("a = b")), (1, Some("c x"))],
    ),
    (
        "a span behind a line whose part behind its span is outside the plain form is unread",
        &[(0, Some("x a < b")), (1, None)],
    ),
    (
        "a span behind a line whose part behind its span is plain is read",
        &[(0, Some("x a = b")), (1, Some("c x"))],
    ),
    (
        "a run of backticks behind a letter opens a span",
        &[(0, Some("a xx c"))],
    ),
];

fn moved(name: &str) -> Option<Value> {
    let (_, entries) = MOVED.iter().find(|(moved, _)| *moved == name)?;
    let entry = |&(at, rest): &(usize, Option<&str>)| {
        let at = Value::Integer(at.into());
        Value::Array(vec![at, rest.map_or(Value::Null, text)])
    };
    Some(Value::Array(entries.iter().map(entry).collect()))
}

#[test]
fn each_row_gives_the_script_s_recorded_result_but_the_rows_the_letter_moved() {
    let rows = documents_support::rows(&RECORDED);
    let mut held = 0;
    for row in &rows {
        let found = used(row.used, row.input);
        if let Some(stated) = moved(row.name) {
            assert_eq!(row.used, "unspanned", "{}", row.name);
            assert_eq!(found, stated, "{}: {:?}", row.name, row.input);
            assert_ne!(&stated, row.result, "{}", row.name);
            held += 1;
        } else {
            assert_eq!(&found, row.result, "{}: {:?}", row.name, row.input);
        }
    }
    assert_eq!(held, MOVED.len());
}

#[test]
fn each_shared_pattern_has_ten_distinct_inputs_or_more() {
    let Some(Value::Array(rows)) = RECORDED.get("rows") else {
        panic!("the table holds rows");
    };
    let inputs = labeled(rows).unwrap_or_else(|why| panic!("{why}"));
    for pattern in [
        "UNSHOWN",
        "LINKED",
        "SPAN",
        "ANCHORED",
        "LED",
        "TAGGED",
        "BARE",
        "CLOSED",
        "UNSPANNED",
        "ADDRESS",
        "FOOTNOTE",
    ] {
        let count = inputs.get(pattern).map_or(0, BTreeSet::len);
        assert!(count >= 10, "{pattern} has {count} distinct inputs");
    }
}

#[test]
fn a_row_with_a_missing_wrong_or_unknown_pattern_is_refused() {
    let row = |pattern: &str, used: &str, input: &str| {
        crate::json::parse(&format!(
            r#"{{"pattern": {pattern}, "use": "{used}", "input": "{input}"}}"#
        ))
        .unwrap_or_else(|why| panic!("{why:?}"))
    };
    let closed = row(r#""CLOSED""#, "closed", "a");
    assert!(labeled(std::slice::from_ref(&closed)).is_ok());
    for refused in [
        row(r#""CLOSED""#, "inset", "a"),
        row("1", "closed", "a"),
        row(r#""OTHER""#, "closed", "a"),
        row("null", "closed", "a"),
    ] {
        assert!(
            labeled(std::slice::from_ref(&refused)).is_err(),
            "{refused:?}"
        );
    }
    let copy = row(r#""CLOSED""#, "closed_search", "a");
    let both = [closed, copy];
    let inputs = labeled(&both).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(inputs.get("CLOSED").map(BTreeSet::len), Some(1));
}

#[test]
fn each_paired_row_differs_from_its_pair_in_one_character() {
    let rows = documents_support::rows(&RECORDED);
    assert_eq!(documents_support::pairs_hold(&rows), 95);
}

#[test]
fn a_span_walk_over_many_runs_keeps_each_length_s_runs_in_order() {
    let line = format!("{}{}", "`a".repeat(100_000), "``b`` ".repeat(100_000));
    let found = spans(&line);
    assert_eq!(found.len(), 150_000);
    assert_eq!(found[0], 0..3);
    assert_eq!(found[50_000], 200_000..200_005);
    assert_eq!(found[149_999], 799_994..799_999);
}

/// The page shows a code span as code between the texts on its two sides. With the letter in the
/// span's place an anchor behind a span that leads its line leads nothing, and a bracket ahead of a
/// span forms no link and ends no label with what stands behind the span.
#[test]
fn the_letter_keeps_the_texts_on_the_two_sides_of_a_span_apart() {
    for (line, read) in [
        (
            "`IRRE`<a id=\"x\"></a>VERSIBLE",
            "x<a id=\"x\"></a>VERSIBLE",
        ),
        (
            "- `flag` <a id=\"target\"></a>",
            "- x <a id=\"target\"></a>",
        ),
        (
            "Read [the note]`<dir>`[again] now.",
            "Read [the note]x[again] now.",
        ),
        ("Step [2]`x`: run.", "Step [2]x: run."),
    ] {
        let rest = unspanned([(0, line)]);
        assert_eq!(rest[&0].as_deref(), Some(read), "{line:?}");
    }
    assert!(tagged("<a id=\"x\"></a>VERSIBLE"));
    assert!(!tagged("x<a id=\"x\"></a>VERSIBLE"));
    assert!(bare("Read [the note]x[again] now."));
    assert!(!bare("Read [the note][again] now."));
    assert!(!"Step [2]x: run.".contains("]:"));
}

/// A line that a fence run leads gets no entry and continues the run of lines it stands in: the line
/// behind it follows the line above it. The run reads again behind it, and what the lines above it
/// hold of the plain form stays. With the fence line left out of the lines, the line behind it
/// starts a run.
#[test]
fn a_line_led_by_a_fence_run_continues_its_run_of_lines_and_makes_it_read_again() {
    let runs = BTreeSet::from([1]);
    let block = [
        "<div>",
        "~~~",
        "See `scripts/hit-<b>gate</b>.py`.",
        "</div>",
    ];
    let rest = unspanned_beside(block.iter().copied().enumerate(), &runs);
    assert_eq!(rest.keys().copied().collect::<Vec<_>>(), [0, 2, 3]);
    assert_eq!(rest[&2], None);
    let apart = unspanned(block.iter().copied().enumerate().filter(|&(at, _)| at != 1));
    assert_eq!(apart[&2].as_deref(), Some("See x."));
    let loose = ["a `b", "```", "c `d`"];
    let rest = unspanned_beside(loose.iter().copied().enumerate(), &runs);
    assert_eq!(rest[&0], None);
    assert_eq!(rest[&2].as_deref(), Some("c x"));
    let above = unspanned(loose.iter().copied().enumerate());
    assert_eq!(above[&2], None);
}

/// The three contexts in which a span of the scan may be no code on the page, each beside a text
/// that differs in the one thing the context names. A definition's paragraph runs from the line
/// that opens the definition through the line ahead of the next blank line. A pipe counts inside a
/// span and with no backslash directly ahead of it. A raw HTML block runs from the line of its opener
/// through the line of its end, across blank lines, and to the last line where no end follows.
#[test]
fn the_older_reading_is_kept_in_a_definition_a_table_cell_and_a_raw_block() {
    let kept = |text: &str| -> Vec<usize> {
        kept_lines(text.split('\n').enumerate())
            .into_iter()
            .collect()
    };
    assert_eq!(kept("a\n[r]: x\ny\n\nz"), [1, 2]);
    assert_eq!(kept("a\n> 1. [r]: x\n \t\nz"), [1]);
    assert_eq!(kept("a\nr: x\ny\n\nz"), Vec::<usize>::new());
    assert_eq!(kept("| `a|b` |\n| `a\\|b` |\n| `a` | `b` |"), [0]);
    assert_eq!(kept("a\n<pre>\n\nb\n</pre>\nc"), [1, 2, 3, 4]);
    assert_eq!(kept("a\n<div>\n\nb\n</div>\nc"), Vec::<usize>::new());
    assert_eq!(kept("<PRE>x</pre><ScRiPt>\n\ny</SCRIPT> z\nw"), [0, 1, 2]);
    assert_eq!(kept("a <!-- b\n\nc --> d <? e\nf ?>\ng"), [0, 1, 2, 3]);
    assert_eq!(kept("<!d\n\n>\na\n<![CDATA[ > \n]]>\nb"), [0, 1, 2, 4, 5]);
    assert_eq!(kept("<! x\n<!-\n<style\n\nx"), [2, 3, 4]);
}

/// On a kept line the span's two sides are joined with nothing between them, and the line is unread
/// where that text is in plain form and the text with the letter is not.
#[test]
fn a_kept_line_joins_the_sides_of_a_span_and_is_unread_where_the_letter_alone_refuses() {
    let read = |line: &str| {
        unspanned([(0, line)])
            .remove(&0)
            .flatten()
            .map(|text| text.into_owned())
    };
    assert_eq!(read("[r]: a `b` c").as_deref(), Some("[r]: a  c"));
    assert_eq!(read("r: a `b` c").as_deref(), Some("r: a x c"));
    assert_eq!(read("| ]` | `[ |").as_deref(), Some("| ][ |"));
    assert_eq!(read("| ]` `[ |").as_deref(), Some("| ]x[ |"));
    assert_eq!(read("`a`<a id=\"x\"></a> b `c|d`"), None);
    assert_eq!(
        read("`a`<a id=\"x\"></a> b `c`").as_deref(),
        Some("x<a id=\"x\"></a> b x")
    );
}
