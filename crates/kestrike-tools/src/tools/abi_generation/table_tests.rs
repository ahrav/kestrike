//! Cases of the reader of the table's four items. Each row names the reader it rejects.

use super::{ITEMS, Item, read};

/// A table's file in the forms of the crate's `abi` target.
const TABLED: &str = r#"//! A table of these cases.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

/// The exported names.
const EXPORTS: [&str; 2] = [
    "kestrike_start",
    "kestrike_version",
];

/// The table of values.
const VALUES: &[Value] = values! {
    KESTRIKE_OK = 0, boundary::OK;
    KESTRIKE_START_CONTAINED = 4,
        boundary::start_error(&StartError::Contained { held: Vec::new() });
    KESTRIKE_CAUSE_CONTAINED = 4;
};

/// The rows no Rust item reads.
const LITERAL: [&str; 1] = ["KESTRIKE_CAUSE_CONTAINED"];

/// The calls' types.
const CALLS: [&str; 2] = [
    "int32_t kestrike_start(const kestrike_config *, kestrike_start_result *)",
    "uint32_t kestrike_version(void)",
];
"#;

/// [`TABLED`] with its one `from` replaced by `to`.
fn swapped(from: &str, to: &str) -> String {
    assert_eq!(TABLED.matches(from).count(), 1, "{from}");
    TABLED.replace(from, to)
}

/// The four items of `text`, which reads as a file.
fn items(text: &str) -> [Item; 4] {
    read(text.as_bytes()).expect("the file reads")
}

/// An item is its tokens from `const` to its `;`, in order, a group by its two brackets.
#[test]
fn an_item_reads_as_its_tokens_in_order() {
    let literal = [
        "const",
        "LITERAL",
        ":",
        "[",
        "&",
        "str",
        ";",
        "1",
        "]",
        "=",
        "[",
        "\"KESTRIKE_CAUSE_CONTAINED\"",
        "]",
        ";",
    ];
    assert_eq!(items(TABLED)[2], Ok(literal.map(str::to_owned).to_vec()));
    let values = items(TABLED)[1].clone().expect("the item reads").join(" ");
    assert_eq!(
        values,
        "const VALUES : & [ Value ] = values ! { KESTRIKE_OK = 0 , boundary :: OK ; \
         KESTRIKE_START_CONTAINED = 4 , boundary :: start_error ( & StartError :: Contained { \
         held : Vec :: new ( ) } ) ; KESTRIKE_CAUSE_CONTAINED = 4 ; } ;"
    );
}

/// A comment, a blank, a doc comment ahead of an item and an item outside the four leave the four
/// items as they were: a reader of the file's bytes, or of an item's lines, tells each apart.
#[test]
fn a_change_of_comments_blanks_and_other_items_leaves_the_four_items() {
    let alike = [
        (
            "    KESTRIKE_OK = 0, boundary::OK;\n",
            "    KESTRIKE_OK = 0,\n        boundary::OK; // zero\n",
        ),
        (
            "    \"kestrike_start\",\n",
            "    /* the start */ \"kestrike_start\" ,\n",
        ),
        (
            "/// The calls' types.",
            "/// The calls' types, as the header spells them.",
        ),
        (
            "#![cfg(all(target_os = \"linux\", target_pointer_width = \"64\"))]",
            "const OTHER: u32 = 7;",
        ),
    ];
    for (from, to) in alike {
        assert_eq!(
            items(&swapped(from, to)),
            items(TABLED),
            "{from:?} to {to:?}"
        );
    }
}

