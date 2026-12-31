//! The rows and cases of [`Reader::expected_panic_in`]. Each row's source is the root of a crate
//! `k`, and its answer is what the attributes of the `fn t` the reader selects there say. A
//! row in which the reader selects none, as where `t` stands in a macro's input or behind an
//! attribute in a form that the reader does not take whole, is read by
//! [`expected_panic`] for the item of `t`; the
//! row of two definitions of one name has no such item, and its answer is no text for that. The
//! rows of a module stand behind them, each with the files of its crate and the id it reads. One
//! case plants two crates of its own, and one holds the rows of [`Reader::own_text_in`].

use std::ffi::OsStr;
use std::ops::Range;
use std::path::Path;

use super::expected::{expected_panic, own_text};
use super::items::{attribute_run, placed_header};
use super::walk::constant_gate;
use super::walk_tests::planted;
use super::{ExpectedPanic, Reader, Start, lexed};
use crate::paths::tests::Scratch;
use crate::production_text::closing;
use crate::rust_text;

/// A checkout that holds each of `files`, a path below `crates` and its text.
fn checkout(files: &[(&str, &str)]) -> Scratch {
    let paths: Vec<String> = files
        .iter()
        .map(|(path, _)| format!("crates/{path}"))
        .collect();
    let texts = paths.iter().zip(files);
    let files: Vec<(&str, &str)> = texts.map(|(path, (_, text))| (&**path, *text)).collect();
    planted("expected-panic", &files)
}

fn text(text: &str) -> ExpectedPanic {
    ExpectedPanic::Text(text.to_owned())
}

/// The expected text that `reader` gives for `id` from the library's root of `krate`.
fn read(reader: &mut Reader<'_>, id: &str, krate: &str) -> ExpectedPanic {
    let (krate, gate) = (OsStr::new(krate), &mut constant_gate);
    let read = reader.expected_panic_in(id, krate, Start::Library, "", gate);
    read.unwrap()
}

/// Whether `reader` selects a function for `id` from the library's root of the crate `k`.
fn selects(reader: &mut Reader<'_>, id: &str) -> bool {
    let text = reader.control_text_from(id, OsStr::new("k"), Start::Library);
    !text.unwrap().is_empty()
}

/// The item of the one `fn t` that `code`, the masked code of `source`, shows, from its run of
/// one-line attributes through the first block behind its header, wherever it stands: a macro's
/// input holds a function that no lookup selects.
fn item(source: &str, code: &str) -> Option<Range<usize>> {
    let mut found = Vec::new();
    let mut ended = 0;
    for start in std::iter::once(0).chain(code.match_indices('\n').map(|(at, _)| at + 1)) {
        let header = start + attribute_run(&code[start..]);
        if start >= ended
            && let Some((named, Some(listed))) = placed_header(source, code, header)
            && listed == "t"
        {
            found.push((start, named));
            ended = named;
        }
    }
    let [(start, named)] = found[..] else {
        return None;
    };
    let open = named + code[named..].find('{')?;
    Some(start..closing(code, open)?)
}

