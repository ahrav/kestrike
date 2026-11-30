//! The table under the heading `## Rules held twice` of `docs/agents/tools.md` keeps two rules: its rows
//! stand in ascending order of their first cells' bytes, and no two rows are equal as whole lines.
//! `faults` returns each breach of a guide's text. One case applies it to the checkout's guide; the
//! others apply it to guides built in the case, each of which differs from `PLANTED` by one edit.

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
    /// The heading of line `first` stands again at `line`.
    SecondHeading {
        line: usize,
        first: usize,
    },
    /// No header line with the rule line under it starts the first run of `|` lines between the
    /// heading at `line` and the next heading.
    NoTable {
        line: usize,
    },
    /// The first cell `cell` of the row at `line` is smaller by its bytes than `above`, the first cell
    /// of the row above.
    Order {
        line: usize,
        cell: String,
        above: String,
    },
    /// The row at `line` equals the row at `first` byte for byte.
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
                "line {line}: no header line with `{RULE_LINE}` under it follows before the next heading"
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

/// A line of one to six `#` followed by a space or the line's end.
fn is_heading(line: &str) -> bool {
    let text = line.trim_start_matches('#');
    (1..=6).contains(&(line.len() - text.len())) && (text.is_empty() || text.starts_with(' '))
}

/// The text between a row's first `|` and its second, or the row's end, without the spaces around it.
fn first_cell(row: &str) -> &str {
    let cell = row.split('|').nth(1).expect("a row starts with `|`");
    cell.trim_matches(' ')
}

/// `faults` reads the table of the one section `HEADING` in `guide`: the first run of consecutive
/// lines that start with `|` between the heading and the next heading, whose first line is the header
/// and whose second is `RULE_LINE`. Each further line of the run is a row. A guide with two such
/// headings returns one fault for each repeat and has no table read.
fn faults(guide: &str) -> Vec<Fault> {
    let lines: Vec<(usize, &str)> = (1..).zip(guide.lines()).collect();
    let mut headings = lines.iter().filter(|(_, line)| line.trim_end() == HEADING);
    let Some(&(heading, _)) = headings.next() else {
        return vec![Fault::NoHeading];
    };
    let repeats: Vec<Fault> = headings
        .map(|&(line, _)| Fault::SecondHeading {
            line,
            first: heading,
        })
        .collect();
    if !repeats.is_empty() {
        return repeats;
    }
    let table: Vec<(usize, &str)> = lines[heading..]
        .iter()
        .copied()
        .take_while(|(_, line)| !is_heading(line))
        .skip_while(|(_, line)| !line.starts_with('|'))
        .take_while(|(_, line)| line.starts_with('|'))
        .collect();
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

fn cell(row: &str) -> String {
    first_cell(row).to_owned()
}

#[test]
fn three_rows_in_order_give_no_fault() {
    assert_eq!(planted(|_| {}), []);
}

#[test]
fn the_spaces_around_a_first_cell_are_no_part_of_it() {
    // With its spaces the cell would start with a space, a smaller byte than the backquote of `B`.
    let row = "|   `crates/kestrike-tools/src/c.rs`   | `scripts/c.py` | The rule `C`. |";
    assert_eq!(cell(row), cell(C));
    assert_eq!(planted(|lines| lines[10] = row), []);
}

#[test]
fn a_row_under_a_greater_first_cell_gives_the_order_fault_at_its_line() {
    let order = |line, row, above| Fault::Order {
        line,
        cell: cell(row),
        above: cell(above),
    };
    assert_eq!(planted(|lines| lines.swap(9, 10)), [order(11, B, C)]);
    assert_eq!(planted(|lines| lines.swap(8, 9)), [order(10, A, B)]);
    // `C` moved above `A`: `B` at line 11 stands under the smaller `A`.
    let moved = planted(|lines| lines[8..11].rotate_right(1));
    assert_eq!(moved, [order(10, A, C)]);
}

#[test]
fn a_row_written_twice_gives_the_equal_rows_fault_at_the_second_line() {
    let equal = |line, first| Fault::Equal {
        line,
        cell: cell(B),
        first,
    };
    assert_eq!(planted(|lines| lines.insert(10, B)), [equal(11, 10)]);
    // The copy stands behind `C`, so it is also a row under a greater first cell.
    let order = Fault::Order {
        line: 12,
        cell: cell(B),
        above: cell(C),
    };
    assert_eq!(planted(|lines| lines.insert(11, B)), [order, equal(12, 10)]);
}

#[test]
fn two_rows_with_one_first_cell_and_different_second_cells_give_no_fault() {
    let row = "| `crates/kestrike-tools/src/b/` | `scripts/d.py` | The rule `B`. |";
    assert_eq!(cell(row), cell(B));
    assert_eq!(planted(|lines| lines.insert(10, row)), []);
}

#[test]
fn a_guide_without_the_heading_gives_the_missing_heading_fault() {
    // A heading of another level with the same words, or with more words, is another heading.
    for heading in ["### Rules held twice", "## Rules held twice by hand"] {
        assert_eq!(planted(|lines| lines[2] = heading), [Fault::NoHeading]);
    }
}

#[test]
fn a_guide_with_the_heading_twice_gives_the_repeat_fault_at_the_second_line() {
    let repeat = Fault::SecondHeading { line: 18, first: 3 };
    assert_eq!(planted(|lines| lines.push(HEADING)), [repeat]);
}

#[test]
fn a_section_without_a_table_gives_the_missing_table_fault() {
    let missing = [Fault::NoTable { line: 3 }];
    assert_eq!(planted(|lines| drop(lines.drain(6..11))), missing);
    // A heading between the section's heading and the table ends the section above the table.
    assert_eq!(
        planted(|lines| lines.insert(6, "## Adding a tool")),
        missing
    );
    // Without the rule line, the run's second line is the row `A`.
    assert_eq!(planted(|lines| lines.remove(7)), missing);
}

#[test]
fn a_table_outside_the_first_of_the_section_is_not_read() {
    // Read as rows, `C`, `A`, `A` give an order fault and an equal-rows fault.
    let table = [HEADER, RULE_LINE, C, A, A, ""];
    // Lines 15 to 19, behind the sentence under the first table and ahead of the next heading.
    assert_eq!(planted(|lines| drop(lines.splice(14..14, table))), []);
    // Lines 3 to 7, ahead of the section's heading.
    assert_eq!(planted(|lines| drop(lines.splice(2..2, table))), []);
}
