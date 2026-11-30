//! The table under the heading `## Rules held twice` of `docs/agents/tools.md` keeps two rules: its rows
//! stand in ascending order of their first cells' bytes, and no two rows are equal as whole lines.
//! `faults` reads a guide's text and returns each row out of order and each repeated row, or the one
//! fault that keeps it from reading the rows. One case applies it to the checkout's guide. The others
//! apply it to `PLANTED`, a guide built in the case with three rows in order, and to guides that differ
//! from `PLANTED` by one edit.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::Path;

const HEADING: &str = "## Rules held twice";
const RULE_LINE: &str = "| --- | --- | --- |";

/// One breach of the table's form. A line number counts the guide's lines from 1.
#[derive(Debug, PartialEq, Eq)]
enum Fault {
    NoHeading,
    /// `HEADING` stands at line `first` and again at `line`.
    SecondHeading {
        line: usize,
        first: usize,
    },
    /// The section of the heading at `line` starts no table ahead of its next heading, code fence and
    /// comment opening. A table starts where the section's first line that starts with `|` is a header
    /// line with the rule line under it.
    NoTable {
        line: usize,
    },
    /// `line` is the first nonblank line after the table. It starts with `|` behind blank lines, or
    /// it stands directly under the table and `is_heading` is false for it.
    Unread {
        line: usize,
    },
    /// The first cell `cell` of the row at `line` is smaller by its bytes than `above`, the first cell
    /// of the row above.
    Order {
        line: usize,
        cell: String,
        above: String,
    },
    /// The rows at `first` and `line` are equal as whole lines; `cell` is their first cell.
    Equal {
        line: usize,
        cell: String,
        first: usize,
    },
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoHeading => write!(f, "no line is `{HEADING}`"),
            Self::SecondHeading { line, first } => {
                write!(f, "line {line}: `{HEADING}` of line {first} stands again")
            }
            Self::NoTable { line } => write!(
                f,
                "line {line}: a header line with `{RULE_LINE}` under it must be the first lines that \
                 start with `|` behind this heading, ahead of any heading, code fence and comment"
            ),
            Self::Unread { line } => write!(
                f,
                "line {line}: the table ends above this line, which stands directly under it and is \
                 neither a heading nor a row that starts with `|`, or starts with `|` behind blank lines"
            ),
            Self::Order { line, cell, above } => write!(
                f,
                "line {line}: the first cell {cell:?} is smaller than {above:?} of the row above"
            ),
            Self::Equal { line, cell, first } => write!(
                f,
                "line {line}: the row with the first cell {cell:?} equals the row at line {first}"
            ),
        }
    }
}

/// At most three spaces, one to six `#`, then a space, a tab or the line's end.
fn is_heading(line: &str) -> bool {
    let text = line.trim_start_matches(' ');
    let rest = text.trim_start_matches('#');
    line.len() - text.len() <= 3
        && (1..=6).contains(&(text.len() - rest.len()))
        && (rest.is_empty() || rest.starts_with([' ', '\t']))
}

/// A line that opens a code fence, after any spaces, or holds the opening of a comment. The lines
/// behind it can be text that Markdown shows as written or hides.
fn opens_literal(line: &str) -> bool {
    let text = line.trim_start_matches(' ');
    text.starts_with("```") || text.starts_with("~~~") || line.contains("<!--")
}

/// The text between a row's first `|` and its second, or the row's end, without the spaces around it.
fn first_cell(row: &str) -> &str {
    let cell = row.split('|').nth(1).expect("a row starts with `|`");
    cell.trim_matches(' ')
}

