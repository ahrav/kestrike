//! The format step that `AGENTS.md` and `REVIEW.md` state, run on the host's rustfmt over a scratch tree
//! whose every file is on the step's list.
//!
//! Each guide hands a NUL-separated list of Rust files to `xargs`, which starts rustfmt. rustfmt formats
//! each file it is handed and, unless `skip_children` is set, each module file that file reaches, so a
//! step without the option formats a listed file once for each listed file that reaches it. The case
//! holds each guide's words to two properties: the step gives the verdict of one plain `rustfmt --check`
//! call over the same list, and it reports a file that needs formatting once. The tree holds a copy of
//! the repository's `rustfmt.toml`, so rustfmt reads that configuration, and no file above the tree,
//! wherever the build's scratch directory stands.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike_tools::temp_dir::make_temp_dir;

use crate::pre_push_checks::push::{Run, finished, spawn_with_input};

/// The files of the scratch tree with their formatted text, named as the step's list names them: a root,
/// the module below it, the module below that, and a file that the root and the module below it each
/// reach through a `path` attribute.
const TREE: [(&str, &str); 4] = [
    (
        "root.rs",
        "mod child;\n#[path = \"shared.rs\"]\nmod first;\n\nfn root() {}\n",
    ),
    (
        "child.rs",
        "mod grandchild;\n#[path = \"shared.rs\"]\nmod second;\n\nfn child() {}\n",
    ),
    ("child/grandchild.rs", "fn grandchild() {}\n"),
    ("shared.rs", "fn shared() {}\n"),
];

/// One line that rustfmt rewrites, so a check of the file that ends with it prints one report.
const UNFORMATTED: &str = "fn planted( ) {}\n";

/// One rustfmt call over the whole list with no option but `--check`. The call follows every module
/// line, so it reads each file of the tree whatever the list names, and its verdict is the one a step
/// must give.
const PLAIN: [&str; 4] = ["xargs", "-0", "rustfmt", "--check"];

/// The words that end a guide's list of Rust files and open its format step.
const LIST_END: &str = "'*.rs' | ";

/// `root` is the repository's top level, two levels above the package.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `step` returns the format step that `guide`, a file of the repository's root, states: the words
/// behind the guide's one list of Rust files, up to the end of the pipeline.
///
/// # Panics
///
/// `step` panics where `guide` cannot be read, hands no list or more than one to a format step, ends
/// its step with neither a backquote nor `&`, or states a step that `xargs` does not start.
fn step(guide: &str) -> Vec<String> {
    let path = root().join(guide);
    let text =
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut steps = text.split(LIST_END).skip(1);
    let (Some(step), None) = (steps.next(), steps.next()) else {
        panic!("{guide} hands one list of Rust files to its format step");
    };
    let end = step
        .find(['`', '&'])
        .unwrap_or_else(|| panic!("{guide} ends its format step"));
    let words: Vec<String> = step[..end].split_whitespace().map(str::to_owned).collect();
    assert_eq!(
        words.first().map(String::as_str),
        Some("xargs"),
        "{guide}: {words:?}"
    );
    words
}

/// `run` starts `words` in `tree` and hands it the list of the tree's files, each name behind a NUL
/// byte.
fn run(tree: &Path, words: &[String]) -> Run {
    let list: Vec<u8> = TREE
        .iter()
        .flat_map(|(name, _)| name.bytes().chain([0]))
        .collect();
    finished(spawn_with_input(
        Command::new(&words[0]).args(&words[1..]).current_dir(tree),
        list,
    ))
}

/// `reports` counts the lines of `printed` that head a report on `file`: `Diff in <path>:<line>:`, where
/// the path is the one rustfmt resolved and ends with the name the list gave. A whole header line is one
/// report, whatever stands between two headers.
fn reports(printed: &str, file: &str) -> usize {
    printed
        .lines()
        .filter(|line| {
            line.strip_prefix("Diff in ")
                .and_then(|rest| rest.strip_suffix(':'))
                .and_then(|rest| rest.rsplit_once(':'))
                .is_some_and(|(path, number)| {
                    number.parse::<u32>().is_ok() && Path::new(path).ends_with(file)
                })
        })
        .count()
}

/// Both guides' steps pass the formatted tree with nothing printed, as the plain call does. With one
/// unformatted line planted in a file, each step ends with the plain call's status and reports that file
/// once and no other, for each of the four files in turn. A step that leaves rustfmt to follow module
/// lines reports the module below the root twice, once for the root and once for itself, and fails here;
/// a step whose rustfmt does not start, or warns on an option, fails on the formatted tree.
///
/// `AGENTS.md` states the step a writer runs, which rewrites the files it is handed. The case runs those
/// words with `--check` added: the check reports each file the writer would rewrite and leaves the tree
/// as it is. The words of `REVIEW.md` run as the guide states them, so a read-only form that rewrites a
/// planted file ends with status 0 where the plain call does not, and fails here.
#[test]
fn each_guide_s_format_step_gives_the_plain_call_s_verdict_and_reports_a_planted_file_once() {
    let scratch = crate::scratch_support::scratch_root();
    let tree = make_temp_dir("format-step-", scratch).expect("the scratch tree is made");
    fs::copy(root().join("rustfmt.toml"), tree.join("rustfmt.toml"))
        .expect("the repository's configuration is copied");
    fs::create_dir(tree.join("child")).expect("the module's directory is made");
    for (name, text) in TREE {
        fs::write(tree.join(name), text).expect("the file is written");
    }
    let plain = PLAIN.map(str::to_owned);
    let mut writer = step("AGENTS.md");
    assert!(
        !writer.iter().any(|word| word == "--check"),
        "AGENTS.md states the step a writer runs: {writer:?}"
    );
    writer.push("--check".to_owned());
    let steps = [("AGENTS.md", writer), ("REVIEW.md", step("REVIEW.md"))];

    let formatted = run(&tree, &plain);
    assert_eq!(formatted.code, Some(0), "{formatted:?}");
    for (guide, words) in &steps {
        let ran = run(&tree, words);
        assert_eq!(ran.code, Some(0), "{guide}: {words:?}: {ran:?}");
        assert!(
            ran.stdout.is_empty() && ran.stderr.is_empty(),
            "{guide}: {words:?}: {ran:?}"
        );
    }

    for (planted, text) in TREE {
        fs::write(tree.join(planted), format!("{text}{UNFORMATTED}")).expect("the line is planted");
        let refused = run(&tree, &plain);
        assert_ne!(refused.code, Some(0), "{planted}: {refused:?}");
        for (guide, words) in &steps {
            let ran = run(&tree, words);
            assert_eq!(
                ran.code, refused.code,
                "{guide}: {words:?} with {planted} planted: {ran:?}"
            );
            for (file, _) in TREE {
                assert_eq!(
                    reports(&ran.stdout, file),
                    usize::from(file == planted),
                    "{guide}: {words:?} reports {file} with {planted} planted:\n{}",
                    ran.stdout
                );
            }
        }
        fs::write(tree.join(planted), text).expect("the file is restored");
    }
    fs::remove_dir_all(&tree).expect("the scratch tree is removed");
}
