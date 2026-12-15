//! The restated rule declares what the build script wrote for the checkout, the reader resolves
//! a tool's test and a case's test through it on a planted tools package and on the checkout's,
//! and each entry the script refuses is refused here with the script's reason.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::symlink;
use std::path::Path;

use super::{GENERATED, list, spliced};
use crate::control_text::Reader;
use crate::control_text::roots::read_source;
use crate::paths::tests::Scratch;

const TOOLS_INCLUDE: &str = "include!(concat!(env!(\"OUT_DIR\"), \"/tools.rs\"));\n";
const CASES_INCLUDE: &str = "include!(concat!(env!(\"OUT_DIR\"), \"/cases.rs\"));\n";
const TOOLS: &str = "kestrike-tools";

fn written(top: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = top.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

/// A checkout whose tools package holds two tools, one of them a directory with a unit test file
/// of its own, and two cases, one of them a directory with a module below it. A second package
/// holds the same includes and is no tools package.
fn planted(name: &str) -> Scratch {
    let top = Scratch::new(name);
    let tools_root = format!("//! Tools.\n{TOOLS_INCLUDE}");
    let cases_root = format!("//! Cases.\n{CASES_INCLUDE}\n#[test]\nfn rooted() {{}}\n");
    written(
        &top.0,
        &[
            ("crates/kestrike-tools/Cargo.toml", "[package]\n"),
            ("crates/kestrike-tools/src/lib.rs", "pub mod tools;\n"),
            ("crates/kestrike-tools/src/tools/mod.rs", &tools_root),
            (
                "crates/kestrike-tools/src/tools/alpha.rs",
                "#[cfg(test)]\nmod tests {\n    #[test]\n    fn holds() {\n        assert!(alpha());\n    }\n}\n",
            ),
            (
                "crates/kestrike-tools/src/tools/beta/mod.rs",
                "#[cfg(test)]\nmod tests;\n",
            ),
            (
                "crates/kestrike-tools/src/tools/beta/tests.rs",
                "#[test]\nfn holds() {\n    assert!(beta());\n}\n\nfn helper() {}\n",
            ),
            ("crates/kestrike-tools/src/tools/notes.md", "no module\n"),
            ("crates/kestrike-tools/tests/tools.rs", &cases_root),
            (
                "crates/kestrike-tools/tests/single.rs",
                "#[test]\nfn holds() {\n    assert!(single());\n}\n",
            ),
            ("crates/kestrike-tools/tests/grouped/mod.rs", "mod inner;\n"),
            (
                "crates/kestrike-tools/tests/grouped/inner.rs",
                "#[test]\nfn holds() {\n    assert!(grouped());\n}\n",
            ),
            ("crates/kestrike-tools/tests/recorded.json", "{}\n"),
            ("crates/other/Cargo.toml", "[package]\n"),
            ("crates/other/src/lib.rs", "pub mod tools;\n"),
            ("crates/other/src/tools/mod.rs", &tools_root),
            (
                "crates/other/src/tools/alpha.rs",
                "#[test]\nfn holds() {}\n",
            ),
            ("crates/other/tests/tools.rs", &cases_root),
            ("crates/other/tests/single.rs", "#[test]\nfn holds() {}\n"),
        ],
    );
    top
}

/// The lines of a file the build script generated that declare a module: every line but its
/// first, the assertion on the package's place, and its last, the `tools!` call or the constant
/// `CASES`.
fn declared_lines(generated: &str) -> String {
    let lines: Vec<&str> = generated.lines().collect();
    let inner = &lines[1..lines.len() - 1];
    inner.iter().map(|line| format!("{line}\n")).collect()
}

/// The build script wrote `OUT_DIR/tools.rs` and `OUT_DIR/cases.rs` for this build of the
/// package. The restated rule, given the package's directory as Cargo names it, writes the same
/// module declarations byte for byte, and the control-text reader reads each including file with
/// them in the include's place, so the reader's tool modules and cases are the build's own.
#[test]
fn the_restated_rule_declares_the_modules_the_build_script_wrote_for_the_checkout() {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wrote = [
        include_str!(concat!(env!("OUT_DIR"), "/tools.rs")),
        include_str!(concat!(env!("OUT_DIR"), "/cases.rs")),
    ];
    for (generated, wrote) in GENERATED.iter().zip(wrote) {
        let declared = generated.declarations(package).unwrap();
        assert!(declared.lines().count() >= 4, "{}", generated.file);
        assert_eq!(declared, declared_lines(wrote), "{}", generated.file);
        // The control-text reader reads the including file with those declarations in place.
        let read = read_source(&package.join(generated.includer)).unwrap();
        let read = read.expect("the including file reads");
        assert!(read.contains(declared.trim_end()), "{}", generated.file);
    }
}

/// An include reads as its declarations in the one file of a tools package that includes that
/// list, at a line's start and in code. The same line in another package, in another file of the
/// tools package, in a comment or in a string, and an include of another generated file, each
/// stay as written.
#[test]
fn an_include_reads_as_its_declarations_in_its_own_file_of_a_tools_package_alone() {
    let top = planted("generated-spliced");
    let package = top.0.join("crates").join(TOOLS);
    let tools = package.join("src/tools");
    let spliced_at = |path: &Path, text: &str| spliced(text.to_owned(), path).unwrap();
    let root = fs::read_to_string(tools.join("mod.rs")).unwrap();
    let alpha = tools.join("alpha.rs");
    let beta = tools.join("beta/mod.rs");
    let declared =
        format!("#[path = {alpha:?}]\npub mod alpha;\n#[path = {beta:?}]\npub mod beta;\n");
    assert_eq!(
        spliced_at(&tools.join("mod.rs"), &root),
        root.replace(TOOLS_INCLUDE, &declared)
    );
    let cases = package.join("tests");
    let (grouped, single) = (cases.join("grouped/mod.rs"), cases.join("single.rs"));
    let declared =
        format!("#[path = {grouped:?}]\nmod grouped;\n#[path = {single:?}]\nmod single;\n");
    let root = fs::read_to_string(cases.join("tools.rs")).unwrap();
    assert_eq!(
        spliced_at(&cases.join("tools.rs"), &root),
        root.replace(CASES_INCLUDE, &declared)
    );
    let indented = format!("mod held {{\n    {TOOLS_INCLUDE}}}\n");
    let read = spliced_at(&tools.join("mod.rs"), &indented);
    assert!(
        read.contains("pub mod alpha;") && !read.contains("include!"),
        "{read}"
    );
    // The script writes a root as a string literal, and the walk reads a literal's text as the
    // path, so a root that a literal would escape is refused.
    let quoted = top.0.join("a\"b/crates").join(TOOLS).join("src/tools");
    fs::create_dir_all(&quoted).unwrap();
    file(&quoted, "alpha.rs");
    let refused = spliced(TOOLS_INCLUDE.to_owned(), &quoted.join("mod.rs")).unwrap_err();
    assert_eq!(refused.path(), quoted.join("alpha.rs"));
    let words = refused.error().to_string();
    assert!(words.contains("a string literal escapes"), "{words}");
    let other = top.0.join("crates/other");
    for (path, text) in [
        (other.join("src/tools/mod.rs"), TOOLS_INCLUDE.to_owned()),
        (other.join("tests/tools.rs"), CASES_INCLUDE.to_owned()),
        (package.join("src/lib.rs"), TOOLS_INCLUDE.to_owned()),
        (tools.join("mod.rs"), CASES_INCLUDE.to_owned()),
        (cases.join("tools.rs"), TOOLS_INCLUDE.to_owned()),
        (tools.join("mod.rs"), format!("// {TOOLS_INCLUDE}")),
        (tools.join("mod.rs"), format!("/*\n{TOOLS_INCLUDE}*/\n")),
        (
            tools.join("mod.rs"),
            format!("const TEXT: &str = \"\n{TOOLS_INCLUDE}\";\n"),
        ),
        (
            tools.join("mod.rs"),
            TOOLS_INCLUDE.replace("tools.rs", "judges.rs"),
        ),
        (tools.join("mod.rs"), format!("fn f() {{}} {TOOLS_INCLUDE}")),
        (tools.join("mod.rs"), "pub mod alpha;\n".to_owned()),
    ] {
        assert_eq!(
            spliced_at(&path, &text),
            text,
            "{}: {text:?}",
            path.display()
        );
    }
}

/// A tool's test resolves from the library's root through the tool rule, and a case's test from
/// the root of the target `tools` through the case rule, in the tools package alone. A name the
/// module does not hold, a function that is no test, a module that is no entry and a target with
/// no root each name no test.
#[test]
fn a_planted_tools_package_resolves_a_tool_s_test_and_a_case_s_test() {
    let top = planted("generated-reader");
    let mut reader = Reader::new(&top.0);
    let tools = OsStr::new(TOOLS);
    for (id, body) in [
        ("tools::alpha::tests::holds", "assert!(alpha());"),
        ("tools::beta::tests::holds", "assert!(beta());"),
    ] {
        assert!(reader.declares_test(id, tools).unwrap(), "{id}");
        let text = reader.control_text(id, tools).unwrap();
        assert!(
            text.contains("#[test]") && text.contains(body),
            "{id}: {text}"
        );
    }
    for id in [
        "tools::alpha::tests::absent",
        "tools::beta::tests::helper",
        "tools::notes::holds",
        "tools::gamma::tests::holds",
    ] {
        assert!(!reader.declares_test(id, tools).unwrap(), "{id}");
    }
    for (id, body) in [
        ("single::holds", "assert!(single());"),
        ("grouped::inner::holds", "assert!(grouped());"),
        ("rooted", "fn rooted() {}"),
    ] {
        let declared = reader.declares_test_from(id, tools, Some("tools"));
        assert!(declared.unwrap(), "{id}");
        let text = reader.control_text_from(id, tools, Some("tools")).unwrap();
        assert!(
            text.starts_with("#[test]") && text.contains(body),
            "{id}: {text}"
        );
        // A case is no module of the library.
        assert!(!reader.declares_test(id, tools).unwrap(), "{id}");
    }
    for (id, target) in [
        ("single::absent", "tools"),
        ("recorded::holds", "tools"),
        ("tools::alpha::tests::holds", "tools"),
        ("single::holds", "absent"),
    ] {
        let declared = reader.declares_test_from(id, tools, Some(target));
        assert!(!declared.unwrap(), "{id} in {target}");
        let text = reader.control_text_from(id, tools, Some(target)).unwrap();
        assert_eq!(text, "", "{id} in {target}");
    }
    let other = OsStr::new("other");
    assert!(!reader.declares_test("tools::alpha::holds", other).unwrap());
    let declared = reader.declares_test_from("single::holds", other, Some("tools"));
    assert!(!declared.unwrap());
    for (krate, target) in [
        ("*", "tools"),
        ("a/b", "tools"),
        (TOOLS, "a/b"),
        (TOOLS, ".."),
    ] {
        let refused = reader.declares_test_from("single::holds", OsStr::new(krate), Some(target));
        let kind = refused.unwrap_err().error().kind();
        assert_eq!(kind, std::io::ErrorKind::InvalidInput, "{krate} {target}");
    }
}

/// The checkout's tools package resolves through the same two rules: a unit test of a tool, the
/// library's one test under `tools::` that the registry ignores, the word check of the target
/// `tools` and that target's own root test.
#[test]
fn the_checkout_s_tools_package_resolves_a_tool_s_test_and_a_case_s_test() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut reader = Reader::new(&top);
    let tools = OsStr::new(TOOLS);
    for id in [
        "tools::lane_read::tests::each_word_the_lane_script_starts_is_one_the_tool_serves",
        "tools::measure_trace::linux::tests::a_thread_the_traced_case_starts_makes_its_calls_with_no_tracer_stop",
    ] {
        assert!(reader.declares_test(id, tools).unwrap(), "{id}");
        let name = id.rsplit("::").next().unwrap();
        let text = reader.control_text(id, tools).unwrap();
        assert!(text.contains(&format!("fn {name}()")), "{id}: {text}");
    }
    for id in [
        "readiness_words::walking::every_word_row_of_the_tables_holds",
        "every_entry_of_tests_is_a_case",
    ] {
        let declared = reader.declares_test_from(id, tools, Some("tools"));
        assert!(declared.unwrap(), "{id}");
        let name = id.rsplit("::").next().unwrap();
        let text = reader.control_text_from(id, tools, Some("tools")).unwrap();
        assert!(text.contains(&format!("fn {name}()")), "{id}: {text}");
        assert!(!reader.declares_test(id, tools).unwrap(), "{id}");
    }
    let absent = "readiness_words::walking::no_such_case";
    let declared = reader.declares_test_from(absent, tools, Some("tools"));
    assert!(!declared.unwrap());
}