/// `faults` reads the table of the one section `HEADING` in `guide`. A line ends at a line feed, at a
/// carriage return, or at the two together. The heading and the rule line are compared without the
/// whitespace at their ends; a guide with a second such heading returns that fault alone. The table
/// is the run of consecutive lines that start with `|` at the section's first such line, which must
/// stand ahead of the section's next heading, code fence and comment opening: the run's first line is
/// the header, its second is `RULE_LINE`, and each further line is a row. The run ends at a blank
/// line, a heading or the guide's end. The first nonblank line behind the run gives `Unread` where
/// it starts with `|`, or where it stands directly under the run and `is_heading` is false for it.
fn faults(guide: &str) -> Vec<Fault> {
    let guide = guide.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<(usize, &str)> = (1..).zip(guide.lines()).collect();
    let mut headings = lines.iter().filter(|(_, line)| line.trim_end() == HEADING);
    let Some(&(heading, _)) = headings.next() else {
        return vec![Fault::NoHeading];
    };
    if let Some(&(line, _)) = headings.next() {
        let first = heading;
        return vec![Fault::SecondHeading { line, first }];
    }
    // The heading stands at index `heading - 1`, so the section starts at index `heading`.
    let section = &lines[heading..];
    let start = section
        .iter()
        .position(|(_, line)| line.starts_with('|') || is_heading(line) || opens_literal(line))
        .unwrap_or(section.len());
    let run = section[start..]
        .iter()
        .take_while(|(_, line)| line.starts_with('|'))
        .count();
    let table = &section[start..start + run];
    if table.get(1).map(|(_, line)| line.trim_end()) != Some(RULE_LINE) {
        return vec![Fault::NoTable { line: heading }];
    }
    let mut found = Vec::new();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut above: Option<&str> = None;
    for &(line, row) in &table[2..] {
        let cell = first_cell(row);
        if let Some(above) = above.filter(|above| cell.as_bytes() < above.as_bytes()) {
            found.push(Fault::Order {
                line,
                cell: cell.to_owned(),
                above: above.to_owned(),
            });
        }
        match seen.get(row) {
            Some(&first) => found.push(Fault::Equal {
                line,
                cell: cell.to_owned(),
                first,
            }),
            None => {
                seen.insert(row, line);
            }
        }
        above = Some(cell);
    }
    let rest = &section[start + run..];
    if let Some(at) = rest.iter().position(|(_, text)| !text.trim().is_empty()) {
        let (line, text) = rest[at];
        if (at == 0 && !is_heading(text)) || (at > 0 && text.starts_with('|')) {
            found.push(Fault::Unread { line });
        }
    }
    found
}

#[test]
fn the_guides_table_is_sorted_by_its_first_cells_and_holds_no_row_twice() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/agents/tools.md");
    let guide = fs::read_to_string(&path).expect("the guide reads");
    let found: Vec<String> = faults(&guide)
        .iter()
        .map(|fault| format!("docs/agents/tools.md: {fault}"))
        .collect();
    assert!(found.is_empty(), "\n{}", found.join("\n"));
}

const CELL_A: &str = "`crates/kestrike-tools/src/a.rs`";
const CELL_B: &str = "`crates/kestrike-tools/src/b/`";
const CELL_C: &str = "`crates/kestrike-tools/src/c.rs`";
const A: &str = "| `crates/kestrike-tools/src/a.rs` | `scripts/a.py` | The rule `A`. |";
const B: &str = "| `crates/kestrike-tools/src/b/` | `scripts/b.py` | The rule `B`. |";
const C: &str = "| `crates/kestrike-tools/src/c.rs` | `scripts/c.py` | The rule `C`. |";
const HEADER: &str = "| Rust module | File that stays | Rules held in both |";

/// A guide whose section holds one table with three rows in order: the heading at line 3, the header
/// at line 7 and the rows `A`, `B` and `C` at lines 9 to 11.
const PLANTED: [&str; 17] = [
    "# Tools",
    "",
    HEADING,
    "",
    "Each row names a Rust module and a file that stays in the tree.",
    "",
    HEADER,
    RULE_LINE,
    A,
    B,
    C,
    "",
    "The rows are kept by hand.",
    "",
    "## What a port keeps",
    "",
    "A port keeps the script's behavior.",
];

