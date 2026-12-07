//! The row files set line-count ceilings for listed Python files.
//!
//! A Python file's row file stands under the rows directory at the Python file's path with
//! `.lines` appended. It holds the file's ceiling and one line feed: the ceiling is a decimal
//! number with no sign and no leading zero that fits 64 bits. A listed Python file passes where
//! its row file holds such a ceiling and the file's count of lines is at or below it.

use std::collections::{BTreeMap, BTreeSet};

/// A file under the rows directory: its path below that directory, and the bytes it holds or the
/// reason its bytes are unavailable.
pub(super) type Row = (String, Result<Vec<u8>, String>);

/// `faults` compares `listed`, each Python file's path with its count of lines, with `rows`, each
/// file under the rows directory once. It returns one string per fault: the rows' strings in the
/// order of `rows`, then the files' strings in the order of `listed`. A row's string starts with
/// `rows/` and the row's path below the rows directory, and a file's string with the file's path.
/// The faults are:
///
/// - a file of `rows` whose name does not end in `.lines`;
/// - a row file whose bytes are unavailable, with its reason;
/// - a row file that holds other bytes than a ceiling and one line feed;
/// - a row file whose path without `.lines` names no file of `listed`;
/// - a file of `listed` with no row file;
/// - a file of `listed` whose count is above its row file's ceiling.
///
/// An unreadable or malformed row file counts as present. For its listed file, `faults` returns
/// only the row's string. `faults` escapes control characters in paths and in a row's bytes, and
/// copies a reason verbatim.
pub(super) fn faults(listed: &[(String, u64)], rows: &[Row]) -> Vec<String> {
    let names: BTreeSet<&str> = listed.iter().map(|(path, _)| path.as_str()).collect();
    let mut found = Vec::new();
    let mut ceilings: BTreeMap<&str, Option<u64>> = BTreeMap::new();
    for (name, held) in rows {
        let row = name.escape_debug();
        let Some(path) = name.strip_suffix(".lines") else {
            found.push(format!(
                "rows/{row}: a file under rows/ whose name does not end in `.lines`"
            ));
            continue;
        };
        let lines = match held {
            Ok(bytes) => {
                let lines = ceiling(bytes);
                if lines.is_none() {
                    found.push(format!(
                        "rows/{row}: {:?} is not a count of lines, decimal digits with no leading \
                         zero that fit 64 bits, and one line feed",
                        String::from_utf8_lossy(bytes)
                    ));
                }
                lines
            }
            Err(reason) => {
                found.push(format!("rows/{row}: {reason}"));
                None
            }
        };
        if !names.contains(path) {
            found.push(format!(
                "rows/{row}: {} is no tracked Python file",
                path.escape_debug()
            ));
        }
        ceilings.insert(path, lines);
    }
    for (path, count) in listed {
        let shown = path.escape_debug();
        match ceilings.get(path.as_str()) {
            None => found.push(format!(
                "{shown}: a tracked Python file with no row file rows/{shown}.lines"
            )),
            Some(Some(lines)) if count > lines => found.push(format!(
                "{shown}: the line count {count} is above the row's {lines}"
            )),
            Some(_) => {}
        }
    }
    found
}

