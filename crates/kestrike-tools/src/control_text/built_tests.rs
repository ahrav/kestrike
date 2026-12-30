//! Crates in which a reader can be led to another text than the one the compiler builds. Each
//! row plants one source form, with the text that the compiler's test expects under the word
//! `built` and a text it does not apply under the word `decoy`. What the compiler expects is
//! the answer of the pinned compiler's own test harness for the row's files, and no answer of
//! the reader: for each row it was taken once from the harness that
//! `rustc 1.99.0 --edition 2024 --crate-name k --test <root>` builds, as
//! `-Zunpretty=expanded` prints its entry for the row's id. No case runs the compiler.
//!
//! The strict read, by which the catalog's admission takes a control's expected text, gives the
//! compiler's text for a row or takes
//! no text at all. The case of this file holds that for the reader, and
//! `verify_receipts::catalog_tests` holds it for that admission over the same rows. The walk
//! over a package's roots, by which no expected text is taken there, gives the other text for
//! many of the forms, and each row states what it gives.

use std::ffi::OsStr;

use super::walk::constant_gate;
use super::{ExpectedPanic, Reader, Start};
use crate::paths::tests::Scratch;

/// What a strict read answers for a row's test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Strict {
    /// The compiler's function and the text its test expects.
    Built,
    /// No function: the id names no test of the target.
    Absent,
    /// A fault with the path of this file of the package, whose words hold these.
    Fault(&'static str, &'static str),
}

/// What the walk over a package's roots gives for a row's test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lenient {
    Built,
    /// The expected text `decoy`.
    Decoy,
    /// The compiler's function with no expected text, where its test expects one.
    Untold,
    Unreadable,
    Absent,
}

pub(crate) struct Made {
    pub form: String,
    pub start: Start<'static>,
    pub id: &'static str,
    /// The files of the crate's package, each by its path there.
    pub files: Vec<(&'static str, String)>,
    /// Whether the compiler's test expects the text `built`. A row holds `false` for a test that
    /// expects no text and for a crate in which the compiler builds no test of the id.
    pub expects: bool,
    pub strict: Strict,
    lenient: Lenient,
}

const LIB: &str = "src/lib.rs";
const MAIN: &str = "src/main.rs";
const RETURNED: &str = "a carriage return with no line feed behind it";
const UNNAMED: Strict = Strict::Fault(LIB, "the root includes a file by another call");
const PARTED: &str = "an `r` ahead of a quote that the compiler reads into the token ahead";

/// A test that expects `built` and holds the word `decoy` as a guard's message.
const BUILT: &str = "#[should_panic(expected = \"built\")]\n#[test]\nfn t() {\n    assert!(true, \"decoy\");\n    panic!(\"built\")\n}\n";
/// A test that expects no text and does not hold the word `decoy`.
const BARE: &str = "#[test]\nfn t() {\n    let _ = \"built\";\n}\n";
/// A macro that drops its input.
const QUIET: &str = "macro_rules! quiet {\n    ($($t:tt)*) => {};\n}\n";
const DECOY: &str =
    "#[should_panic(expected = \"decoy\")]\n#[test]\nfn t() {\n    panic!(\"decoy\")\n}\n";

fn module(name: &str, body: &str) -> String {
    format!("mod {name} {{\n{body}}}\n")
}

/// A row of a library in which a strict read finds no function and the walk over a package's
/// roots takes the decoy, as most forms of this file have it.
fn made(form: &str, id: &'static str, files: &[(&'static str, &str)]) -> Made {
    let files = files.iter().map(|(file, text)| (*file, (*text).to_owned()));
    Made {
        form: form.to_owned(),
        start: Start::Library,
        id,
        files: files.collect(),
        expects: true,
        strict: Strict::Absent,
        lenient: Lenient::Decoy,
    }
}

