//! One case holds the private types named `Scratch` to a list. It reads every Rust file under
//! `crates/`, leaves out the files that `frozen_paths` of `chaos/project.yaml` covers, and holds the
//! files that define a type of that name to the checked helper's file and the files of
//! `EXCEPTIONS`. Each listed file says at each such definition, in one sentence of the line
//! comment (`//` or `///` lines) directly above it, why the type stays apart from the helper. The
//! helper's own text alone builds its type, its entries that make a value in the `tools` test
//! executable check the parent, and its drop removes by the
//! path the directory was made at, whatever a holder writes into the first field; it ignores a
//! failed removal and removes nothing once an entry has taken that path. So the case reads
//! definitions and their sentences and no use of the
//! type. The scan reads lines of text: a definition is a line that starts, behind its indentation
//! and an optional visibility, with `struct`, `enum`, `union` or `type` and the name.

use std::fs;
use std::path::Path;

use kestrike_tools::chaos_contract::{under, yaml_list};
use kestrike_tools::json::Text;

use crate::pre_push_checks::push::top;

/// The file of the checked helper, below the repository's top.
const HELPER: &str = "crates/kestrike-tools/tests/paths/scratch.rs";

/// The words that open an exception's sentence. The reason follows them and ends with a full stop.
const OPENING: &str = "This `Scratch` stays apart from the tools crate's checked helper: ";

/// The files outside the frozen paths that keep a type named `Scratch` of their own, below the
/// repository's top, in ascending order.
const EXCEPTIONS: &[&str] = &[
    "crates/kept-threads/src/descriptor_tests.rs",
    "crates/kestrike-reconciler/src/fixture.rs",
    "crates/kestrike-tools/tests/process_support/mod.rs",
    "crates/kestrike/src/bind/changes_absent_tests.rs",
    "crates/kestrike/src/host/config_tests.rs",
    "crates/kestrike/src/host/exit_tests.rs",
    "crates/kestrike/src/net/takeover_history_tests/gameday_export.rs",
    "crates/kestrike/src/net/world_tests.rs",
    "crates/kestrike/src/storage/device/spdk/connect_tests.rs",
    "crates/kestrike/src/storage/device/spdk/hardware_tests/batch/run_tests.rs",
    "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/owner_tests.rs",
    "crates/kestrike/src/storage/device/spdk/hardware_tests/gated/hold_tests.rs",
    "crates/kestrike/src/storage/device/spdk/hardware_tests/gated/reading_tests.rs",
    "crates/kestrike/src/storage/marklog_replay_tests.rs",
    "crates/kestrike/src/worker.rs",
    "crates/kestrike/tests/soak_cli.rs",
];

/// `rust_files` adds to `found` each regular file `*.rs` at or below `top/below`, as its path below
/// `top`. It follows no link. It reads an entry's type first and passes over an entry that is
/// neither a directory nor a regular file `*.rs`, whatever bytes its name holds; a directory or a
/// Rust file whose name is no UTF-8 text fails the walk, by a text that names the directory and
/// the name.
fn rust_files(top: &Path, below: &str, found: &mut Vec<String>) {
    let directory = top.join(below);
    let entries = fs::read_dir(&directory).unwrap_or_else(|error| panic!("{below}: {error}"));
    for entry in entries {
        let entry = entry.unwrap_or_else(|error| panic!("{below}: {error}"));
        let name = entry.file_name();
        let kind = entry
            .file_type()
            .unwrap_or_else(|error| panic!("{below}/{name:?}: {error}"));
        let rust = kind.is_file() && name.as_encoded_bytes().ends_with(b".rs");
        if !(kind.is_dir() || rust) {
            continue;
        }
        let Some(name) = name.to_str() else {
            panic!("{below}: the name {name:?} of a directory or a Rust file is no UTF-8 text");
        };
        let path = format!("{below}/{name}");
        if kind.is_dir() {
            rust_files(top, &path, found);
        } else {
            found.push(path);
        }
    }
}

/// `names` holds for a character of an identifier.
fn names(letter: char) -> bool {
    letter.is_alphanumeric() || letter == '_'
}

/// `defines` holds where `line` starts a definition of a type named `Scratch`.
fn defines(line: &str) -> bool {
    let mut rest = line.trim_start();
    if let Some(public) = rest.strip_prefix("pub") {
        let public = public.trim_start();
        rest = match public.strip_prefix('(') {
            Some(scope) => scope.split_once(')').map_or("", |(_, behind)| behind),
            None => public,
        }
        .trim_start();
    }
    ["struct", "enum", "union", "type"].iter().any(|keyword| {
        rest.strip_prefix(keyword)
            .filter(|behind| behind.starts_with(char::is_whitespace))
            .and_then(|behind| behind.trim_start().strip_prefix("Scratch"))
            .is_some_and(|behind| !behind.starts_with(names))
    })
}

