use super::{First, Found, Wanted};

/// `found` feeds `pieces` to a reader of `prefix` and `line` and closes the stream.
fn found(prefix: &str, line: &str, pieces: &[&str]) -> Found {
    let mut first = First::new(prefix.as_bytes(), Wanted::Line(line.as_bytes()));
    for piece in pieces {
        first.take(piece.as_bytes());
    }
    first.end()
}

#[test]
fn the_first_line_that_starts_with_the_prefix_is_compared_whole_and_by_its_bytes() {
    let guard = "error: the guard [refuses] a.c";
    let (long, ahead) = ("y".repeat(4096), "z".repeat(4096));
    let rows: [(&str, &str, &str, &[&str], Found); 16] = [
        (
            "the first line is the line",
            "",
            "lab",
            &["lab\nrefused\n"],
            Found::Line,
        ),
        (
            "another line stands first",
            "",
            "lab",
            &["refused\nlab\n"],
            Found::Other,
        ),
        (
            "the first line holds the line and more",
            "",
            "lab",
            &["lab, serving\n"],
            Found::Other,
        ),
        (
            "the first line is a part of the line",
            "",
            "lab",
            &["la\nlab\n"],
            Found::Other,
        ),
        (
            "an empty line stands first",
            "",
            "lab",
            &["\nlab\n"],
            Found::Other,
        ),
        ("the stream holds no byte", "", "lab", &[], Found::None),
        (
            "a last line with no line feed counts",
            "",
            "lab",
            &["lab"],
            Found::Line,
        ),
        (
            "lines that do not start with the prefix are passed over",
            "error",
            guard,
            &[
                "Compiling\n",
                guard,
                "\n  | ",
                guard,
                "\nerror: could not compile\n",
            ],
            Found::Line,
        ),
        (
            "another error stands ahead of the line",
            "error",
            guard,
            &["error[E0308]: mismatched types\n", guard, "\n"],
            Found::Other,
        ),
        (
            "a line that the line matches as a pattern and not by its bytes",
            "error",
            guard,
            &["error: the guard r abc\n"],
            Found::Other,
        ),
        (
            "no line starts with the prefix",
            "error",
            guard,
            &["warning: unused\n  error\n"],
            Found::None,
        ),
        (
            "a quoted line that holds the line starts with no prefix",
            "error",
            guard,
            &["  | error: the guard [refuses] a.c\n"],
            Found::None,
        ),
        (
            "the line arrives a byte at a time",
            "error",
            "error: x",
            &["e", "r", "r", "o", "r", ":", " ", "x", "\n"],
            Found::Line,
        ),
        (
            "a line longer than the head the reader keeps",
            "error",
            "error: x",
            &["error: x", &long, "\n", "error: x\n"],
            Found::Other,
        ),
        (
            "a long line ahead of the line",
            "error",
            "error: x",
            &[&ahead, "\nerror: x\n"],
            Found::Line,
        ),
        (
            "the line does not start with the prefix",
            "error",
            "lab",
            &["lab\n"],
            Found::None,
        ),
    ];
    for (row, prefix, line, pieces, expected) in rows {
        assert_eq!(found(prefix, line, pieces), expected, "{row}");
    }
}

#[test]
fn the_reader_keeps_one_byte_more_than_the_longer_of_the_prefix_and_the_line() {
    let mut first = First::new(b"error", Wanted::Line(b"error: x"));
    first.take(&[b'a'; 1 << 20]);
    assert_eq!(first.head.len(), 9);
    assert!(first.head.capacity() <= 64, "{}", first.head.capacity());
    first.take(b"\n");
    assert!(first.head.is_empty());
    assert_eq!(first.end(), Found::None);
}