/// A row whose root holds `head` above `mod m;`, where `head` names the file `named.rs` to the
/// compiler and `m.rs` is the module's default file.
fn named(form: &str, head: &str) -> Made {
    let root = format!("{head}mod m;\n");
    let files = [
        (LIB, root.as_str()),
        ("src/named.rs", BUILT),
        ("src/m.rs", DECOY),
    ];
    made(form, "m::t", &files)
}

/// The rows of a carriage return with no line feed behind it, in each kind of file a read
/// takes: a comment that runs through the byte and spells an attribute behind it, and an
/// attribute above such a comment.
fn returns() -> Vec<Made> {
    let behind = format!("// a note\r#[should_panic(expected = \"decoy\")]\n{BARE}");
    let above = BUILT.replace("#[test]", "// a note\rfn u() {}\n#[test]");
    let mut rows = Vec::new();
    for (text, expects, lenient) in [
        (&behind, false, Lenient::Decoy),
        (&above, true, Lenient::Untold),
    ] {
        let place = if expects { "below" } else { "ahead of" };
        let mut add = |file: &str, id, files: &[(&'static str, &str)], start, lenient| {
            let form = format!("a lone carriage return {place} the attribute, in {file}");
            rows.push(Made {
                start,
                expects,
                strict: Strict::Fault(files.last().unwrap().0, RETURNED),
                lenient,
                ..made(&form, id, files)
            });
        };
        add("a root", "t", &[(LIB, text)], Start::Library, lenient);
        let files = [(LIB, "mod m;\n"), ("src/m.rs", text)];
        add("a module file", "m::t", &files, Start::Library, lenient);
        let included = "::core::include!(\"cases.rs\");\n";
        let files = [(LIB, included), ("src/cases.rs", text)];
        add(
            "an included file",
            "t",
            &files,
            Start::Library,
            Lenient::Built,
        );
        add(
            "a target's root",
            "t",
            &[("tests/probe.rs", text)],
            Start::Target("probe"),
            Lenient::Absent,
        );
        let files = [
            (LIB, "::core::include!(\"mods.inc\");\n"),
            ("src/mods.inc", "#[path = \"named.rs\"]\nmod m;\n"),
            ("src/named.rs", text),
        ];
        add(
            "a file that an included file of another extension names",
            "m::t",
            &files,
            Start::Library,
            lenient,
        );
        let files = [
            (LIB, "#[path = \"d\"]\nmod outer {\n    mod m;\n}\n"),
            ("src/d/m.rs", text),
        ];
        add(
            "a file below an inline module whose path names a directory",
            "outer::m::t",
            &files,
            Start::Library,
            lenient,
        );
    }
    rows
}

/// The rows of a module whose file a `path` attribute names in a form that a pattern can read
/// otherwise than the compiler does.
fn paths() -> Vec<Made> {
    let escaped = [
        (LIB, "#[path = \"n\\x61med.rs\"]\nmod m;\n"),
        ("src/named.rs", BUILT),
        ("src/n\\x61med.rs", DECOY),
    ];
    let directory = [
        (LIB, "#[path = \"d\\x61r\"]\nmod outer {\n    mod m;\n}\n"),
        ("src/dar/m.rs", BUILT),
        ("src/d\\x61r/m.rs", DECOY),
    ];
    let raw = [
        (LIB, "#[path = r#\"one.rs\"]two.rs\"#]\nmod m;\n"),
        ("src/one.rs\"]two.rs", BUILT),
        ("src/one.rs", DECOY),
    ];
    let unclosed = [
        (
            LIB,
            "#[allow(dead_code)]\n// #[path = \"\n#[path = \"]named.rs\"]\nmod m;\n",
        ),
        ("src/]named.rs", BUILT),
        ("src/m.rs", DECOY),
    ];
    let consumed = [
        (
            LIB,
            "#[allow(dead_code)]\n// #[path = \"\n#[path = \"]named.rs\"]\n#[path = \"other.rs\"]\nmod m;\n",
        ),
        ("src/]named.rs", BUILT),
        ("src/other.rs", DECOY),
        ("src/m.rs", DECOY),
    ];
    let twice = |first: &str| format!("{first}\n#[path = \"other.rs\"]\nmod m;\n");
    let applied = twice("#[cfg_attr(all(), path = \"named.rs\")]");
    let commented = twice("#[path /* a note */ = \"named.rs\"]");
    let two = |root| {
        [
            (LIB, root),
            ("src/named.rs", BUILT),
            ("src/other.rs", DECOY),
            ("src/m.rs", DECOY),
        ]
    };
    let absent = |row: Made| Made {
        lenient: Lenient::Absent,
        ..row
    };
    let read = |row: Made| Made {
        strict: Strict::Built,
        ..row
    };
    let both = |row: Made| Made {
        lenient: Lenient::Built,
        ..row
    };
    vec![
        made("an escape in a cooked path", "m::t", &escaped),
        made("an escape in a directory's path", "outer::m::t", &directory),
        made("a raw path that holds a quote and a bracket", "m::t", &raw),
        named("a sign apart from its list", "# [path = \"named.rs\"]\n"),
        named(
            "a sign that a comment parts from its list",
            "#/* a note */[path = \"named.rs\"]\n",
        ),
        named(
            "a sign apart from a list that applies a path",
            "# [cfg_attr(all(), path = \"named.rs\")]\n",
        ),
        named(
            "a sign apart from its list below an interpreter line",
            "#!/usr/bin/env tool\n# [path = \"named.rs\"]\n",
        ),
        absent(read(made(
            "a path behind the head of one in a comment",
            "m::t",
            &unclosed,
        ))),
        made(
            "two paths, the first behind the head of one in a comment",
            "m::t",
            &consumed,
        ),
        made(
            "an applied path ahead of a plain one",
            "m::t",
            &two(&*applied),
        ),
        made(
            "a path with a comment inside ahead of a plain one",
            "m::t",
            &two(&*commented),
        ),
        absent(named(
            "an applied path alone",
            "#[cfg_attr(all(), path = \"named.rs\")]\n",
        )),
        absent(named(
            "a path with a comment inside alone",
            "#[path = /* a note */ \"named.rs\"]\n",
        )),
        named(
            "an attribute whose sign stands apart, below the path",
            "#[path = \"named.rs\"]\n# [allow(dead_code)]\n",
        ),
        named(
            "code ahead of the path on its line",
            "const A: u8 = 0; #[path = \"named.rs\"]\n",
        ),
        absent(named(
            "code ahead of the path and the module on one line",
            "const A: u8 = 0; #[path = \"named.rs\"] ",
        )),
        read(named(
            "a byte order mark ahead of the path",
            "\u{feff}#[path = \"named.rs\"]\n",
        )),
        named(
            "a direction mark behind the path",
            "#[path = \"named.rs\"]\u{200e}\n",
        ),
        named(
            "a direction mark ahead of the path",
            "\u{200f}#[path = \"named.rs\"]\n",
        ),
        named(
            "an attribute of three nested brackets below the path",
            "#[path = \"named.rs\"]\n#[cfg_attr(any(), a([[[]]]))]\n",
        ),
        both(read(named(
            "a path over several lines",
            "#[\n    path = \"named.rs\"\n]\n",
        ))),
    ]
}

/// The rows of a file's interpreter line, which the compiler discards ahead of its lexer. In most
/// of them the line opens a comment or a literal, and a mask of the whole text reads it on: it hides
/// the place that the compiler builds and ends inside a comment or a literal of the compiler's,
/// whose text then stands as code. No `cfg` tells the two places apart but in the two rows
/// that say so.
fn interpreter_lines() -> Vec<Made> {
    let hidden = |live: &str, shown: &str| {
        format!("#!/usr/bin/env tool /*\n{live}const S: &str = r#\"*/\n{shown}\"#;\n// \"\n")
    };
    let shown =
        |live: &str, shown: &str| format!("#!/usr/bin/env tool \"\n/* \"\n{shown}*/ {live}");
    let (live, other) = (module("n", BUILT), module("n", DECOY));
    let read = |row: Made| Made {
        strict: Strict::Built,
        ..row
    };
    let mut rows = Vec::new();
    for (opened, make) in [
        ("a comment", &hidden as &dyn Fn(&str, &str) -> String),
        ("a literal", &shown),
    ] {
        let form = |what: &str| format!("an interpreter line that opens {opened} over {what}");
        let declared = make("mod n;\n", &other);
        let files = [
            (LIB, "mod m;\n"),
            ("src/m.rs", &*declared),
            ("src/m/n.rs", BUILT),
        ];
        let what = form("a module's declaration in a module file");
        rows.push(read(made(&what, "m::n::t", &files)));
        let files = [(LIB, &*declared), ("src/n.rs", BUILT)];
        let what = form("a module's declaration in a root");
        rows.push(read(made(&what, "n::t", &files)));
        let inline = make(&live, &other);
        let what = form("an inline module of a root");
        rows.push(read(made(&what, "n::t", &[(LIB, &*inline)])));
        let what = form("an inline module of a target's root");
        rows.push(Made {
            start: Start::Target("probe"),
            lenient: Lenient::Absent,
            ..read(made(&what, "n::t", &[("tests/probe.rs", &*inline)]))
        });
        let what = form("an inline module of a target's root in the sources");
        rows.push(Made {
            start: Start::Source("unit.rs"),
            lenient: Lenient::Absent,
            ..read(made(&what, "n::t", &[("src/unit.rs", &*inline)]))
        });
        let included = make("::core::include!(\"cases.rs\");\n", &other);
        let files = [(LIB, &*included), ("src/cases.rs", &*live)];
        let what = form("an include of a root");
        // The call behind the comment of the second form does not open its line.
        let strict = if opened == "a comment" {
            Strict::Built
        } else {
            Strict::Absent
        };
        rows.push(Made {
            strict,
            ..made(&what, "n::t", &files)
        });
        let direct = make(&format!("\n{BUILT}"), DECOY) + "fn main() {}\n";
        let lenient = if opened == "a comment" {
            Lenient::Unreadable
        } else {
            Lenient::Absent
        };
        for (start, root) in [(Start::Library, LIB), (Start::Binary, MAIN)] {
            let what = form(&format!("the test's function in {root}"));
            rows.push(Made {
                start,
                lenient,
                ..read(made(&what, "t", &[(root, &*direct)]))
            });
        }
    }
    rows.extend([
        read(named(
            "an interpreter line that opens a comment over a path",
            "#!/usr/bin/env tool /*\n#[path = \"named.rs\"]\n// */\n",
        )),
        named(
            "an interpreter line that opens a comment over an applied path",
            "#!/usr/bin/env tool /*\n#[cfg_attr(all(), path = \"named.rs\")]\n// */\n",
        ),
    ]);
    // Both masks show the keyword of the test's function at one offset, and the mask of the whole
    // text shows no header on its line.
    let second = format!("#[cfg(not(test))]\n{DECOY}");
    for (form, opened, header, strict) in [
        (
            "an interpreter line whose raw string ends on the header's line, ahead of a second function under a `cfg`",
            "r#\"",
            "/* \"# */ fn t()",
            Strict::Built,
        ),
        (
            "an interpreter line whose comment ends on the header's line, ahead of a second function under a `cfg`",
            "/*",
            "#[doc = \"*/\\\"\"] fn t()",
            Strict::Absent,
        ),
    ] {
        let first = BUILT.replace("fn t()", header);
        let root = format!("#!/usr/bin/env tool {opened}\n#[cfg(test)]\n{first}{second}");
        rows.push(Made {
            strict,
            ..made(form, "t", &[(LIB, &*root)])
        });
    }
    // Both masks show the keyword here as well. The head of the macro's call, which makes the
    // first function its input, stands in what the line opens, and the compiler's function
    // stands behind other code on its line, where no reader looks.
    let quiet = format!("{QUIET}quiet! {{");
    let live = format!("const A: u8 = 0; {}", BUILT.replace("]\n", "] "));
    for (what, opened, closed) in [("a raw string", "r#\"", "\"#"), ("a comment", "/*", "*/")] {
        let root =
            format!("#!/usr/bin/env tool {opened}\n{quiet} // {closed}\n;\n{DECOY}}}\n{live}");
        let form = format!("an interpreter line that opens {what} over the head of a macro's call");
        rows.push(made(&form, "t", &[(LIB, &*root)]));
    }
    for (form, gate, lenient) in [
        (
            "an interpreter line that opens a comment over a gate no build holds",
            "#!/usr/bin/env tool /*\n#![cfg(any())]\n// */\n",
            Lenient::Unreadable,
        ),
        (
            "an interpreter line whose literal stands ahead of a list, above a gate no build holds",
            "#!\"tool\" [x];\n#![cfg(any())]\n",
            Lenient::Decoy,
        ),
    ] {
        let gated = format!("{gate}{DECOY}");
        rows.push(Made {
            expects: false,
            lenient,
            ..made(form, "m::t", &[(LIB, "mod m;\n"), ("src/m.rs", &*gated)])
        });
    }
    let touching = format!("#!/usr/bin/env tool \"a\"r\"b\"\n{BUILT}");
    rows.push(Made {
        lenient: Lenient::Built,
        ..read(made(
            "an interpreter line on which an `r` ends a string's suffix",
            "t",
            &[(LIB, &*touching)],
        ))
    });
    // The included file's text ends the compiler's comment in the reader's text of the root,
    // which then stands as code between the attribute and the function.
    let alone = "#!/usr/bin/env tool r#\"\n#[should_panic(expected = \"built\")]\n/* \"#\n::core::include!(\"gap.rs\");\n// */\n#[test]\nfn t() {\n    assert!(true, \"decoy\");\n    panic!(\"built\")\n}\n";
    rows.push(Made {
        lenient: Lenient::Untold,
        ..read(made(
            "an include that a mask of the interpreter line alone shows",
            "t",
            &[
                (LIB, alone),
                ("src/gap.rs", "const GAP: &str = \"*/\\\"\";\n"),
            ],
        ))
    });
    rows
}

/// The rows of an include in a root: a name that the compiler decodes, an included file with an
/// interpreter line of its own, a root that the crate's other root includes, and a call whose
/// name the crate can give to another macro.
fn includes() -> Vec<Made> {
    let line = format!("#!/usr/bin/env tool #[should_panic(expected = \"decoy\")]\n{BARE}");
    let bare_main = format!("{line}fn main() {{}}\n");
    let read = |row: Made| Made {
        strict: Strict::Built,
        lenient: Lenient::Built,
        ..row
    };
    let untexted = |row: Made| Made {
        expects: false,
        ..read(row)
    };
    let escaped = [
        (LIB, "::core::include!(\"n\\x61med.rs\");\n"),
        ("src/named.rs", BUILT),
        ("src/n\\x61med.rs", DECOY),
    ];
    let commented = [
        (
            LIB,
            "/*\n::core::include!(\"other.rs\");\n::core::include!(\"\n*/\n::core::include!(\"named.rs\");\n",
        ),
        ("src/named.rs", BUILT),
        ("src/other.rs", DECOY),
    ];
    let held = "const A: u8 = 0;\nmod m {\n    ::core::include!(\"main.rs\");\n}\n";
    let holding = held.replace("main.rs", "lib.rs") + "fn main() {}\n";
    let ahead =
        format!("mod m {{\n    ::core::include!(\"lib.rs\");\n{BUILT}// \"\n}}\nfn main() {{}}\n");
    let two = format!(
        "#!/usr/bin/env tool r#\"\n#[cfg(test)]\n{}// \"#\n#[cfg(not(test))]\n{}fn main() {{}}\n",
        module("m", BUILT),
        module("m", DECOY)
    );
    let cases = "const A: u8 = 0;\n::core::include!(\"cases.rs\");\n";
    let below = format!(
        "#!/usr/bin/env tool /*\n{}",
        BUILT.replace("#[test]", "// */\n#[test]")
    );
    let mut rows = vec![
        made("an escape in an include's name", "t", &escaped),
        read(made(
            "an include in a comment ahead of one",
            "t",
            &commented,
        )),
        untexted(made(
            "an attribute on the interpreter line of an included file",
            "t",
            &[(LIB, cases), ("src/cases.rs", &*line)],
        )),
        read(made(
            "an interpreter line of an included file that opens a comment",
            "t",
            &[(LIB, cases), ("src/cases.rs", &*below)],
        )),
        untexted(made(
            "an attribute on the interpreter line of main.rs, which lib.rs includes",
            "m::t",
            &[(LIB, held), (MAIN, &*bare_main)],
        )),
        Made {
            start: Start::Binary,
            ..untexted(made(
                "an attribute on the interpreter line of lib.rs, which main.rs includes",
                "m::t",
                &[(MAIN, &*holding), (LIB, &*line)],
            ))
        },
        Made {
            start: Start::Binary,
            ..read(made(
                "an interpreter line alone in lib.rs, which main.rs includes",
                "m::t",
                &[(MAIN, &*ahead), (LIB, "#!/usr/bin/env tool r\"")],
            ))
        },
        Made {
            lenient: Lenient::Absent,
            ..read(made(
                "an interpreter line of main.rs that opens a literal, which lib.rs includes",
                "m::t",
                &[(LIB, "::core::include!(\"main.rs\");\n"), (MAIN, &*two)],
            ))
        },
    ];
    let quiet = |name: &str| format!("macro_rules! {name} {{\n    ($($t:tt)*) => {{}};\n}}\n");
    let taken = quiet("include");
    let renamed = quiet("quiet") + "pub(crate) use quiet as include;\n";
    let exported = format!("#[macro_export]\n{taken}");
    let imported = module("names", &renamed) + "use names::include;\n";
    let named = "#![no_std]\nmacro_rules! named {\n    ($n:ident) => {\n        extern crate self as $n;\n    };\n}\nnamed!(std);\nmod names;\n";
    // The compiler's module stands behind other code on its line, where no reader looks.
    let hidden = format!("const A: u8 = 0; {}", module("m", BUILT));
    let other = module("m", DECOY);
    for (form, head, call, names) in [
        ("a macro of the root", &*taken, "include!", ""),
        ("an import of the root", &*imported, "include!", ""),
        (
            "a macro that a module's file exports",
            "mod names;\n",
            "include!",
            &*exported,
        ),
        (
            "a macro that an attribute brings in",
            "#[macro_use]\nmod names;\n",
            "include!",
            &*taken,
        ),
        (
            "a module of the path's first name",
            "#[path = \"names.rs\"]\nmod core;\n",
            "core::include!",
            &*renamed,
        ),
        (
            "an alias of `std` that a macro makes",
            named,
            "::std::include!",
            &*exported,
        ),
        (
            "an alias of the crate",
            "extern crate self as core;\nmod names;\n",
            "::core::include!",
            &*exported,
        ),
        (
            "an alias of the crate by a raw name behind a direction mark",
            "extern crate self as\u{200e}r#core;\nmod names;\n",
            "::core::include!",
            &*exported,
        ),
    ] {
        let root = format!("{head}{call}(\"other.rs\");\n{hidden}");
        let files = [
            (LIB, &*root),
            ("src/other.rs", &*other),
            ("src/names.rs", names),
        ];
        let form = format!("an include whose name {form} takes");
        rows.push(Made {
            strict: UNNAMED,
            ..made(&form, "m::t", &files)
        });
    }
    let absolute = "#[macro_use]\nmod names;\nconst A: u8 = 0 as core::primitive::u8;\n::core::include!(\"cases.rs\");\n";
    let files = [
        (LIB, absolute),
        ("src/names.rs", &*taken),
        ("src/cases.rs", BUILT),
    ];
    let form = "an include by the standard library's path beside a macro of its name";
    rows.push(read(made(form, "t", &files)));
    // The compiler reads the file's first expression and passes over the rest.
    let valued = "const X: u8 =\n::core::include!(\"other.rs\");\n";
    let root = format!("#![allow(incomplete_include)]\n{valued}{hidden}");
    let files = [(LIB, &*root), ("src/other.rs", &*format!("5\n;\n{other}"))];
    let form = "an include in the place of a constant's value";
    rows.push(made(form, "m::t", &files));
    let live = format!("const A: u8 = 0; {}", BUILT.replace("]\n", "] "));
    let within = module("m", &format!("::core::include!(\"other.rs\");\n{live}"));
    let root = format!("extern crate self as core;\nmod names;\n{within}");
    let files = [
        (LIB, &*root),
        ("src/other.rs", DECOY),
        ("src/names.rs", &*exported),
    ];
    let form = "an include of an inline module whose name an alias of the crate takes";
    rows.push(Made {
        strict: UNNAMED,
        ..made(form, "m::t", &files)
    });
    rows
}

/// The rows of a macro's input in which the compiler reads a first `r` into the token ahead of
/// it and the mask does not. In most of them the literal behind the `r` is a plain one, whose `\"`
/// does not end it: the mask takes a raw literal there, which ends at that quote, and a comment
/// that the compiler's literal holds opens in it. The comment hides the compiler's function and
/// ends inside a literal of the compiler's, whose text then stands as code. In the others the
/// compiler's literal is a raw one behind a second `r`, and the mask's plain one runs on.
fn literals() -> Vec<Made> {
    let file = |tokens: &str, live: &str, shown: &str| {
        format!(
            "{QUIET}quiet!({tokens}\"\\\" /* \");\n{live}const S: &str = r#\"*/ );\n{shown}\"#;\n// \"\n"
        )
    };
    let refused = |row: Made| {
        let held = row.files.last().unwrap().0;
        Made {
            strict: Strict::Fault(held, PARTED),
            ..row
        }
    };
    let mut rows = Vec::new();
    for (what, tokens) in [
        ("a string's suffix", "\"a\"r"),
        ("a raw string's suffix", "r#\"a\"#br"),
        ("a character's suffix", "'a'cr"),
        ("a lifetime with a combining mark", "'x\u{301}r"),
        ("a number's suffix with a middle dot", "1x\u{b7}br"),
    ] {
        let root = file(tokens, BUILT, DECOY);
        let form = format!("an `r` that ends {what} ahead of a string");
        rows.push(refused(made(&form, "t", &[(LIB, &*root)])));
    }
    let text = file("\"a\"r", BUILT, DECOY);
    for (what, tokens) in [
        ("a raw string", "\"a\"r#r\"\\\""),
        ("a raw byte string with marks", "'a'r#br#\"\\\"#"),
        (
            "a raw string behind a number with a combining mark",
            "1x\u{301}r#r\"\\\"",
        ),
    ] {
        let shown = module("m", DECOY);
        let root = format!(
            "{QUIET}quiet!({tokens});\nmod m;\nconst S: &str = r#\" );\n{shown}\"#;\n// \"\n"
        );
        let form = format!("an `r` and a sign ahead of {what}");
        let files = [("src/m.rs", BUILT), (LIB, &*root)];
        rows.push(refused(made(&form, "m::t", &files)));
    }
    let form = |place: &str| format!("an `r` that ends a string's suffix, in {place}");
    let files = [(LIB, "mod m;\n"), ("src/m.rs", &*text)];
    rows.push(refused(made(&form("a module file"), "m::t", &files)));
    // The root is checked ahead of this splice, so the included file is checked at its read.
    let within = module("m", "::core::include!(\"cases.rs\");\n");
    let files = [(LIB, &*within), ("src/cases.rs", &*text)];
    let what = form("a file that an inline module includes");
    rows.push(refused(made(&what, "m::t", &files)));
    rows.push(Made {
        start: Start::Target("probe"),
        lenient: Lenient::Absent,
        ..refused(made(
            &form("a target's root"),
            "t",
            &[("tests/probe.rs", &*text)],
        ))
    });
    let listed = format!(
        "const L: [&str; 3] = [\"a\",\"r\",\"\\\" /* \"];\nconst B: &[u8] = br\"\\\";\n{BUILT}// */ \"\n"
    );
    rows.push(Made {
        strict: Strict::Built,
        lenient: Lenient::Built,
        ..made(
            "a string that holds an `r` alone between two others, ahead of a raw one",
            "t",
            &[(LIB, &*listed)],
        )
    });
    rows
}

/// Every row of this file.
pub(crate) fn rows() -> Vec<Made> {
    let input = "macro_rules! decl {\n    ($($t:tt)*) => {};\n}\ndecl! {\n    #[should_panic(expected = \"built\")]\n    #[test]\n    fn t() where u8: Copy,\n    trait Tr: Sized {\n        #![should_panic(expected = \"decoy\")]\n    }\n}\n";
    let form = "a macro's input that holds a trait behind the comma of a `where` clause";
    let mut rows = vec![Made {
        expects: false,
        lenient: Lenient::Unreadable,
        ..made(form, "t", &[(LIB, input)])
    }];
    rows.extend(returns());
    rows.extend(paths());
    rows.extend(interpreter_lines());
    rows.extend(includes());
    rows.extend(literals());
    rows
}

/// A read from one root gives the function that the compiler builds with the text its test
/// expects, or it gives neither: a fault that names the form's file, or no function of the id. No
/// row gives the decoy, and none gives the function without its text. The gate of the strict read
/// is that of a test build. The walk over a package's roots gives what each row states.
#[test]
fn a_read_from_one_root_gives_the_compiler_s_expected_text_or_takes_no_function() {
    let krate = OsStr::new("k");
    for row in rows() {
        let top = Scratch::new("built-text");
        for (file, text) in &row.files {
            let path = top.0.join("crates/k").join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let form = &row.form;
        let expected = if row.expects {
            ExpectedPanic::Text("built".to_owned())
        } else {
            ExpectedPanic::NoText
        };
        let mut reader = Reader::new(&top.0);
        let tested = &mut |attributes: &str| {
            let left_out = attributes.contains("#[cfg(not(test))]");
            constant_gate(attributes).map(|holds| holds && !left_out)
        };
        let own = reader.own_text_in(row.id, krate, row.start, "", tested);
        let said = reader.expected_panic_in(row.id, krate, row.start, "", tested);
        match (row.strict, own, said) {
            (Strict::Built, Ok(own), Ok(said)) => {
                assert!(own.contains("built"), "{form}: {own}");
                assert_eq!(said, expected, "{form}");
            }
            (Strict::Absent, Ok(own), Ok(said)) => {
                assert_eq!((&*own, said), ("", ExpectedPanic::NoText), "{form}");
            }
            (Strict::Fault(file, words), Err(own), Err(said)) => {
                for fault in [own, said] {
                    let told = fault.error().to_string();
                    assert!(told.contains(words), "{form}: {told}");
                    assert_eq!(fault.path(), top.0.join("crates/k").join(file), "{form}");
                }
            }
            (strict, own, said) => {
                panic!("{form}: {strict:?} is stated, and the read is {own:?}, {said:?}")
            }
        }
        let own = reader.own_text(row.id, krate).unwrap();
        let lenient = match reader.expected_panic(row.id, krate).unwrap() {
            _ if own.is_empty() => Lenient::Absent,
            ExpectedPanic::Unreadable => Lenient::Unreadable,
            ExpectedPanic::Text(text) if text == "decoy" => Lenient::Decoy,
            said if said == expected => Lenient::Built,
            ExpectedPanic::NoText => Lenient::Untold,
            other => panic!("{form}: the walk over the roots gives {other:?}"),
        };
        assert_eq!(lenient, row.lenient, "{form}");
    }
}
