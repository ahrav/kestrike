//! The rows and cases of [`Reader::expected_panic`]. Each row's source is the root of a crate
//! `k`, and its answer is what the attributes of the `fn t` the reader selects there say; the
//! row of two definitions of one name selects none, and its answer is no text for that. The
//! rows of a module stand behind them, each with the files of its crate and the id it reads. The
//! cases of the scope, the crate and the module that hold the item plant crates and roots of
//! their own, one case holds the rows of [`Reader::own_text`], and the last two cases hold the
//! premise of the read on a carriage return in this checkout's own sources.

use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path};
use std::sync::LazyLock;

use regex::Regex;

use super::declarations::{PATH, spaces};
use super::roots::crate_roots;
use super::{ExpectedPanic, Reader};
use crate::classes::{compiled, is_word};
use crate::paths::tests::Scratch;
use crate::rust_text::{self, Lexeme};
use crate::rust_tokens::{interpreted, shebang_end};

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
    let respelled = place("a", "a text") + &place("not(a)", "a\\u{20}text");
    let differing = place("a", "a text") + &place("not(a)", "another text");
    let one_bare = place("a", "a text") + "#[cfg(\n    not(a)\n)]\n#[test]\nfn t() {}\n";
    let bare_first =
        "#[cfg(\n    a\n)]\n#[test]\nfn t() {}\n".to_owned() + &place("not(a)", "a text");
    let twice = "#[should_panic(\n    expected = \"a text\"\n)]\n";
    let unread_last =
        place("a", "a text") + "#[cfg(not(a))]\n" + twice + twice + "#[test]\nfn t() {}\n";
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
        ("two places that agree", agreeing.as_str(), text("a text")),
        (
            "two places whose literals spell one text in two ways",
            respelled.as_str(),
            text("a text"),
        ),
        ("two places that differ", differing.as_str(), Unreadable),
        (
            "two places, one of which names a text and one none",
            one_bare.as_str(),
            Unreadable,
        ),
        (
            "two places, the first of which names no text and the second a text",
            bare_first.as_str(),
            Unreadable,
        ),
        (
            "two places, the first of which names a text and the second is unreadable",
            unread_last.as_str(),
            Unreadable,
        ),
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
            "below `pub` on a line of its own that a comment of the interpreter line hides from the reader",
            "#!/usr/bin/env tool /*\n#[should_panic(expected = \"a text\")]\n#[test]\npub // */\nfn t() {}\n",
            Unreadable,
        ),
        (
            "behind the end of a comment of the interpreter line, on a line the compiler reads as a comment, above a function under a text",
            "#!/usr/bin/env tool \"\n// \" /*\n#[should_panic(expected = \"other\")]\n#[test]\n// */ fn t() {}\nfn u() {}\n",
            Unreadable,
        ),
        (
            "behind the end of a literal of the interpreter line, on a line the compiler reads as a comment",
            "#!/usr/bin/env tool \"\n// \" fn t() {}\n",
            Unreadable,
        ),
        (
            "below a comment that ends a literal of the interpreter line and spells `pub` to the reader",
            "#!/usr/bin/env tool \"\n// \" pub /*\n#[test]\n#[should_panic(expected = \"real\")]\n// */\nfn t() {}\n",
            Unreadable,
        ),
        (
            "below a qualifier whose close alone the comment of the interpreter line leaves to the reader",
            "#!/usr/bin/env tool /*\n#[should_panic(expected = \"a text\")]\n#[test]\npub(crate // */\n)\nfn t() {}\n",
            Unreadable,
        ),
        (
            "below a qualifier whose opening alone the comment of the interpreter line hides from the reader",
            "#!/usr/bin/env tool /*\n#[should_panic(expected = \"a text\")]\n#[test]\npub( // */\ncrate)\nfn t() {}\n",
            Unreadable,
        ),
        (
            "below a qualifier that other code precedes on its line in the reader's mask alone",
            "#!/usr/bin/env tool \"\n#[should_panic(expected = \"a text\")]\n#[test]\n/* \" s(); */ pub\nfn t() {}\n",
            Unreadable,
        ),
        (
            "below an interpreter line and code that both masks show alike, which ends the run",
            "#!/usr/bin/env tool\nuse a::b;\n#[should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n",
            text("a text"),
        ),
        (
            "below a place of the function under another text that a comment of the interpreter line hides from the reader",
            "#!/usr/bin/env tool /*\n#[cfg(test)]\n#[should_panic(\n    expected = \"real\"\n)]\n#[test]\nfn t() {}\n// */\nconst SEP: () = ();\n#[cfg(not(test))]\n#[should_panic(\n    expected = \"decoy\"\n)]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "below a module that a comment of the interpreter line hides from the reader",
            "#!/usr/bin/env tool /*\nmod hidden {}\n// */\nconst SEP: () = ();\n#[should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "below an `include!` call that a comment of the interpreter line hides from the reader",
            "#!/usr/bin/env tool /*\ninclude!(\"real.rs\");\n// */\nconst SEP: () = ();\n#[should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n",
            Unreadable,
        ),
        (
            "below a function of another name that the reader's mask alone shows, on a line the compiler reads as a comment",
            "#!/usr/bin/env tool \"\n// \" fn u() {}\n#[should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n",
            Unreadable,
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
    // The rows of a module. The body of an inline module opens no file, so the compiler discards
    // no line of it, and a body can open with `#!` and a word as the input of a macro that drops
    // the two. A module file opens one, wherever its declaration stands.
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
        ),
        (
            "behind `#!` and a word on the first line of an inline module's body, which is no interpreter line",
            "m::t",
            vec![("k/src/lib.rs", written)],
            text("a text"),
        ),
        (
            "in such a comment of an inline module's body in a module file, whose first line is no interpreter line",
            "f::m::t",
            vec![("k/src/lib.rs", "mod f;\n"), ("k/src/f.rs", commented)],
            NoText,
        ),
        (
            "below the interpreter line of a module file that an inline module declares, which the compiler discards with the comment it opens",
            "f::m::t",
            vec![
                ("k/src/lib.rs", "mod f {\n    mod m;\n}\n"),
                ("k/src/f/m.rs", headed),
            ],
            text("a text"),
        ),
        (
            "below the interpreter line of a module file that a `#[path]` attribute names, which the compiler discards with the comment it opens",
            "m::t",
            vec![
                ("k/src/lib.rs", "#[path = \"other.rs\"]\nmod m;\n"),
                ("k/src/other.rs", headed),
            ],
            text("a text"),
        ),
    ];
    for (what, id, files, expected) in of_a_module {
        let top = checkout(&files);
        let mut reader = Reader::new(&top.0);
        assert_eq!(reader.expected_panic(id, any).unwrap(), expected, "{what}");
        assert!(!reader.control_text(id, any).unwrap().is_empty(), "{what}");
    }
}

