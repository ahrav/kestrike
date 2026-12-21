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

/// `paired` feeds `pieces` to a reader of `prefix` and of a line whose head is `head`, with a
/// pair of digests behind it, and closes the stream.
fn paired(prefix: &str, head: &str, pieces: &[&str]) -> Found {
    let mut first = First::new(prefix.as_bytes(), Wanted::Pair(head.as_bytes()));
    for piece in pieces {
        first.take(piece.as_bytes());
    }
    first.end()
}

/// Behind a head the line holds a pair of digests to its end: the install's digest or `null`,
/// then the commit's digest, each digest 64 lowercase hexadecimal digits in double quotes, with
/// no space. The head is compared by its bytes. Every other line is another line: one that ends
/// at its head, as a program that states no pair writes it, and each pair that leaves the form
/// by one byte or one member.
#[test]
fn a_pair_of_digests_behind_the_head_is_held_to_its_form_and_the_head_to_its_bytes() {
    let (install, commit) = ("0f".repeat(32), "a5".repeat(32));
    let pair = |install: &str, commit: &str| {
        format!(r#"lab build patches={{"install":{install},"commit":{commit}}}"#)
    };
    let quoted = |digest: &str| format!("\"{digest}\"");
    let (stated, given) = (quoted(&install), quoted(&commit));
    let passing = [
        ("both digests", pair(&stated, &given)),
        ("an install that gave no digest", pair("null", &given)),
        ("one digest in both places", pair(&given, &given)),
    ];
    for (row, line) in passing {
        let whole = format!("{line}\nrefused\n");
        assert_eq!(
            paired("", "lab build patches=", &[&whole]),
            Found::Line,
            "{row}"
        );
        let bytes: Vec<&str> = whole.split_inclusive(|_: char| true).collect();
        assert_eq!(
            paired("", "lab build patches=", &bytes),
            Found::Line,
            "{row}, a byte at a time"
        );
    }
    let whole = pair(&stated, &given);
    let other = [
        ("the head alone", "lab build patches=".to_owned()),
        (
            "the line of a program that states no pair",
            "lab build".to_owned(),
        ),
        (
            "a head that differs by a byte",
            whole.replacen("lab build", "lab-build", 1),
        ),
        (
            "a pattern's byte in the head's place",
            whole.replacen("lab build", "lab.build", 1),
        ),
        (
            "a digest of 63 digits",
            pair(&stated, &quoted(&commit[1..])),
        ),
        (
            "a digest of 65 digits",
            pair(&quoted(&format!("{install}0")), &given),
        ),
        ("an uppercase digit", pair(&stated, &given.to_uppercase())),
        (
            "a digit past f",
            pair(&stated, &given.replacen('a', "g", 1)),
        ),
        ("no digest for the commit", pair(&stated, "null")),
        ("null in quotes", pair("\"null\"", &given)),
        ("a digest with no quotes", pair(&install, &given)),
        (
            "a space behind a colon",
            whole.replacen("\"install\":", "\"install\": ", 1),
        ),
        (
            "a space behind the comma",
            whole.replacen(",\"commit\"", ", \"commit\"", 1),
        ),
        (
            "the commit's digest first",
            format!(r#"lab build patches={{"commit":{given},"install":{stated}}}"#),
        ),
        (
            "another name for a member",
            whole.replacen("\"install\"", "\"installed\"", 1),
        ),
        (
            "the commit's member alone",
            format!(r#"lab build patches={{"commit":{given}}}"#),
        ),
        (
            "the install's member alone",
            format!(r#"lab build patches={{"install":{stated}}}"#),
        ),
        ("a byte behind the pair", format!("{whole} ")),
        ("a carriage return behind the pair", format!("{whole}\r")),
        (
            "a second pair behind the pair",
            format!("{whole}{}", &whole["lab build patches=".len()..]),
        ),
    ];
    for (row, line) in other {
        let line = format!("{line}\n{whole}\n");
        assert_eq!(
            paired("", "lab build patches=", &[&line]),
            Found::Other,
            "{row}"
        );
    }
    assert_eq!(paired("", "lab build patches=", &[]), Found::None);
    let behind = format!("Compiling\n{whole}\n");
    assert_eq!(
        paired("lab", "lab build patches=", &[&behind]),
        Found::Line,
        "a line that does not start with the prefix is passed over"
    );
    assert_eq!(
        found("", "lab build patches=", &[&whole]),
        Found::Other,
        "without the word, the head alone is the line"
    );
}

/// For a pair the reader keeps one byte more than the head and the longest pair, the one of two
/// digests, so a longer line is never the expected one.
#[test]
fn the_reader_of_a_pair_keeps_one_byte_more_than_the_head_and_the_longest_pair() {
    let longest = format!(
        r#"{{"install":"{}","commit":"{}"}}"#,
        "0f".repeat(32),
        "a5".repeat(32)
    );
    let mut first = First::new(b"", Wanted::Pair(b"lab"));
    first.take(&[b'a'; 1 << 20]);
    assert_eq!(first.head.len(), "lab".len() + longest.len() + 1);
    first.take(b"\n");
    assert_eq!(first.end(), Found::Other);
}