/// `ceiling` returns the row's `u64` value when `held` contains its ASCII decimal representation
/// with no leading zeros except for `0`, followed by exactly one line feed. Otherwise it returns
/// `None`.
fn ceiling(held: &[u8]) -> Option<u64> {
    let digits = held.strip_suffix(b"\n")?;
    let plain = digits == b"0"
        || (!digits.starts_with(b"0")
            && !digits.is_empty()
            && digits.iter().all(u8::is_ascii_digit));
    if !plain {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

fn files(listed: &[(&str, u64)]) -> Vec<(String, u64)> {
    listed
        .iter()
        .map(|(path, count)| ((*path).to_owned(), *count))
        .collect()
}

fn rows(held: &[(&str, &str)]) -> Vec<Row> {
    held.iter()
        .map(|(name, bytes)| ((*name).to_owned(), Ok(bytes.as_bytes().to_vec())))
        .collect()
}

const NONE: [&str; 0] = [];

#[test]
fn a_python_file_with_no_row_file_is_named() {
    let held = rows(&[("scripts/a.py.lines", "3\n")]);
    let listed = files(&[("scripts/a.py", 3), ("scripts/new.py", 1)]);
    assert_eq!(
        faults(&listed, &held),
        ["scripts/new.py: a tracked Python file with no row file rows/scripts/new.py.lines"]
    );
    assert_eq!(
        faults(&files(&[("scripts/empty.py", 0)]), &[]),
        ["scripts/empty.py: a tracked Python file with no row file rows/scripts/empty.py.lines"],
        "a file of no line needs a row file too"
    );
    assert_eq!(
        faults(&files(&[("scripts/a\nb.py", 2)]), &[]),
        ["scripts/a\\nb.py: a tracked Python file with no row file rows/scripts/a\\nb.py.lines"],
        "a line feed of a path is written as its escape"
    );
    assert_eq!(
        faults(
            &files(&[("a.py", 1), ("scripts/a.py", 1)]),
            &rows(&[("a.py.lines", "1\n")])
        ),
        ["scripts/a.py: a tracked Python file with no row file rows/scripts/a.py.lines"],
        "a row file holds the file of its whole path and no file of the same name elsewhere"
    );
}

#[test]
fn a_file_above_its_row_is_named_and_a_file_at_or_below_its_row_passes() {
    let held = rows(&[("scripts/a.py.lines", "3\n")]);
    assert_eq!(
        faults(&files(&[("scripts/a.py", 4)]), &held),
        ["scripts/a.py: the line count 4 is above the row's 3"]
    );
    for count in [0, 2, 3] {
        assert_eq!(
            faults(&files(&[("scripts/a.py", count)]), &held),
            NONE,
            "{count}"
        );
    }
    assert_eq!(
        faults(
            &files(&[("scripts/a.py", 1)]),
            &rows(&[("scripts/a.py.lines", "0\n")])
        ),
        ["scripts/a.py: the line count 1 is above the row's 0"]
    );
    let most = format!("{}\n", u64::MAX);
    assert_eq!(
        faults(
            &files(&[("scripts/a.py", u64::MAX)]),
            &rows(&[("scripts/a.py.lines", &most)])
        ),
        NONE
    );
}

#[test]
fn a_row_file_of_no_listed_file_is_named() {
    let held = rows(&[
        ("scripts/a.py.lines", "3\n"),
        ("scripts/gone.py.lines", "7\n"),
    ]);
    assert_eq!(
        faults(&files(&[("scripts/a.py", 3)]), &held),
        ["rows/scripts/gone.py.lines: scripts/gone.py is no tracked Python file"]
    );
    assert_eq!(
        faults(&[], &held),
        [
            "rows/scripts/a.py.lines: scripts/a.py is no tracked Python file",
            "rows/scripts/gone.py.lines: scripts/gone.py is no tracked Python file",
        ]
    );
    assert_eq!(
        faults(
            &files(&[("scripts/a.py", 3)]),
            &rows(&[
                (".lines", "1\n"),
                ("notes.txt.lines", "1\n"),
                ("a.py.lines", "3\n"),
                ("scripts/a.py.lines", "3\n"),
            ])
        ),
        [
            "rows/.lines:  is no tracked Python file",
            "rows/notes.txt.lines: notes.txt is no tracked Python file",
            "rows/a.py.lines: a.py is no tracked Python file",
        ],
        "a row file names the listed file of its whole path alone"
    );
}

#[test]
fn a_file_under_rows_of_another_name_is_named_and_is_no_row_file() {
    let listed = files(&[("scripts/a.py", 1)]);
    for name in [
        "scripts/a.py",
        "scripts/a.py.LINES",
        "scripts/a.py.lines.orig",
        "scripts/a.py.lines ",
        "scripts/a.py.line",
        "scripts/a.pylines",
        "README.md",
        "lines",
    ] {
        assert_eq!(
            faults(&listed, &rows(&[(name, "1\n")])),
            [
                format!("rows/{name}: a file under rows/ whose name does not end in `.lines`"),
                "scripts/a.py: a tracked Python file with no row file rows/scripts/a.py.lines"
                    .to_owned(),
            ],
            "{name:?}"
        );
    }
    assert_eq!(
        faults(
            &listed,
            &rows(&[("scripts/a.py.lines", "1\n"), ("scripts/b\tc", "1\n")])
        ),
        ["rows/scripts/b\\tc: a file under rows/ whose name does not end in `.lines`"],
        "a file of another name beside a row file is named alone"
    );
}

#[test]
fn a_row_file_of_another_form_is_named_and_holds_no_ceiling() {
    let listed = files(&[("a.py", 1)]);
    for held in [
        "",
        "\n",
        "1",
        "01\n",
        "00\n",
        "+1\n",
        "-1\n",
        "1x\n",
        "0x1\n",
        "1.0\n",
        " 1\n",
        "1 \n",
        "1\t\n",
        "1\r\n",
        "1\n\n",
        "\n1\n",
        "1\n2\n",
        "1\0\n",
        "1 a.py\n",
        "one\n",
        "\u{661}\n",
        "18446744073709551616\n",
    ] {
        assert_eq!(
            faults(&listed, &rows(&[("a.py.lines", held)])),
            [format!(
                "rows/a.py.lines: {held:?} is not a count of lines, decimal digits with no \
                 leading zero that fit 64 bits, and one line feed"
            )],
            "{held:?}"
        );
    }
    assert_eq!(
        faults(
            &listed,
            &[("a.py.lines".to_owned(), Ok(b"1\xff\n".to_vec()))]
        ),
        [
            "rows/a.py.lines: \"1\u{fffd}\\n\" is not a count of lines, decimal digits with no \
          leading zero that fit 64 bits, and one line feed"
        ],
        "bytes that are no UTF-8 are shown with U+FFFD in their place"
    );
    assert_eq!(
        faults(&[], &rows(&[("gone.py.lines", "x\n")])),
        [
            "rows/gone.py.lines: \"x\\n\" is not a count of lines, decimal digits with no \
             leading zero that fit 64 bits, and one line feed",
            "rows/gone.py.lines: gone.py is no tracked Python file",
        ],
        "a row file of another form that names no listed file has both strings"
    );
}

#[test]
fn a_row_file_whose_bytes_are_unavailable_is_named_with_its_reason() {
    let unread = |reason: &str| vec![("a.py.lines".to_owned(), Err(reason.to_owned()))];
    assert_eq!(
        faults(&files(&[("a.py", 9)]), &unread("is no regular file")),
        ["rows/a.py.lines: is no regular file"],
        "the row file stands, so its Python file is not named as a file with no row file"
    );
    assert_eq!(
        faults(&[], &unread("is not opened: gone")),
        [
            "rows/a.py.lines: is not opened: gone",
            "rows/a.py.lines: a.py is no tracked Python file",
        ]
    );
}

#[test]
fn no_python_file_and_no_file_under_rows_pass() {
    assert_eq!(faults(&[], &[]), NONE);
}

#[test]
fn one_call_names_every_fault() {
    let mut held = rows(&[
        ("a.py.lines", "5\n"),
        ("b.py.lines", "5\n"),
        ("c.py.lines", "five\n"),
        ("d.py.txt", "5\n"),
        ("gone.py.lines", "5\n"),
        ("kept.py.lines", "5"),
    ]);
    held.push(("link.py.lines".to_owned(), Err("is unread".to_owned())));
    let listed = files(&[
        ("a.py", 6),
        ("b.py", 5),
        ("c.py", 4),
        ("d.py", 5),
        ("kept.py", 5),
        ("link.py", 5),
        ("new.py", 0),
    ]);
    assert_eq!(
        faults(&listed, &held),
        [
            "rows/c.py.lines: \"five\\n\" is not a count of lines, decimal digits with no \
             leading zero that fit 64 bits, and one line feed",
            "rows/d.py.txt: a file under rows/ whose name does not end in `.lines`",
            "rows/gone.py.lines: gone.py is no tracked Python file",
            "rows/kept.py.lines: \"5\" is not a count of lines, decimal digits with no leading \
             zero that fit 64 bits, and one line feed",
            "rows/link.py.lines: is unread",
            "a.py: the line count 6 is above the row's 5",
            "d.py: a tracked Python file with no row file rows/d.py.lines",
            "new.py: a tracked Python file with no row file rows/new.py.lines",
        ]
    );
}
