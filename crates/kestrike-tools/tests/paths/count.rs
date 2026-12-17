//! One case holds the private types named `Scratch` to a list. It reads every Rust file under
//! `crates/`, leaves out the files that `frozen_paths` of `chaos/project.yaml` covers, and holds the
//! files that define a type of that name to the checked helper's file and the files of
//! `EXCEPTIONS`. Each listed file says at each such definition, in one sentence of the comment above
//! it, why the type stays apart from the helper. A case file of the `tools` test executable that
//! defines no such type makes the helper's directory through an entry that checks the parent. The
//! scan reads lines of text: a definition is a line that starts, behind its indentation and an
//! optional visibility, with `struct`, `enum`, `union` or `type` and the name.

use std::fs;
use std::path::Path;

use kestrike_tools::chaos_contract::{under, yaml_list};
use kestrike_tools::json::Text;

use crate::pre_push_checks::push::top;

/// The file of the checked helper, below the repository's top.
const HELPER: &str = "crates/kestrike-tools/tests/paths/scratch.rs";

/// The words that open an exception's sentence. The reason follows them and ends with a full stop.
const OPENING: &str = "This `Scratch` stays apart from the tools crate's checked helper: ";

/// The directory of the `tools` test executable's case files, below the repository's top.
const CASES: &str = "crates/kestrike-tools/tests/";

/// The helper's place. The look for a value built with no check passes over it, since this file
/// holds such lines as samples.
const PLACE: &str = "crates/kestrike-tools/tests/paths/";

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
    "crates/kestrike/src/storage/marklog_replay_tests.rs",
    "crates/kestrike/src/worker.rs",
    "crates/kestrike/tests/soak_cli.rs",
];