/// `reason` returns the reason of the exception's sentence in the line comment, of `//` or `///`
/// lines, that stands directly above line `at` of `lines`, outer attributes passed over, one that
/// wraps over lines included: the text between `OPENING` and the full stop that ends the
/// sentence. It reads no block comment. It returns `None` where the
/// comment holds no such sentence or the reason is empty. A line that ends in `)]` closes a
/// wrapped attribute only where it is no comment line: a comment line reads as a comment outside
/// such an attribute, whatever it ends in. An inner attribute, a line that starts with `#![`,
/// belongs to the item or the file around the definition and ends the walk: no line above it is
/// the definition's comment.
fn reason(lines: &[&str], at: usize) -> Option<String> {
    let mut comment = Vec::new();
    let mut attribute = false;
    for line in lines[..at].iter().rev() {
        let line = line.trim();
        if line.starts_with("#![") {
            break;
        }
        if line.starts_with("#[") {
            attribute = false;
        } else if !attribute {
            if let Some(text) = line.strip_prefix("//") {
                comment.push(text.trim_start_matches(['/', '!']).trim());
            } else if line.ends_with(")]") {
                attribute = true;
            } else {
                break;
            }
        }
    }
    comment.reverse();
    let comment = comment.join(" ");
    let (_, behind) = comment.split_once(OPENING)?;
    let reason = match behind.split_once(". ") {
        Some((reason, _)) => reason,
        None => behind.strip_suffix('.')?,
    };
    (!reason.trim().is_empty()).then(|| reason.to_owned())
}

/// `judged` reads the text of the file `path`: whether it defines a type named `Scratch`, and each
/// failure it holds as `<path>:<line>: <what>`. A definition fails in a file that is not `listed`,
/// and in a listed file where no sentence stands above it.
fn judged(path: &str, text: &str, listed: bool) -> (bool, Vec<String>) {
    let lines: Vec<&str> = text.lines().collect();
    let own: Vec<usize> = (0..lines.len()).filter(|&at| defines(lines[at])).collect();
    let mut failures = Vec::new();
    for &at in &own {
        if !listed {
            failures.push(format!("{path}:{}: an unlisted definition", at + 1));
        } else if reason(&lines, at).is_none() {
            failures.push(format!(
                "{path}:{}: no sentence above the definition",
                at + 1
            ));
        }
    }
    (!own.is_empty(), failures)
}

/// The case fails for a definition in a file that is neither the helper's nor listed, for a listed
/// file that holds no definition outside the frozen paths, and for a definition in a listed file
/// with no sentence above it. Its failure states the rule and the sentence's form.
#[test]
fn a_private_type_named_scratch_stands_in_a_listed_file_alone_and_says_why() {
    let top = top();
    let project = fs::read_to_string(top.join("chaos/project.yaml")).expect("the project reads");
    let frozen = yaml_list(&Text::from(project.as_str()), "frozen_paths", None);
    assert!(
        !frozen.is_empty(),
        "the project file names its frozen paths"
    );
    let mut files = Vec::new();
    rust_files(top, "crates", &mut files);
    files.sort_unstable();
    let mut failures = Vec::new();
    let mut holding = Vec::new();
    for path in files {
        if path == HELPER || under(&Text::from(path.as_str()), &frozen) {
            continue;
        }
        let bytes = fs::read(top.join(&path)).unwrap_or_else(|error| panic!("{path}: {error}"));
        let listed = EXCEPTIONS.contains(&path.as_str());
        let (defined, found) = judged(&path, &String::from_utf8_lossy(&bytes), listed);
        failures.extend(found);
        if defined {
            holding.push(path);
        }
    }
    for listed in EXCEPTIONS {
        if !holding.iter().any(|path| path == listed) {
            failures.push(format!("{listed}: listed, and it holds no definition"));
        }
    }
    assert!(
        failures.is_empty(),
        "{}\nA type named `Scratch` is defined, in the Rust files under crates/ outside the frozen \
         paths of chaos/project.yaml, in {HELPER} and in the files that EXCEPTIONS of \
         crates/kestrike-tools/tests/paths/count.rs lists, and nowhere else. Test code of the tools \
         crate takes `crate::paths::tests::Scratch`. A definition that stays is listed there, and the \
         line comment directly above it, of `//` or `///` lines, holds one sentence that begins \
         \"{OPENING}\", gives the reason and ends with a full stop.",
        failures.join("\n")
    );
    assert!(
        EXCEPTIONS.is_sorted(),
        "EXCEPTIONS stands in ascending order"
    );
}