/// The reader reads a definition in the scope that holds it. Under `*` the crate `a` stands
/// ahead of `k` and defines no `t`, so the item stands in the second scope. A crate whose
/// library root and binary root hold the item under attributes that name two texts holds it at
/// two scopes, and the two answers of those places make the expected text unreadable.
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

/// The reader's item of a declaration with no body runs on through the first block behind it,
/// which is a later item's. [`Reader::own_text`] ends where the declaration ends, at a comma,
/// at the next function's header, at a `;` and at a closing delimiter, so the word `neighbor`
/// or `other` of the later item, which the item holds, stands outside it. It is the whole item
/// where the body opens, where the item ends in a block of the signature and behind macro
/// syntax, and it is empty where the item's own mask does not show the header at its start.
/// Each row is the root of a crate `k` and the own text of its `t`.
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
            "a function whose item ends in a block of its signature",
            "#[test]\nfn t() where [(); { 1 }]: Sized {\n    work()\n}\n",
            "#[test]\nfn t() where [(); { 1 }",
        ),
        (
            "a function of a macro's rule behind a repetition, whose end the search does not resolve",
            "macro_rules! make {\n    ($($ty:ty),*) => {\n        #[test]\n        fn t() $(where $ty: Copy),* {\n            work()\n        }\n    };\n}\nmake!(u8);\n",
            "        #[test]\n        fn t() $(where $ty: Copy),* {\n            work()\n        }",
        ),
        (
            "a function whose header's line opens with the end of a block comment",
            "#[test]\n/* a note\n*/ fn t() {\n    work()\n}\n",
            "",
        ),
    ];
    let any = OsStr::new("*");
    for (what, source, own) in rows {
        let top = checkout(&[("k/src/lib.rs", source)]);
        let mut reader = Reader::new(&top.0);
        assert_eq!(reader.own_text("t", any).unwrap(), own, "{what}");
        assert!(!reader.control_text("t", any).unwrap().is_empty(), "{what}");
    }
}