/// A row that changes, changes places, joins or leaves changes its item and no other. The index
/// is the item's in [`ITEMS`]. A reader of one item passes the rows of the three others, and a
/// reader that compares an item's tokens as a set passes the rows that change places.
#[test]
fn a_row_that_changes_moves_joins_or_leaves_changes_its_item_alone() {
    let start = "    KESTRIKE_START_CONTAINED = 4,\n        \
                 boundary::start_error(&StartError::Contained { held: Vec::new() });\n";
    let cause = "    KESTRIKE_CAUSE_CONTAINED = 4;\n";
    let (started, version) = ("    \"kestrike_start\",\n", "    \"kestrike_version\",\n");
    let calls = [
        "    \"int32_t kestrike_start(const kestrike_config *, kestrike_start_result *)\",\n",
        "    \"uint32_t kestrike_version(void)\",\n",
    ];
    let otherwise = [
        // The list of exported names: a name, the order, one more and one fewer.
        (
            version.to_owned(),
            "    \"kestrike_revision\",\n".to_owned(),
            0,
        ),
        (
            format!("{started}{version}"),
            format!("{version}{started}"),
            0,
        ),
        (
            version.to_owned(),
            format!("{version}    \"kestrike_wait\",\n"),
            0,
        ),
        (started.to_owned(), String::new(), 0),
        // The table of values: a number, a name, a reading that joins and one that changes, the
        // order, one more row and one fewer.
        (
            "KESTRIKE_OK = 0,".to_owned(),
            "KESTRIKE_OK = 1,".to_owned(),
            1,
        ),
        (
            "KESTRIKE_OK = 0,".to_owned(),
            "KESTRIKE_FINE = 0,".to_owned(),
            1,
        ),
        (
            cause.to_owned(),
            "    KESTRIKE_CAUSE_CONTAINED = 4, boundary::cause(Refusal::Contained);\n".to_owned(),
            1,
        ),
        (
            "boundary::OK;".to_owned(),
            "boundary::REFUSED;".to_owned(),
            1,
        ),
        (format!("{start}{cause}"), format!("{cause}{start}"), 1),
        (
            cause.to_owned(),
            format!("{cause}    KESTRIKE_TAKEN_GONE = 3;\n"),
            1,
        ),
        (cause.to_owned(), String::new(), 1),
        // The rows no Rust item reads: the one name leaves.
        (
            "[&str; 1] = [\"KESTRIKE_CAUSE_CONTAINED\"]".to_owned(),
            "[&str; 0] = []".to_owned(),
            2,
        ),
        // The calls' types: a type, the order, one more and one fewer.
        (
            "uint32_t kestrike_version".to_owned(),
            "uint64_t kestrike_version".to_owned(),
            3,
        ),
        (calls.concat(), format!("{}{}", calls[1], calls[0]), 3),
        (
            calls[1].to_owned(),
            format!("{}    \"int32_t kestrike_stop(void)\",\n", calls[1]),
            3,
        ),
        (calls[0].to_owned(), String::new(), 3),
    ];
    let was = items(TABLED);
    for (from, to, item) in otherwise {
        let is = items(&swapped(&from, &to));
        for (at, (was, is)) in was.iter().zip(&is).enumerate() {
            assert_eq!(
                was != is,
                at == item,
                "{} from {from:?} to {to:?}",
                ITEMS[at]
            );
        }
    }
}

/// A file that is no text of the reader's is refused whole, with the line where it has one.
#[test]
fn a_file_that_is_no_utf_8_text_with_line_feeds_or_does_not_lex_is_refused() {
    let ends = |line: usize| {
        Err(format!(
            "line {line} holds a carriage return, and its line ends are line feeds alone"
        ))
    };
    assert_eq!(
        read(b"const EXPORTS: [&str; 1] = [\"\xff\"];\n"),
        Err("it is no UTF-8 text".to_owned())
    );
    assert_eq!(read(TABLED.replace('\n', "\r\n").as_bytes()), ends(1));
    let inside = swapped("/// The exported names.", "/// The exported\rnames.");
    assert_eq!(read(inside.as_bytes()), ends(4));
    let open = swapped(
        "];\n\n/// The table of values.",
        "\n\n/// The table of values.",
    );
    let refused = read(open.as_bytes()).expect_err("an open bracket does not lex");
    assert!(refused.starts_with("line "), "{refused}");
    assert!(refused.contains("a token does not lex"), "{refused}");
}

