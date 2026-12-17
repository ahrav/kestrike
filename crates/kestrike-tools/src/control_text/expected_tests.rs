//! The rows and cases of [`Reader::expected_panic`]. Each row's source is the root of a crate
//! `k`, and its answer is what the attributes of the `fn t` the reader selects there say. The
//! cases of the scope, the crate and the module that hold the item plant crates and roots of
//! their own, and the last two cases hold the premise of the read on a carriage return in this
//! checkout's own sources.

use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path};

use super::{ExpectedPanic, Reader};
use crate::paths::tests::Scratch;

/// A checkout that holds each of `files`, a path of plain names below `crates` and its text.
///
/// # Panics
///
/// `checkout` panics ahead of its first write where a path holds a root, a prefix or a `..`, so
/// it writes no file outside the checkout.
fn checkout(files: &[(&str, &str)]) -> Scratch {
    for (path, _) in files {
        let mut parts = Path::new(path).components();
        let plain = parts.all(|part| matches!(part, Component::Normal(_)));
        assert!(plain, "{path} is no path of plain names below `crates`");
    }
    let top = Scratch::new("expected-panic");
    for (path, text) in files {
        let path = top.0.join("crates").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
    }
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
    let place = |cfg: &str, expected: &str| {
        format!(
            "#[cfg({cfg})]\n#[should_panic(\n    expected = \"{expected}\"\n)]\n#[test]\nfn t() {{}}\n"
        )
    };
    let agreeing = place("a", "a text") + &place("not(a)", "a text");
    let differing = place("a", "a text") + &place("not(a)", "another text");
    let third_differs = agreeing.clone() + &place("b", "another text");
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
            "three places, the last of which differs",
            third_differs.as_str(),
            Unreadable,
        ),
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
            "a direction mark between two tokens of the attribute",
            "#[should_panic(expected\u{200e}= \"a text\")]\n#[test]\nfn t() {}\n",
            text("a text"),
        ),
        (
            "a direction mark between the sign of the attribute and its list",
            "#\u{200e}[should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n",
            text("a text"),
        ),
        (
            "the other direction mark ahead of the literal",
            "#[should_panic(expected =\u{200f}\"a text\")]\n#[test]\nfn t() {}\n",
            text("a text"),
        ),
        (
            "a separator that is no white space to the compiler, between two tokens",
            "#[should_panic(expected\u{1c}= \"a text\")]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "a space that is no white space to the compiler, between two tokens",
            "#[should_panic(expected\u{a0}= \"a text\")]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "above `const` on a line of its own, which ends the run",
            "#[test]\n#[should_panic(expected = \"a text\")]\nconst\nfn t() {}\n",
            NoText,
        ),
        (
            "above `pub` on a line of its own, which belongs to the header",
            "#[should_panic(expected = \"a text\")]\n#[test]\npub\nfn t() {}\n",
            text("a text"),
        ),
        (
            "the word inside a longer word",
            "#[should_panic_free]\n#[test]\nfn t() {}\n",
            NoText,
        ),
        (
            "the word at the end of a longer word",
            "#[my_should_panic]\n#[test]\nfn t() {}\n",
            NoText,
        ),
        (
            "a path that starts with the word",
            "#[should_panic::x]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "the word alone as a raw identifier",
            "#[r#should_panic]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "a tool's path with white space behind its separator",
            "#[kani::proof]\n#[kani:: should_panic]\nfn t() {}\n",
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
            "a tool's path whose last name is a raw identifier",
            "#[kani::proof]\n#[kani::r#should_panic]\nfn t() {}\n",
            NoText,
        ),
        (
            "a tool's path under a condition, its last name a raw identifier",
            "#[cfg_attr(kani, kani::r#should_panic)]\n#[test]\nfn t() {}\n",
            NoText,
        ),
        (
            "a tool's path with a raw last name in an inner attribute of the body",
            "#[test]\nfn t() {\n    #![kani::r#should_panic]\n}\n",
            NoText,
        ),
        (
            "a longer identifier that a combining mark ends",
            "#[cfg(should_panic\u{301})]\n#[test]\nfn t() {}\n",
            NoText,
        ),
        (
            "the word as an option of a condition, which the read does not tell from an attribute",
            "#[cfg(not(should_panic))]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "the word as the input of a macro in another attribute's value",
            "#[doc = stringify!(should_panic)]\n#[test]\nfn t() {}\n",
            Unreadable,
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
            "behind the interpreter line that opens the file, which the compiler discards",
            "#!/usr/bin/env tool #[should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n",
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
            "a second literal behind the comma",
            "#[should_panic(expected = \"a text\", \"more\")]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "a char literal behind the comma",
            "#[should_panic(expected = \"a text\", 'm')]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "one literal, behind the comma and outside the value's place",
            "#[should_panic(expected = , \"a text\")]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "a literal beside the bare word",
            "#[should_panic \"a text\"]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "above a literal, which ends the run as other code does",
            "#[should_panic(expected = \"a text\")]\n\"between\"\n#[test]\nfn t() {}\n",
            NoText,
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
            "#[test]\nfn t() {\n    #\u{200f}![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "in an inner attribute with white space ahead of its list",
            "#[test]\nfn t() {\n    #! [should_panic]\n}\n",
            Unreadable,
        ),
        (
            "in an inner attribute of a body that opens behind a block of the signature",
            "#[test]\nfn t() where [(); { 1 }]: Sized {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "no attribute, on a function whose signature holds a block",
            "#[test]\nfn t() where [(); { 1 }]: Sized {}\n",
            NoText,
        ),
        (
            "in an inner attribute of a body behind a const argument of the return type",
            "#[test]\nfn t() -> Result<(), Fault<{ 1 }>> {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "in an inner attribute of a body behind an arrow inside a type's list",
            "#[test]\nfn t() where Holder<fn() -> u8, { 1 }>: Sized {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "in an inner attribute of a body behind a macro's input",
            "#[test]\nfn t() -> unit! { u8 } {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "in an inner attribute of a body behind the never type",
            "#[test]\nfn t() -> ! {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
    ];
    let any = OsStr::new("*");
    for (what, source, expected) in rows {
        let top = checkout(&[("k/src/lib.rs", source)]);
        let mut reader = Reader::new(&top.0);
        // The expected text is the id's first read here; the admission reads the text first.
        let read = reader.expected_panic("t", any).unwrap();
        assert_eq!(read, expected, "{what}: {source}");
        // Every row but one selects `t`, so its answer is read from the attributes of `t`.
        let selected = !reader.control_text("t", any).unwrap().is_empty();
        assert_eq!(selected, what != "two definitions of one name", "{what}");
    }
}