/// The offset of the first carriage return of `bytes` that no line feed follows.
fn lone_return(bytes: &[u8]) -> Option<usize> {
    (0..bytes.len()).find(|&at| bytes[at] == b'\r' && bytes.get(at + 1) != Some(&b'\n'))
}

/// The path of each `#[path]` attribute that `source` spells in its code, which can be more than
/// the walk follows, as a second one of a module: each match of the walk's
/// own pattern that starts at a `#` of the code, outside every comment and literal. The pattern
/// is tried at each such `#`, so a match that opens in a comment or a literal takes no part of
/// an attribute behind it.
fn path_overrides(source: &str) -> Vec<&str> {
    if !PATH.is_match(source) {
        return Vec::new();
    }
    let code = rust_text::code(source);
    let signs = code.match_indices('#').map(|(at, _)| at);
    let real = signs.filter_map(|at| {
        let found = PATH.captures_at(source, at)?;
        (found.get_match().start() == at).then_some(found)
    });
    real.filter_map(|found| found.get(1))
        .map(|path| path.as_str())
        .collect()
}

/// Whether `path`, the path of a `#[path]` attribute in a source whose directory stands `depth`
/// names below the scanned one, names a file of the extension `rs` below the scanned directory
/// by its names alone, which is a file the scan reads. The reader joins such a path to the
/// directory of the source or to one below it, so a path that stays below from the source's own
/// directory stays below from either; below an inline module whose own `#[path]` names a
/// directory the reader joins it elsewhere, which this test does not judge. A path that holds a
/// backslash is refused whatever its literal: in a cooked literal the compiler decodes an
/// escape where the reader takes the path as it is spelled, so the two can open two files, and
/// a raw literal, which holds no escape, is refused with it. A true answer judges the spelling
/// alone and does not say that the named file stands.
fn stays_below(depth: usize, path: &str) -> bool {
    let mut depth = Some(depth);
    for part in Path::new(path).components() {
        depth = match part {
            Component::Normal(_) => depth.map(|depth| depth + 1),
            Component::CurDir => depth,
            Component::ParentDir => depth.and_then(|depth| depth.checked_sub(1)),
            Component::RootDir | Component::Prefix(_) => None,
        };
    }
    depth.is_some() && Path::new(path).extension() == Some(OsStr::new("rs")) && !path.contains('\\')
}

/// An `include!` call up to its opening delimiter, in the masked code of a source.
static INCLUDE_CALL: LazyLock<Regex> = LazyLock::new(|| compiled(r"include!\s*[(\[{]"));