/// An item that the file holds no `const` of, or more than one at any depth, that stands inside a
/// module or under an attribute, or whose rows do not stand in its value, does not read, and the
/// three other items do. A reader that takes the first item of a name reads the rows of the one
/// the build does not use, and one that compares a value's tokens reads `ROWS` at both commits
/// while the rows behind that name change.
#[test]
fn an_item_of_another_form_is_refused_by_name_and_the_others_read() {
    let list = "list of string literals between brackets";
    let rows = "values! { } of rows that each open with a name, = and a whole number";
    let value =
        |line: usize, form: &str| format!("the value of the item at line {line} is no {form}");
    let literal = "const LITERAL: [&str; 1] = [\"KESTRIKE_CAUSE_CONTAINED\"];";
    let named = "= [\"KESTRIKE_CAUSE_CONTAINED\"];";
    let cause = "    KESTRIKE_CAUSE_CONTAINED = 4;\n";
    let braces = "values! {\n    KESTRIKE_OK = 0, boundary::OK;";
    let refused = [
        (
            swapped("const LITERAL:", "const LITERALS:"),
            2,
            "the file holds no item const LITERAL".to_owned(),
        ),
        (
            format!("{TABLED}const LITERAL: [&str; 0] = [];\n"),
            2,
            "the file holds 2 items const LITERAL".to_owned(),
        ),
        (
            format!("{TABLED}mod pins {{\n    const LITERAL: [&str; 0] = [];\n}}\n"),
            2,
            "the file holds 2 items const LITERAL".to_owned(),
        ),
        (
            swapped(literal, &format!("mod rows {{\n    pub {literal}\n}}")),
            2,
            "the item at line 20 stands inside a module or a block".to_owned(),
        ),
        (
            swapped("const LITERAL:", "#[cfg(any())]\nconst LITERAL:"),
            2,
            "the item at line 20 stands under an attribute".to_owned(),
        ),
        (swapped(named, "= OTHER;"), 2, value(19, list)),
        (
            swapped(named, "= include!(\"rows.in\");"),
            2,
            value(19, list),
        ),
        (swapped(named, "= [CAUSE];"), 2, value(19, list)),
        // A doc comment is a token, so one inside a list leaves no list of string literals.
        (
            swapped(
                "    \"kestrike_start\",\n",
                "    /// The start.\n    \"kestrike_start\",\n",
            ),
            0,
            value(5, list),
        ),
        (
            swapped(named, "= [concat!(\"KESTRIKE_\", \"CAUSE\")];"),
            2,
            value(19, list),
        ),
        (swapped("= values! {", "= other! {"), 1, value(11, rows)),
        (
            swapped(braces, "values! {\n    include!(\"rows.in\");"),
            1,
            value(11, rows),
        ),
        (
            swapped("KESTRIKE_OK = 0,", "KESTRIKE_OK ="),
            1,
            value(11, rows),
        ),
        (
            swapped("KESTRIKE_OK = 0,", "KESTRIKE_OK = -1,"),
            1,
            value(11, rows),
        ),
        (
            swapped("KESTRIKE_OK = 0,", "KESTRIKE_OK = 0"),
            1,
            value(11, rows),
        ),
        (
            swapped(cause, "    KESTRIKE_CAUSE_CONTAINED = 4,;\n"),
            1,
            value(11, rows),
        ),
        (
            swapped(cause, "    KESTRIKE_CAUSE_CONTAINED = 4\n"),
            1,
            value(11, rows),
        ),
    ];
    for (text, item, reason) in refused {
        for (at, read) in items(&text).iter().enumerate() {
            match at == item {
                true => assert_eq!(read, &Err(reason.clone()), "{text}"),
                false => assert!(read.is_ok(), "{}: {read:?}\n{text}", ITEMS[at]),
            }
        }
    }
}