/// The reader reads a definition in the scope that holds it. Under `*` the crate `a` stands
/// ahead of `k` and defines no `t`, so the item stands in the second scope. A crate whose
/// library root and binary root hold the item under differing attributes holds it at two
/// scopes, and those two places make the expected text unreadable.
#[test]
fn the_text_and_the_expected_text_are_read_in_the_scope_that_holds_the_item() {
    let item = |expected: &str| {
        format!("#[should_panic(\n    expected = \"{expected}\"\n)]\n#[test]\nfn t() {{}}\n")
    };
    let (first, second) = (item("a text"), item("another text"));
    let any = OsStr::new("*");
    let top = checkout(&[
        ("a/src/lib.rs", "fn other() {}\n"),
        ("k/src/lib.rs", &first),
    ]);
    let mut reader = Reader::new(&top.0);
    assert_eq!(reader.control_text("t", any).unwrap(), "#[test]\nfn t() {}");
    assert_eq!(reader.expected_panic("t", any).unwrap(), text("a text"));
    let top = checkout(&[("k/src/lib.rs", &first), ("k/src/main.rs", &second)]);
    let mut reader = Reader::new(&top.0);
    assert_eq!(reader.control_text("t", any).unwrap(), "#[test]\nfn t() {}");
    assert_eq!(
        reader.expected_panic("t", any).unwrap(),
        ExpectedPanic::Unreadable
    );
}

/// The expected text is read in the crate and in the module that the id names, as the control's
/// text is. The crates `j` and `k` each define `m::t` and `n::t`, every one under a text of its
/// own. A crate's name gives that crate's text of the module the id names, and no function of
/// the same last name in another module or crate is read. Under `*` the id has no one
/// definition, so it has no text and no expected text.
#[test]
fn the_expected_text_is_read_in_the_crate_and_the_module_the_id_names() {
    let library = |krate: &str| {
        let module = |name: &str| {
            format!(
                "mod {name} {{\n    #[test]\n    #[should_panic(expected = \"{name} of {krate}\")]\n    fn t() {{}}\n}}\n"
            )
        };
        module("m") + &module("n")
    };
    let top = checkout(&[
        ("j/src/lib.rs", &library("j")),
        ("k/src/lib.rs", &library("k")),
    ]);
    let mut reader = Reader::new(&top.0);
    for (id, krate, expected) in [
        ("m::t", "j", "m of j"),
        ("m::t", "k", "m of k"),
        ("n::t", "k", "n of k"),
    ] {
        let read = reader.expected_panic(id, OsStr::new(krate)).unwrap();
        assert_eq!(read, text(expected), "{id} in {krate}");
    }
    let any = OsStr::new("*");
    assert_eq!(
        reader.expected_panic("m::t", any).unwrap(),
        ExpectedPanic::NoText
    );
    assert_eq!(reader.control_text("m::t", any).unwrap(), "");
}

