//! One case holds the private types named `Scratch` to a list. It reads every Rust file under
//! `crates/`, leaves out the files that `frozen_paths` of `chaos/project.yaml` covers, and holds the
//! files that define a type of that name to the checked helper's file and the files of
//! `EXCEPTIONS`. Each listed file says at each such definition, in one sentence of the comment above
//! it, why the type stays apart from the helper. A case file of the `tools` test executable that
//! defines no such type makes the helper's directory through an entry that checks the parent. The
//! scan reads lines of text: a definition is a line that starts, behind its indentation and an
//! optional visibility, with `struct`, `enum`, `union` or `type` and the name.

use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::chaos_contract::{under, yaml_list};
use kestrike_tools::json::Text;

/// The file of the checked helper, below the repository's top.
const HELPER: &str = "crates/kestrike-tools/tests/paths/scratch.rs";

/// The words that open an exception's sentence. The reason follows them and ends with a full stop.
const OPENING: &str = "This `Scratch` stays apart from the tools crate's checked helper: ";

/// The directory of the `tools` test executable's case files, below the repository's top.
const CASES: &str = "crates/kestrike-tools/tests/";

/// The helper's place. The look for a value built from a path passes over its files: the helper's
/// own text builds one, and this file holds sample lines.
const PLACE: &str = "crates/kestrike-tools/tests/paths/";

/// The files outside the frozen paths that keep a type named `Scratch` of their own, below the
/// repository's top, in ascending order.
const EXCEPTIONS: &[&str] = &[
    "crates/kept-threads/src/descriptor_tests.rs",
    "crates/kestrike-reconciler/src/fixture.rs",
    "crates/kestrike-tools/tests/process_support/mod.rs",
    "crates/kestrike-tools/tests/tenure_fixtures.rs",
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

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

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
            .is_some_and(|behind| {
                !behind.starts_with(|next: char| next.is_alphanumeric() || next == '_')
            })
    })
}

/// `builds` holds where `line`, a line of code, builds a value named `Scratch` from its field or
/// names `Scratch::under`: the two ways to a value of the helper's type that check no parent.
fn builds(line: &str) -> bool {
    let line = line.trim_start();
    let literal = |at: usize| {
        let before = &line[..at];
        !before.ends_with(|last: char| last.is_alphanumeric() || last == '_')
            && !before.trim_end().ends_with("struct")
    };
    !line.starts_with("//")
        && (line.contains("Scratch::under(")
            || line.match_indices("Scratch(").any(|(at, _)| literal(at)))
}

/// `reason` returns the reason of the exception's sentence in the comment that stands directly
/// above line `at` of `lines`, attribute lines passed over: the text between `OPENING` and the full
/// stop that ends the sentence. It returns `None` where the comment holds no such sentence or the
/// reason is empty.
fn reason(lines: &[&str], at: usize) -> Option<String> {
    let mut comment = Vec::new();
    for line in lines[..at].iter().rev() {
        let line = line.trim_start();
        match line.strip_prefix("//") {
            Some(text) => comment.push(text.trim_start_matches(['/', '!']).trim()),
            None if line.starts_with("#[") => {}
            None => break,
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

/// The case fails for a definition in a file that is neither the helper's nor listed, for a listed
/// file that holds no definition outside the frozen paths, for a definition in a listed file with
/// no sentence above it, and for a case file that builds the helper's type from a path or by
/// `under`. Its failure states the rule and the sentence's form.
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
    rust_files(&top, "crates", &mut files);
    files.sort_unstable();
    let mut failures = Vec::new();
    let mut holding = Vec::new();
    for path in files {
        if path == HELPER || under(&Text::from(path.as_str()), &frozen) {
            continue;
        }
        let bytes = fs::read(top.join(&path)).unwrap_or_else(|error| panic!("{path}: {error}"));
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<&str> = text.lines().collect();
        let listed = EXCEPTIONS.contains(&path.as_str());
        let own: Vec<usize> = (0..lines.len()).filter(|&at| defines(lines[at])).collect();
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
        if !own.is_empty() {
            holding.push(path.clone());
        } else if path.starts_with(CASES) && !path.starts_with(PLACE) {
            for at in (0..lines.len()).filter(|&at| builds(lines[at])) {
                failures.push(format!(
                    "{path}:{}: the helper's type is built from a path or made by `under`",
                    at + 1
                ));
            }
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
         builds no `Scratch` from a path and calls no `Scratch::under`.",
        failures.join("\n")
    );
    assert!(
        EXCEPTIONS.is_sorted() && !EXCEPTIONS.contains(&HELPER),
        "EXCEPTIONS stands in ascending order and leaves out the helper's file"
    );
}

/// The scan takes each form of a definition and no use of the name, and reads a sentence that the
/// comment wraps over lines and that attribute lines stand below.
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
    for line in [
        "let scratch = Scratch(fresh(scratch_root(), \"label-\"));",
        "    let outer = crate::fis_support::Scratch(made);",
        "let nested = Scratch::under(&scratch.0, \"label\");",
    ] {
        assert!(builds(line), "{line}");
    }
    for line in [
        "// let scratch = Scratch(path);",
        "let scratch = Scratch::within(scratch_root(), \"label\");",
        "struct Tree(Scratch);",
        "pub(crate) struct Scratch(pub(crate) PathBuf);",
        "let made = BuildScratch(path);",
    ] {
        assert!(!builds(line), "{line}");
    }
    let wrapped = [
        "/// A directory of one case. This `Scratch` stays apart from the tools",
        "/// crate's checked helper: a case asserts its name. It is removed on drop.",
        "#[derive(Debug)]",
        "struct Scratch(PathBuf);",
    ];
    assert_eq!(
        reason(&wrapped, 3).as_deref(),
        Some("a case asserts its name")
    );
    let last = [
        "// This `Scratch` stays apart from the tools crate's checked helper: it holds buffers.",
        "",
    ];
    assert_eq!(reason(&last, 1).as_deref(), Some("it holds buffers"));
    for (lines, at) in [
        (
            &["/// A directory of one case.", "struct Scratch(PathBuf);"][..],
            1,
        ),
        (
            &[
                "/// This `Scratch` stays apart from the tools crate's checked helper: .",
                "",
            ][..],
            1,
        ),
        (
            &[
                "/// This `Scratch` stays apart from the tools crate's checked helper: no stop",
                "",
            ][..],
            1,
        ),
        (
            &[
                "/// This `Scratch` stays apart from the tools crate's checked helper: a reason.",
                "",
                "",
            ][..],
            2,
        ),
    ] {
        assert_eq!(reason(lines, at), None, "{lines:?}");
    }
}
