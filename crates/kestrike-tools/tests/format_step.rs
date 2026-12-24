//! The format step that `AGENTS.md` and `REVIEW.md` state, run on the host's rustfmt over a scratch tree
//! whose every Rust file is on the step's list.
//!
//! Each guide hands a NUL-separated list of Rust files to `xargs`, which starts rustfmt. rustfmt formats
//! each file it is handed and, unless `skip_children` is set, each module file that file reaches, so a
//! step without the option formats a listed file once for each listed file that reaches it. The case
//! holds each guide's words to two properties: the step gives the verdict of one plain `rustfmt --check`
//! call over the same list, and it reports a file that needs formatting once. A report is one `Diff in`
//! header line. Each planting is one line, which rustfmt reports as one hunk under one header, so the
//! count of a file's headers is the count of times rustfmt checked it. The tree holds a copy of the
//! repository's `rustfmt.toml`, so rustfmt reads that configuration, and no file above the tree,
//! wherever the build's scratch directory stands.

use std::fs;
use std::path::Path;
use std::process::Command;

use crate::pre_push_checks::push::{Run, finished, spawn_with_input, top};
use crate::scratch_support::Own;

/// The Rust files of the scratch tree with their formatted text, named as the step's list names them: a
/// root, the module below it, the module below that, and a file that the root and the module below it
/// each reach through a `path` attribute.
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

/// One rustfmt call over the whole list with no option but `--check`. The list names every Rust file of
/// the tree and the call follows every module line, so it reads each of them, and its verdict is the one
/// a step must give.
const PLAIN: [&str; 4] = ["xargs", "-0", "rustfmt", "--check"];

/// The words that end a guide's list of Rust files and open its format step.
const LIST_END: &str = "'*.rs' | ";

/// `stated` returns the two halves of the format step that `guide`, a file of the repository's root,
/// states in one code span: the words of the list in front of the pipe, and the words that open with
/// `xargs` behind it, up to the end of the span or to the ` && ` that chains the next command.
///
/// # Panics
///
/// `stated` panics where `guide` cannot be read, where words that open with `xargs` stand behind a list
/// of Rust files at no place of the guide or at more than one, or where no backquote opens or closes
/// the step.
fn stated(guide: &str) -> (Vec<String>, Vec<String>) {
    let path = top().join(guide);
    let text =
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut steps = text
        .match_indices(LIST_END)
        .filter(|(at, end)| text[at + end.len()..].starts_with("xargs "));
    let (Some((at, end)), None) = (steps.next(), steps.next()) else {
        panic!("{guide} hands one list of Rust files to a format step");
    };
    let (front, behind) = text.split_at(at + end.len());
    let (_, list) = front
        .rsplit_once('`')
        .unwrap_or_else(|| panic!("{guide} opens its format step"));
    let (span, _) = behind
        .split_once('`')
        .unwrap_or_else(|| panic!("{guide} closes its format step"));
    let step = span.split_once(" && ").map_or(span, |(step, _)| step);
    let words = |text: &str| text.split_whitespace().map(str::to_owned).collect();
    (words(list.trim_end_matches(" | ")), words(step))
}

/// `step` returns the words of `guide`'s format step behind its list, as [`stated`] reads them.
fn step(guide: &str) -> Vec<String> {
    stated(guide).1
}

/// `run` starts `words` in `tree` and hands it the list of the tree's Rust files, a NUL byte behind each
/// name.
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

/// `reported` lists the path of each line of `printed` that heads a report, `Diff in <path>:<line>:`,
/// in the order printed. The path is the one rustfmt resolved, which ends with the name the list gave.
/// A whole header line is one report, whatever stands between two headers.
fn reported(printed: &str) -> Vec<&Path> {
    printed
        .lines()
        .filter_map(|line| {
            let header = line.strip_prefix("Diff in ")?.strip_suffix(':')?;
            let (path, number) = header.rsplit_once(':')?;
            number.parse::<u32>().is_ok().then_some(Path::new(path))
        })
        .collect()
}