/// The faults of `PLANTED` after `edit`, which takes the guide's lines with line `n` at index `n - 1`.
fn planted<R>(edit: impl FnOnce(&mut Vec<&'static str>) -> R) -> Vec<Fault> {
    let mut lines = PLANTED.to_vec();
    edit(&mut lines);
    faults(&(lines.join("\n") + "\n"))
}

fn order(line: usize, cell: &str, above: &str) -> Fault {
    let (cell, above) = (cell.to_owned(), above.to_owned());
    Fault::Order { line, cell, above }
}

fn equal(line: usize, cell: &str, first: usize) -> Fault {
    let cell = cell.to_owned();
    Fault::Equal { line, cell, first }
}

#[test]
fn three_rows_in_order_give_no_fault() {
    assert_eq!(planted(|_| {}), []);
    assert_eq!(planted(|lines| lines.truncate(11)), []);
}

#[test]
fn a_row_under_a_greater_first_cell_gives_the_order_fault_at_its_line() {
    let swapped = planted(|lines| lines.swap(9, 10));
    assert_eq!(swapped, [order(11, CELL_B, CELL_C)]);
    let swapped = planted(|lines| lines.swap(8, 9));
    assert_eq!(swapped, [order(10, CELL_A, CELL_B)]);
    // `A` at line 10 follows the greater `C`, and `B` follows the smaller `A`.
    let moved = planted(|lines| lines[8..11].rotate_right(1));
    assert_eq!(moved, [order(10, CELL_A, CELL_C)]);
    // `both` starts with the cell of `B` and is longer, so it is the greater: `B` at line 11
    // follows it.
    let both = "`crates/kestrike-tools/src/b/` and `crates/kestrike-tools/src/d.rs`";
    let row = "| `crates/kestrike-tools/src/b/` and `crates/kestrike-tools/src/d.rs` | `scripts/d.py` | The rule `D`. |";
    let found = planted(|lines| lines.insert(9, row));
    assert_eq!(found, [order(11, CELL_B, both)]);
}

#[test]
fn first_cells_compare_by_their_bytes_without_the_spaces_around_them() {
    // `Z` is byte 0x5A and `b` is byte 0x62, so the cell at line 9 sorts ahead of the cell of `B`.
    let upper = "| `crates/kestrike-tools/src/Z.rs` | `scripts/a.py` | The rule `A`. |";
    assert_eq!(planted(|lines| lines[8] = upper), []);
    // Untrimmed, the cell of `wide` starts with three spaces and sorts ahead of the cell of `B`,
    // whose second byte is a backquote. The trimmed cell equals `CELL_C` and sorts after the cell of `B`.
    let wide = "|   `crates/kestrike-tools/src/c.rs`   | `scripts/c.py` | The rule `C`. |";
    assert_eq!(first_cell(wide), CELL_C);
    assert_eq!(planted(|lines| lines[10] = wide), []);
}

#[test]
fn the_rule_line_is_no_row() {
    // `(` is a smaller byte than `-`, the first byte of the rule line's first cell.
    let low = "| (every module) | `scripts/a.py` | The rule `A`. |";
    assert_eq!(planted(|lines| lines[8] = low), []);
}

#[test]
fn a_row_written_twice_gives_the_equal_rows_fault_at_the_second_line() {
    assert_eq!(
        planted(|lines| lines.insert(10, B)),
        [equal(11, CELL_B, 10)]
    );
    // The copy stands behind `C`, so it is also a row under a greater first cell.
    let found = planted(|lines| lines.insert(11, B));
    assert_eq!(found, [order(12, CELL_B, CELL_C), equal(12, CELL_B, 10)]);
}

#[test]
fn two_rows_with_one_first_cell_and_different_second_cells_give_no_fault() {
    // `row` at line 11 shares the first cell of `B` and has a smaller second cell: the order rule
    // reads first cells alone.
    let row = "| `crates/kestrike-tools/src/b/` | `scripts/a.py` | The rule `B`. |";
    assert_eq!(planted(|lines| lines.insert(10, row)), []);
}

#[test]
fn whitespace_at_the_end_of_the_heading_and_of_the_rule_line_is_no_part_of_them() {
    assert_eq!(planted(|lines| lines[2] = "## Rules held twice \t"), []);
    assert_eq!(planted(|lines| lines[7] = "| --- | --- | --- |  "), []);
}

#[test]
fn a_carriage_return_ends_a_line_alone_and_ahead_of_a_line_feed() {
    assert_eq!(faults(&PLANTED.join("\r\n")), []);
    // A lone carriage return ends line 11, placing the second `C` on line 12.
    let guide = PLANTED.join("\n").replace(C, &format!("{C}\r{C}"));
    assert_eq!(faults(&guide), [equal(12, CELL_C, 11)]);
}

#[test]
fn a_guide_without_the_heading_gives_the_missing_heading_fault() {
    // A heading of another level with the same words, or with more words, is another heading.
    for heading in ["### Rules held twice", "## Rules held twice by hand"] {
        assert_eq!(planted(|lines| lines[2] = heading), [Fault::NoHeading]);
    }
}

#[test]
fn a_guide_with_the_heading_twice_gives_the_repeat_fault_alone_at_the_second_line() {
    let repeat = |line| [Fault::SecondHeading { line, first: 3 }];
    assert_eq!(planted(|lines| lines.push(HEADING)), repeat(18));
    // The second heading at line 5 ends the first heading's section before the table.
    assert_eq!(planted(|lines| lines.insert(4, HEADING)), repeat(5));
}

#[test]
fn a_section_without_a_table_ahead_of_its_next_heading_gives_the_missing_table_fault() {
    let missing = [Fault::NoTable { line: 3 }];
    assert_eq!(planted(|lines| drop(lines.drain(6..11))), missing);
    // With `RULE_LINE` removed, the row `A` is the run's second line.
    assert_eq!(planted(|lines| lines.remove(7)), missing);
    // Each heading goes in at line 7, between the section's sentence and the table.
    let headings = [
        "## Adding a tool",
        "### Adding a tool",
        "######",
        "   # Adding a tool",
        "#\tAdding a tool",
    ];
    for heading in headings {
        let found = planted(|lines| lines.insert(6, heading));
        assert_eq!(found, missing, "{heading:?}");
    }
    // Seven `#`, a `#` with a letter behind it and a `#` behind four spaces make no heading.
    for text in [
        "####### Adding a tool",
        "#Adding a tool",
        "    ## Adding a tool",
    ] {
        assert_eq!(planted(|lines| lines.insert(6, text)), [], "{text:?}");
    }
}

#[test]
fn a_table_inside_a_code_fence_or_a_comment_is_not_the_sections_table() {
    // Each sample stands at lines 7 to 11, ahead of the table: a header, the rule line and the row
    // `A` between the lines that open and close a code fence or a comment.
    for (open, close) in [("```text", "```"), ("  ~~~", "  ~~~"), ("<!--", "-->")] {
        let sample = [open, HEADER, RULE_LINE, A, close, ""];
        let found = planted(|lines| drop(lines.splice(6..6, sample)));
        assert_eq!(found, [Fault::NoTable { line: 3 }], "{open}");
    }
}

#[test]
fn a_line_under_the_table_that_is_no_row_gives_the_unread_fault_at_its_line() {
    // A row behind a space and a row without its first `|` stand at line 11, between `B` and `C`.
    let rows = [
        " | `crates/kestrike-tools/src/bb.rs` | `scripts/b.py` | The rule `B`. |",
        "`crates/kestrike-tools/src/bb.rs` | `scripts/b.py` | The rule `B`. |",
    ];
    for row in rows {
        let found = planted(|lines| lines.insert(10, row));
        assert_eq!(found, [Fault::Unread { line: 11 }], "{row:?}");
    }
    // A heading or a line of spaces at line 12, directly under `C`, ends the table.
    for under in ["## What a port keeps", "  "] {
        assert_eq!(planted(|lines| lines[11] = under), [], "{under:?}");
    }
}

#[test]
fn a_row_behind_a_blank_line_under_the_table_gives_the_unread_fault_at_its_line() {
    // A blank line at line 11 ends the table behind `B`, so `C` at line 12 is a row outside it.
    let split = planted(|lines| lines.insert(10, ""));
    assert_eq!(split, [Fault::Unread { line: 12 }]);
    // The blank line ends the table, so the repeated `B` at line 12 gives `Fault::Unread` alone.
    let copy = planted(|lines| drop(lines.splice(10..10, ["", B])));
    assert_eq!(copy, [Fault::Unread { line: 12 }]);
    // The line of two spaces counts as blank, so `C` at line 13 is the first unread row.
    let apart = planted(|lines| drop(lines.splice(10..10, ["", "  "])));
    assert_eq!(apart, [Fault::Unread { line: 13 }]);
    let heading_behind_the_blank_line = planted(|lines| lines[12] = "## Adding a tool");
    assert_eq!(heading_behind_the_blank_line, []);
}

#[test]
fn a_table_outside_the_first_of_the_section_is_not_read() {
    // Read as rows, `C`, `A`, `A` would give an order fault and an equal-rows fault.
    let table = [HEADER, RULE_LINE, C, A, A, ""];
    // Lines 15 to 19, behind the sentence under the first table and ahead of the next heading.
    assert_eq!(planted(|lines| drop(lines.splice(14..14, table))), []);
    // Lines 3 to 7, ahead of the section's heading.
    assert_eq!(planted(|lines| drop(lines.splice(2..2, table))), []);
}

#[test]
fn a_fault_reads_as_a_sentence_with_its_lines_and_its_quoted_cells() {
    assert_eq!(
        order(11, CELL_B, CELL_C).to_string(),
        "line 11: the first cell \"`crates/kestrike-tools/src/b/`\" is smaller than \
         \"`crates/kestrike-tools/src/c.rs`\" of the row above"
    );
    assert_eq!(
        equal(12, CELL_B, 10).to_string(),
        "line 12: the row with the first cell \"`crates/kestrike-tools/src/b/`\" equals the row at \
         line 10"
    );
    let repeat = Fault::SecondHeading { line: 18, first: 3 };
    assert_eq!(
        repeat.to_string(),
        "line 18: `## Rules held twice` of line 3 stands again"
    );
    assert_eq!(
        Fault::Unread { line: 12 }.to_string(),
        "line 12: the table ends above this line, which stands directly under it and is neither a \
         heading nor a row that starts with `|`, or starts with `|` behind blank lines"
    );
}