/// The walk reads an entry's type ahead of its name. Under a directory of the checked helper it
/// finds the Rust file of a plain subdirectory and passes over a file that is no Rust file, whose
/// name is no UTF-8 text; a Rust file of such a name fails it, by a text that names the
/// directory it stands in.
#[cfg(target_os = "linux")]
#[test]
fn the_walk_passes_over_a_name_that_is_no_text_unless_it_is_a_rust_file() {
    use std::os::unix::ffi::OsStrExt as _;
    let scratch = crate::paths::tests::Scratch::new("paths-count-walk");
    let top = scratch.0.as_path();
    fs::create_dir_all(top.join("crates/plain")).expect("the directories are made");
    fs::write(top.join("crates/plain/one.rs"), "").expect("the file is written");
    let odd = |name: &[u8]| top.join("crates").join(std::ffi::OsStr::from_bytes(name));
    fs::write(odd(b"odd-\xff.txt"), "").expect("the file is written");
    let mut found = Vec::new();
    rust_files(top, "crates", &mut found);
    assert_eq!(found, ["crates/plain/one.rs"]);
    fs::write(odd(b"odd-\xff.rs"), "").expect("the file is written");
    let walked = std::panic::catch_unwind(|| rust_files(top, "crates", &mut Vec::new()));
    let payload = walked.expect_err("a Rust file of such a name fails the walk");
    let said = payload
        .downcast_ref::<String>()
        .expect("a formatted message");
    assert!(said.starts_with("crates: the name "), "{said}");
}

/// The scan takes each form of a definition and no use of the name, and reads a sentence that the
/// comment wraps over lines and that attributes stand below, one of them wrapped.
#[test]
fn the_scan_finds_each_form_of_a_definition_and_the_sentence_above_it() {
    for line in [
        "struct Scratch(PathBuf);",
        "    pub(crate) struct Scratch {",
        "pub(in crate::bind) enum Scratch {",
        "pub type Scratch = PathBuf;",
        "\tunion  Scratch {",
    ] {
        assert!(defines(line), "{line}");
    }
    for line in [
        "// struct Scratch(PathBuf);",
        "struct Scratched(PathBuf);",
        "struct BuildScratch(PathBuf);",
        "impl Drop for Scratch {",
        "use crate::paths::tests::Scratch;",
        "let scratch = Scratch::new(\"label\");",
        "pub(crate struct Scratch;",
    ] {
        assert!(!defines(line), "{line}");
    }
    let wrapped = [
        "/// A directory of one case. This `Scratch` stays apart from the tools",
        "/// crate's checked helper: a case asserts its name. It is removed on drop.",
        "#[derive(Debug)]",
        "#[expect(",
        "    dead_code,",
        "    reason = \"a sample\"",
        ")]",
        "struct Scratch(PathBuf);",
    ];
    assert_eq!(
        reason(&wrapped, 7).as_deref(),
        Some("a case asserts its name")
    );
    let last = [
        "// This `Scratch` stays apart from the tools crate's checked helper: it holds buffers.",
        "",
    ];
    assert_eq!(reason(&last, 1).as_deref(), Some("it holds buffers"));
    let closing = [
        "/// This `Scratch` stays apart from the tools crate's checked helper: it keeps [a list (of)]",
        "/// names.",
        "struct Scratch(PathBuf);",
    ];
    assert_eq!(
        reason(&closing, 2).as_deref(),
        Some("it keeps [a list (of)] names")
    );
    let inner = [
        "/// This `Scratch` stays apart from the tools crate's checked helper: a module's reason.",
        "#[cfg(test)]",
        "mod cases {",
        "    #![allow(dead_code)]",
        "    struct Scratch(PathBuf);",
    ];
    assert_eq!(reason(&inner, 4), None, "a sentence above the module");
    assert_eq!(
        reason(&inner, 2).as_deref(),
        Some("a module's reason"),
        "an item behind its outer attribute"
    );
    let opening = "/// This `Scratch` stays apart from the tools crate's checked helper:";
    for (lines, at) in [
        (vec!["/// A directory of one case.".to_owned()], 1),
        (vec![format!("{opening} .")], 1),
        (vec![format!("{opening} no stop")], 1),
        (vec![format!("{opening} a reason."), String::new()], 2),
    ] {
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        assert_eq!(reason(&lines, at), None, "{lines:?}");
    }
}

/// One file is judged by its definitions and their sentences: each failure the count's case can
/// give for a file, by its line, and the texts that give none.
#[test]
fn a_file_is_judged_by_its_definitions_and_their_sentences() {
    let sentence =
        "/// This `Scratch` stays apart from the tools crate's checked helper: a reason.";
    let defined = "use std::path::PathBuf;\n\nstruct Scratch(PathBuf);\n";
    let said = format!("{sentence}\nstruct Scratch(PathBuf);\n");
    let used = "fn moved(scratch: &mut Scratch) {\n    scratch.0 = PathBuf::new();\n}\n";
    let case = "crates/kestrike-tools/tests/suite.rs";
    let other = "crates/kestrike/src/suite_tests.rs";
    let unlisted = format!("{other}:3: an unlisted definition");
    let unsaid = format!("{other}:3: no sentence above the definition");
    for (path, text, listed, expected) in [
        (other, defined, false, (true, vec![unlisted])),
        (other, defined, true, (true, vec![unsaid])),
        (other, said.as_str(), true, (true, vec![])),
        (case, used, false, (false, vec![])),
        (case, said.as_str(), true, (true, vec![])),
    ] {
        assert_eq!(judged(path, text, listed), expected, "{path}: {text}");
    }
}