/// The literal of each `include!` call that `source` spells in its code and whose literal holds
/// a backslash, as the source spells the literal. A call is the touching spelling `include!`
/// alone, the one the reader's splice takes: a call whose `!` white space or a comment parts
/// from the word is none here. A call is found in the masked code, so one
/// spelled in a comment or in a string is none, and its literal is the first string behind its
/// opening delimiter, with white space and comments alone between the two; the two direction
/// marks, which the compiler takes as white space, are none here, behind the `!` or ahead of
/// the literal, and the reader's splice takes no call with one. A source whose text
/// holds no `include!` is not masked.
fn escaped_includes(source: &str) -> Vec<&str> {
    if !source.contains("include!") {
        return Vec::new();
    }
    let code = rust_text::code(source);
    let lexemes = rust_text::lexemes(source);
    let calls = INCLUDE_CALL.find_iter(&code);
    let literals = calls.filter_map(|call| {
        let behind = lexemes.partition_point(|&(_, start, _)| start < call.end());
        let mut strings = lexemes[behind..]
            .iter()
            .filter(|found| found.0 == Lexeme::String);
        let &(_, start, end) = strings.next()?;
        let own = !code[..call.start()].ends_with(is_word);
        (own && code[call.end()..start].trim().is_empty()).then(|| &source[start..end])
    });
    literals.filter(|literal| literal.contains('\\')).collect()
}

/// The offset of each `#[path]` attribute that `source` spells at a `#` of its code and whose
/// value is a raw literal, whatever the literal holds: a `#`, a `[`, the word, a `=` and an
/// `r` with its `#`s and a quote, with the white space of the walk's pattern between them. That
/// pattern ends a literal at its first quote that a `]` follows, and a raw literal can hold
/// such a quote ahead of its end, so the pattern's path can be shorter than the literal. A
/// source whose text spells no such attribute is not masked.
fn raw_paths(source: &str) -> Vec<usize> {
    let raw = |&(at, _): &(usize, &str)| {
        let value = || {
            let word = source[at + 1..]
                .strip_prefix('[')?
                .trim_start_matches(spaces);
            let sign = word.strip_prefix("path")?.trim_start_matches(spaces);
            sign.strip_prefix('=')?
                .trim_start_matches(spaces)
                .strip_prefix('r')
        };
        value().is_some_and(|literal| literal.trim_start_matches('#').starts_with('"'))
    };
    let signs = source.match_indices('#').filter(raw);
    let spelled: Vec<usize> = signs.map(|(at, _)| at).collect();
    if spelled.is_empty() {
        return spelled;
    }
    let code = rust_text::code(source);
    let real = spelled
        .into_iter()
        .filter(|&at| code.as_bytes()[at] == b'#');
    real.collect()
}

/// White space between two tokens as the compiler takes it, which the two directional marks
/// are as well; in the masked code a blanked comment is such space.
fn gap(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{200e}' | '\u{200f}')
}

/// Whether white space stands behind the `#` at `at` of `text`, and the text behind the two.
fn behind_sign(text: &str, at: usize) -> (bool, &str) {
    let all = &text[at + 1..];
    let rest = all.trim_start_matches(gap);
    (rest.len() < all.len(), rest)
}

/// The offset of each `#` of the code of `source` that white space, a line feed and a blanked
/// comment among it, and then `[` follow, whatever the list holds: an attribute to the
/// compiler, and none to the walk's patterns, which ask the `[` directly behind the `#`. Such an
/// attribute can be a `#[path]` in any spelling, as with a raw name or inside `cfg_attr`, and it
/// ends the run of attributes that the walk's header takes, so an adjacent `#[path]` above it
/// is cut from its `mod` line. A
/// source is masked where its text spells a `#` apart from a `[`: with white space and the `[`
/// behind it, or with a comment's opening behind it or behind its white space.
fn apart_attributes(source: &str) -> Vec<usize> {
    let spelled = source.match_indices('#').any(|(at, _)| {
        let (apart, rest) = behind_sign(source, at);
        rest.starts_with("//") || rest.starts_with("/*") || (apart && rest.starts_with('['))
    });
    if !spelled {
        return Vec::new();
    }
    let code = rust_text::code(source);
    let named = |&(at, _): &(usize, &str)| {
        let (apart, rest) = behind_sign(&code, at);
        apart && rest.starts_with('[')
    };
    let signs = code.match_indices('#').filter(named);
    signs.map(|(at, _)| at).collect()
}

/// Whether the mask of `text`, a root's, parts below its interpreter line from the mask of the
/// text behind that line: whether the line opens a comment or a literal that runs on below it.
fn runs_on(text: &str) -> bool {
    let line = shebang_end(text);
    rust_text::code(text)[line..] != rust_text::code(&text[line..])
}