/// `#[test]` above an attribute over several lines stands outside the reader's item, so the id
/// names no `#[test]` fn to [`Reader::declares_test`], while the text of the item and the
/// expected text of the attribute above it are read.
#[test]
fn a_several_line_attribute_below_the_test_attribute_leaves_the_item_no_test_fn() {
    let top = checkout(&[(
        "k/src/lib.rs",
        "#[test]\n#[should_panic(\n    expected = \"a text\"\n)]\nfn t() {\n    work()\n}\n",
    )]);
    let mut reader = Reader::new(&top.0);
    let any = OsStr::new("*");
    assert!(!reader.declares_test("t", any).unwrap());
    assert_eq!(
        reader.control_text("t", any).unwrap(),
        "fn t() {\n    work()\n}"
    );
    assert_eq!(reader.expected_panic("t", any).unwrap(), text("a text"));
}

/// The offset of the first carriage return of `bytes` that no line feed follows.
fn lone_return(bytes: &[u8]) -> Option<usize> {
    (0..bytes.len()).find(|&at| bytes[at] == b'\r' && bytes.get(at + 1) != Some(&b'\n'))
}

/// The count of the `.rs` files below `directory`, and each of them that holds a carriage
/// return with no line feed behind it, as its path below `directory` and the offset of the
/// first such byte, in the paths' order. A link to a file is read, and a link to a directory is
/// not entered, since its files are read where they stand.
fn lone_returns(directory: &Path) -> (usize, Vec<String>) {
    let mut pending = vec![directory.to_owned()];
    let (mut read, mut held) = (0, Vec::new());
    while let Some(listed) = pending.pop() {
        for entry in fs::read_dir(&listed).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if !path.is_symlink() {
                    pending.push(path);
                }
            } else if path.extension() == Some(OsStr::new("rs")) && path.is_file() {
                read += 1;
                if let Some(offset) = lone_return(&fs::read(&path).unwrap()) {
                    let below = path.strip_prefix(directory).unwrap();
                    held.push(format!("{}: byte {offset}", below.display()));
                }
            }
        }
    }
    held.sort();
    (read, held)
}

/// The read takes the text of a root and of a module file as the reader holds it, where a
/// carriage return with no line feed behind it stands as a line feed. The compiler ends no line
/// comment at such a byte, so behind one the two would part: the reader's text would show the
/// comment's tail as code, a `should_panic` spelled there as an attribute, and a comment between
/// an attribute and its `fn` as the end of the run. The read rests on what this case holds: no
/// Rust source below `crates` of this checkout, the directory that every root and every module
/// file of the workspace's crates is read from, holds such a byte.
#[test]
fn no_rust_source_of_the_workspace_s_crates_holds_a_lone_carriage_return() {
    let crates = super::recorded_tests::checkout().join("crates");
    let (read, held) = lone_returns(&crates);
    assert!(read > 0, "no source was read below {}", crates.display());
    assert_eq!(held, [] as [String; 0]);
}

/// The judgment of the case above names a real byte with its file and its offset: one that a
/// line comment runs through, and one that ends a file. A carriage return ahead of a line feed
/// is no such byte, and a file that is no Rust source is not read.
#[test]
fn a_lone_carriage_return_of_a_rust_source_is_named_with_its_file_and_offset() {
    let top = Scratch::new("lone-return");
    let source = top.0.join("k/src");
    fs::create_dir_all(&source).unwrap();
    let commented = "// a note\r#[should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n";
    for (name, text) in [
        ("lib.rs", commented),
        ("paired.rs", "// a note\r\nfn t() {}\r\n"),
        ("last.rs", "fn t() {}\r"),
        ("notes.txt", "a note\r"),
    ] {
        fs::write(source.join(name), text).unwrap();
    }
    let held = ["k/src/last.rs: byte 9", "k/src/lib.rs: byte 9"].map(str::to_owned);
    assert_eq!(lone_returns(&top.0), (3, held.to_vec()));
}
