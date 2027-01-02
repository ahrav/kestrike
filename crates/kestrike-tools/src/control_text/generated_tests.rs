//! The restated rule declares what the build script wrote for the checkout, the reader resolves
//! a tool's test and a case's test through it on a planted tools package and on the checkout's,
//! and `list` refuses each entry of the table [`REFUSED`] with the entry's path and the reason
//! the table specifies.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::{
    Build, GENERATED, KEYWORDS, LIMIT, Module, PROBED, includes_item, list_within, spliced,
    spliced_with,
};
use crate::control_text::declarations::nested;
use crate::control_text::roots::read_source;
use crate::control_text::{Reader, Start};
use crate::paths::tests::Scratch;
use crate::rust_text::code_text;

const TOOLS_INCLUDE: &str = "include!(concat!(env!(\"OUT_DIR\"), \"/tools.rs\"));\n";
const CASES_INCLUDE: &str =
    "::core::include!(::core::concat!(::core::env!(\"OUT_DIR\"), \"/cases.rs\"));\n";
const TOOLS: &str = "kestrike-tools";

/// The script's own call: the listed directory is the file the list is read for, and the
/// ceiling is the limit of a root.
fn list(
    directory: &Path,
    skip: &str,
    taken: &[&str],
) -> Result<Vec<Module>, crate::ownership::PathError> {
    list_within(directory, skip, taken, directory, LIMIT)
}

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
    planted_under(&top.0);
    top
}