/// The text of the crate's root at `path` as the walk reads it, with each included sibling in
/// the place of its `include!` call, by the reader's own splice; `None` where the reader gives
/// no such text. A literal that the root's interpreter line opens can end inside a sibling, so
/// the root's own text can pass [`runs_on`] where the text the walk masks does not.
fn spliced_root(path: &Path) -> Option<String> {
    let roots = crate_roots(path.parent()?.parent()?).ok()?;
    let name = path.file_name()?;
    let own = roots.into_iter().find(|(root, _)| OsStr::new(root) == name);
    own.map(|(_, text)| text)
}

/// The count of the `.rs` files below `directory`, and one line for each thing among them that
/// the read of an expected panic text rests on the absence of, in the lines' order: a source
/// that holds a carriage return with no line feed behind it, with the offset of the first; a
/// `#[path]` attribute that names no `.rs` file below `directory`, through which a source
/// outside this scan would come under the reader; a source other than the root of a crate that
/// opens with an interpreter line, which stands at no file's head where a root includes the
/// source; the root of a crate whose interpreter line opens a comment or a literal that runs
/// on below it, in the root's own text or in the text with its included siblings spliced, as
/// the walk reads it, where the reader's mask of the root, which reads the line, parts from the
/// compiler's; and a link to a directory, which the scan
/// does not enter. Each line opens with the path below `directory`. A link to a file is read.
/// A line also names each `include!` call of a source whose literal holds a backslash, with the
/// literal: the compiler decodes an escape of the literal where the reader splices the file
/// that the literal spells, where that file stands as a sibling, so the two can read two files. The line refuses such a call in
/// these sources and changes nothing of the reader, which still splices the spelled file.
/// A line names each `#[path]` attribute whose value is a raw literal, whatever the literal
/// holds, in the spelling the walk's pattern takes, with white space alone between its tokens,
/// with the attribute's offset: the walk's pattern can end such a literal ahead of its
/// end, where the walk follows a shorter path than the compiler's. The line refuses the
/// attribute in these sources, and the walk still reads a raw literal by its pattern. A
/// `#[path]` attribute whose tokens a comment parts is not named: the walk's pattern does not
/// match it, and the walk gives its module the empty scope.
/// A line names each attribute whose `#` white space or a comment parts from its
/// `[`, with the offset of the `#`: the compiler reads the attribute and the walk's patterns
/// do not, so where it is a `#[path]` in any spelling, or stands between an adjacent `#[path]`
/// and its `mod` line, the walk opens the module's conventional file where the compiler opens
/// the named one. The line refuses the attribute in these sources, and the walk's patterns
/// still do not read it.
fn unread_sources(directory: &Path) -> (usize, Vec<String>) {
    let mut pending = vec![directory.to_owned()];
    let (mut read, mut held) = (0, Vec::new());
    while let Some(listed) = pending.pop() {
        for entry in fs::read_dir(&listed).unwrap() {
            let path = entry.unwrap().path();
            let below = path.strip_prefix(directory).unwrap();
            let shown = below.display();
            if path.is_dir() {
                if path.is_symlink() {
                    held.push(format!("{shown}: a link to a directory"));
                } else {
                    pending.push(path);
                }
            } else if path.extension() == Some(OsStr::new("rs")) && path.is_file() {
                read += 1;
                let bytes = fs::read(&path).unwrap();
                if let Some(offset) = lone_return(&bytes) {
                    held.push(format!("{shown}: byte {offset}"));
                }
                let depth = below.components().count() - 1;
                let text = String::from_utf8_lossy(&bytes);
                let root = depth == 2
                    && below.parent().is_some_and(|source| source.ends_with("src"))
                    && (below.ends_with("lib.rs") || below.ends_with("main.rs"));
                if interpreted(&text) {
                    if !root {
                        held.push(format!("{shown}: an interpreter line"));
                    } else if runs_on(&text)
                        || spliced_root(&path).is_none_or(|whole| runs_on(&whole))
                    {
                        held.push(format!(
                            "{shown}: an interpreter line that opens a comment or a literal"
                        ));
                    }
                }
                for named in path_overrides(&text) {
                    if !stays_below(depth, named) {
                        held.push(format!("{shown}: #[path = {named:?}]"));
                    }
                }
                for literal in escaped_includes(&text) {
                    held.push(format!("{shown}: include!({literal})"));
                }
                for at in raw_paths(&text) {
                    held.push(format!("{shown}: #[path] with a raw literal, byte {at}"));
                }
                for at in apart_attributes(&text) {
                    held.push(format!(
                        "{shown}: an attribute with its # apart from its [, byte {at}"
                    ));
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
/// Rust source below `crates` of this checkout holds such a byte, and a root or a module file
/// that those sources name is such a source or one of the reach tool's, since the `#[path]`
/// attributes of theirs that leave `crates` are the two of [`REACH_TOOL_MODULES`], and no link
/// to a directory stands there. The case scans the reach tool's sources by the same rules. The read also takes the interpreter
/// line of an included file for a line of its root, so the case holds that no Rust source there
/// but the root of a crate opens with one. The reader masks a root with its interpreter line,
/// which the compiler discards, so the case also holds that no root's interpreter line opens a
/// comment or a literal that runs on below it, in its own text or in the text with its included
/// siblings spliced, where a literal that the line opens can end inside a sibling: there the
/// walk, the splice and the selection
/// would read another text than the compiler. A root's `include!` call names its sibling by a
/// literal whose escapes the compiler decodes and the reader does not: the reader still splices
/// the file that the literal spells, another file than the compiler's where both stand, so the
/// case holds that no call of those sources in the touching spelling `include!`, the one the
/// splice takes, spells a backslash in its literal; a call whose `!` stands apart from the
/// word is not judged. The
/// walk takes the path of a `#[path]` attribute up to the first quote that a `]` follows, and a
/// raw literal can hold such a quote ahead of its end: the walk still follows that shorter
/// path, another file than the compiler's, so the case holds that no `#[path]` attribute of
/// those sources that the walk's pattern can match, with white space alone between its tokens,
/// has a raw literal. The walk's patterns ask the `[` of an attribute
/// directly behind its `#`, where the compiler takes white space and comments between the
/// two: for such a `#[path]` attribute, in any spelling of its name, and for an adjacent one
/// above such an attribute, the walk still opens the module's conventional file, another
/// file than the compiler's, so the case holds that no attribute of those sources
/// stands with its `#` apart from its `[`. A
/// module file that a `#[path]` attribute of an
/// included sibling of another extension names, and one below an inline module whose own
/// `#[path]` names a directory, stay outside the case.
#[test]
fn no_rust_source_of_the_workspace_s_crates_holds_a_lone_carriage_return() {
    let crates = super::recorded_tests::checkout().join("crates");
    let (read, held) = unread_sources(&crates);
    assert!(read > 0, "no source was read below {}", crates.display());
    let modules = REACH_TOOL_MODULES.map(|module| {
        format!("kestrike-tools/tests/reach_paths.rs: #[path = \"../../../{REACH_TOOL}/{module}\"]")
    });
    assert_eq!(held, modules);
    let tool = crates.with_file_name(REACH_TOOL);
    let (read, held) = unread_sources(&tool);
    assert!(read > 0, "no source was read below {}", tool.display());
    assert_eq!(held, [] as [String; 0]);
}

/// The directory of the reach tool's sources, from the top of the checkout.
const REACH_TOOL: &str = "verification/reach/tool/src";

/// The sources of the reach tool that `reach_paths` of the tools' test target compiles as its modules.
const REACH_TOOL_MODULES: [&str; 2] = ["cfg.rs", "source.rs"];

/// The judgment of the case above names each thing it rests on the absence of. A carriage
/// return that a line comment runs through and one that ends a file are named with the file and
/// the offset; one ahead of a line feed is no such byte, and a file that is no Rust source is
/// not read. A `#[path]` attribute is named where its path climbs out of the scanned directory,
/// starts at the root or names no file of the extension `rs`, which a file named `.rs` alone is
/// not, and where it holds an escape; one that names a `.rs` file of another crate below
/// the directory is not, and neither is one spelled in a comment or in a string, which takes no
/// part of an attribute that follows it. A source that
/// opens with an interpreter line is named where it is no root of a crate, also one that bears
/// a root's name in a directory `src` deeper below the crate; an inner attribute at
/// a file's head is no such line. The root of a crate is named where its interpreter line opens
/// a comment that runs on below it, and a root with a line that opens none is not. A root whose
/// interpreter line opens a raw string that ends only inside an included sibling is named as
/// well, and a root with a plain interpreter line that includes a sibling with such an end in
/// a comment is not. A path that
/// opens with `./` is judged as the path behind it. A link to a
/// directory is named and not entered, and a link to a file is read as the file by the link's
/// own name, also where the file it leads to is no Rust source by its name. An `include!` call
/// in a root's code whose literal holds an escape is named with the literal, which the reader
/// would splice by its spelling, also behind `::core::`; a call whose literal holds no
/// backslash, the call of a longer macro whose name ends in the word, and a literal below a
/// line comment that ends in the call's opening are not named. A `#[path]` attribute whose
/// literal is raw is named with its
/// offset, also where the path that the walk's pattern takes from it names a file below the
/// directory: the planted literal holds a quote and a `]`, and the pattern ends at them. A
/// `#[path]` attribute whose `#` a space parts from its `[`, on a line of its own above its
/// `mod` line and with an ordinary name, is named with the offset of its `#`, and so is one
/// whose `#` a block comment alone parts from its `[` and one whose `[` stands on the line
/// below a line comment that follows the `#`. An attribute of another first word whose `#`
/// stands apart is named as well: one that spells the name raw, one that gives the path inside
/// `cfg_attr`, and one of another name that
/// stands between an adjacent `#[path]` and its `mod` line, with its offset in the file.
#[test]
fn a_source_the_read_rests_on_the_absence_of_is_named_with_its_file() {
    let top = Scratch::new("unread-sources");
    let source = top.0.join("k/src");
    fs::create_dir_all(source.join("nested/src")).unwrap();
    let commented = "// a note\r#[should_panic(expected = \"a text\")]\n#[test]\nfn t() {}\n";
    let overrides = "#[path = \"../../j/src/shared.rs\"]\nmod shared;\n\
                     #[path = \"../../../outside.rs\"]\nmod outside;\n\
                     #[path = \"/rooted.rs\"]\nmod rooted;\n\
                     #[path = \"notes.txt\"]\nmod notes;\n\
                     #[path = \"./near.rs\"]\nmod near;\n\
                     #[path = \"./../../../far.rs\"]\nmod far;\n\
                     #[path = \".rs\"]\nmod unnamed;\n\
                     #[path = \"c\\x61ses.rs\"]\nmod cases;\n\
                     // #[path = \"\n#[path = \"]c\\x61ses.rs\"]\nmod behind;\n\
                     // #[path = \"../../../commented.rs\"]\n\
                     const QUOTED: &str = r#\"#[path = \"../../../quoted.rs\"]\"#;\n";
    for (name, text) in [
        ("lib.rs", commented),
        ("main.rs", "#!/usr/bin/env tool\nfn main() {}\n"),
        ("nested/src/main.rs", "#!/usr/bin/env tool\nfn main() {}\n"),
        ("tool.rs", "#!/usr/bin/env tool\nfn t() {}\n"),
        ("inner.rs", "#![allow(unused)]\nfn t() {}\n"),
        ("paired.rs", "// a note\r\nfn t() {}\r\n"),
        ("last.rs", "fn t() {}\r"),
        ("notes.txt", "a note\r"),
        ("overrides.rs", overrides),
        ("raw.rs", "#[path = r#\"one.rs\"]two.rs\"#]\nmod raw;\n"),
        ("spaced.rs", "# [path = \"plain.rs\"]\nmod spaced;\n"),
        (
            "parted.rs",
            "#/* a note */[path = \"plain.rs\"]\nmod parted;\n",
        ),
        (
            "lined.rs",
            "#// a note\n[path = \"plain.rs\"]\nmod lined;\n",
        ),
        ("rawed.rs", "# [r#path = \"plain.rs\"]\nmod rawed;\n"),
        (
            "gated.rs",
            "# [cfg_attr(all(), path = \"plain.rs\")]\nmod gated;\n",
        ),
        (
            "cut.rs",
            "#[path = \"plain.rs\"]\n# [allow(dead_code)]\nmod cut;\n",
        ),
    ] {
        fs::write(source.join(name), text).unwrap();
    }
    let other = top.0.join("j/src");
    fs::create_dir_all(&other).unwrap();
    fs::write(
        other.join("main.rs"),
        "#!/usr/bin/env tool /*\n*/ fn main() {}\n",
    )
    .unwrap();
    let included = "include!(\"c\\x61ses.rs\");\n\
                    include!(\"plain.rs\");\n\
                    // the cases come by include!(\n\
                    \"comm\\x65nted.rs\";\n\
                    my_include!(\"long\\x65r.rs\");\n\
                    ::core::include!(\"qu\\x61lified.rs\");\n";
    fs::write(other.join("lib.rs"), included).unwrap();
    for (krate, line, sibling) in [
        ("h", "#!/usr/bin/env tool", "// \"##\nfn x() {}\n"),
        (
            "i",
            "#!/usr/bin/env tool r##\"x\"",
            "#[path = \"y.rs\"]\n// \"##\nmod x;\n",
        ),
    ] {
        let source = top.0.join(krate).join("src");
        fs::create_dir_all(&source).unwrap();
        fs::write(
            source.join("lib.rs"),
            format!("{line}\ninclude!(\"mods.rs\");\n"),
        )
        .unwrap();
        fs::write(source.join("mods.rs"), sibling).unwrap();
    }
    std::os::unix::fs::symlink(top.0.join("k"), top.0.join("linked")).unwrap();
    std::os::unix::fs::symlink(source.join("notes.txt"), source.join("again.rs")).unwrap();
    let held = [
        "i/src/lib.rs: an interpreter line that opens a comment or a literal",
        "j/src/lib.rs: include!(\"c\\x61ses.rs\")",
        "j/src/lib.rs: include!(\"qu\\x61lified.rs\")",
        "j/src/main.rs: an interpreter line that opens a comment or a literal",
        "k/src/again.rs: byte 6",
        "k/src/cut.rs: an attribute with its # apart from its [, byte 21",
        "k/src/gated.rs: an attribute with its # apart from its [, byte 0",
        "k/src/last.rs: byte 9",
        "k/src/lib.rs: byte 9",
        "k/src/lined.rs: an attribute with its # apart from its [, byte 0",
        "k/src/nested/src/main.rs: an interpreter line",
        "k/src/overrides.rs: #[path = \"../../../outside.rs\"]",
        "k/src/overrides.rs: #[path = \"./../../../far.rs\"]",
        "k/src/overrides.rs: #[path = \".rs\"]",
        "k/src/overrides.rs: #[path = \"/rooted.rs\"]",
        "k/src/overrides.rs: #[path = \"]c\\\\x61ses.rs\"]",
        "k/src/overrides.rs: #[path = \"c\\\\x61ses.rs\"]",
        "k/src/overrides.rs: #[path = \"notes.txt\"]",
        "k/src/parted.rs: an attribute with its # apart from its [, byte 0",
        "k/src/raw.rs: #[path] with a raw literal, byte 0",
        "k/src/rawed.rs: an attribute with its # apart from its [, byte 0",
        "k/src/spaced.rs: an attribute with its # apart from its [, byte 0",
        "k/src/tool.rs: an interpreter line",
        "linked: a link to a directory",
    ];
    assert_eq!(
        unread_sources(&top.0),
        (22, held.map(str::to_owned).to_vec())
    );
}
