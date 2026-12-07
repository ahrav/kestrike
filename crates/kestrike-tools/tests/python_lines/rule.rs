//! The table sets line-count ceilings for listed Python files.
//!
//! A table is a sequence of rows, each `<lines> <path>` and a line feed. `lines` is a decimal
//! number with no sign and no leading zero that fits 64 bits, one space follows it, and `path` is
//! the rest of the row: one byte or more, none of them an ASCII control character. The rows ascend
//! by the bytes of their paths, so a path stands in one row. A listed file passes where a row
//! names it and the file's count is at or below the row's.

use std::collections::{BTreeMap, BTreeSet};

/// `faults` compares `listed`, each file's path with its count of lines, with the rows of `table`
/// and returns one line for each fault: the rows' lines in the table's order, then the files'
/// lines in the order of `listed`. A row's line starts with `row` and the row's number from 1, and
/// a file's line with the file's path. The faults are:
///
/// - a row of another form than `<lines> <path>`;
/// - a parsed row whose path an earlier parsed row holds;
/// - a first row of a path that sorts, in byte order, before the path of the nearest earlier
///   parsed row that was the first of its path;
/// - a first row of a path that names no file of `listed`;
/// - a last row with no line feed behind it;
/// - a file of `listed` that no parsed row names;
/// - a file of `listed` whose count is above its row's.
///
/// Only parsed rows count toward the coverage of `listed`, and the first parsed row of a path
/// sets the path's line limit. `faults` renders each control character of a listed path as its
/// escape, so a line holds no line feed.
pub(super) fn faults(listed: &[(String, u64)], table: &str) -> Vec<String> {
    let names: BTreeSet<&str> = listed.iter().map(|(path, _)| path.as_str()).collect();
    let mut found = Vec::new();
    let mut rows: BTreeMap<&str, u64> = BTreeMap::new();
    let mut ahead: Option<&str> = None;
    let mut last = 0_usize;
    for (number, row) in (1_usize..).zip(table.split_terminator('\n')) {
        last = number;
        let Some((lines, path)) = parsed(row) else {
            found.push(format!("row {number}: {row:?} is not `<lines> <path>`"));
            continue;
        };
        if rows.contains_key(path) {
            found.push(format!("row {number}: {path} stands in an earlier row"));
            continue;
        }
        if let Some(before) = ahead.filter(|before| *before > path) {
            found.push(format!(
                "row {number}: {path} stands behind {before}, out of the order of the paths' bytes"
            ));
        }
        if !names.contains(path) {
            found.push(format!("row {number}: {path} is no tracked Python file"));
        }
        ahead = Some(path);
        rows.insert(path, lines);
    }
    if !table.is_empty() && !table.ends_with('\n') {
        found.push(format!("row {last}: the row ends with no line feed"));
    }
    for (path, count) in listed {
        let shown = path.escape_debug();
        match rows.get(path.as_str()) {
            None => found.push(format!("{shown}: a tracked Python file with no row")),
            Some(lines) if count > lines => found.push(format!(
                "{shown}: the line count {count} is above the row's {lines}"
            )),
            Some(_) => {}
        }
    }
    found
}

/// `parsed` reads `row`, a table's line without its line feed, as its count and its path, or
/// `None` for a row of another form.
fn parsed(row: &str) -> Option<(u64, &str)> {
    let (lines, path) = row.split_once(' ')?;
    let plain = lines == "0"
        || (!lines.is_empty()
            && !lines.starts_with('0')
            && lines.bytes().all(|byte| byte.is_ascii_digit()));
    if !plain || path.is_empty() || path.bytes().any(|byte| byte.is_ascii_control()) {
        return None;
    }
    Some((lines.parse().ok()?, path))
}

fn files(listed: &[(&str, u64)]) -> Vec<(String, u64)> {
    listed
        .iter()
        .map(|(path, count)| ((*path).to_owned(), *count))
        .collect()
}

const NONE: [&str; 0] = [];

#[test]
fn a_python_file_with_no_row_is_named() {
    let table = "3 scripts/a.py\n";
    let listed = files(&[("scripts/a.py", 3), ("scripts/new.py", 1)]);
    assert_eq!(
        faults(&listed, table),
        ["scripts/new.py: a tracked Python file with no row"]
    );
    assert_eq!(
        faults(&files(&[("scripts/empty.py", 0)]), ""),
        ["scripts/empty.py: a tracked Python file with no row"],
        "a file of no line needs a row too"
    );
    assert_eq!(
        faults(&files(&[("scripts/a\nb.py", 2)]), ""),
        ["scripts/a\\nb.py: a tracked Python file with no row"],
        "a line feed of a path is written as its escape"
    );
}

#[test]
fn a_file_above_its_row_is_named_and_a_file_at_or_below_its_row_passes() {
    let table = "3 scripts/a.py\n";
    assert_eq!(
        faults(&files(&[("scripts/a.py", 4)]), table),
        ["scripts/a.py: the line count 4 is above the row's 3"]
    );
    for count in [0, 2, 3] {
        assert_eq!(
            faults(&files(&[("scripts/a.py", count)]), table),
            NONE,
            "{count}"
        );
    }
    assert_eq!(
        faults(&files(&[("scripts/a.py", 1)]), "0 scripts/a.py\n"),
        ["scripts/a.py: the line count 1 is above the row's 0"]
    );
    let most = format!("{} scripts/a.py\n", u64::MAX);
    assert_eq!(faults(&files(&[("scripts/a.py", u64::MAX)]), &most), NONE);
}