/// Both guides' steps pass the formatted tree with nothing printed, as the plain call does. With one
/// unformatted line planted in a file, each step ends with the plain call's status and reports that file
/// once and no other, for each of the four files in turn. A step that leaves rustfmt to follow module
/// lines reports the module below the root twice, once for the root and once for itself, and fails here;
/// a step whose rustfmt does not start, or warns on an option, fails on the formatted tree. The plain
/// call reports a file below the root more than once, which keeps the tree able to tell the two apart.
///
/// `AGENTS.md` states the step a writer runs, which rewrites the files it is handed. The case runs those
/// words with `--check` added: the check reports each file the writer would rewrite and leaves the tree
/// as it is. The words of `REVIEW.md` run as the guide states them, so a read-only form that rewrites a
/// planted file ends with status 0 where the plain call does not, and fails here. The two guides state
/// one form: the review's words are the writer's with `--check`.
#[test]
fn each_guide_s_format_step_gives_the_plain_call_s_verdict_and_reports_a_planted_file_once() {
    let own = Own::new();
    let tree = own.0.as_path();
    fs::copy(top().join("rustfmt.toml"), tree.join("rustfmt.toml"))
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

    let formatted = run(tree, &plain);
    assert_eq!(formatted.code, Some(0), "{formatted:?}");
    for (guide, words) in &steps {
        let ran = run(tree, words);
        assert_eq!(ran.code, Some(0), "{guide}: {words:?}: {ran:?}");
        assert!(
            ran.stdout.is_empty() && ran.stderr.is_empty(),
            "{guide}: {words:?}: {ran:?}"
        );
    }

    for (planted, text) in TREE {
        fs::write(tree.join(planted), format!("{text}{UNFORMATTED}")).expect("the line is planted");
        let refused = run(tree, &plain);
        assert_ne!(refused.code, Some(0), "{planted}: {refused:?}");
        let followed = reported(&refused.stdout);
        assert!(
            followed.iter().all(|path| path.ends_with(planted)),
            "the plain call reports {planted} alone: {refused:?}"
        );
        // The list alone reaches the root; each file below it is also reached through a module line.
        let at_least = if planted == "root.rs" { 1 } else { 2 };
        assert_eq!(
            followed.len().min(2),
            at_least,
            "the plain call reports a file once for each listed file that reaches it: {refused:?}"
        );
        for (guide, words) in &steps {
            let ran = run(tree, words);
            assert_eq!(
                ran.code, refused.code,
                "{guide}: {words:?} with {planted} planted: {ran:?}"
            );
            let listed = reported(&ran.stdout);
            assert!(
                listed.iter().all(|path| path.ends_with(planted)),
                "{guide}: {words:?} reports {planted} alone: {ran:?}"
            );
            assert_eq!(
                listed.len(),
                1,
                "{guide}: {words:?} reports {planted} with it planted:\n{}",
                ran.stdout
            );
        }
        fs::write(tree.join(planted), text).expect("the file is restored");
    }
    let [(_, writer), (_, review)] = &steps;
    assert_eq!(
        writer, review,
        "the review's words are the writer's with `--check`"
    );
}

/// The list that `AGENTS.md` hands its format step names a path once while the index holds several
/// stages of it, as it does for a conflicted path of a merge. The step's calls run side by side, so a
/// list that names such a path once for each stage can hand one file to two calls that write it. The
/// repository holds a tracked file, an untracked file that Git does not ignore, and a path of which the
/// index holds three stages. The list without `--deduplicate` prints that path three times there; the
/// guide's list ends with status 0 and prints each of the three paths once.
#[test]
fn the_writer_s_list_names_a_path_once_while_the_index_holds_several_stages_of_it() {
    let own = Own::new();
    let repository = own.0.as_path();
    let git = |args: &[&str], input: &str| {
        let mut command = Command::new("git");
        command
            .args(args)
            .current_dir(repository)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", repository)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        let ran = finished(spawn_with_input(&mut command, input));
        assert_eq!(ran.code, Some(0), "git {args:?}: {ran:?}");
        ran.stdout
    };
    git(&["init", "--quiet"], "");
    let blob = git(&["hash-object", "-w", "--stdin"], "fn listed() {}\n");
    let blob = blob.trim_end();
    let index: String = [
        (0, "tracked.rs"),
        (1, "unmerged.rs"),
        (2, "unmerged.rs"),
        (3, "unmerged.rs"),
    ]
    .iter()
    .map(|(stage, path)| format!("100644 {blob} {stage}\t{path}\n"))
    .collect();
    git(&["update-index", "--index-info"], &index);
    fs::write(repository.join("untracked.rs"), "fn listed() {}\n")
        .expect("the untracked file is written");
    let names = |printed: String| {
        let mut names: Vec<String> = printed.split_terminator('\0').map(str::to_owned).collect();
        names.sort_unstable();
        names
    };
    let every_stage = [
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
        "*.rs",
    ];
    assert_eq!(
        names(git(&every_stage, "")),
        [
            "tracked.rs",
            "unmerged.rs",
            "unmerged.rs",
            "unmerged.rs",
            "untracked.rs"
        ]
    );

    let (list, _) = stated("AGENTS.md");
    let list: Vec<&str> = list.iter().map(|word| word.trim_matches('\'')).collect();
    assert_eq!(list.first(), Some(&"git"), "{list:?}");
    assert_eq!(
        names(git(&list[1..], "")),
        ["tracked.rs", "unmerged.rs", "untracked.rs"],
        "{list:?}"
    );
}