/// The rows a control of the admission's cases does not hold: each form of the literal, each
/// place a `should_panic` stands at without being an attribute of `t`, and each unreadable form.
#[test]
fn the_expected_text_is_read_from_the_attributes_of_the_selected_fn() {
    use ExpectedPanic::{NoText, Unreadable};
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
            "attributes of the item's run that tabs indent",
            "\t#[should_panic(expected = \"a text\")]\n\t#[test]\n\tfn t() {}\n",
            text("a text"),
        ),
        (
            "comments between the attributes and at the literal",
            "# [ should_panic ( expected = /* why */ \"a text\" ) ] // above\n/// A doc line.\n\n#[test]\nfn t() {}\n",
            text("a text"),
        ),
        (
            "below a block comment that closes on the line of the function's header",
            "#[test]\n#[should_panic(expected = \"a text\")]\n/* a note\n*/ fn t() {}\n",
            text("a text"),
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
            "above a space that is no white space to the compiler, which ends the run",
            "#[should_panic(expected = \"a text\")]\u{a0}\n#[test]\nfn t() {}\n",
            NoText,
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
            "the word at the end of a longer word, behind a letter outside ASCII",
            "#[\u{e9}should_panic]\n#[test]\nfn t() {}\n",
            NoText,
        ),
        (
            "the word alone behind a longer word that holds it, in one attribute",
            "#[cfg_attr(should_panic_free, should_panic)]\n#[test]\nfn t() {}\n",
            Unreadable,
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
        // A row that plants a proof attribute parts it into two literals, behind the tool's name.
        // The census of the Kani subject list reads each tracked source as text, a string
        // literal included: it takes a file as a harness file by one line that spells the
        // attribute through the last word of its path, the closing bracket or not, and refuses
        // a file where a line spells the tool's name, the separator and that word with spaces
        // or tabs alone between them. This file holds no harness and no such line.
        (
            "a tool's path with white space behind its separator",
            concat!("#[kani", "::proof]\n#[kani:: should_panic]\nfn t() {}\n"),
            NoText,
        ),
        (
            "a tool's path",
            concat!("#[kani", "::proof]\n#[kani::should_panic]\nfn t() {}\n"),
            NoText,
        ),
        (
            "a tool's path under a condition",
            "#[cfg_attr(kani, kani::should_panic)]\n#[test]\nfn t() {}\n",
            NoText,
        ),
        (
            "a tool's path whose last name is a raw identifier",
            concat!("#[kani", "::proof]\n#[kani::r#should_panic]\nfn t() {}\n"),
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
            "below an interpreter line that opens a comment, which the compiler discards with it",
            "#!/usr/bin/env tool /*\n#[should_panic(expected = \"a text\")]\n// */\n#[test]\nfn t() {}\n",
            text("a text"),
        ),
        (
            "below a comment that ends a literal of the interpreter line and spells another attribute",
            "#!/usr/bin/env tool \"\n// \" #[x]\n#[should_panic(expected = \"real\")]\n#[test]\nfn t() {}\n",
            text("real"),
        ),
        (
            "below a comment that ends a literal of the interpreter line and spells another text",
            "#!/usr/bin/env tool \"\n// \" #[should_panic(expected = \"fake\")]\n#[should_panic(expected = \"real\")]\n#[test]\nfn t() {}\n",
            text("real"),
        ),
        (
            "below `pub` on a line of its own in what a mask of the interpreter line reads as a comment",
            "#!/usr/bin/env tool /*\n#[should_panic(expected = \"a text\")]\n#[test]\npub // */\nfn t() {}\n",
            text("a text"),
        ),
        (
            "behind the end of a comment of the interpreter line, on a line the compiler reads as a comment, above a function under a text",
            "#!/usr/bin/env tool \"\n// \" /*\n#[should_panic(expected = \"other\")]\n#[test]\n// */ fn t() {}\nfn u() {}\n",
            NoText,
        ),
        (
            "behind the end of a literal of the interpreter line, on a line the compiler reads as a comment",
            "#!/usr/bin/env tool \"\n// \" fn t() {}\n",
            NoText,
        ),
        (
            "below a comment that ends a literal of the interpreter line and spells `pub`",
            "#!/usr/bin/env tool \"\n// \" pub /*\n#[test]\n#[should_panic(expected = \"real\")]\n// */\nfn t() {}\n",
            text("real"),
        ),
        (
            "below a qualifier whose close alone stands outside such a comment",
            "#!/usr/bin/env tool /*\n#[should_panic(expected = \"a text\")]\n#[test]\npub(crate // */\n)\nfn t() {}\n",
            text("a text"),
        ),
        (
            "below a qualifier whose opening alone stands in such a comment",
            "#!/usr/bin/env tool /*\n#[should_panic(expected = \"a text\")]\n#[test]\npub( // */\ncrate)\nfn t() {}\n",
            text("a text"),
        ),
        (
            "below a qualifier behind a comment that ends such a literal",
            "#!/usr/bin/env tool \"\n#[should_panic(expected = \"a text\")]\n#[test]\n/* \" s(); */ pub\nfn t() {}\n",
            text("a text"),
        ),
        (
            "below an interpreter line and other code",
            "#!/usr/bin/env tool\nuse a::b;\n#[should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n",
            text("a text"),
        ),
        (
            "below a module in what a mask of the interpreter line reads as a comment",
            "#!/usr/bin/env tool /*\nmod hidden {}\n// */\nconst SEP: () = ();\n#[should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n",
            text("a text"),
        ),
        (
            "below a function of another name on a line the compiler reads as a comment",
            "#!/usr/bin/env tool \"\n// \" fn u() {}\n#[should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n",
            text("a text"),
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
            "in an inner attribute of the body, below an outer attribute that names a text",
            "#[test]\n#[should_panic(expected = \"a text\")]\nfn t() {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "in an inner attribute of the body under a condition",
            "#[test]\nfn t() {\n    #![cfg_attr(all(), should_panic)]\n}\n",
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
            "in an inner attribute of the function behind a declaration that ends with no body",
            "#[test]\nfn t() where [(); { 1 }]: Sized;\nfn other() {\n    #![should_panic]\n}\n",
            NoText,
        ),
        (
            "in an inner attribute of the function behind a declaration that a macro's brace ends",
            "decl! {\n    #[test]\n    fn t()\n}\nfn other() {\n    #![should_panic]\n}\n",
            NoText,
        ),
        (
            "in an inner attribute of a block behind a declaration that a parenthesis ends",
            "decl! {\n    (\n        #[test]\n        fn t()\n    ) other {\n        #![should_panic]\n    }\n}\n",
            NoText,
        ),
        (
            "in an inner attribute of a block behind a declaration that a bracket ends",
            "decl! {\n    [\n        #[test]\n        fn t()\n    ] other {\n        #![should_panic]\n    }\n}\n",
            NoText,
        ),
        (
            "above a declaration of a macro's input that a comma ends, ahead of a function with the word in an inner attribute",
            "decl! {\n    #[should_panic(expected = \"own\")]\n    #[test]\n    fn t(),\n    fn other() {\n        #![should_panic]\n    }\n}\n",
            text("own"),
        ),
        (
            "in an inner attribute of the next function of a macro's input behind a declaration that a comma ends",
            "decl! {\n    #[test]\n    fn t(),\n    fn other() {\n        #![should_panic]\n    }\n}\n",
            NoText,
        ),
        (
            "in an inner attribute of the next function of a macro's input behind a declaration that nothing ends",
            "decl! {\n    #[test]\n    fn t()\n    fn other() {\n        #![should_panic]\n    }\n}\n",
            NoText,
        ),
        (
            "above a declaration of a macro's input that a comma ends, ahead of a module with the word in an inner attribute",
            "decl! {\n    #[should_panic(expected = \"own\")]\n    #[test]\n    fn t(),\n    mod m {\n        #![should_panic]\n    }\n}\n",
            text("own"),
        ),
        (
            "in an inner attribute of a body behind a `where` clause that holds a comma",
            "#[test]\nfn t<A, B>()\nwhere\n    A: Copy,\n    B: Copy,\n{\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "above a declaration that a comma ends behind its `where` clause, ahead of a module with the word in an inner attribute",
            "decl! {\n    #[should_panic(expected = \"own\")]\n    #[test]\n    fn t() where u8: Copy,\n    mod m {\n        #![should_panic(expected = \"other\")]\n    }\n}\n",
            text("own"),
        ),
        (
            "above such a declaration, ahead of an `impl` whose header holds a `::` and a `:` inside its `<..>`, which make no bound",
            "decl! {\n    #[should_panic(expected = \"own\")]\n    #[test]\n    fn t() where u8: Copy,\n    impl<T: Copy> a::B<T> {\n        #![should_panic]\n    }\n}\n",
            text("own"),
        ),
        (
            "above such a declaration, ahead of a block whose head holds a `:` inside parentheses, which makes no bound",
            "decl! {\n    #[should_panic(expected = \"own\")]\n    #[test]\n    fn t() where u8: Copy,\n    on(x: u8) {\n        #![should_panic]\n    }\n}\n",
            text("own"),
        ),
        (
            "above such a declaration, ahead of a second comma with a bound behind it",
            "decl! {\n    #[should_panic(expected = \"own\")]\n    #[test]\n    fn t() where u8: Copy,\n    a,\n    b: Copy {\n        #![should_panic]\n    }\n}\n",
            text("own"),
        ),
        (
            "above a declaration that a macro's brace ends, ahead of a function with the word in an inner attribute",
            "decl! {\n    #[should_panic(expected = \"own\")]\n    #[test]\n    fn t()\n}\nfn other() {\n    #![should_panic]\n}\n",
            text("own"),
        ),
        (
            "above a declaration that a `;` ends, ahead of a module with the word in an inner attribute",
            "decl! {\n    #[should_panic(expected = \"own\")]\n    #[test]\n    fn t();\n    mod m {\n        #![should_panic]\n    }\n}\n",
            text("own"),
        ),
        (
            "above a declaration that a macro's brace ends, ahead of a module with the word in an inner attribute",
            "decl! {\n    #[should_panic(expected = \"own\")]\n    #[test]\n    fn t()\n}\nmod m {\n    #![should_panic]\n}\n",
            text("own"),
        ),
        (
            "in an inner attribute of a body that a macro forwards from behind a literal whose suffix spells `fn`",
            "macro_rules! row {\n    (#[test] fn $name:ident() $lit:tt $tag:tt $body:tt) => {\n        #[test]\n        fn $name() $body\n    };\n}\nrow! {\n    #[test]\n    fn t() \"\"fn tag {\n        #![should_panic(expected = \"real\")]\n        let _ = \"guard\";\n        panic!(\"real\");\n    }\n}\n",
            Unreadable,
        ),
        (
            "in an inner attribute of a body behind a repetition of a macro's rule whose separator is a comma",
            "macro_rules! make {\n    ($($ty:ty),*) => {\n        #[test]\n        fn t() $(where $ty: Copy),* {\n            #![should_panic(expected = \"real\")]\n            let _ = \"guard\";\n            panic!(\"real\");\n        }\n    };\n}\nmake!(u8);\n",
            Unreadable,
        ),
        (
            "in an inner attribute of a body behind a metavariable of a macro's rule that is named `fn`",
            "macro_rules! make {\n    ($fn:tt) => {\n        #[test]\n        fn t() where *$fn u8: Sized {\n            #![should_panic(expected = \"real\")]\n            let _ = \"guard\";\n            panic!(\"real\");\n        }\n    };\n}\nmake!(const);\n",
            Unreadable,
        ),
        (
            "in an inner attribute of a body behind a comma inside the parentheses of the return type",
            "#[test]\nfn t() -> (u8, u8) {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "in an inner attribute of a body behind a function pointer whose `fn` white space parts from its list",
            "#[test]\nfn t() -> fn () {\n    #![should_panic]\n}\n",
            Unreadable,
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
            "in an inner attribute of a body behind the input of a macro whose mark stands apart",
            "#[test]\nfn t() -> unit ! { u8 } {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "in an inner attribute of a body behind the never type",
            "#[test]\nfn t() -> ! {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "in an inner attribute of a body behind a reference with no lifetime to the never type",
            "#[test]\nfn t() -> &! {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "in an inner attribute of a body behind a reference to the never type",
            "#[test]\nfn t() -> &'static ! {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        // The pinned compiler refuses the never type behind a reference as experimental, so the
        // row holds the reader's answer alone and no test of that form is built.
        (
            "in an inner attribute of a body behind a reference of a raw lifetime to the never type",
            "#[test]\nfn t<'r#a>() -> &'r#a ! {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        // The pinned compiler refuses the never type in a bound's return type as experimental,
        // so the row holds the reader's answer alone and no test of that form is built.
        (
            "in an inner attribute of a body behind a clause that ends in such a reference",
            "#[test]\nfn t<'r#a>() where fn() -> &'r#a !: Fn() -> &'r#a ! {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "in an inner attribute of a body behind a pointer to the never type",
            "#[test]\nfn t() -> *const ! {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "in an inner attribute of a body behind a unique reference to the never type",
            "#[test]\nfn t() -> &mut ! {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "in the input of a macro whose name is a raw identifier, ahead of the body",
            "#[test]\nfn t() -> r#const! {\n    #![should_panic]\n} {}\n",
            NoText,
        ),
        (
            "in an inner attribute of a body behind the braces of a pattern in the parameter list",
            "#[test]\nfn t(Wrap { inner: _ }: Wrap) {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "in an inner attribute of a body behind a shift in the length of a parameter's array",
            "#[test]\nfn t(_: [u8; 1 << 2]) {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "in the tokens of an attribute over several lines, each of which looks like an attribute of its own",
            "#[doc = stringify!([x]\n#[should_panic(expected = \"decoy\")]\nfn t() {}\n)]\n#[test]\n#[should_panic(expected = \"a text\")]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "in an inner attribute of a body behind a shift and a block in the return type's list",
            "#[test]\nfn t() -> Holder<[u8; 8 >> 1], { 1 }> {\n    #![should_panic]\n}\n",
            Unreadable,
        ),
        (
            "below a byte order mark at the file's head",
            "\u{feff}#[should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n",
            text("a text"),
        ),
        (
            "above a sign and a list that a literal parts, which make no attribute",
            "#[should_panic(expected = \"a text\")]\n# \"cut\" [marker]\n#[test]\nfn t() {}\n",
            NoText,
        ),
        (
            "a comment between the sign and the list of the attribute, which is passed over",
            "# /* a note */ [should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n",
            text("a text"),
        ),
        (
            "above a literal that opens the line of the function's header, which ends the run",
            "#[should_panic(expected = \"a text\")]\n#[test]\n\"cut\" fn t() {}\n",
            NoText,
        ),
    ];
    let mut selected = String::new();
    for (what, source, expected) in rows {
        let top = checkout(&[("k/src/lib.rs", source)]);
        let mut reader = Reader::new(&top.0);
        // The expected text is the id's first read here; the admission reads the text first.
        let said = read(&mut reader, "t", "k");
        if selects(&mut reader, "t") {
            selected.push('s');
            assert_eq!(said, expected, "{what}: {source}");
            continue;
        }
        selected.push('-');
        assert_eq!(said, NoText, "{what}: {source}");
        let source = lexed(source.to_owned(), Path::new("lib.rs")).unwrap();
        let code = rust_text::code(&source);
        let said = item(&source, &code).map(|item| expected_panic(&source, &code, item));
        assert_eq!(said.unwrap_or(NoText), expected, "{what}: {source}");
    }
    // Which rows the reader selects is a part of the answer, so each row's selection is held, in
    // the rows' order: `s` for one it selects and `-` for one it passes over.
    assert_eq!(
        selected,
        "sssss-sss-s-sss--ssssssssssss-sssssssssssss--ssssssss-sssssssssssssss-------s--------------------------------s--s-s--s"
    );
    // The rows of a module. The body of an inline module opens no file, so the compiler discards
    // no line of it, and a body can open with `#!` and a word as the input of a macro that drops
    // the two. The lookup selects no function behind them, since no item starts there. A module file
    // opens one, wherever its declaration stands.
    let commented = "mod m {#! marker /*\n#[should_panic(expected = \"commented\")]\n// */\n#[test]\nfn t() {}\n}\n";
    let written =
        "mod m {#! marker #[should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n}\n";
    let headed = "#!/usr/bin/env tool /*\n#[should_panic(expected = \"a text\")]\n// */\n#[test]\nfn t() {}\n";
    let of_a_module = [
        (
            "in a comment that the first line of an inline module's body opens, which is no interpreter line",
            "m::t",
            vec![("k/src/lib.rs", commented)],
            NoText,
            false,
        ),
        (
            "behind `#!` and a word on the first line of an inline module's body, where no item starts",
            "m::t",
            vec![("k/src/lib.rs", written)],
            NoText,
            false,
        ),
        (
            "in such a comment of an inline module's body in a module file, whose first line is no interpreter line",
            "f::m::t",
            vec![("k/src/lib.rs", "mod f;\n"), ("k/src/f.rs", commented)],
            NoText,
            false,
        ),
        (
            "below the interpreter line of a module file that an inline module declares, which the compiler discards with the comment it opens",
            "f::m::t",
            vec![
                ("k/src/lib.rs", "mod f {\n    mod m;\n}\n"),
                ("k/src/f/m.rs", headed),
            ],
            text("a text"),
            true,
        ),
        (
            "below the interpreter line of a module file that a `#[path]` attribute names, which the compiler discards with the comment it opens",
            "m::t",
            vec![
                ("k/src/lib.rs", "#[path = \"other.rs\"]\nmod m;\n"),
                ("k/src/other.rs", headed),
            ],
            text("a text"),
            true,
        ),
    ];
    for (what, id, files, expected, selected) in of_a_module {
        let top = checkout(&files);
        let mut reader = Reader::new(&top.0);
        assert_eq!(read(&mut reader, id, "k"), expected, "{what}");
        assert_eq!(selects(&mut reader, id), selected, "{what}");
    }
}

/// The expected text is read in the crate and in the module that the id names, as the control's
/// text is. The crates `j` and `k` each define `m::t` and `n::t`, every one under a text of its
/// own. A crate's name gives that crate's text of the module the id names, and no function of
/// the same last name in another module or crate is read.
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
        let read = read(&mut reader, id, krate);
        assert_eq!(read, text(expected), "{id} in {krate}");
    }
}