/// The files of [`planted`], written under the directory `top`.
fn planted_under(top: &Path) {
    let tools_root = format!("//! Tools.\n{TOOLS_INCLUDE}");
    let cases_root = format!("//! Cases.\n{CASES_INCLUDE}\n#[test]\nfn rooted() {{}}\n");
    written(
        top,
        &[
            (
                "crates/kestrike-tools/Cargo.toml",
                "[package]\nname = \"kestrike-tools\"\nedition = \"2024\"\n",
            ),
            ("crates/kestrike-tools/build.rs", "fn main() {}\n"),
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
            ("crates/other/Cargo.toml", "[package]\nname = \"other\"\n"),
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
/// package. Rendering the modules from `list` reproduces the script's declarations byte for
/// byte. The splice declares the same modules in the same order, and each root it names, joined
/// to the including file's directory, is the script's root. The control-text reader reads each
/// including file with those declarations in place.
#[test]
fn the_restated_rule_declares_the_modules_the_build_script_wrote_for_the_checkout() {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wrote = [
        include_str!(concat!(env!("OUT_DIR"), "/tools.rs")),
        include_str!(concat!(env!("OUT_DIR"), "/cases.rs")),
    ];
    for (generated, wrote) in GENERATED.iter().zip(wrote) {
        let file = generated.includer;
        let listed = package.join(generated.directory);
        let modules = list(&listed, generated.skip, generated.taken).unwrap();
        assert!(modules.len() >= 2, "{file}");
        let visibility = if generated.public { "pub " } else { "" };
        let script: String = modules
            .iter()
            .map(|module| {
                let (root, id) = (&module.root, &module.id);
                format!("#[path = {root:?}]\n{visibility}mod {id};\n")
            })
            .collect();
        assert_eq!(script, declared_lines(wrote), "{file}");
        let includer = package.join(generated.includer);
        let directory = includer.parent().unwrap();
        let declared = generated.declarations(package, &includer, LIMIT).unwrap();
        let mut lines = declared.lines();
        for module in &modules {
            let path = lines.next().unwrap();
            let relative = path.strip_prefix("#[path = \"");
            let relative = relative.and_then(|rest| rest.strip_suffix("\"]"));
            let relative = relative.unwrap_or_else(|| panic!("{file}: {path}"));
            assert_eq!(directory.join(relative), Path::new(&module.root), "{file}");
            let declaration = format!("{visibility}mod {};", module.id);
            assert_eq!(lines.next(), Some(&*declaration), "{file}");
        }
        assert_eq!(lines.next(), None, "{file}");
        let read = read_source(&includer).unwrap();
        let read = read.expect("the including file reads");
        assert!(read.contains(declared.trim_end()), "{file}");
    }
}

/// An include reads as its declarations in the one file of a tools package that includes that
/// list, at a line's start, in code and outside every block. Each generated `#[path]` names a
/// module file relative to the including file's directory, so the text is the same under any
/// top directory. The same line in another package, in another file of the tools package, in a
/// comment, a string or a block, and an include of another generated file, each stay as written.
#[test]
fn an_include_reads_as_its_declarations_in_its_own_file_of_a_tools_package_alone() {
    let top = planted("generated-spliced");
    let package = top.0.join("crates").join(TOOLS);
    let tools = package.join("src/tools");
    let spliced_at = |path: &Path, text: &str| spliced(text.to_owned(), path).unwrap();
    let tools_root = fs::read_to_string(tools.join("mod.rs")).unwrap();
    let declared =
        "#[path = \"alpha.rs\"]\npub mod alpha;\n#[path = \"beta/mod.rs\"]\npub mod beta;\n";
    let tools_read = tools_root.replace(TOOLS_INCLUDE, declared);
    assert_eq!(spliced_at(&tools.join("mod.rs"), &tools_root), tools_read);
    let cases = package.join("tests");
    let declared =
        "#[path = \"grouped/mod.rs\"]\nmod grouped;\n#[path = \"single.rs\"]\nmod single;\n";
    let cases_root = fs::read_to_string(cases.join("tools.rs")).unwrap();
    let cases_read = cases_root.replace(CASES_INCLUDE, declared);
    assert_eq!(spliced_at(&cases.join("tools.rs"), &cases_root), cases_read);
    let escaped = "a\"b\\c\u{301} target_arch";
    let odd = top.0.join(escaped);
    planted_under(&odd);
    let odd_package = odd.join("crates").join(TOOLS);
    for (includer, root, read) in [
        ("src/tools/mod.rs", &tools_root, &tools_read),
        ("tests/tools.rs", &cases_root, &cases_read),
    ] {
        let text = spliced_at(&odd_package.join(includer), root);
        assert_eq!(&text, read, "{includer}");
        for part in [escaped, "\\", "\u{301}", "target_arch"] {
            assert!(!text.contains(part), "{includer}: {part:?} in {text}");
        }
    }
    let mut reader = Reader::new(&odd);
    let name = OsStr::new(TOOLS);
    let tool = "tools::beta::tests::holds";
    assert!(
        reader
            .declares_test_from(tool, name, Start::Library)
            .unwrap()
    );
    let text = reader
        .control_text_from(tool, name, Start::Library)
        .unwrap();
    assert!(text.contains("assert!(beta());"), "{text}");
    let case = "grouped::inner::holds";
    let declared = reader.declares_test_from(case, name, Start::Target("tools"));
    assert!(declared.unwrap());
    let text = reader
        .control_text_from(case, name, Start::Target("tools"))
        .unwrap();
    assert!(text.contains("assert!(grouped());"), "{text}");
    let other = top.0.join("crates/other");
    for (path, text) in [
        (other.join("src/tools/mod.rs"), TOOLS_INCLUDE.to_owned()),
        (other.join("tests/tools.rs"), CASES_INCLUDE.to_owned()),
        (package.join("src/lib.rs"), TOOLS_INCLUDE.to_owned()),
        (tools.join("mod.rs"), CASES_INCLUDE.to_owned()),
        (cases.join("tools.rs"), TOOLS_INCLUDE.to_owned()),
        // A macro that a case module exports takes each bare name of a call in the target's root.
        (
            cases.join("tools.rs"),
            CASES_INCLUDE.replace("::core::", ""),
        ),
        (
            cases.join("tools.rs"),
            CASES_INCLUDE.replace("::core::env", "env"),
        ),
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
        (
            tools.join("mod.rs"),
            format!("mod held {{\n    {TOOLS_INCLUDE}}}\n"),
        ),
        (tools.join("mod.rs"), "pub mod alpha;\n".to_owned()),
    ] {
        assert_eq!(
            spliced_at(&path, &text),
            text,
            "{}: {text:?}",
            path.display()
        );
    }
    let root = cases.join("tools.rs");
    let aliased = format!("extern crate self as core;\n{CASES_INCLUDE}");
    let refused = spliced(aliased, &root).unwrap_err();
    assert_eq!(refused.path(), root);
    let words = "the file gives the name `core` to another crate";
    assert!(refused.error().to_string().starts_with(words));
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
        assert!(
            reader
                .declares_test_from(id, tools, Start::Library)
                .unwrap(),
            "{id}"
        );
        let text = reader.control_text_from(id, tools, Start::Library).unwrap();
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
        assert!(
            !reader
                .declares_test_from(id, tools, Start::Library)
                .unwrap(),
            "{id}"
        );
    }
    for (id, body) in [
        ("single::holds", "assert!(single());"),
        ("grouped::inner::holds", "assert!(grouped());"),
        ("rooted", "fn rooted() {}"),
    ] {
        let declared = reader.declares_test_from(id, tools, Start::Target("tools"));
        assert!(declared.unwrap(), "{id}");
        let text = reader
            .control_text_from(id, tools, Start::Target("tools"))
            .unwrap();
        assert!(
            text.starts_with("#[test]") && text.contains(body),
            "{id}: {text}"
        );
        // A case is no module of the library.
        assert!(
            !reader
                .declares_test_from(id, tools, Start::Library)
                .unwrap(),
            "{id}"
        );
    }
    for (id, target) in [
        ("single::absent", "tools"),
        ("recorded::holds", "tools"),
        ("tools::alpha::tests::holds", "tools"),
        ("single::holds", "absent"),
    ] {
        let declared = reader.declares_test_from(id, tools, Start::Target(target));
        assert!(!declared.unwrap(), "{id} in {target}");
        let text = reader
            .control_text_from(id, tools, Start::Target(target))
            .unwrap();
        assert_eq!(text, "", "{id} in {target}");
    }
    let other = OsStr::new("other");
    assert!(
        !reader
            .declares_test_from("tools::alpha::holds", other, Start::Library)
            .unwrap()
    );
    let declared = reader.declares_test_from("single::holds", other, Start::Target("tools"));
    assert!(!declared.unwrap());
    for (krate, target) in [
        ("*", "tools"),
        ("a/b", "tools"),
        (TOOLS, "a/b"),
        (TOOLS, ".."),
    ] {
        let refused =
            reader.declares_test_from("single::holds", OsStr::new(krate), Start::Target(target));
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
        assert!(
            reader
                .declares_test_from(id, tools, Start::Library)
                .unwrap(),
            "{id}"
        );
        let name = id.rsplit("::").next().unwrap();
        let text = reader.control_text_from(id, tools, Start::Library).unwrap();
        assert!(text.contains(&format!("fn {name}()")), "{id}: {text}");
    }
    for id in [
        "readiness_words::walking::every_word_row_of_the_tables_holds",
        "every_entry_of_tests_is_a_case",
    ] {
        let declared = reader.declares_test_from(id, tools, Start::Target("tools"));
        assert!(declared.unwrap(), "{id}");
        let name = id.rsplit("::").next().unwrap();
        let text = reader
            .control_text_from(id, tools, Start::Target("tools"))
            .unwrap();
        assert!(text.contains(&format!("fn {name}()")), "{id}: {text}");
        assert!(
            !reader
                .declares_test_from(id, tools, Start::Library)
                .unwrap(),
            "{id}"
        );
    }
    let absent = "readiness_words::walking::no_such_case";
    let declared = reader.declares_test_from(absent, tools, Start::Target("tools"));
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

/// Each row names one entry that `list` refuses beside the two entries of [`listed_directory`]
/// that `list` accepts, the fixture at the rejected path, and the expected reason for rejection.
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
/// candidate. `list` refuses each entry of [`REFUSED`] with the entry's path, the kind
/// `InvalidData` and a message containing the row's reason, the directory's path and [`FORM`].
#[test]
fn an_entry_the_build_script_refuses_is_refused_with_its_path_and_this_file_s_reason() {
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
    let refused = reader.declares_test_from("tools::alpha::tests::holds", tools, Start::Library);
    let refused = refused.unwrap_err();
    assert_eq!(refused.path(), package.join("src/tools/tests.rs"));
    assert_eq!(refused.error().kind(), std::io::ErrorKind::InvalidData);
    let words = refused.error().to_string();
    assert!(words.contains("one of [\"std\", \"tests\"]"), "{words}");
    let refused = reader.control_text_from("single::holds", tools, Start::Target("tools"));
    let refused = refused.unwrap_err();
    assert_eq!(refused.path(), package.join("tests/tools"));
    let words = refused.error().to_string();
    assert!(words.contains("one of [\"std\", \"tools\"]"), "{words}");
    assert!(
        !reader
            .declares_test_from("absent::holds", tools, Start::Library)
            .unwrap()
    );
    assert!(
        !reader
            .declares_test_from("tools", tools, Start::Library)
            .unwrap()
    );
}

/// A `cfg` on the generated include gates the whole list; the same attribute on the first
/// module declaration gates only that module.
/// The splice and the reader each reject an outer attribute on the generated include and report
/// the including file's path:
/// for an attribute on one line, for one that spans lines and for one with a doc comment between
/// it and the include. An inner attribute, which
/// applies to the whole file, reads on.
#[test]
fn an_outer_attribute_on_a_generated_include_is_refused() {
    let top = planted("generated-attributed");
    let includer = top.0.join("crates").join(TOOLS).join("tests/tools.rs");
    let tools = OsStr::new(TOOLS);
    for attribute in [
        "#[cfg(any())]\n",
        "#[cfg(any(\n    target_arch = \"x86_64\",\n    target_arch = \"aarch64\",\n))]\n",
        "#[cfg(any())]\n/// Cases.\n",
    ] {
        let text = format!("{attribute}{CASES_INCLUDE}");
        let refused = spliced(text.clone(), &includer).expect_err(attribute);
        assert_eq!(refused.path(), includer, "{attribute}");
        assert_eq!(refused.error().kind(), std::io::ErrorKind::InvalidData);
        let words = refused.error().to_string();
        assert!(
            words.contains("an outer attribute on the include"),
            "{words}"
        );
        fs::write(&includer, &text).unwrap();
        let mut reader = Reader::new(&top.0);
        let refused = reader.declares_test_from("single::holds", tools, Start::Target("tools"));
        assert_eq!(refused.expect_err(attribute).path(), includer);
    }
    let text = format!("#![allow(dead_code)]\n/// Cases.\n{CASES_INCLUDE}");
    let read = spliced(text.clone(), &includer).unwrap();
    assert!(read.ends_with("mod single;\n"), "{read}");
    fs::write(&includer, &text).unwrap();
    let mut reader = Reader::new(&top.0);
    let declared = reader.declares_test_from("single::holds", tools, Start::Target("tools"));
    assert!(declared.unwrap());
}

fn quoted(text: &str) -> Vec<String> {
    let words = text.split('"').skip(1).step_by(2);
    words.map(str::to_owned).collect()
}

fn call_words(code: &str) -> Vec<Vec<String>> {
    let calls = code.split("list(&package.join(").skip(1);
    let calls = calls.map(|call| quoted(call.split_once(")?;").unwrap().0));
    calls.collect()
}

fn script_lists(script: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let code = code_text(script, Path::new("build.rs")).unwrap();
    let (_, block) = code.split_once("const KEYWORDS: &[&str] = &[").unwrap();
    let (block, _) = block.split_once("];").unwrap();
    (quoted(block), call_words(&code))
}

const SCRIPT: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/build.rs"));

/// The keyword list is the build script's, word for word, and each row of the generated files
/// holds the directory, the skipped entry and the reserved names of the script's own call of its
/// `list`, as the script's text states them. A word added to or removed from one list alone
/// fails this case.
#[test]
fn the_keywords_and_the_list_parameters_are_the_build_script_s() {
    let (keywords, calls) = script_lists(SCRIPT);
    assert_eq!(keywords, KEYWORDS);
    let mut calls = calls.into_iter();
    for generated in &GENERATED {
        let mut words = calls.next().expect(generated.includer);
        assert_eq!(words.remove(0), generated.directory);
        assert_eq!(words.remove(0), generated.skip);
        assert_eq!(words, generated.taken, "{}", generated.includer);
    }
    assert_eq!(calls.next(), None);
}

#[test]
fn a_word_or_a_call_in_a_comment_of_the_build_script_counts_for_no_list() {
    let (keywords, calls) = script_lists(SCRIPT);
    assert_eq!(keywords, KEYWORDS);
    let live: Vec<String> = keywords
        .iter()
        .filter(|word| *word != "yield")
        .cloned()
        .collect();
    assert_eq!(live.len() + 1, keywords.len());
    let opening = "const KEYWORDS: &[&str] = &[\n";
    let first = "    let tools = list(&package.join(\"src/tools\")";
    let more = "    // let more = list(&package.join(\"src/more\"), \"mod.rs\", &[\"std\"])?;\n";
    let reserved = "&[\"std\", \"tests\"]";
    let rows = [
        ("\"yield\",", "/* \"yield\", */".to_owned(), &live),
        (
            opening,
            format!("{opening}    // \"planted\",\n"),
            &keywords,
        ),
        (first, format!("{more}{first}"), &keywords),
        (
            reserved,
            reserved.replace(", ", ", /* \"planted\", */ "),
            &keywords,
        ),
    ];
    let mut differing = Vec::new();
    for (from, to, expected) in &rows {
        assert_eq!(SCRIPT.matches(from).count(), 1, "{from}");
        let text = SCRIPT.replacen(from, to, 1);
        assert_ne!(text, SCRIPT, "{from}");
        if script_lists(&text) != ((*expected).clone(), calls.clone()) {
            differing.push(to);
        }
    }
    assert_eq!(differing, [""; 0]);
}

/// Rust drops a byte order mark at a file's start, so an include behind one stands at its
/// line's start.
#[test]
fn a_placed_read_declares_the_modules_of_an_include_behind_a_byte_order_mark() {
    let top = planted("generated-marked");
    let package = top.0.join("crates").join(TOOLS);
    for (includer, include) in [
        ("src/tools/mod.rs", TOOLS_INCLUDE),
        ("tests/tools.rs", CASES_INCLUDE),
    ] {
        fs::write(package.join(includer), format!("\u{feff}{include}")).unwrap();
    }
    let mut reader = Reader::new(&top.0);
    let tools = OsStr::new(TOOLS);
    for (id, start, body) in [
        (
            "tools::beta::tests::holds",
            Start::Library,
            "assert!(beta());",
        ),
        (
            "grouped::inner::holds",
            Start::Target("tools"),
            "assert!(grouped());",
        ),
    ] {
        assert!(reader.declares_test_from(id, tools, start).unwrap(), "{id}");
        let text = reader.control_text_from(id, tools, start).unwrap();
        assert!(text.contains(body), "{id}: {text}");
    }
}

/// Tokens inside the parentheses or brackets of a macro call are the call's input, and an include
/// behind the `=` of a constant is the constant's value. The splice preserves both, with
/// `#[cfg(any())]` in the one and ahead of the other, and expands the top-level `CASES_INCLUDE` once.
#[test]
fn an_include_inside_a_macro_call_or_in_a_constant_s_place_stays_as_written() {
    let top = planted("generated-inert");
    let includer = top.0.join("crates").join(TOOLS).join("tests/tools.rs");
    let tools = OsStr::new(TOOLS);
    let declared =
        "#[path = \"grouped/mod.rs\"]\nmod grouped;\n#[path = \"single.rs\"]\nmod single;\n";
    for (open, close) in [
        ("discard!(\n#[cfg(any())]\n", ");\n"),
        ("discard![\n#[cfg(any())]\n", "];\n"),
        ("#[cfg(any())]\nconst UNUSED: () =\n", ""),
    ] {
        let inert = format!("{open}{CASES_INCLUDE}{close}");
        let text = format!("{inert}{CASES_INCLUDE}");
        let read = spliced(text.clone(), &includer).expect(open);
        assert_eq!(read, format!("{inert}{declared}"), "{open}");
        fs::write(&includer, &text).unwrap();
        let mut reader = Reader::new(&top.0);
        let declared = reader.declares_test_from("single::holds", tools, Start::Target("tools"));
        assert!(declared.expect(open), "{open}");
    }
}

/// The splice checks for a matching include in code before calling `nested`, and calls it once
/// for a text with two such includes.
#[test]
fn the_splice_reads_the_delimiter_groups_once_and_for_an_include_in_code_alone() {
    let top = planted("generated-groups");
    let includer = top.0.join("crates").join(TOOLS).join("tests/tools.rs");
    let counted = |text: &str| {
        let mut reads = 0;
        let groups = |masked: &str| {
            reads += 1;
            nested(masked)
        };
        let read = spliced_with(text.to_owned(), &includer, Build::Own, groups).unwrap();
        (reads, read)
    };
    let passed = [
        format!("// {CASES_INCLUDE}").repeat(64),
        format!("/*\n{}*/\n", CASES_INCLUDE.repeat(64)),
        format!("const TEXT: &str = \"\n{CASES_INCLUDE}\";\n"),
        TOOLS_INCLUDE.repeat(64),
    ]
    .concat();
    let (reads, read) = counted(&passed);
    assert_eq!(reads, 0);
    assert!(
        read == passed,
        "the splice changes a text with no include in code"
    );
    let (reads, read) = counted(&format!("{passed}{CASES_INCLUDE}{passed}{CASES_INCLUDE}"));
    assert_eq!(reads, 1);
    assert_eq!(read.matches("\nmod single;\n").count(), 2, "{read}");
}

/// A file's includes of its generated list share one listing and one text of declarations, and
/// the file's text with those declarations in place of each include stays within the bound of a
/// root with its sibling includes. The splice charges the whole text ahead of appending an
/// include's declarations and refuses the first include that passes the bound, with the
/// including file's path.
#[test]
fn the_generated_declarations_are_charged_against_a_root_s_bound() {
    let top = planted("generated-bound");
    let package = top.0.join("crates").join(TOOLS);
    let includer = package.join("tests/tools.rs");
    // A long module name makes an include's declarations longer than the include.
    let long = format!("crates/kestrike-tools/tests/{}.rs", "a".repeat(200));
    written(&top.0, &[(&long, "")]);
    let one = spliced(CASES_INCLUDE.to_owned(), &includer).unwrap();
    assert!(one.len() > CASES_INCLUDE.len(), "{one}");
    let twice = spliced(CASES_INCLUDE.repeat(2), &includer).unwrap();
    assert_eq!(twice, one.repeat(2));
    let fits = usize::try_from(LIMIT).unwrap() / one.len();
    let read = spliced(CASES_INCLUDE.repeat(fits), &includer).unwrap();
    assert_eq!(read.len(), fits * one.len());
    let too_large = |error: crate::ownership::PathError| {
        assert_eq!(error.path(), includer);
        assert_eq!(error.error().kind(), ErrorKind::FileTooLarge, "{error}");
    };
    too_large(spliced(CASES_INCLUDE.repeat(fits + 1), &includer).unwrap_err());
    let cases = &GENERATED[1];
    let listed = package.join(cases.directory);
    let names = |ceiling| list_within(&listed, cases.skip, cases.taken, &includer, ceiling);
    assert_eq!(names(LIMIT).unwrap().len(), 3);
    let declared = |ceiling| cases.declarations(&package, &includer, ceiling);
    assert_eq!(declared(LIMIT).unwrap(), one);
}

#[test]
fn the_entry_names_and_the_declarations_are_each_refused_one_byte_past_their_ceiling() {
    type Refusal = (PathBuf, ErrorKind, String);
    fn answer<T>(found: Result<T, crate::ownership::PathError>) -> Result<T, Refusal> {
        found.map_err(|error| {
            let io = error.error();
            (error.path().to_owned(), io.kind(), io.to_string())
        })
    }
    let top = planted("generated-ceilings");
    let package = top.0.join("crates").join(TOOLS);
    let includer = package.join("tests/tools.rs");
    let cases = &GENERATED[1];
    let listed = package.join(cases.directory);
    let names = |ceiling| {
        let modules = list_within(&listed, cases.skip, cases.taken, &includer, ceiling);
        answer(modules).map(|modules| modules.len())
    };
    let declared = |ceiling| answer(cases.declarations(&package, &includer, ceiling));
    let charge = |entries: &[&str]| -> u64 {
        let slots = entries
            .iter()
            .map(|name| size_of::<OsString>() + name.len());
        slots.sum::<usize>() as u64
    };
    let refused = |words: String| (includer.clone(), ErrorKind::FileTooLarge, words);
    let prefix = listed.to_str().unwrap();
    let by_names = |ceiling: u64| {
        refused(format!(
            "the entry names of {prefix} hold more than {ceiling} bytes as a list"
        ))
    };
    let by_text = |ceiling: u64| {
        refused(format!(
            "the declarations of tests hold more than {ceiling} bytes"
        ))
    };

    let held = charge(&["grouped", "recorded.json", "single.rs"]);
    let text = "#[path = \"grouped/mod.rs\"]\nmod grouped;\n#[path = \"single.rs\"]\nmod single;\n";
    assert!((text.len() as u64) < held, "{held}");
    assert_eq!(names(held), Ok(2));
    assert_eq!(names(held - 1), Err(by_names(held - 1)));
    assert_eq!(declared(held), Ok(text.to_owned()));
    assert_eq!(declared(held - 1), Err(by_names(held - 1)));

    let long = "a".repeat(200);
    let file = format!("crates/kestrike-tools/tests/{long}.rs");
    written(&top.0, &[(&file, "")]);
    let held = held + charge(&[&format!("{long}.rs")]);
    let text = format!("#[path = \"{long}.rs\"]\nmod {long};\n{text}");
    let size = text.len() as u64;
    assert!(held < size, "{held}");
    assert_eq!(declared(size), Ok(text));
    assert_eq!(declared(size - 1), Err(by_text(size - 1)));
    assert_eq!(names(held), Ok(3));
    assert_eq!(names(held - 1), Err(by_names(held - 1)));
    assert_eq!(declared(held), Err(by_text(held)));
    assert_eq!(declared(held - 1), Err(by_names(held - 1)));
}

/// The build script writes the two module lists. A read refuses each including file of a
/// tools package with no regular file `build.rs` at its top, with the file's path: with no
/// entry at the script's place, with a directory there and with a link to a script. The
/// refusal is the reader's and says nothing of the build: the reader asks for the file at
/// the script's default place and reads neither the manifest's `build` key nor a line of
/// the script, so it refuses a package that a script at another place, or one behind a
/// link, builds with its lists. A lookup that stops above the including file answers.
#[test]
fn a_strict_read_refuses_a_generated_include_of_a_package_with_no_regular_build_script() {
    let top = planted("generated-no-script");
    let package = top.0.join("crates").join(TOOLS);
    let script = package.join("build.rs");
    let tools = OsStr::new(TOOLS);
    let placed = [
        ("single::holds", Start::Target("tools"), "tests/tools.rs"),
        (
            "tools::alpha::tests::holds",
            Start::Library,
            "src/tools/mod.rs",
        ),
    ];
    let read = || {
        let mut reader = Reader::new(&top.0);
        placed.map(|(id, start, _)| reader.declares_test_from(id, tools, start))
    };
    for answer in read() {
        assert!(answer.unwrap());
    }
    fs::remove_file(&script).unwrap();
    let absent = read();
    fs::create_dir(&script).unwrap();
    let directory = read();
    fs::remove_dir(&script).unwrap();
    written(
        &top.0,
        &[("crates/kestrike-tools/elsewhere.rs", "fn main() {}\n")],
    );
    symlink("elsewhere.rs", &script).unwrap();
    let linked = read();
    fs::remove_file(&script).unwrap();
    for (what, answers) in [
        ("no script", absent),
        ("a directory", directory),
        ("a link", linked),
    ] {
        for (answer, (_, _, includer)) in answers.into_iter().zip(placed) {
            let refused = answer.expect_err(what);
            assert_eq!(refused.path(), package.join(includer), "{what}");
            assert_eq!(refused.error().kind(), ErrorKind::InvalidData, "{what}");
            let words = refused.error().to_string();
            assert!(words.contains("no regular build script"), "{what}: {words}");
        }
    }
    let mut reader = Reader::new(&top.0);
    let above = reader.declares_test_from("tools", tools, Start::Library);
    assert!(!above.unwrap());
}

/// The argument list of each call of the script's `list`, in the script's order, with its
/// blanks and one trailing comma taken out: the text between `list(&package.join(` and the
/// `)?;` that ends the call.
fn script_calls(script: &str) -> Vec<String> {
    let code = code_text(script, Path::new("build.rs")).unwrap();
    let calls = code.split("list(&package.join(").skip(1);
    calls
        .map(|call| {
            let (arguments, _) = call.split_once(")?;").unwrap();
            let joined: String = arguments.split_whitespace().collect();
            joined.strip_suffix(',').unwrap_or(&joined).to_owned()
        })
        .collect()
}

/// The two calls of a `list` as the build script writes them, in a text of the case's own:
/// the changed forms of a call are tried on it, so a change of the script's layout or of a
/// name in it changes no answer here.
const CALLS: &str = "    let tools = list(&package.join(\"src/tools\"), \"mod.rs\", &[\"std\", \"tests\"])?;\n    \
                     let cases = list(&package.join(\"tests\"), \"tools.rs\", &[\"std\", \"tools\"])?;\n";

/// Each call of the script's `list` holds the directory, the skipped entry and the reserved
/// names of its row of the generated files, as three arguments in that order, and no other
/// argument. The script is compared with those calls and with nothing else of its text. The
/// comparison reads the call and no name beside it: on a text of the two calls, a renamed
/// local variable and a call broken over lines keep the answer. A call with another
/// argument list loses it: the reserved names split over two lists, the skipped entry moved
/// into a list, a fourth argument, and another reserved name. The first three hold the same
/// quoted words in the same order, which the case of the list parameters compares.
#[test]
fn each_call_of_the_script_s_list_holds_the_three_arguments_of_its_row_and_no_other() {
    let expected: Vec<String> = GENERATED
        .iter()
        .map(|generated| {
            let taken: Vec<String> = generated.taken.iter().map(|n| format!("{n:?}")).collect();
            let (directory, skip) = (generated.directory, generated.skip);
            format!("{directory:?}),{skip:?},&[{}]", taken.join(","))
        })
        .collect();
    assert_eq!(script_calls(SCRIPT), expected);
    assert_eq!(script_calls(CALLS), expected);
    let renamed = CALLS.replace("let tools = list(", "let listed = list(");
    assert_ne!(renamed, CALLS);
    assert_eq!(script_calls(&renamed), expected);
    let broken = CALLS.replace("\"mod.rs\", &[", "\"mod.rs\",\n        &[");
    assert_ne!(broken, CALLS);
    assert_eq!(script_calls(&broken), expected);
    for (from, to, same_words) in [
        (
            "&[\"std\", \"tests\"])?;",
            "&[\"std\"], &[\"tests\"])?;",
            true,
        ),
        (
            "\"mod.rs\", &[\"std\", ",
            "&[\"mod.rs\", \"std\"], &[",
            true,
        ),
        (
            "&[\"std\", \"tools\"])?;",
            "&[\"std\", \"tools\"], true)?;",
            true,
        ),
        ("\"tools.rs\", &[\"std\"", "\"tools.rs\", &[\"core\"", false),
    ] {
        assert_eq!(CALLS.matches(from).count(), 1, "{from}");
        let text = CALLS.replacen(from, to, 1);
        assert_ne!(script_calls(&text), expected, "{to}");
        assert_eq!(call_words(&text) == call_words(CALLS), same_words, "{to}");
    }
}

/// The call of `src/tools/mod.rs` names `include`, `concat` and `env` with no path, and the
/// compiler gives a bare name to the file's own macro of that name ahead of the standard
/// library's: below `macro_rules! include` the call supplies no module of the list, and a
/// file's own `concat` or `env` selects another file. The reader resolves no name, so it
/// refuses the including file whose code holds one of the three as an identifier at another
/// place than a call of its list, or `macro_use` or `macro_escape` at any place, with the
/// word and its line. The read is of tokens: a raw identifier is one, and a word in a
/// comment, in a literal, in a lifetime or inside a longer identifier is none. A reader that
/// asks for the spelling `macro_rules! include` passes the raw name, the import, a macro of
/// `concat` or of `env`, and the parameter of a macro that defines one. The rooted call of
/// `tests/tools.rs` names no macro that the file's own text can take.
#[test]
fn an_including_file_whose_code_holds_a_bare_name_of_its_call_elsewhere_is_refused() {
    let top = planted("generated-rebound");
    let package = top.0.join("crates").join(TOOLS);
    let path = package.join("src/tools/mod.rs");
    let dropped = "{\n    ($($t:tt)*) => {};\n}\n";
    let spaced =
        "const SECOND: () = {\n    include! (concat!(env!(\"OUT_DIR\"), \"/tools.rs\"));\n};\n";
    for (text, word, line) in [
        (
            format!("macro_rules! include {dropped}{TOOLS_INCLUDE}"),
            "include",
            1,
        ),
        (
            format!("macro_rules! r#include {dropped}{TOOLS_INCLUDE}"),
            "include",
            1,
        ),
        (
            format!("macro include($($t:tt)*) {{}}\n{TOOLS_INCLUDE}"),
            "include",
            1,
        ),
        (
            format!("use crate::quiet as include;\n{TOOLS_INCLUDE}"),
            "include",
            1,
        ),
        (
            format!("use crate::held::{{quiet,\n    include}};\n{TOOLS_INCLUDE}"),
            "include",
            2,
        ),
        (
            format!("macro_rules! concat {dropped}{TOOLS_INCLUDE}"),
            "concat",
            1,
        ),
        (
            format!("// a note\nmacro_rules! env {dropped}{TOOLS_INCLUDE}"),
            "env",
            2,
        ),
        (format!("define!(include);\n{TOOLS_INCLUDE}"), "include", 1),
        (
            format!("#[macro_use]\nmod held;\n{TOOLS_INCLUDE}"),
            "macro_use",
            1,
        ),
        (
            format!("#[macro_escape]\nmod held;\n{TOOLS_INCLUDE}"),
            "macro_escape",
            1,
        ),
        (
            format!("{TOOLS_INCLUDE}fn late() {{\n    let _ = std::env::var(\"HOME\");\n}}\n"),
            "env",
            3,
        ),
        (format!("{TOOLS_INCLUDE}{spaced}"), "include", 3),
        (
            format!("define! {{\n    {TOOLS_INCLUDE}}}\n{TOOLS_INCLUDE}"),
            "include",
            2,
        ),
        (
            format!("const SECOND: () = {{\n    {TOOLS_INCLUDE}}};\n{TOOLS_INCLUDE}"),
            "include",
            2,
        ),
        (format!("other_{TOOLS_INCLUDE}{TOOLS_INCLUDE}"), "concat", 1),
        (
            format!("{TOOLS_INCLUDE}const LATER: () = {TOOLS_INCLUDE}"),
            "include",
            2,
        ),
    ] {
        let refused = spliced(text.clone(), &path).unwrap_err();
        assert_eq!(refused.path(), path, "{text}");
        assert_eq!(refused.error().kind(), ErrorKind::InvalidData, "{text}");
        let told = refused.error().to_string();
        let named = format!("line {line}: the identifier `{word}` ");
        assert!(told.starts_with(&named), "{text}: {told}");
        let unresolved = "cannot tell a rebound name from a use of the standard library's";
        assert!(told.contains(unresolved), "{text}: {told}");
        fs::write(&path, &text).unwrap();
        let mut reader = Reader::new(&top.0);
        let tool = "tools::alpha::tests::holds";
        let read = reader.declares_test_from(tool, OsStr::new(TOOLS), Start::Library);
        assert_eq!(read.unwrap_err().path(), path, "{text}");
    }
    for head in [
        "",
        "// include, concat and env are the standard library's, and no macro_use stands here\n",
        "const NOTE: &str = \"include concat env macro_use\";\nconst MARK: char = 'e';\n",
        "fn include_all() {}\nconst CONCAT: u8 = 0;\nmod environment {}\nuse std::include_str as text;\n",
        "fn held<'env>(_: &'env u8) {}\n",
    ] {
        let read = spliced(format!("{head}{TOOLS_INCLUDE}"), &path).unwrap();
        assert!(read.contains("pub mod alpha;"), "{head}: {read}");
    }
    let twice = spliced(format!("{TOOLS_INCLUDE}{TOOLS_INCLUDE}"), &path).unwrap();
    assert_eq!(twice.matches("pub mod alpha;").count(), 2, "{twice}");
    let rooted = format!("macro_rules! include {dropped}use std::env;\n{CASES_INCLUDE}");
    let read = spliced(rooted, &package.join("tests/tools.rs")).unwrap();
    assert!(read.contains("mod single;"), "{read}");
}

/// The list that an include stands for is the one that the compiled package's build script
/// writes into that build's `OUT_DIR`. A root of another package that reaches an including
/// file of the tools package by a `path` attribute compiles the file against its own
/// script's output, so the reader, which lists the tools package's directory, refuses the
/// including file there with its path. A reader that takes the package from the including
/// file's path alone lists a directory that the compiled package's script did not write
/// from. The tools package's own roots read their including files with the list, also
/// where a `path` attribute of theirs names one.
#[test]
fn an_including_file_that_another_package_s_root_reaches_is_refused() {
    let top = planted("generated-other-package");
    let reach = "#[path = \"../../../crates/kestrike-tools/src/tools/mod.rs\"]\npub mod tools;\n";
    let cases = "#[path = \"../../../crates/kestrike-tools/tests/tools.rs\"]\nmod cases;\n";
    written(
        &top.0,
        &[
            ("crates/reach/build.rs", "fn main() {}\n"),
            ("crates/reach/src/lib.rs", reach),
            ("crates/reach/tests/probe.rs", cases),
        ],
    );
    let package = top.0.join("crates/reach");
    let mut reader = Reader::new(&top.0);
    for (id, start, file) in [
        (
            "tools::alpha::tests::holds",
            Start::Library,
            "src/../../../crates/kestrike-tools/src/tools/mod.rs",
        ),
        (
            "cases::single::holds",
            Start::Target("probe"),
            "tests/../../../crates/kestrike-tools/tests/tools.rs",
        ),
    ] {
        let read = reader.declares_test_from(id, OsStr::new("reach"), start);
        let Err(refused) = read else {
            panic!("{id} is read from another package's root: {read:?}");
        };
        assert_eq!(refused.path(), package.join(file), "{id}");
        assert_eq!(refused.error().kind(), ErrorKind::InvalidData, "{id}");
        let told = refused.error().to_string();
        assert!(
            told.contains("for the build of another package"),
            "{id}: {told}"
        );
    }
    let name = OsStr::new(TOOLS);
    let tool = reader.declares_test_from("tools::alpha::tests::holds", name, Start::Library);
    assert!(tool.unwrap());
    let case = reader.declares_test_from("single::holds", name, Start::Target("tools"));
    assert!(case.unwrap());
    let pathed = "#[path = \"tools/mod.rs\"]\npub mod named;\n";
    written(&top.0, &[("crates/kestrike-tools/src/lib.rs", pathed)]);
    let mut reader = Reader::new(&top.0);
    let tool = reader.declares_test_from("named::alpha::tests::holds", name, Start::Library);
    assert!(tool.unwrap());
    // The package is the directory, whatever the path spells: a path of another package's
    // root that climbs to the tools package with no `crates` of its own is refused.
    let climbed = "#[path = \"../../kestrike-tools/src/tools/mod.rs\"]\npub mod tools;\n";
    written(&top.0, &[("crates/reach/src/lib.rs", climbed)]);
    let mut reader = Reader::new(&top.0);
    let id = "tools::alpha::tests::holds";
    let read = reader.declares_test_from(id, OsStr::new("reach"), Start::Library);
    let Err(refused) = read else {
        panic!("{id} is read from another package's root: {read:?}");
    };
    let spelled = "src/../../kestrike-tools/src/tools/mod.rs";
    assert_eq!(refused.path(), package.join(spelled));
    assert_eq!(refused.error().kind(), ErrorKind::InvalidData);
    let told = refused.error().to_string();
    assert!(told.contains("for the build of another package"), "{told}");
}

/// The package that compiles an including file is a directory, and a path can spell one
/// directory in many ways. A `path` attribute of the tools package's own root that climbs
/// out of the package and back by its name reaches the package's own including file: the
/// build includes the package's own list, and the reader reads the file with it. A reader
/// that compares the spelling of the two directories takes the file for another package's
/// and refuses a lookup that builds. The file's own path in a spelling that ends in neither
/// the package's name nor the including file's is left as written, as before the packages
/// were compared: the include stays an include, and the build reads as one that can hold
/// the test.
#[test]
fn an_including_file_that_its_own_package_s_root_reaches_by_a_climbing_path_is_read() {
    use crate::control_text::walk::constant_gate;

    let top = planted("generated-own-package-climb");
    let name = OsStr::new(TOOLS);
    let id = "named::alpha::tests::holds";
    for (own, listed) in [
        ("../../../crates/kestrike-tools/src/tools/mod.rs", true),
        ("../../kestrike-tools/src/tools/mod.rs", false),
        ("tools/../tools/mod.rs", false),
    ] {
        let pathed = format!("#[path = \"{own}\"]\npub mod named;\n");
        written(&top.0, &[("crates/kestrike-tools/src/lib.rs", &pathed)]);
        let mut reader = Reader::new(&top.0);
        let declares = reader.declares_test_from(id, name, Start::Library);
        assert_eq!(declares.unwrap(), listed, "{own}");
        let unread = reader.unread_in(id, name, Start::Library, "", &mut constant_gate);
        assert_eq!(unread.unwrap(), !listed, "{own}");
    }
}

/// The names of many calls of the list are held against the calls' spans in one pass a
/// name. The places of a name ascend as the spans do, so one cursor steps through the spans
/// for all the places of a name, where a search of every span for each place costs the
/// square of the calls ahead of the first listing. The bound is of steps and of no clock.
#[test]
fn the_names_of_many_calls_are_held_against_their_spans_in_one_pass() {
    let top = planted("generated-many-calls");
    let path = top.0.join("crates").join(TOOLS).join("src/tools/mod.rs");
    let many = 512;
    let before = PROBED.get();
    let read = spliced(TOOLS_INCLUDE.repeat(many), &path).unwrap();
    let probed = PROBED.get() - before;
    assert_eq!(read.matches("pub mod alpha;").count(), many);
    assert!(probed >= many, "{probed} probes of {many} calls");
    assert!(probed <= 6 * many, "{probed} probes of {many} calls");
}

/// Two builds of one module, the first with the test where the reader sees it and the
/// second with the module's items behind a raw call of `include`, have no one text of the
/// test. The second build can hold the test in the included file, so it is no build that
/// lacks it: the reader gives it no text and says that it can hold the test unread, and a
/// caller that folds the builds finds two answers. A reader that takes the raw call for no
/// include reads the second build as one without the test, and the first build's text
/// answers for both.
#[test]
fn a_build_whose_module_stands_behind_a_raw_include_stands_against_another_build_s_text() {
    let k = OsStr::new("k");
    let top = Scratch::new("generated-include-raw-builds");
    let seen = "#[cfg(left)]\nmod m {\n    #[test]\n    fn t() {\n        one()\n    }\n}\n";
    let behind = "#[cfg(right)]\nmod m {\n    ::core::r#include\u{200e}!(\"part.rs\");\n}\n";
    let root = format!("{seen}{behind}");
    let files = [
        ("crates/k/src/lib.rs", &*root),
        ("crates/k/src/part.rs", "#[test]\nfn t() {\n    two()\n}\n"),
    ];
    written(&top.0, &files);
    let mut reader = Reader::new(&top.0);
    let side =
        |build: &'static str| move |run: &str| Some(!run.contains("cfg(") || run.contains(build));
    let (id, start) = ("m::t", Start::Library);
    let left = &mut side("left");
    assert!(reader.declares_test_in(id, k, start, "left", left).unwrap());
    let text = reader.control_text_in(id, k, start, "left", left).unwrap();
    assert!(text.contains("one()"), "{text}");
    let right = &mut side("right");
    let declares = reader.declares_test_in(id, k, start, "right", right);
    let unread = reader.unread_in(id, k, start, "right", right);
    assert_eq!((declares.unwrap(), unread.unwrap()), (false, true));
    let text = reader.control_text_in(id, k, start, "right", right);
    assert_eq!(text.unwrap(), "");
}

/// An include is a call to the lexer across any of its white space: U+200E or U+200F between
/// the name and its `!`, or inside the path ahead of the name, parts nothing, and the
/// compiler includes the file. A raw identifier is the identifier of its word, on the name
/// and on the crate of its path: `::core::r#include!` and `r#std::include!` include the
/// file too. Such a call where an item may start can give its scope an
/// item that no reader sees, so a build that holds one in the scope where a test is missing
/// can hold the test, as with a space in those places. A pattern that reads the blanks of
/// `\s` takes the name and its sign for no call, and one that starts at the word `include`
/// finds `r#` ahead of it, where no item starts: the build reads as one that lacks the test,
/// and another build's text answers for the lane. A longer name is no include.
#[test]
fn an_include_whose_tokens_a_direction_mark_parts_is_an_include() {
    use crate::control_text::walk::constant_gate;

    let k = OsStr::new("k");
    for (call, taken) in [
        ("include!(\"part.rs\");\n", true),
        ("include !(\"part.rs\");\n", false),
        ("include\u{200e}!(\"part.rs\");\n", false),
        ("include\u{200f} !(\"part.rs\");\n", false),
        ("::core::\u{200f}include!(\"part.rs\");\n", false),
        ("::core\u{200e}::include\u{200f} !(\"part.rs\");\n", false),
        ("std\u{200e}::\u{200f}include!(\"part.rs\");\n", false),
        ("::core::r#include\u{200e}!(\"part.rs\");\n", false),
        ("r#include!(\"part.rs\");\n", false),
        ("::r#core::include!(\"part.rs\");\n", false),
        ("r#std\u{200f}::r#include !(\"part.rs\");\n", false),
    ] {
        // The splice's own pattern takes the first call alone, and refuses its root.
        if !taken {
            let top = Scratch::new("generated-include-mark");
            let files = [
                ("crates/k/src/lib.rs", call),
                ("crates/k/src/part.rs", "#[test]\nfn t() {}\n"),
            ];
            written(&top.0, &files);
            let mut reader = Reader::new(&top.0);
            let declares = reader.declares_test_from("t", k, Start::Library).unwrap();
            let unread = reader.unread_in("t", k, Start::Library, "", &mut constant_gate);
            assert_eq!((declares, unread.unwrap()), (false, true), "{call}");
        }
        assert!(includes_item(call), "{call}");
    }
    for other in [
        "included!(\"part.rs\");\n",
        "const TEXT: &str = include_str!(\"part.rs\");\n",
        "fn include() {}\n",
    ] {
        assert!(!includes_item(other), "{other}");
    }
}

/// A glob at the including file's own scope can bring a macro of any name into that scope,
/// `include`, `concat` or `env` among them, with no spelling of the name in the file. Where
/// it brings one, the compiler refuses the bare call as ambiguous between the glob's name
/// and the standard library's, so that text builds nowhere, and a reader that lists the
/// directory for it answers for a test of no build. The reader resolves no name, so it
/// refuses the including file whose code holds any glob in a `use` at its outer depth,
/// with the glob's line, as it refuses the word `env` of `std::env::var`. A glob
/// inside an inline module or a function's body binds nothing at the file's scope, a
/// `use<..>` of a return type is no import, and a `*` outside a `use` is no glob. The
/// rooted call of `tests/tools.rs` names no macro that a glob can take.
#[test]
fn an_including_file_whose_own_scope_holds_a_glob_import_is_refused() {
    let top = planted("generated-glob");
    let package = top.0.join("crates").join(TOOLS);
    let path = package.join("src/tools/mod.rs");
    let provider =
        "macro_rules! quiet {\n    ($($t:tt)*) => {};\n}\npub(crate) use quiet as include;\n";
    written(
        &top.0,
        &[
            ("crates/kestrike-tools/src/providers.rs", provider),
            (
                "crates/kestrike-tools/src/lib.rs",
                "mod providers;\npub mod tools;\n",
            ),
        ],
    );
    for (text, line) in [
        (format!("use crate::providers::*;\n{TOOLS_INCLUDE}"), 1),
        (format!("{TOOLS_INCLUDE}use super::*;\n"), 2),
        (
            format!("pub(crate) use crate::{{providers,\n    providers::*}};\n{TOOLS_INCLUDE}"),
            2,
        ),
        (
            format!("// a note\nuse\u{200e}crate::providers::{{*}};\n{TOOLS_INCLUDE}"),
            2,
        ),
    ] {
        let refused = spliced(text.clone(), &path).unwrap_err();
        assert_eq!(refused.path(), path, "{text}");
        assert_eq!(refused.error().kind(), ErrorKind::InvalidData, "{text}");
        let told = refused.error().to_string();
        let named = format!("line {line}: a glob import ");
        assert!(told.starts_with(&named), "{text}: {told}");
        fs::write(&path, &text).unwrap();
        let mut reader = Reader::new(&top.0);
        let tool = "tools::alpha::tests::holds";
        let read = reader.declares_test_from(tool, OsStr::new(TOOLS), Start::Library);
        assert_eq!(read.unwrap_err().path(), path, "{text}");
    }
    for head in [
        "use std::fmt::Write;\nconst SIX: usize = 2 * 3;\n",
        "mod inner {\n    use super::*;\n}\n",
        "fn scoped() {\n    use std::fmt::*;\n}\n",
        "fn kept<'a>(_: &'a u8) -> impl Sized + use<'a> {}\nconst NONE: *const u8 = std::ptr::null();\n",
        "// use std::fmt::*;\nconst NOTE: &str = \"use std::fmt::*;\";\n",
    ] {
        let read = spliced(format!("{head}{TOOLS_INCLUDE}"), &path).unwrap();
        assert!(read.contains("pub mod alpha;"), "{head}: {read}");
    }
    let rooted = format!("use crate::single::*;\n{CASES_INCLUDE}");
    let read = spliced(rooted, &package.join("tests/tools.rs")).unwrap();
    assert!(read.contains("mod single;"), "{read}");
}

/// The call of `tests/tools.rs` names the standard library's macros by the rooted path
/// `::core`, which the crate's root alone can give to another crate. The reader holds that
/// to the file's own text, so it takes the list where the file is the root it reads. A root
/// of the same package that declares the file as a module is another crate root: it can
/// write `extern crate self as core;` and export a macro named `include`, and the call then
/// supplies no module of the list. The reader refuses the including file there with its
/// path, ahead of the listing. A reader that asks the including file's own text for the
/// alias lists the directory, and a test of a listed module answers for a target that does
/// not build it. The file's own target reads it with the list.
#[test]
fn a_root_s_list_that_another_root_of_its_package_declares_as_a_module_is_refused() {
    let top = planted("generated-not-the-root");
    let quiet = "#[macro_export]\nmacro_rules! include {\n    ($($t:tt)*) => {};\n}\n";
    let aliased =
        format!("extern crate self as core;\n{quiet}#[path = \"tools.rs\"]\nmod suite;\n");
    let plain = "#[path = \"tools.rs\"]\nmod suite;\n";
    let package = top.0.join("crates").join(TOOLS);
    let name = OsStr::new(TOOLS);
    for probe in [&*aliased, plain] {
        written(&top.0, &[("crates/kestrike-tools/tests/probe.rs", probe)]);
        let mut reader = Reader::new(&top.0);
        for id in ["suite::single::holds", "suite::rooted"] {
            let read = reader.declares_test_from(id, name, Start::Target("probe"));
            let Err(refused) = read else {
                panic!("{id} is read below another root: {read:?}");
            };
            assert_eq!(refused.path(), package.join("tests/tools.rs"), "{id}");
            assert_eq!(refused.error().kind(), ErrorKind::InvalidData, "{id}");
            let told = refused.error().to_string();
            assert!(told.contains("as a module of another root"), "{id}: {told}");
        }
        let direct = reader.declares_test_from("single::holds", name, Start::Target("tools"));
        assert!(direct.unwrap());
        let rooted = reader.declares_test_from("rooted", name, Start::Target("tools"));
        assert!(rooted.unwrap());
    }
}

/// A module file that its own inner gate takes out of the lookup's build gives that build
/// no module of its list. The checks that hold the including file's own text to the build,
/// the bare name, the glob, the other package's root and the root's list read as a module,
/// are asked for a file that the build compiles: behind `#![cfg(any())]` a `use std::env;`
/// beside the call refuses nothing, and the live inline module of the name answers. A walk
/// that asks those checks ahead of the file's gate faults on a file of no build. What a
/// splice refused before those checks stands for a file that is left out as well: an outer
/// attribute on the include, and a package with no regular build script.
#[test]
fn an_including_file_that_its_own_gate_leaves_out_meets_none_of_the_build_s_checks() {
    let top = planted("generated-gated-out");
    let package = top.0.join("crates").join(TOOLS);
    let path = package.join("src/tools/mod.rs");
    let live = "#[path = \"tools/mod.rs\"]\nmod a;\nmod a {\n    #[test]\n    fn t() {\n        live()\n    }\n}\n";
    written(&top.0, &[("crates/kestrike-tools/src/lib.rs", live)]);
    let name = OsStr::new(TOOLS);
    let read = |text: &str| {
        fs::write(&path, text).unwrap();
        let mut reader = Reader::new(&top.0);
        let declares = reader.declares_test_from("a::t", name, Start::Library)?;
        let text = reader.control_text_from("a::t", name, Start::Library)?;
        Ok::<_, crate::ownership::PathError>((declares, text))
    };
    let taken = "macro_rules! include {\n    ($($t:tt)*) => {};\n}\n";
    for out in [
        format!("#![cfg(any())]\nuse std::env;\n{TOOLS_INCLUDE}"),
        format!("#![cfg(false)]\nuse crate::held::*;\n{TOOLS_INCLUDE}"),
        format!("// a note\n#! [cfg(any())]\n{taken}{TOOLS_INCLUDE}"),
    ] {
        let (declares, text) = read(&out).unwrap();
        assert!(declares, "{out}");
        assert!(text.contains("live()"), "{out}: {text}");
    }
    // The same file in the build: its own check comes ahead of the count of the pair.
    let refused = read(&format!("use std::env;\n{TOOLS_INCLUDE}")).unwrap_err();
    assert_eq!(refused.path(), path);
    let told = refused.error().to_string();
    assert!(told.contains("the identifier `env`"), "{told}");
    let attributed = format!("#![cfg(any())]\n#[allow(unused)]\n{TOOLS_INCLUDE}");
    let refused = read(&attributed).unwrap_err();
    assert_eq!(refused.path(), path);
    let told = refused.error().to_string();
    assert!(told.contains("an outer attribute on the include"), "{told}");
    // The root of another package that reaches the file, by a path that climbs to the
    // package and by one that writes the package's name: behind its gate the file is none
    // of that build either, and in the build the other package's root is refused.
    for route in [
        "../../kestrike-tools/src/tools/mod.rs",
        "../../../crates/kestrike-tools/src/tools/mod.rs",
    ] {
        let reach = live.replace("tools/mod.rs", route);
        written(&top.0, &[("crates/reach/src/lib.rs", &reach)]);
        let other = |text: &str| {
            fs::write(&path, text).unwrap();
            let mut reader = Reader::new(&top.0);
            reader.declares_test_from("a::t", OsStr::new("reach"), Start::Library)
        };
        let out = other(&format!("#![cfg(any())]\n{TOOLS_INCLUDE}"));
        assert!(out.unwrap(), "{route}");
        let refused = other(TOOLS_INCLUDE).unwrap_err();
        let told = refused.error().to_string();
        assert!(
            told.contains("for the build of another package"),
            "{route}: {told}"
        );
    }
    fs::remove_file(package.join("build.rs")).unwrap();
    let refused = read(&format!("#![cfg(any())]\n{TOOLS_INCLUDE}")).unwrap_err();
    assert_eq!(refused.path(), path);
    let told = refused.error().to_string();
    assert!(told.contains("no regular build script"), "{told}");
}
