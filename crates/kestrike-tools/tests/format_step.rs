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
//!
//! `REVIEW.md` starts rustfmt through `rustup run` and the stable toolchain that the workflows pin,
//! since a reviewer runs its step in the checkout under review. Bare `rustfmt` is rustup's proxy on a
//! build host, and with no `RUSTUP_TOOLCHAIN` and no directory override the proxy takes its toolchain
//! from a toolchain file of the working directory, so a reviewed checkout that holds such a file
//! would choose the program a bare step starts. One case holds the review's words to the writer's and
//! to the workflows' pin, and starts no program. One runs the guide's whole command in a scratch
//! repository whose toolchain file names a directory of that tree: the command starts the pinned
//! rustfmt, and the same command without the toolchain words starts the tree's own program. It, the
//! case that runs both guides' steps and the case of the planted guides need `rustup`, the pinned
//! toolchain and its rustfmt on the host.
//!
//! Three cases start words that they take out of a guide, on the host that runs them, and one hands
//! them to a shell. Each first holds those words, whole and in order, to words this file writes: the
//! writer's step to [`WRITER_STEP`], the review's step to the same words with `rustup`, `run` and the
//! pin directly ahead of `rustfmt` and `--check` at the end, each guide's list to its literal, and the
//! pin to a version's form. A guide that states another utility, another Git command, a pin of another
//! form or another word in the review's step fails its case with none of its words started. One case
//! shows that on eight planted guides, each refused in the words of the check that holds its wrong
//! word, beside a right guide whose words pass the checks and reach the starts, where each of its two
//! steps reports a planted file once.

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::Path;
use std::process::Command;

use crate::agent_hooks::stable_pins;
use crate::pre_push_checks::push::{Run, finished, spawn_with_input, top};
use crate::scratch_support::{MARK, Own};
use crate::stand_in::executable;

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

/// The names under which rustup reads a toolchain file of a working directory.
const TOOLCHAIN_FILES: [&str; 2] = ["rust-toolchain.toml", "rust-toolchain"];

/// The words of the list that `REVIEW.md` hands its format step: the tracked Rust files, a NUL byte
/// behind each name.
const REVIEW_LIST: [&str; 4] = ["git", "ls-files", "-z", "'*.rs'"];

/// The words of the list that `AGENTS.md` hands its format step: the tracked Rust files and the
/// untracked ones that Git does not ignore, each path once, a NUL byte behind each name.
const WRITER_LIST: [&str; 8] = [
    "git",
    "ls-files",
    "-z",
    "--deduplicate",
    "--cached",
    "--others",
    "--exclude-standard",
    "'*.rs'",
];

/// The words of the step that `AGENTS.md` states behind its list, up to the `&&` that chains its
/// build commands: rustfmt over at most 64 files a call, the calls side by side, and no module line
/// followed.
const WRITER_STEP: [&str; 9] = [
    "xargs",
    "-0",
    "-P",
    "0",
    "-n",
    "64",
    "rustfmt",
    "--config",
    "skip_children=true",
];

/// `stated` returns the two halves of the format step that `guide`, a file of the repository's root,
/// states, as [`stated_in`] reads them from the file's text.
///
/// # Panics
///
/// `stated` panics where `guide` cannot be read, and where [`stated_in`] panics on its text.
fn stated(guide: &str) -> (Vec<String>, Vec<String>) {
    let path = top().join(guide);
    let text =
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    stated_in(guide, &text)
}

/// `stated_in` returns the two halves of the format step that `text`, the text of the guide `guide`,
/// states in one code span: the words of the list in front of the pipe, and every word behind it,
/// from `xargs` to the end of the span.
///
/// # Panics
///
/// `stated_in` panics where words that open with `xargs` stand behind a list of Rust files at no
/// place of the text or at more than one, or where no backquote opens or closes the step.
fn stated_in(guide: &str, text: &str) -> (Vec<String>, Vec<String>) {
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
    let words = |text: &str| text.split_whitespace().map(str::to_owned).collect();
    (words(list.trim_end_matches(" | ")), words(span))
}

