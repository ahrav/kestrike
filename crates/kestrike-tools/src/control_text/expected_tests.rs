//! The rows of [`Reader::expected_panic`]. Each source is the root of a crate `k`, and the answer
//! is what the attributes of the `fn t` the reader selects there say.

use std::ffi::OsStr;
use std::fs;

use super::{ExpectedPanic, Reader};
use crate::paths::tests::Scratch;

/// A checkout whose crate `k` holds `source` as its root.
fn checkout(source: &str) -> Scratch {
    let top = Scratch::new("expected-panic");
    let directory = top.0.join("crates/k/src");
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("lib.rs"), source).unwrap();
    fs::write(
        top.0.join("crates/k/Cargo.toml"),
        "[package]\nname = \"k\"\n",
    )
    .unwrap();
    top
}

fn text(text: &str) -> ExpectedPanic {
    ExpectedPanic::Text(text.to_owned())
}

/// The rows a control of the admission's cases does not hold: each form of the literal, each
/// place a `should_panic` stands at without being an attribute of `t`, and each unreadable form.
#[test]
fn the_expected_text_is_read_from_the_attributes_of_the_selected_fn() {
    use ExpectedPanic::{NoText, Unreadable};
    let two_places = |second: &str| {
        let place = |cfg: &str, expected: &str| {
            format!(
                "#[cfg({cfg})]\n#[should_panic(\n    expected = \"{expected}\"\n)]\n#[test]\nfn t() {{}}\n"
            )
        };
        place("a", "a text") + &place("not(a)", second)
    };
    let (agreeing, differing) = (two_places("a text"), two_places("another text"));
    let rows = [
        (
            "a comma behind the literal",
            "#[should_panic(expected = \"a text\",)]\n#[test]\nfn t() {}\n",
            text("a text"),
        ),
        (
            "a raw string keeps its backslash",
            "#[should_panic(expected = r#\"a \"raw\" \\n text\"#)]\n#[test]\nfn t() {}\n",
            text("a \"raw\" \\n text"),
        ),
        (
            "an empty literal is a text",
            "#[should_panic(expected = \"\")]\n#[test]\nfn t() {}\n",
            text(""),
        ),
        (
            "an attribute over several lines, above the item",
            "#[test]\n#[should_panic(\n    expected = \"a text\"\n)]\nfn t() {}\n",
            text("a text"),
        ),
        (
            "comments between the attributes and at the literal",
            "# [ should_panic ( expected = /* why */ \"a text\" ) ] // above\n/// A doc line.\n\n#[test]\nfn t() {}\n",
            text("a text"),
        ),
        ("two places that agree", agreeing.as_str(), text("a text")),
        ("two places that differ", differing.as_str(), Unreadable),
        (
            "above an attribute that nests brackets",
            "#[should_panic(expected = \"a text\")]\n#[cases([1, [2]])]\n#[test]\nfn t() {}\n",
            text("a text"),
        ),
        (
            "characters outside ASCII above the attribute and in its literal",
            "// é\n#[should_panic(expected = \"naïve ✓\")]\n#[test]\nfn t() {}\n",
            text("naïve ✓"),
        ),
        (
            "a direction mark, white space to the compiler, behind the attribute",
            "#[should_panic(expected = \"a text\")]\u{200e}\n#[test]\nfn t() {}\n",
            text("a text"),
        ),
        (
            "above a qualifier on a line of its own, which ends the run",
            "#[test]\n#[should_panic(expected = \"a text\")]\nconst\nfn t() {}\n",
            NoText,
        ),
        (
            "the word inside a longer word",
            "#[should_panic_free]\n#[test]\nfn t() {}\n",
            NoText,
        ),
        (
            "a tool's path",
            "#[kani::proof]\n#[kani::should_panic]\nfn t() {}\n",
            NoText,
        ),
        (
            "a tool's path under a condition",
            "#[cfg_attr(kani, kani::should_panic)]\n#[test]\nfn t() {}\n",
            NoText,
        ),
        (
            "in a comment above",
            "// #[should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n",
            NoText,
        ),
        (
            "in a string above",
            "#[doc = \"#[should_panic(expected = \\\"a text\\\")]\"]\n#[test]\nfn t() {}\n",
            NoText,
        ),
        (
            "on an item of the body",
            "#[test]\nfn t() {\n    #[should_panic(expected = \"a text\")]\n    fn nested() {}\n}\n",
            NoText,
        ),
        (
            "on the item above",
            "#[should_panic(expected = \"a text\")]\nfn other() {}\n#[test]\nfn t() {}\n",
            NoText,
        ),
        (
            "in an inner attribute of the module, above",
            "#![should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n",
            NoText,
        ),
        (
            "an attribute that a macro reads",
            "#[panics_with(\"a text\")]\n#[test]\nfn t() {}\n",
            NoText,
        ),
        (
            "two definitions of one name",
            "#[should_panic(expected = \"a text\")]\nfn t() {}\n#[should_panic(expected = \"a text\")]\nfn t() { let _ = 1; }\n",
            NoText,
        ),
        (
            "a macro call as the value",
            "#[should_panic(expected = concat!(\"a \", \"text\"))]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "a constant's name as the value",
            "#[should_panic(expected = TEXT)]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "a byte string",
            "#[should_panic(expected = b\"a text\")]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "two literals",
            "#[should_panic(expected = \"a \" \"text\")]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "a literal that does not decode",
            "#[should_panic(expected = \"a \\q text\")]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "the form of a name and a value",
            "#[should_panic = \"a text\"]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "a list with no member",
            "#[should_panic()]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "another member than expected",
            "#[should_panic(message = \"a text\")]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "twice",
            "#[should_panic]\n#[should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "inside cfg_attr",
            "#[cfg_attr(not(miri), should_panic(expected = \"a text\"))]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "in an inner attribute at the head of the body",
            "#[test]\nfn t() {\n    // The compiler reads this as an attribute of `t`.\n    #![should_panic(expected = \"a text\")]\n}\n",
            Unreadable,
        ),
        (
            "in the second inner attribute of the body",
            "#[test]\nfn t() {\n    #![cases([1, [2]])]\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "in an inner attribute whose sign holds a direction mark",
            "#[test]\nfn t() {\n    #\u{200e}![should_panic]\n}\n",
            Unreadable,
        ),
    ];
    for (what, source, expected) in rows {
        let top = checkout(source);
        let read = Reader::new(&top.0).expected_panic("t", OsStr::new("*"));
        assert_eq!(read.unwrap(), expected, "{what}: {source}");
    }
}

/// `#[test]` above an attribute over several lines stands outside the reader's item, so the id
/// names no `#[test]` fn to [`Reader::declares_test`], while the text of the item and the
/// expected text of the attribute above it are read.
#[test]
fn a_several_line_attribute_below_the_test_attribute_leaves_the_item_no_test_fn() {
    let top = checkout(
        "#[test]\n#[should_panic(\n    expected = \"a text\"\n)]\nfn t() {\n    work()\n}\n",
    );
    let mut reader = Reader::new(&top.0);
    let any = OsStr::new("*");
    assert!(!reader.declares_test("t", any).unwrap());
    assert_eq!(
        reader.control_text("t", any).unwrap(),
        "fn t() {\n    work()\n}"
    );
    assert_eq!(reader.expected_panic("t", any).unwrap(), text("a text"));
}