/// The item of a declaration with no body runs on through the first block behind it,
/// which is a later item's. Its own text ends where the declaration ends, at a comma,
/// at the next function's header, at a `;` and at a closing delimiter, so the word `neighbor`
/// or `other` of the later item, which the item holds, stands outside it. It is the whole item
/// where the body opens and behind macro
/// syntax, and it is empty where the item's own mask does not show the header at its start.
/// Each row is the root of a crate `k` and the own text of its `t`, which is the reader's where the
/// reader selects the function.
#[test]
fn the_own_text_of_a_declaration_with_no_body_ends_ahead_of_the_next_item() {
    let rows = [
        (
            "a declaration under the bare attribute that a comma ends, ahead of a test under another text",
            "cases! {\n    #[test]\n    #[should_panic]\n    fn t(),\n    #[test]\n    fn other() {\n        #![should_panic(expected = \"neighbor\")]\n        panic!(\"neighbor\")\n    }\n}\n",
            "    #[test]\n    #[should_panic]\n    fn t()",
        ),
        (
            "a declaration of a `stringify!` input that a comma ends, above a test of its name that the reader does not select",
            "const _: &str = stringify! {\n    #[test]\n    fn t(), fn other() { #![should_panic(expected = \"other\")] }\n};\n#[should_panic(expected = \"real\")]\n#[test] fn t() { panic!(\"real\"); }\n",
            "    #[test]\n    fn t()",
        ),
        (
            "a declaration that nothing parts from the next function's header",
            "decl! {\n    #[test]\n    fn t()\n    fn other() {\n        panic!(\"neighbor\")\n    }\n}\n",
            "    #[test]\n    fn t()\n    ",
        ),
        (
            "a declaration that a `;` ends",
            "decl! {\n    #[test]\n    fn t();\n    fn other() {\n        panic!(\"neighbor\")\n    }\n}\n",
            "    #[test]\n    fn t()",
        ),
        (
            "a declaration that a comma ends behind its `where` clause, ahead of a function under another text",
            "decl! {\n    #[test]\n    fn t() where u8: Copy,\n    fn other() {\n        #![should_panic(expected = \"other\")]\n    }\n}\n",
            "    #[test]\n    fn t() where u8: Copy",
        ),
        (
            "a declaration that a macro's brace ends",
            "decl! {\n    #[test]\n    fn t()\n}\nfn other() {\n    panic!(\"neighbor\")\n}\n",
            "    #[test]\n    fn t()\n",
        ),
        (
            "a function with a body, which is the whole item",
            "#[test]\nfn t() {\n    work()\n}\nfn other() {}\n",
            "#[test]\nfn t() {\n    work()\n}",
        ),
        (
            "a function with a block in its signature",
            "#[test]\nfn t() where [(); { 1 }]: Sized {\n    work()\n}\n",
            "#[test]\nfn t() where [(); { 1 }]: Sized {\n    work()\n}",
        ),
        (
            "a function of a macro's rule behind a repetition, whose end the search does not resolve",
            "macro_rules! make {\n    ($($ty:ty),*) => {\n        #[test]\n        fn t() $(where $ty: Copy),* {\n            work()\n        }\n    };\n}\nmake!(u8);\n",
            "        #[test]\n        fn t() $(where $ty: Copy),* {\n            work()\n        }",
        ),
        (
            "a function under a raw name, which libtest lists without its `r#`",
            "#[test]\nfn r#t() {\n    work()\n}\n",
            "#[test]\nfn r#t() {\n    work()\n}",
        ),
        (
            "a function whose header's line opens with the end of a block comment",
            "#[test]\n/* a note\n*/ fn t() {\n    work()\n}\n",
            "",
        ),
    ];
    let mut selected = String::new();
    for (what, source, own) in rows {
        let top = checkout(&[("k/src/lib.rs", source)]);
        let mut reader = Reader::new(&top.0);
        let (k, gate) = (OsStr::new("k"), &mut constant_gate);
        let said = if selects(&mut reader, "t") {
            selected.push('s');
            let own = reader.own_text_in("t", k, Start::Library, "", gate);
            own.unwrap()
        } else {
            selected.push('-');
            let item = item(source, &rust_text::code(source)).expect(what);
            own_text(source[item].to_owned(), "t")
        };
        assert_eq!(said, own, "{what}");
    }
    // Each row's selection is held, as above.
    assert_eq!(selected, "------ss-ss");
}
