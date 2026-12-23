use super::{First, Found, Wanted};

/// `found` feeds `pieces` to a reader of `prefix` and of the `wanted` line and closes the
/// stream.
fn found(prefix: &str, wanted: Wanted<'_>, pieces: &[&str]) -> Found {
    let mut first = First::new(prefix.as_bytes(), wanted);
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
        let wanted = Wanted::Line(line.as_bytes());
        assert_eq!(found(prefix, wanted, pieces), expected, "{row}");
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

/// The opening of the lines the pair's cases feed.
const OPENING: &str = "lab build patches=";

/// Behind its opening the line holds a pair of digests to its end: the install's digest or
/// `null`, then the commit's digest, each digest 64 lowercase hexadecimal digits in double
/// quotes, with no space. The opening is compared by its bytes. Every other line is another
/// line: one that ends at its opening, as a program that states no pair writes it, a byte
/// between the opening and the pair, and each pair that leaves the form by one byte or one
/// member. Each defect of a digest is stated once in the install's place and once in the
/// commit's, so a form that held one place alone to a digest fails on a row of the other, and
/// once more in the commit's place behind `null` in the install's, beside the rows of a pair
/// that opens with `null`: a form that held the commit, or the line's end, behind a digest
/// alone fails on those.
#[test]
fn a_pair_of_digests_behind_the_opening_is_held_to_its_form_and_the_opening_to_its_bytes() {
    let wanted = Wanted::Pair(OPENING.as_bytes());
    let (install, commit) = ("0f".repeat(32), "a5".repeat(32));
    let every = "0123456789abcdef".repeat(4);
    let pair = |install: &str, commit: &str| {
        format!(r#"{OPENING}{{"install":{install},"commit":{commit}}}"#)
    };
    let quoted = |digest: &str| format!("\"{digest}\"");
    let (stated, given) = (quoted(&install), quoted(&commit));
    let passing = [
        ("both digests", pair(&stated, &given)),
        ("`null` in the install's place", pair("null", &given)),
        (
            "each of the sixteen digits in both places",
            pair(&quoted(&every), &quoted(&every)),
        ),
    ];
    for (row, line) in passing {
        let whole = format!("{line}\nrefused\n");
        assert_eq!(found("", wanted, &[&whole]), Found::Line, "{row}");
        let bytes: Vec<&str> = whole.split_inclusive(|_: char| true).collect();
        assert_eq!(
            found("", wanted, &bytes),
            Found::Line,
            "{row}, a byte at a time"
        );
    }
    let whole = pair(&stated, &given);
    let defects = [
        ("a digest of 63 digits", quoted(&commit[1..])),
        ("a digest of 65 digits", quoted(&format!("{commit}0"))),
        ("uppercase digits", given.to_uppercase()),
        ("a digit past f", given.replacen('a', "g", 1)),
        ("a digest with no quotes", commit.clone()),
        ("null in quotes", "\"null\"".to_owned()),
    ];
    for (row, digest) in &defects {
        let places = [
            ("the install's place", pair(digest, &given)),
            ("the commit's place", pair(&stated, digest)),
            (
                "the commit's place behind `null` in the install's",
                pair("null", digest),
            ),
        ];
        for (place, line) in places {
            let line = format!("{line}\n{whole}\n");
            assert_eq!(
                found("", wanted, &[&line]),
                Found::Other,
                "{row} in {place}"
            );
        }
    }
    let other = [
        ("the opening alone", OPENING.to_owned()),
        (
            "the line of a program that states no pair",
            "lab build".to_owned(),
        ),
        (
            "an opening that differs by a byte",
            whole.replacen("lab build", "lab-build", 1),
        ),
        (
            "a byte between the opening and the pair",
            whole.replacen("patches={", "patches=x{", 1),
        ),
        ("no digest for the commit", pair(&stated, "null")),
        (
            "no digest for the commit behind `null` for the install",
            pair("null", "null"),
        ),
        (
            "the install's member alone, `null`",
            format!(r#"{OPENING}{{"install":null}}"#),
        ),
        (
            "a byte behind the pair of `null` and a digest",
            format!("{} ", pair("null", &given)),
        ),
        (
            "a space behind the install's colon",
            whole.replacen("\"install\":", "\"install\": ", 1),
        ),
        (
            "a space behind the commit's colon",
            whole.replacen("\"commit\":", "\"commit\": ", 1),
        ),
        (
            "a space behind the comma",
            whole.replacen(",\"commit\"", ", \"commit\"", 1),
        ),
        (
            "the commit's digest first",
            format!(r#"{OPENING}{{"commit":{given},"install":{stated}}}"#),
        ),
        (
            "another name for a member",
            whole.replacen("\"install\"", "\"installed\"", 1),
        ),
        (
            "the commit's member alone",
            format!(r#"{OPENING}{{"commit":{given}}}"#),
        ),
        (
            "the install's member alone",
            format!(r#"{OPENING}{{"install":{stated}}}"#),
        ),
        ("a byte behind the pair", format!("{whole} ")),
        ("a carriage return behind the pair", format!("{whole}\r")),
        (
            "a second pair behind the pair",
            format!("{whole}{}", &whole[OPENING.len()..]),
        ),
    ];
    for (row, line) in other {
        let line = format!("{line}\n{whole}\n");
        assert_eq!(found("", wanted, &[&line]), Found::Other, "{row}");
    }
    assert_eq!(found("", wanted, &[]), Found::None);
    let behind = format!("Compiling\n{whole}\n");
    assert_eq!(
        found("lab", wanted, &[&behind]),
        Found::Line,
        "a line that does not start with the prefix is passed over"
    );
    assert_eq!(
        found("", Wanted::Pair(b"lab.build patches="), &[&whole]),
        Found::Other,
        "an opening that the line matches as a pattern and not by its bytes"
    );
    assert_eq!(
        found("", Wanted::Line(OPENING.as_bytes()), &[&whole]),
        Found::Other,
        "without the word, the opening alone is the line"
    );
}

/// For a pair the reader keeps one byte more than the opening and the longest pair, the one of
/// two digests, so a longer line is never the expected one.
#[test]
fn the_reader_of_a_pair_keeps_one_byte_more_than_the_opening_and_the_longest_pair() {
    let longest = format!(
        r#"{{"install":"{}","commit":"{}"}}"#,
        "0f".repeat(32),
        "a5".repeat(32)
    );
    let mut first = First::new(b"", Wanted::Pair(OPENING.as_bytes()));
    first.take(&[b'a'; 1 << 20]);
    assert_eq!(first.head.len(), OPENING.len() + longest.len() + 1);
    first.take(b"\n");
    assert_eq!(first.end(), Found::Other);
}
