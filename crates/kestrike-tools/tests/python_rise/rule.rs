//! The fault of one Python file's change in one commit, from the change as data.

use kestrike_tools::tools::python_rise::{
    Before, CHANGED, Change, ROWS, Row, fault, frozen, row_path, shown,
};

const ROW: &str = "crates/kestrike-tools/tests/python_lines/rows/scripts/a.py.lines";

fn change(added: bool, counts: Option<(u64, u64)>, row: Row) -> Change {
    Change {
        path: b"scripts/a.py".to_vec(),
        added,
        counts,
        row,
    }
}

/// A row file the commit adds with the bytes `held`, beside a Python file of `lines` lines.
fn set(held: &str, lines: u64) -> Row {
    changed(held, lines, Before::Absent)
}

/// A row file the commit sets to the bytes `held` where its first parent holds `before`.
fn changed(held: &str, lines: u64, before: Before) -> Row {
    Row::Set {
        held: held.as_bytes().to_vec(),
        lines,
        before,
    }
}

fn earlier(bytes: &str) -> Before {
    Before::Held(bytes.as_bytes().to_vec())
}

/// The three changes that fail under a row file the commit keeps: an added file, a file with
/// more lines added than removed, and a file Git counts no lines of.
fn failing() -> [(bool, Option<(u64, u64)>); 3] {
    [(true, Some((3, 0))), (false, Some((2, 1))), (false, None)]
}

/// Counts of a change that adds no more lines than it removes.
const LEVEL: [(u64, u64); 5] = [(0, 0), (1, 1), (0, 5), (3, 4), (u64::MAX, u64::MAX)];

#[test]
fn a_change_that_adds_no_more_lines_than_it_removes_passes_under_any_row_file() {
    for counts in LEVEL {
        for row in [Row::Kept, Row::Irregular, set("7\n", 9), set("x", 9)] {
            assert_eq!(
                fault(&change(false, Some(counts), row.clone())),
                None,
                "{counts:?} {row:?}"
            );
        }
    }
}

#[test]
fn a_change_that_adds_more_lines_than_it_removes_is_named_with_its_counts() {
    for (added, removed) in [(2, 1), (1, 0), (u64::MAX, u64::MAX - 1)] {
        assert_eq!(
            fault(&change(false, Some((added, removed)), Row::Kept)),
            Some(format!(
                "scripts/a.py: +{added} -{removed} lines: the commit adds more lines than it \
                 removes"
            ))
        );
    }
}

#[test]
fn an_added_file_is_named_whatever_lines_it_holds() {
    for (added, removed) in [(0, 0), (12, 0), (1, 1)] {
        assert_eq!(
            fault(&change(true, Some((added, removed)), Row::Kept)),
            Some(format!(
                "scripts/a.py: +{added} -{removed} lines: the commit adds the file"
            )),
            "an empty file is an added file too"
        );
    }
    assert_eq!(
        fault(&change(true, None, Row::Kept)),
        Some(
            "scripts/a.py: lines not counted, Git reads the file as binary: the commit adds the \
             file"
                .to_owned()
        )
    );
}

#[test]
fn a_changed_file_whose_lines_git_does_not_count_is_named() {
    assert_eq!(
        fault(&change(false, None, Row::Kept)),
        Some(
            "scripts/a.py: lines not counted, Git reads the file as binary: no count shows that \
             the commit adds no more lines than it removes"
                .to_owned()
        )
    );
}

#[test]
fn a_row_file_the_commit_sets_to_the_file_s_count_lifts_each_fault() {
    for (added, counts) in failing() {
        for (held, lines) in [("9\n", 9), ("0\n", 0), ("18446744073709551615\n", u64::MAX)] {
            assert_eq!(
                fault(&change(added, counts, set(held, lines))),
                None,
                "{added} {counts:?} {held:?}"
            );
        }
        assert!(
            fault(&change(added, counts, Row::Kept)).is_some(),
            "{added} {counts:?} fails under a row file the commit keeps"
        );
    }
}

#[test]
fn a_row_file_the_commit_raises_to_the_file_s_count_lifts_each_fault() {
    for (added, counts) in failing() {
        for (before, held, lines) in [
            ("8\n", "9\n", 9),
            ("0\n", "1\n", 1),
            ("18446744073709551614\n", "18446744073709551615\n", u64::MAX),
        ] {
            assert_eq!(
                fault(&change(
                    added,
                    counts,
                    changed(held, lines, earlier(before))
                )),
                None,
                "{added} {counts:?} {before:?} {held:?}"
            );
        }
    }
}

#[test]
fn a_row_file_the_commit_lowers_to_the_file_s_count_lifts_no_fault_and_is_named() {
    for (added, counts) in failing() {
        for (before, count) in [
            ("9\n", 9),
            ("5\n", 5),
            ("4\n", 4),
            ("18446744073709551615\n", u64::MAX),
        ] {
            let named = fault(&change(added, counts, changed("4\n", 4, earlier(before))))
                .expect("the change fails");
            assert!(
                named.ends_with(&format!(
                    "; the row file {ROW} holds 4 at the commit and {count} at its first \
                     parent, and only a row file the commit adds or raises lifts the fault"
                )),
                "{before:?}: {named}"
            );
        }
        assert_eq!(
            fault(&change(added, counts, changed("4\n", 4, earlier("3\n")))),
            None,
            "the same row file over a first parent's count of 3 is raised"
        );
    }
}