/// `rust_files` adds to `found` each regular file `*.rs` at or below `top/below`, as its path below
/// `top`. It follows no link.
fn rust_files(top: &Path, below: &str, found: &mut Vec<String>) {
    let directory = top.join(below);
    let entries = fs::read_dir(&directory).unwrap_or_else(|error| panic!("{below}: {error}"));
    for entry in entries {
        let entry = entry.unwrap_or_else(|error| panic!("{below}: {error}"));
        let name = entry.file_name();
        let name = name.to_str().expect("a source path is UTF-8");
        let path = format!("{below}/{name}");
        let kind = entry
            .file_type()
            .unwrap_or_else(|error| panic!("{path}: {error}"));
        if kind.is_dir() {
            rust_files(top, &path, found);
        } else if kind.is_file() && name.ends_with(".rs") {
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

/// `builds` holds where `line`, a line of code, holds one of the three spellings the scan knows
/// for a value of the helper's type with no check of a parent: `Scratch(..)` built from its field,
/// `Scratch::under`, and an import of the type under another name. A variant `Scratch(..)` of an
/// enum, named behind its type, is none of them. The type's field is public to the crate, so a
/// write of the field or a literal in braces reaches the same end and passes this scan.
fn builds(line: &str) -> bool {
    let line = line.trim_start();
    let literal = |at: usize| {
        let before = &line[..at];
        let variant = before.strip_suffix("::").is_some_and(|path| {
            let owner = path.rsplit(|letter| !names(letter)).next();
            owner.is_some_and(|owner| owner.starts_with(char::is_uppercase))
        });
        !before.ends_with(names) && !before.trim_end().ends_with("struct") && !variant
    };
    !line.starts_with("//")
        && (line.contains("Scratch::under")
            || line.contains("Scratch as ")
            || line.match_indices("Scratch(").any(|(at, _)| literal(at)))
}

/// `reason` returns the reason of the exception's sentence in the comment that stands directly
/// above line `at` of `lines`, attributes passed over, one that wraps over lines included: the
/// text between `OPENING` and the full stop that ends the sentence. It returns `None` where the
/// comment holds no such sentence or the reason is empty.
fn reason(lines: &[&str], at: usize) -> Option<String> {
    let mut comment = Vec::new();
    let mut attribute = false;
    for line in lines[..at].iter().rev() {
        let line = line.trim();
        if line.starts_with("#[") {
            attribute = false;
        } else if attribute || line.ends_with(")]") {
            attribute = true;
        } else if let Some(text) = line.strip_prefix("//") {
            comment.push(text.trim_start_matches(['/', '!']).trim());
        } else {
            break;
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
/// and in a listed file where no sentence stands above it. A case file that defines none fails for
/// each line that [`builds`] holds for.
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
    if own.is_empty() && path.starts_with(CASES) && !path.starts_with(PLACE) {
        for at in (0..lines.len()).filter(|&at| builds(lines[at])) {
            failures.push(format!(
                "{path}:{}: a `Scratch` built with no check of its parent",
                at + 1
            ));
        }
    }
    (!own.is_empty(), failures)
}

/// The case fails for a definition in a file that is neither the helper's nor listed, for a listed
/// file that holds no definition outside the frozen paths, for a definition in a listed file with
/// no sentence above it, and for a case file that reaches the helper's type with no check of a
/// parent. Its failure states the rule and the sentence's form.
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
         comment directly above it holds one sentence that begins \"{OPENING}\", gives the \
         reason and ends with a full stop. A case file under {CASES} that defines no such type makes \
         the helper's directory by `Scratch::new` or `Scratch::within`, which check the parent: it \
         holds no `Scratch(..)` built from a path, no `Scratch::under` and no import of the type \
         under another name.",
        failures.join("\n")
    );
    assert!(
        EXCEPTIONS.is_sorted(),
        "EXCEPTIONS stands in ascending order"
    );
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

/// The scan takes the three spellings of a value built with no check of its parent, and passes
/// over a comment, the checked entries, a type that holds the helper and a variant of an enum.
#[test]
fn the_scan_finds_a_value_built_with_no_check_of_its_parent() {
    for line in [
        "let scratch = Scratch(fresh(scratch_root(), \"label-\"));",
        "    let outer = crate::fis_support::Scratch(made);",
        "let nested = Scratch::under(&scratch.0, \"label\");",
        "let make = Scratch::under;",
        "use crate::paths::tests::Scratch as Owned;",
    ] {
        assert!(builds(line), "{line}");
    }
    for line in [
        "// let scratch = Scratch(path);",
        "let scratch = Scratch::within(scratch_root(), \"label\");",
        "let scratch = Scratch::new(\"label\");",
        "struct Tree(Scratch);",
        "pub(crate) struct Scratch(pub(crate) PathBuf);",
        "let made = BuildScratch(path);",
        "Err(Stopped::Scratch(sentence))",
    ] {
        assert!(!builds(line), "{line}");
    }
}

/// One file is judged by its definitions, their sentences and its place: each failure the count's
/// case can give for a file, by its line, and the texts that give none.
#[test]
fn a_file_is_judged_by_its_definitions_their_sentences_and_its_place() {
    let sentence =
        "/// This `Scratch` stays apart from the tools crate's checked helper: a reason.";
    let defined = "use std::path::PathBuf;\n\nstruct Scratch(PathBuf);\n";
    let said = format!("{sentence}\nstruct Scratch(PathBuf);\n");
    let built = "fn made() -> Scratch {\n    Scratch(path())\n}\n";
    let case = "crates/kestrike-tools/tests/suite.rs";
    let other = "crates/kestrike/src/suite_tests.rs";
    let unlisted = format!("{other}:3: an unlisted definition");
    let unsaid = format!("{other}:3: no sentence above the definition");
    let unchecked = format!("{case}:2: a `Scratch` built with no check of its parent");
    for (path, text, listed, expected) in [
        (other, defined, false, (true, vec![unlisted])),
        (other, defined, true, (true, vec![unsaid])),
        (other, said.as_str(), true, (true, vec![])),
        (case, built, false, (false, vec![unchecked])),
        (
            "crates/kestrike-tools/tests/paths/suite.rs",
            built,
            false,
            (false, vec![]),
        ),
        (other, built, false, (false, vec![])),
        (case, said.as_str(), true, (true, vec![])),
    ] {
        assert_eq!(judged(path, text, listed), expected, "{path}: {text}");
    }
}