fn file(directory: &Path, name: &str) {
    fs::write(directory.join(name), "").unwrap();
}

fn module_directory(directory: &Path, name: &str) {
    fs::create_dir(directory.join(name)).unwrap();
    file(&directory.join(name), "mod.rs");
}

/// What a row of [`REFUSED`] plants at its entry's name.
enum Planted {
    File,
    EmptyDirectory,
    ModuleDirectory,
    LinkTo(&'static str),
    Fifo,
}

impl Planted {
    fn at(&self, directory: &Path, name: &str) {
        let path = directory.join(name);
        match self {
            Self::File => file(directory, name),
            Self::EmptyDirectory => fs::create_dir(path).unwrap(),
            Self::ModuleDirectory => module_directory(directory, name),
            Self::LinkTo(target) => symlink(target, path).unwrap(),
            Self::Fifo => {
                let path = std::ffi::CString::new(path.into_os_string().into_vec()).unwrap();
                // SAFETY: `path` is a NUL-terminated string that lives across the call.
                assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
            }
        }
    }
}

const OUTSIDE: &str = "the module name is outside [a-z][a-z0-9_]*";
const RESERVED: &str =
    "the module name is a Rust keyword or one of [\"std\", \"tests\"], which the build reserves";

/// Each row names one entry the build script refuses, beside the two entries of
/// [`listed_directory`] that it takes, with the reason the script gives for it.
const REFUSED: [(&str, Planted, &str); 11] = [
    ("linked.rs", Planted::LinkTo("alpha.rs"), "a link"),
    ("linked", Planted::LinkTo("beta"), "a link"),
    (
        "bare",
        Planted::EmptyDirectory,
        "a directory that holds no regular file mod.rs",
    ),
    ("Upper.rs", Planted::File, OUTSIDE),
    ("9x.rs", Planted::File, OUTSIDE),
    ("_x.rs", Planted::File, OUTSIDE),
    ("a-b", Planted::ModuleDirectory, OUTSIDE),
    ("fn.rs", Planted::File, RESERVED),
    ("tests", Planted::ModuleDirectory, RESERVED),
    (
        "beta.rs",
        Planted::File,
        "a file beside the directory beta/ of the same module",
    ),
    (
        "pipe.rs",
        Planted::Fifo,
        "neither a regular file nor a directory",
    ),
];

const FORM: &str = "is a regular file <id>.rs or a directory <id>/ that holds a regular file mod.rs, with <id> matching [a-z][a-z0-9_]*";

/// A directory that holds the tool `alpha`, a file, the tool `beta`, a directory, the including
/// file and four entries the script passes over: a file named with a leading `.`, a file and a
/// link to a file that are not named `*.rs`, and a link that leads nowhere.
fn listed_directory(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    for name in ["alpha.rs", "mod.rs", ".hidden.rs", "notes.md"] {
        file(&scratch.0, name);
    }
    module_directory(&scratch.0, "beta");
    symlink("alpha.rs", scratch.0.join("alias")).unwrap();
    symlink("gone", scratch.0.join("dangling")).unwrap();
    scratch
}

/// `list` gives the modules in the order of their entry names' bytes, each with its root under
/// the directory as named, and passes over the including file and every entry that is no
/// candidate. Each entry the script refuses is refused with its path, the script's reason and
/// the form the script states, and of two such entries the one whose name sorts first.
#[test]
fn an_entry_the_build_script_refuses_is_refused_with_the_script_s_reason() {
    let taken = ["std", "tests"];
    let clean = listed_directory("generated-listed");
    let prefix = clean.0.to_str().unwrap();
    let modules = list(&clean.0, "mod.rs", &taken).unwrap();
    let found: Vec<(&str, &str)> = modules
        .iter()
        .map(|module| (module.id.as_str(), module.root.as_str()))
        .collect();
    let roots = [
        format!("{prefix}/alpha.rs"),
        format!("{prefix}/beta/mod.rs"),
    ];
    assert_eq!(found, [("alpha", &*roots[0]), ("beta", &*roots[1])]);
    // With no entry skipped, the including file is an entry, and its name is a keyword.
    let unskipped = list(&clean.0, "absent.rs", &taken).unwrap_err();
    assert_eq!(unskipped.path(), clean.0.join("mod.rs"));
    for (entry, planted, reason) in REFUSED {
        let scratch = listed_directory("generated-refused");
        planted.at(&scratch.0, entry);
        let refused = list(&scratch.0, "mod.rs", &taken).expect_err(entry);
        assert_eq!(refused.path(), scratch.0.join(entry), "{entry}");
        assert_eq!(refused.error().kind(), std::io::ErrorKind::InvalidData);
        let prefix = scratch.0.to_str().unwrap();
        let words =
            format!("{reason}; a directory, a link to one or a `*.rs` entry of {prefix} {FORM}");
        assert_eq!(refused.error().to_string(), words, "{entry}");
    }
    let scratch = listed_directory("generated-unnamed");
    let unnamed = OsString::from_vec(b"\xff.rs".to_vec());
    fs::write(scratch.0.join(&unnamed), "").unwrap();
    let refused = list(&scratch.0, "mod.rs", &taken).unwrap_err();
    assert_eq!(refused.path(), scratch.0.join(&unnamed));
    let words = refused.error().to_string();
    assert!(words.starts_with("the name is not UTF-8; "), "{words}");
    // `Upper.rs` sorts ahead of `zebra-1.rs`, so its refusal is the one reported.
    let scratch = listed_directory("generated-first");
    file(&scratch.0, "zebra-1.rs");
    file(&scratch.0, "Upper.rs");
    let refused = list(&scratch.0, "mod.rs", &taken).unwrap_err();
    assert_eq!(refused.path(), scratch.0.join("Upper.rs"));
    // The case rule reserves the name of its own including file.
    let scratch = listed_directory("generated-cases");
    fs::rename(scratch.0.join("mod.rs"), scratch.0.join("tools.rs")).unwrap();
    module_directory(&scratch.0, "tools");
    let taken = ["std", "tools"];
    let refused = list(&scratch.0, "tools.rs", &taken).unwrap_err();
    assert_eq!(refused.path(), scratch.0.join("tools"));
    let words = refused.error().to_string();
    assert!(words.contains("one of [\"std\", \"tools\"]"), "{words}");
    let absent = list(&scratch.0.join("absent"), "mod.rs", &taken).unwrap_err();
    assert_eq!(absent.error().kind(), std::io::ErrorKind::NotFound);
}

/// A tools package with an entry the script refuses has no build, so a lookup that reaches the
/// including file fails with the entry's refusal, where a lookup that stops above it answers.
/// Each list refuses the name its own including file reserves: `tests` among the tools, which is
/// a case's name, and `tools` among the cases.
#[test]
fn a_refused_entry_fails_each_lookup_that_reads_its_including_file() {
    let top = planted("generated-unbuilt");
    let package = top.0.join("crates").join(TOOLS);
    file(&package.join("src/tools"), "tests.rs");
    module_directory(&package.join("tests"), "tools");
    let mut reader = Reader::new(&top.0);
    let tools = OsStr::new(TOOLS);
    let refused = reader.declares_test("tools::alpha::tests::holds", tools);
    let refused = refused.unwrap_err();
    assert_eq!(refused.path(), package.join("src/tools/tests.rs"));
    assert_eq!(refused.error().kind(), std::io::ErrorKind::InvalidData);
    let words = refused.error().to_string();
    assert!(words.contains("one of [\"std\", \"tests\"]"), "{words}");
    let refused = reader.control_text_from("single::holds", tools, Some("tools"));
    let refused = refused.unwrap_err();
    assert_eq!(refused.path(), package.join("tests/tools"));
    let words = refused.error().to_string();
    assert!(words.contains("one of [\"std\", \"tools\"]"), "{words}");
    assert!(!reader.declares_test("absent::holds", tools).unwrap());
    assert!(!reader.declares_test("tools", tools).unwrap());
}