/// `checking` returns the words that a checking place states behind its list, built from `step`, the
/// words that the writer's guide states behind its list: those words up to the `&&` that chains its
/// build commands, with `through` directly ahead of the word `rustfmt` and one `--check` at the end.
/// With no word in `through` they are the writer's words with `--check`, which report each file the
/// writer would rewrite and leave the tree as it is.
///
/// # Panics
///
/// `checking` panics where the writer's words up to `&&` are other words than [`WRITER_STEP`], whole
/// and in order. A case starts what `checking` returns, so a writer's guide that states another
/// utility, another option or a further word has none of its words started.
fn checking(step: &[String], through: &[&str]) -> Vec<String> {
    let chained = step.iter().position(|word| word == "&&");
    let mut words = step[..chained.unwrap_or(step.len())].to_vec();
    assert_eq!(
        words, WRITER_STEP,
        "the writer's guide states the step that this file holds for it"
    );
    let at = words
        .iter()
        .position(|word| word == "rustfmt")
        .expect("the held step names rustfmt");
    words.splice(at..at, through.iter().map(|word| (*word).to_owned()));
    words.push("--check".to_owned());
    words
}

/// `through` returns the words through which the review starts rustfmt: `rustup`, `run` and `pin`.
///
/// # Panics
///
/// `through` panics where `pin` is no version, three numbers of decimal digits with a point between
/// them. One case hands the words to a shell, which reads digits and points as a word's text and
/// nothing more.
fn through(pin: &str) -> [&str; 3] {
    let numbers: Vec<&str> = pin.split('.').collect();
    let number = |text: &&str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    assert!(
        numbers.len() == 3 && numbers.iter().all(number),
        "the pin is three numbers with a point between them: {pin:?}"
    );
    ["rustup", "run", pin]
}

/// `held` returns the words that a case starts for the two guides' steps: first the words that
/// [`checking`] builds from the writer's step `writer` with nothing ahead of `rustfmt`, then `review`,
/// every word that the review's guide states behind its list. Each case that starts a guide's step
/// takes its words from `held`, ahead of its first start.
///
/// # Panics
///
/// `held` panics where [`through`] refuses `pin`, where [`checking`] refuses `writer`, and where
/// `review` is other words than [`checking`] builds from `writer` with [`through`] of `pin` ahead of
/// `rustfmt`. The words it returns are therefore [`WRITER_STEP`] with `--check`, and the same words
/// with `rustup`, `run` and a version directly ahead of `rustfmt`.
fn held(writer: &[String], review: Vec<String>, pin: &str) -> [Vec<String>; 2] {
    let through = through(pin);
    assert_eq!(
        review,
        checking(writer, &through),
        "the review starts rustfmt through {through:?} and states no other word behind its list"
    );
    [checking(writer, &[]), review]
}

/// `listing` returns the words that Git takes for `list`, the words of the writer's list: each word
/// behind `git`, without the quotes that a shell takes off.
///
/// # Panics
///
/// `listing` panics where `list` is other words than [`WRITER_LIST`], whole and in order, so a
/// guide whose list is another Git command has none of its words started.
fn listing(list: &[String]) -> Vec<&str> {
    assert_eq!(
        list, WRITER_LIST,
        "the writer's guide states the list that this file holds for it"
    );
    list[1..]
        .iter()
        .map(|word| word.trim_matches('\''))
        .collect()
}

/// `piped` returns the command that a shell runs ahead of the pipe for `list`, the words of the
/// review's list: the words with a space between them.
///
/// # Panics
///
/// `piped` panics where `list` is other words than [`REVIEW_LIST`], whole and in order, so a guide
/// whose list is another command has none of its words handed to a shell.
fn piped(list: &[String]) -> String {
    assert_eq!(
        list, REVIEW_LIST,
        "the review's guide states the list that this file holds for it"
    );
    list.join(" ")
}