#[test]
fn a_row_of_no_listed_file_is_named() {
    let table = "3 scripts/a.py\n7 scripts/gone.py\n";
    assert_eq!(
        faults(&files(&[("scripts/a.py", 3)]), table),
        ["row 2: scripts/gone.py is no tracked Python file"]
    );
    assert_eq!(
        faults(&[], table),
        [
            "row 1: scripts/a.py is no tracked Python file",
            "row 2: scripts/gone.py is no tracked Python file",
        ]
    );
}

#[test]
fn a_row_out_of_order_is_named_once() {
    let listed = files(&[("a.py", 1), ("b.py", 1), ("c.py", 1)]);
    assert_eq!(faults(&listed, "1 a.py\n1 b.py\n1 c.py\n"), NONE);
    assert_eq!(
        faults(&listed, "1 b.py\n1 a.py\n1 c.py\n"),
        ["row 2: a.py stands behind b.py, out of the order of the paths' bytes"]
    );
    assert_eq!(
        faults(&listed, "1 c.py\n1 a.py\n1 b.py\n"),
        ["row 2: a.py stands behind c.py, out of the order of the paths' bytes"],
        "one moved row is one fault"
    );
    let cased = files(&[("B.py", 1), ("a.py", 1)]);
    assert_eq!(faults(&cased, "1 B.py\n1 a.py\n"), NONE);
    assert_eq!(
        faults(&cased, "1 a.py\n1 B.py\n"),
        ["row 2: B.py stands behind a.py, out of the order of the paths' bytes"],
        "the order is of bytes, and an upper-case letter stands ahead of a lower-case one"
    );
}

#[test]
fn a_path_in_two_rows_is_named_and_its_first_row_holds_the_file() {
    let listed = files(&[("a.py", 2), ("b.py", 1)]);
    assert_eq!(
        faults(&listed, "2 a.py\n2 a.py\n1 b.py\n"),
        ["row 2: a.py stands in an earlier row"]
    );
    assert_eq!(
        faults(&listed, "2 a.py\n1 b.py\n9 a.py\n"),
        ["row 3: a.py stands in an earlier row"]
    );
    assert_eq!(
        faults(&listed, "1 a.py\n9 a.py\n1 b.py\n"),
        [
            "row 2: a.py stands in an earlier row",
            "a.py: the line count 2 is above the row's 1",
        ]
    );
}

#[test]
fn a_row_of_another_form_is_named_and_is_no_row() {
    let listed = files(&[("a.py", 1)]);
    for row in [
        "",
        "1",
        "a.py",
        " a.py",
        "1 ",
        "01 a.py",
        "00 a.py",
        "+1 a.py",
        "-1 a.py",
        "1x a.py",
        "0x1 a.py",
        "1\ta.py",
        "1 a.py\r",
        "1 a\tb.py",
        "1 a.py\0",
        "18446744073709551616 a.py",
        "a.py 1",
    ] {
        assert_eq!(
            faults(&listed, &format!("{row}\n")),
            [
                format!("row 1: {row:?} is not `<lines> <path>`"),
                "a.py: a tracked Python file with no row".to_owned(),
            ],
            "{row:?}"
        );
    }
    assert_eq!(
        faults(&listed, "\n1 a.py\n"),
        ["row 1: \"\" is not `<lines> <path>`"],
        "an empty line is a row of another form"
    );
    assert_eq!(
        faults(
            &files(&[(" a.py", 1), ("a b.py", 1)]),
            "1  a.py\n1 a b.py\n"
        ),
        NONE,
        "a path keeps each space behind the first of its row"
    );
}

#[test]
fn a_last_row_with_no_line_feed_is_named() {
    let listed = files(&[("a.py", 1), ("b.py", 1)]);
    assert_eq!(
        faults(&listed, "1 a.py\n1 b.py"),
        ["row 2: the row ends with no line feed"]
    );
    assert_eq!(
        faults(&listed, "1 a.py\n1 b.py\n1"),
        [
            "row 3: \"1\" is not `<lines> <path>`",
            "row 3: the row ends with no line feed",
        ]
    );
}

#[test]
fn an_empty_table_passes_with_no_python_file() {
    assert_eq!(faults(&[], ""), NONE);
    assert_eq!(
        faults(&[], "\n"),
        ["row 1: \"\" is not `<lines> <path>`"],
        "a table of one line feed holds a row"
    );
}

#[test]
fn one_call_names_every_fault() {
    let table = "5 a.py\n\
                 5 c.py\n\
                 5 b.py\n\
                 5 b.py\n\
                 five d.py\n\
                 5 gone.py\n\
                 5 kept.py";
    let listed = files(&[
        ("a.py", 6),
        ("b.py", 5),
        ("c.py", 4),
        ("d.py", 5),
        ("kept.py", 5),
        ("new.py", 0),
    ]);
    assert_eq!(
        faults(&listed, table),
        [
            "row 3: b.py stands behind c.py, out of the order of the paths' bytes",
            "row 4: b.py stands in an earlier row",
            "row 5: \"five d.py\" is not `<lines> <path>`",
            "row 6: gone.py is no tracked Python file",
            "row 7: the row ends with no line feed",
            "a.py: the line count 6 is above the row's 5",
            "d.py: a tracked Python file with no row",
            "new.py: a tracked Python file with no row",
        ]
    );
}