#[test]
fn a_row_file_with_no_count_at_the_first_parent_lifts_no_fault_and_is_named() {
    let none = format!(
        "; the row file {ROW} holds 4 at the commit and no count of lines at its first parent, \
         and only a row file the commit adds or raises lifts the fault"
    );
    for (added, counts) in failing() {
        for before in [
            Before::Irregular,
            earlier(""),
            earlier("3"),
            earlier("03\n"),
            earlier("three\n"),
            earlier("3\n\n"),
        ] {
            let named = fault(&change(added, counts, changed("4\n", 4, before.clone())))
                .expect("the change fails");
            assert!(named.ends_with(&none), "{before:?}: {named}");
        }
        assert_eq!(
            fault(&change(added, counts, changed("4\n", 4, Before::Absent))),
            None,
            "the same row file is added where the first parent holds no entry"
        );
    }
}

#[test]
fn a_row_file_the_commit_sets_to_another_count_lifts_no_fault_and_is_named() {
    for (held, count, lines) in [("7\n", 7, 9), ("10\n", 10, 9), ("0\n", 0, 1)] {
        assert_eq!(
            fault(&change(false, Some((2, 1)), set(held, lines))),
            Some(format!(
                "scripts/a.py: +2 -1 lines: the commit adds more lines than it removes; the row file {ROW} holds {count} at the commit and the file {lines} \
                 lines"
            ))
        );
    }
    assert_eq!(
        fault(&change(true, Some((9, 0)), set("8\n", 9))),
        Some(format!(
            "scripts/a.py: +9 -0 lines: the commit adds the file; the row file \
             {ROW} holds 8 at the commit and the file 9 lines"
        ))
    );
}

#[test]
fn a_row_file_of_another_form_lifts_no_fault_and_is_named() {
    for held in [
        "",
        "\n",
        "9",
        "09\n",
        "+9\n",
        " 9\n",
        "9 \n",
        "9\r\n",
        "9\n\n",
        "9\n9\n",
        "nine\n",
        "18446744073709551616\n",
    ] {
        for (added, counts) in failing() {
            let named = fault(&change(added, counts, set(held, 9))).expect("the change fails");
            assert!(
                named.ends_with(&format!(
                    "; the row file {ROW} holds {held:?} at the commit, which is not a count of \
                     lines, decimal digits with no leading zero that fit 64 bits, and one line \
                     feed"
                )),
                "{held:?}: {named}"
            );
        }
    }
}

#[test]
fn a_row_file_or_a_python_path_that_is_no_regular_file_lifts_no_fault_and_is_named() {
    assert_eq!(
        fault(&change(true, Some((1, 0)), Row::Irregular)),
        Some(format!(
            "scripts/a.py: +1 -0 lines: the commit adds the file; the row file \
             {ROW} or the Python file is no regular file at the commit"
        ))
    );
}

#[test]
fn a_path_s_control_characters_and_stray_bytes_are_written_as_escapes() {
    let named = fault(&Change {
        path: b"scripts/a\nb\xff.py".to_vec(),
        added: true,
        counts: Some((1, 0)),
        row: Row::Irregular,
    })
    .expect("the change fails");
    assert_eq!(
        named,
        format!(
            "scripts/a\\nb\\udcff.py: +1 -0 lines: the commit adds the file; the \
             row file {ROWS}scripts/a\\nb\\udcff.py.lines or the Python file is no regular file \
             at the commit"
        )
    );
    assert_eq!(shown(b"a\tb\r\x1b.py"), "a\\tb\\r\\x1b.py");
    assert_eq!(shown("scripts/\u{e9}.py".as_bytes()), "scripts/\u{e9}.py");
}

#[test]
fn a_row_file_stands_under_the_rows_directory_at_the_python_path_with_lines_appended() {
    assert_eq!(row_path(b"scripts/a.py"), ROW.as_bytes());
    assert_eq!(row_path(b"a.py"), format!("{ROWS}a.py.lines").as_bytes());
    assert_eq!(
        row_path(b"x/\xff.py"),
        [ROWS.as_bytes(), b"x/\xff.py.lines"].concat()
    );
}

#[test]
fn a_change_outside_the_exceptions_fails_where_the_same_change_passes_under_them() {
    for (added, removed) in LEVEL {
        let change = change(false, Some((added, removed)), Row::Kept);
        assert_eq!(
            frozen(&change),
            format!("scripts/a.py: +{added} -{removed} lines: {CHANGED}")
        );
        assert_eq!(fault(&change), None, "+{added} -{removed}");
    }
}

#[test]
fn a_change_outside_the_exceptions_is_named_as_an_added_file_or_as_a_changed_one() {
    for counts in [Some((3, 0)), Some((0, 0)), None] {
        let change = change(true, counts, Row::Kept);
        assert_eq!(Some(frozen(&change)), fault(&change), "{counts:?}");
        assert!(frozen(&change).ends_with(": the commit adds the file"));
    }
    assert_eq!(
        frozen(&change(false, Some((2, 1)), Row::Kept)),
        format!("scripts/a.py: +2 -1 lines: {CHANGED}")
    );
    assert_eq!(
        frozen(&change(false, None, Row::Kept)),
        format!("scripts/a.py: lines not counted, Git reads the file as binary: {CHANGED}")
    );
}

#[test]
fn no_row_file_lifts_or_extends_the_fault_of_a_change_outside_the_exceptions() {
    let counts = failing().into_iter().chain([(false, Some((1, 1)))]);
    for (added, counts) in counts {
        let kept = frozen(&change(added, counts, Row::Kept));
        for row in [
            Row::Irregular,
            set("9\n", 9),
            set("x", 9),
            changed("9\n", 9, earlier("8\n")),
            changed("4\n", 4, earlier("9\n")),
        ] {
            assert_eq!(
                frozen(&change(added, counts, row.clone())),
                kept,
                "{added} {counts:?} {row:?}"
            );
        }
    }
    assert_eq!(
        fault(&change(false, Some((2, 1)), set("9\n", 9))),
        None,
        "the same row file lifts the fault of a path the exceptions name"
    );
}