/// `pins` lists each stable toolchain that the workflow file `name` pins, as [`stable_pins`] reads
/// its text.
///
/// # Panics
///
/// `pins` panics where the workflow cannot be read.
fn pins(name: &str) -> Vec<String> {
    let path = top().join(".github/workflows").join(name);
    let text =
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    stable_pins(&text)
}

/// `pin` returns the stable toolchain that `.github/workflows/agent-checks.yml` pins, the value its
/// format job hands `rustup run`.
///
/// # Panics
///
/// `pin` panics where that workflow pins no stable toolchain or several.
fn pin() -> String {
    let pinned = pins("agent-checks.yml");
    let [pin] = pinned.as_slice() else {
        panic!("agent-checks.yml pins one stable toolchain: {pinned:?}");
    };
    pin.clone()
}

/// `git_in` runs Git with `args` in `repository`, hands it `input` and returns what it printed. The
/// child's environment holds `PATH` and three settings alone: Git reads the repository's own
/// configuration and no file of the user or the system, and takes no variable of a hook that started
/// the test.
///
/// # Panics
///
/// `git_in` panics where Git ends with another status than 0.
fn git_in(repository: &Path, args: &[&str], input: &str) -> String {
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
}

/// `reviewing` gives `command` the working directory `tree` and the environment of a reviewer's shell
/// in a checkout: the caller's `PATH`, its home and its rustup and Cargo homes, and no other variable
/// of the caller. The test process holds `RUSTUP_TOOLCHAIN` where rustup's `cargo` started it, under
/// which rustup's proxy reads no toolchain file, and the Git variables of a hook that started it; the
/// child holds neither. Git reads no configuration of the user or the system there.
fn reviewing<'a>(command: &'a mut Command, tree: &Path) -> &'a mut Command {
    command.current_dir(tree).env_clear();
    for name in ["PATH", "HOME", "RUSTUP_HOME", "CARGO_HOME"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
}

/// `written` writes into `tree` a copy of the repository's `rustfmt.toml` and each file of [`TREE`]
/// with its formatted text.
fn written(tree: &Path) {
    fs::copy(top().join("rustfmt.toml"), tree.join("rustfmt.toml"))
        .expect("the repository's configuration is copied");
    fs::create_dir(tree.join("child")).expect("the module's directory is made");
    for (name, text) in TREE {
        fs::write(tree.join(name), text).expect("the file is written");
    }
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

/// `shell` runs `list`, a pipe and `words` as one command through a shell in `tree`, with the
/// environment that [`reviewing`] gives.
fn shell(tree: &Path, list: &str, words: &[String]) -> Run {
    let command = format!("{list} | {}", words.join(" "));
    let shell = &mut Command::new("sh");
    finished(spawn_with_input(
        reviewing(shell.args(["-c", command.as_str()]), tree),
        "",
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
/// words with `--check` added, as [`checking`] builds them. The words of `REVIEW.md` run as the guide
/// states them, every word of its span behind the list, so a read-only form that rewrites a planted
/// file ends with status 0 where the plain call does not, and fails here. The case takes both steps
/// from [`held`] ahead of its first start, so a guide whose step is other words than this file holds
/// for it fails the case with no program started.
#[test]
fn each_guide_s_format_step_gives_the_plain_call_s_verdict_and_reports_a_planted_file_once() {
    let own = Own::new();
    let tree = own.0.as_path();
    written(tree);
    let plain = PLAIN.map(str::to_owned);
    let [writer, review] = held(&stated("AGENTS.md").1, stated("REVIEW.md").1, &pin());
    let steps = [("AGENTS.md", writer), ("REVIEW.md", review)];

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
}

/// The two guides state one form: the review's words are the writer's with `--check` and with rustfmt
/// started through `rustup run` and the workflows' pin. The pin is the one `STABLE` value of
/// `.github/workflows/agent-checks.yml`, which the review job of
/// `.github/workflows/claude-code-review.yml` repeats; each workflow hands its value to `rustup run`.
/// The case builds the review's words from the writer's, as [`checking`] does: `rustup`, `run` and the
/// pin directly ahead of the writer's one word `rustfmt`, and one `--check` at the end. `REVIEW.md`
/// states those words behind its list, whole and in order, from `xargs` to the backquote that closes
/// its span. A guide whose literal is another version than the pin, whose toolchain words stand at
/// another place or at none, or whose span chains a further command behind the step fails here. The
/// two lists stay out of the comparison, since each place keeps its own. The case starts no program.
#[test]
fn the_review_s_format_step_is_the_writer_s_with_check_through_rustup_run_and_the_workflows_pin() {
    let pin = pin();
    assert_eq!(
        pins("claude-code-review.yml"),
        [pin.as_str()],
        "the review workflow pins the stable toolchain of agent-checks.yml"
    );
    let (_, review) = stated("REVIEW.md");
    assert_eq!(
        review,
        checking(&stated("AGENTS.md").1, &through(&pin)),
        "the review's words are the writer's with `--check` and with rustfmt started through \
         `rustup run` and the workflows' pin"
    );
}

/// A toolchain file of the reviewed checkout does not choose the program that the review's format
/// check starts. The scratch repository tracks one Rust file that ends with an unformatted line and
/// holds a toolchain file whose `path` names a directory of the tree. The stand-in at `bin/rustfmt` of
/// that directory writes a marker beside itself and ends with status 0. The file names no channel, so
/// rustup reaches no network for it. For each name under which rustup reads a toolchain file, the
/// whole command that `REVIEW.md` states, list and step, runs through a shell in that tree with the
/// environment that [`reviewing`] gives. It leaves no marker, ends with the status of one plain
/// `rustfmt --check` call over the same list started through `rustup run` and the pin, which is not 0,
/// reports the planted file once and leaves the file's bytes as they were.
///
/// The shell runs the guide's text, so the case holds both halves of the command ahead of its first
/// start: the list through [`piped`], to [`REVIEW_LIST`], and the step through [`held`], to the words
/// that [`checking`] builds from the writer's step and the pin. A guide that states another list or
/// another step fails the case with no program started.
///
/// The same command without `rustup run` and the pin, in the same tree and environment, is the
/// control: it starts the stand-in, which leaves the marker, and ends with status 0. On a host whose
/// bare `rustfmt` is not rustup's proxy, or where a rustup directory override reaches the scratch
/// tree, the control leaves no marker and the case fails, since it then shows nothing of a toolchain
/// file.
#[test]
fn a_toolchain_file_of_the_reviewed_checkout_does_not_choose_the_review_s_rustfmt() {
    let pin = pin();
    let (list, review) = stated("REVIEW.md");
    let list = piped(&list);
    let [bare, review] = held(&stated("AGENTS.md").1, review, &pin);
    let planted = format!("fn kept() {{}}\n{UNFORMATTED}");
    for name in TOOLCHAIN_FILES {
        let own = Own::new();
        let tree = own.0.as_path();
        git_in(tree, &["init", "--quiet"], "");
        fs::copy(top().join("rustfmt.toml"), tree.join("rustfmt.toml"))
            .expect("the repository's configuration is copied");
        fs::write(tree.join("planted.rs"), &planted).expect("the file is written");
        git_in(tree, &["add", "planted.rs"], "");
        let chosen = tree.join("chosen");
        fs::create_dir_all(chosen.join("bin")).expect("the stand-in's directory is made");
        executable(&chosen.join("bin/rustfmt"), &format!("#!/bin/sh\n{MARK}\n"));
        let marker = chosen.join("bin/ran");
        let path = chosen.to_str().expect("the scratch tree's path is UTF-8");
        fs::write(tree.join(name), format!("[toolchain]\npath = {path:?}\n"))
            .expect("the toolchain file is written");

        let ran = shell(tree, &list, &review);
        assert!(
            !marker.exists(),
            "{name}: the review's command started the program that the tree's file names: {ran:?}"
        );
        let plain = &mut Command::new("xargs");
        plain
            .arg("-0")
            .args(through(&pin))
            .args(["rustfmt", "--check"]);
        let plain = finished(spawn_with_input(reviewing(plain, tree), "planted.rs\0"));
        assert_ne!(plain.code, Some(0), "{name}: {plain:?}");
        assert_eq!(ran.code, plain.code, "{name}: {review:?}: {ran:?}");
        let listed = reported(&ran.stdout);
        assert!(
            listed.len() == 1 && listed[0].ends_with("planted.rs"),
            "{name}: {review:?} reports the planted file once: {ran:?}"
        );
        assert_eq!(
            fs::read(tree.join("planted.rs")).expect("the file reads"),
            planted.as_bytes(),
            "{name}: the check leaves the planted file as it was"
        );

        let control = shell(tree, &list, &bare);
        assert!(
            marker.exists(),
            "{name}: {bare:?} left no marker in {}: the host's `rustfmt` is not rustup's proxy, \
             or a rustup directory override reaches the tree: {control:?}",
            tree.display()
        );
        assert_eq!(control.code, Some(0), "{name}: {bare:?}: {control:?}");
    }
}

/// The list that `AGENTS.md` hands its format step names a path once while the index holds several
/// stages of it, as it does for a conflicted path of a merge. The step's calls run side by side, so a
/// list that names such a path once for each stage can hand one file to two calls that write it. The
/// repository holds a tracked file, an untracked file that Git does not ignore, and a path of which the
/// index holds three stages. The list without `--deduplicate` prints that path three times there; the
/// guide's list ends with status 0 and prints each of the three paths once. The case starts Git with
/// the guide's words, so it first takes them from [`listing`], ahead of its own first Git call.
#[test]
fn the_writer_s_list_names_a_path_once_while_the_index_holds_several_stages_of_it() {
    let (list, _) = stated("AGENTS.md");
    let list = listing(&list);
    let own = Own::new();
    let repository = own.0.as_path();
    let git = |args: &[&str], input: &str| git_in(repository, args, input);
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

    assert_eq!(
        names(git(&list, "")),
        ["tracked.rs", "unmerged.rs", "untracked.rs"],
        "{list:?}"
    );
}

/// `refusal` returns what `check` returns, or the words of its panic where it panics. A caller hands
/// it a check of this file over words it has parsed already and starts nothing inside it, so the
/// words of a panic are a check's own and no fault of a fixture or of a start.
///
/// # Panics
///
/// `refusal` panics with the panic of `check` where its payload is no text.
fn refusal<T>(check: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(check)).map_err(|payload| {
        let said = payload.downcast_ref::<String>().cloned();
        said.or_else(|| {
            payload
                .downcast_ref::<&str>()
                .map(|said| (*said).to_owned())
        })
        .unwrap_or_else(|| resume_unwind(payload))
    })
}

/// Each check refuses the planted guide whose wrong word it holds, with none of the guide's words
/// started, and a right guide passes the checks and reaches the starts. A row is the writer's list
/// and step, the review's list and step, and the workflows' pin. The case hands the text of each
/// guide to [`stated_in`] outside [`refusal`], so a text that does not parse fails the case as the
/// fixture's fault. It takes the words through [`listing`], [`piped`] and [`held`] under
/// [`refusal`], which returns the words of a check's panic, and holds those to the words of the
/// check that is to refuse the row: a panic in other words fails the case. Words that pass the
/// checks go to the starts of the cases above, in their order: the writer's list to Git as
/// [`git_in`] starts it, the writer's step as [`run`] does, and the review's list and step to a
/// shell as [`shell`] does. Git that ends with another status than 0, an `xargs` or a shell that
/// does not start, and a marker whose state cannot be read fail the case where they occur.
///
/// The tree is a repository of its own, so Git reads no other repository there. It holds what
/// [`written`] writes, with one unformatted line planted in the root, and its index tracks the root
/// alone. The writer's step, which [`run`] hands the four files, and the review's, whose list names
/// the root, therefore each have that one file to report.
///
/// The first row is the control: its guides state the words this file holds for them, with the pin
/// of the workflows, so it passes the checks and its words go to the three starts. A right guide
/// names no stand-in, so no marker can show its start, and the case reads two counts of each row.
/// The count of a row's hand-offs to the starts rises ahead of them, so it shows that the checks
/// let the row through and nothing of what a start did: it is 1 for the control and 0 for each
/// other row. The count of the two steps whose return reports the root once, and no other file, is
/// 2 for the control, which a step that started no rustfmt over the root does not reach, and 0 for
/// each other row. What Git prints for the writer's list goes unread. Each other row is the control
/// with one part wrong:
///
/// - both guides name the stand-in behind `xargs`, ahead of the words that start rustfmt, which
///   [`checking`] refuses for the writer's step;
/// - the writer's list is a Git command whose alias names the stand-in, which [`listing`] refuses;
/// - the review's list states `--cached` ahead of its pattern, which [`piped`] refuses;
/// - the pin, in the review's guide and as the workflows' value, ends with `;` and the stand-in's
///   name as `./stand-in`, whose point makes four parts of it, which [`through`] refuses;
/// - the pin is three parts, the count of a version's, and its last is a number with one letter
///   behind it, so the count of the parts lets it through and [`through`] refuses it for that
///   letter;
/// - the pin is three parts and its last is a number, `;` and the stand-in's name as
///   `$PWD/stand-in`, which holds no point and which a shell reads as a second command, the tree's
///   stand-in, so [`through`] refuses what a part holds on the road by which a pin reaches a shell;
/// - the pin is three parts and its last is a number and `;`, so a shell's character is the one
///   thing of it that is no digit and no point, which [`through`] refuses; this pin names no
///   stand-in, so the marker shows nothing of the row, and its count of hand-offs shows that the
///   check let nothing through;
/// - the review's step hands rustfmt 32 files a call where the writer's hands it 64, beside a right
///   writer's step, right lists and a right pin, which the comparison of [`held`] refuses.
///
/// The stand-in `stand-in` of the tree writes a marker beside itself, so a row that names it and
/// that a check lets through leaves the marker. The set-up starts the stand-in by itself, requires
/// the marker at the path where the case looks for it behind each row, and removes it ahead of the
/// first row. No row leaves it.
#[test]
fn each_check_refuses_the_planted_guide_of_its_wrong_word_and_a_right_guide_reaches_the_starts() {
    let own = Own::new();
    let tree = own.0.as_path();
    git_in(tree, &["init", "--quiet"], "");
    written(tree);
    let (root, text) = TREE[0];
    fs::write(tree.join(root), format!("{text}{UNFORMATTED}")).expect("the line is planted");
    git_in(tree, &["add", root], "");
    executable(&tree.join("stand-in"), &format!("#!/bin/sh\n{MARK}\n"));
    let marker = tree.join("ran");
    let alone = finished(spawn_with_input(
        &mut Command::new(tree.join("stand-in")),
        "",
    ));
    assert!(
        alone.code == Some(0) && marker.try_exists().expect("the marker's state is read"),
        "the stand-in, started by itself, leaves the marker where the rows look for it: {alone:?}"
    );
    fs::remove_file(&marker).expect("the marker is removed");
    let planted = |list: &str, step: &str| {
        stated_in(
            "a planted guide",
            &format!("Run `{list} | {step}` after a change."),
        )
    };
    // The words with which each check refuses, as its assertion states them.
    let [list_held, tracked_held, step_held, pin_held, review_held] = [
        "the writer's guide states the list that this file holds for it",
        "the review's guide states the list that this file holds for it",
        "the writer's guide states the step that this file holds for it",
        "the pin is three numbers with a point between them",
        "the review starts rustfmt through",
    ];
    let pin = pin();
    let pin = pin.as_str();
    let tracked = "git ls-files -z '*.rs'";
    let listed = "git ls-files -z --deduplicate --cached --others --exclude-standard '*.rs'";
    let writer = "xargs -0 -P 0 -n 64 rustfmt --config skip_children=true && cargo check";
    let review =
        format!("xargs -0 -P 0 -n 64 rustup run {pin} rustfmt --config skip_children=true --check");
    let rows = [
        (
            "a right guide",
            listed,
            writer,
            tracked,
            review.clone(),
            pin,
        ),
        (
            "another utility",
            listed,
            "xargs -0 -P 0 -n 64 ./stand-in rustfmt --config skip_children=true && cargo check",
            tracked,
            review.replace("rustup", "./stand-in rustup"),
            pin,
        ),
        (
            "another Git command",
            "git -c alias.listed=!./stand-in listed '*.rs'",
            writer,
            tracked,
            review.clone(),
            pin,
        ),
        (
            "another word in the review's list",
            listed,
            writer,
            "git ls-files -z --cached '*.rs'",
            review.clone(),
            pin,
        ),
        (
            "a pin of another form",
            listed,
            writer,
            tracked,
            review.replace(pin, "1.99.0;./stand-in"),
            "1.99.0;./stand-in",
        ),
        (
            "a pin of three parts with a letter",
            listed,
            writer,
            tracked,
            review.replace(pin, "1.99.0b"),
            "1.99.0b",
        ),
        (
            "a pin of three parts with a shell's character",
            listed,
            writer,
            tracked,
            review.replace(pin, "1.99.0;$PWD/stand-in"),
            "1.99.0;$PWD/stand-in",
        ),
        (
            "a pin of three parts with a shell's character and no letter",
            listed,
            writer,
            tracked,
            review.replace(pin, "1.99.0;"),
            "1.99.0;",
        ),
        (
            "another batch size in the review's step",
            listed,
            writer,
            tracked,
            review.replace("-n 64", "-n 32"),
            pin,
        ),
    ];
    let mut outcomes = Vec::new();
    let mut returned = Vec::new();
    for (row, list, writer, tracked, review, pin) in rows {
        let (list, writer) = planted(list, writer);
        let (tracked, review) = planted(tracked, &review);
        let (mut handed, mut named) = (0, 0);
        let checked = refusal(|| (listing(&list), piped(&tracked), held(&writer, review, pin)));
        let refused = match checked {
            Ok((list, tracked, [bare, review])) => {
                handed += 1;
                git_in(tree, &list, "");
                for ran in [run(tree, &bare), shell(tree, &tracked, &review)] {
                    let reports = reported(&ran.stdout);
                    named += usize::from(reports.len() == 1 && reports[0].ends_with(root));
                    returned.push((row, ran));
                }
                None
            }
            Err(said) => Some(
                [list_held, tracked_held, step_held, pin_held, review_held]
                    .into_iter()
                    .find(|words| said.contains(words))
                    .unwrap_or_else(|| panic!("{row}: no check refuses in these words: {said}")),
            ),
        };
        let started = marker.try_exists().expect("the marker's state is read");
        if started {
            fs::remove_file(&marker).expect("the marker is removed");
        }
        outcomes.push((row, refused, handed, named, started));
    }
    assert_eq!(
        outcomes,
        [
            ("a right guide", None, 1, 2, false),
            ("another utility", Some(step_held), 0, 0, false),
            ("another Git command", Some(list_held), 0, 0, false),
            (
                "another word in the review's list",
                Some(tracked_held),
                0,
                0,
                false
            ),
            ("a pin of another form", Some(pin_held), 0, 0, false),
            (
                "a pin of three parts with a letter",
                Some(pin_held),
                0,
                0,
                false
            ),
            (
                "a pin of three parts with a shell's character",
                Some(pin_held),
                0,
                0,
                false
            ),
            (
                "a pin of three parts with a shell's character and no letter",
                Some(pin_held),
                0,
                0,
                false
            ),
            (
                "another batch size in the review's step",
                Some(review_held),
                0,
                0,
                false
            ),
        ],
        "each row with the words of the check that refused it, the count of its hand-offs to the \
         starts, the count of its steps that reported the root once and no other file, and whether \
         its stand-in started; the steps returned {returned:?}"
    );
}
