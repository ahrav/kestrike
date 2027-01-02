//! The cases check `.github/workflows/claude-code-review.yml`, the lane workflow's toolchain pin,
//! `REVIEW.md` and the agent guides. The workflow cases read the checkout's files; the reference check's
//! cases build scratch trees under [`scratch_root`]. The cases that run script text with `bash` put
//! `/bin/sh` stand-ins first on the child's `PATH`, and each such run sets the environment and scratch
//! working directory on its own `Command`.

mod controls;
mod references;
mod workflow;

#[cfg(target_os = "linux")]
mod children;
#[cfg(target_os = "linux")]
mod own_change;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::classes::compiled;
use kestrike_tools::text::{Text, strip_str};

#[cfg(target_os = "linux")]
use crate::pre_push_checks::push::Run;
use crate::pre_push_checks::push::fresh;
use crate::scratch_support::{judged, scratch_root};
// The bound of a child of these cases. The pre-push fixture's one runner of git takes it as its own
// bound, so the case on real git starts its children and its git under one value.
#[cfg(target_os = "linux")]
pub(crate) use children::LIMIT;
use kestrike_tools::ownership;
use references::{
    LOCAL_ONLY_MARK, OUTSIDE_MARK, WORD, guidance_length, heading_anchors, unresolved,
};
use workflow::{
    ACTION, BASE_REF_EXPR, HEAD_SHA, HEAD_SHA_EXPR, NUMBER, Quote, REPO, RUNNER_TEMP, Workflow,
    read, regular, root, spaced,
};

/// Kilo's review service loads at most this many characters of `REVIEW.md`.
const KILO_GUIDANCE_LIMIT: usize = 10_000;

/// The limit models a loader that reads the first 32 KiB of `AGENTS.md`.
const AGENTS_SIZE_LIMIT: usize = 32 * 1024;

/// The limit models a loader that keeps the first 2,000 UTF-16 code units of each line.
const AGENTS_LINE_LIMIT: usize = 2_000;

const POLICY_POSTING_BANS: [&str; 2] = [
    "Stay read-only.",
    "Return review findings without posting comments or mutating issues.",
];

const CONDITION: &str = "github.event.action != 'closed' && \
     (github.event.action != 'edited' || github.event.changes.base != null) && \
     github.event.pull_request.draft == false && \
     github.event.pull_request.head.repo.full_name == github.repository && \
     github.event.pull_request.base.ref == github.event.repository.default_branch";

/// A directory of mode 0700 under a fresh name in [`scratch_root`]; drop removes it, the one removal.
/// [`Tree::new`] makes it under the root as [`judged`] returns it: resolved, with no directory of its
/// lineage that another user owns or can write. Under such a directory another account can rename a
/// case's directory and put its own program at the path of a stand-in, which a child of the case
/// then starts. The checked helper makes it there and gives its path up. The helper refuses a root
/// that resolves to a path that is no UTF-8 text, so under such a root, which one case passes,
/// [`fresh`] makes it.
struct Tree(PathBuf);

impl Tree {
    fn new() -> Self {
        Self::under(scratch_root())
    }

    /// `under` is [`Tree::new`] with `root` in the scratch root's place.
    fn under(root: &Path) -> Self {
        let root = judged(root);
        if root.to_str().is_some() {
            Self(crate::paths::tests::Scratch::within(&root, "review-workflow").released())
        } else {
            // The helper refuses a parent whose resolved path is no UTF-8 text, and the case on
            // such a root needs a tree under it.
            Self(fresh(&root, "review-workflow-"))
        }
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.0);
        if !std::thread::panicking() {
            removed.expect("the case's scratch directory is removed");
        }
    }
}

/// A scratch root that resolves, through a link, to a directory under one that takes its group's
/// writes and has no sticky bit is refused by the name of that physical directory, and nothing is
/// made under the refused root at any time of the call: the root's modification time, set to a past
/// instant ahead of the call, stands unchanged behind it, and a directory made there and removed
/// again on the unwinding would move it. The same root under a directory of mode 0700 is taken
/// through its link, and the scratch directory stands under the resolved root. The lineage of each
/// link as it is spelled holds no shared directory, so both rows hold only where the root is
/// resolved ahead of the check.
/// The case makes both lineages in a scratch directory of its own, as its own user.
#[cfg(unix)]
#[test]
fn a_scratch_root_under_a_directory_that_a_group_can_write_is_refused_ahead_of_any_stand_in() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let own = Tree::new();
    let rooted = |mode: u32| {
        let parent = own.path().join(format!("{mode:o}"));
        let root = parent.join("root");
        directory(&root);
        for (path, mode) in [(&root, 0o700), (&parent, mode)] {
            fs::set_permissions(path, fs::Permissions::from_mode(mode))
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        }
        let link = own.path().join(format!("link-{mode:o}"));
        symlink(&root, &link).unwrap_or_else(|error| panic!("{}: {error}", link.display()));
        (parent, root, link)
    };
    let (shared, root, link) = rooted(0o770);
    let past = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let opened = fs::File::open(&root).expect("the root opens");
    opened
        .set_modified(past)
        .expect("the root's modification time is set");
    let refused = std::panic::catch_unwind(|| Tree::under(&link)).err();
    let said = refused.and_then(|payload| payload.downcast_ref::<String>().cloned());
    let said = said.expect("a root under a group-writable directory is refused with a sentence");
    assert!(
        said.starts_with("another user owns or can write") && said.contains(&format!("{shared:?}")),
        "the refusal names {shared:?}: {said}"
    );
    let modified = fs::metadata(&root).and_then(|status| status.modified());
    assert_eq!(
        modified.expect("the root's modification time reads"),
        past,
        "nothing is made under the refused root at any time of the call"
    );
    let (_, root, link) = rooted(0o700);
    let taken = Tree::under(&link);
    assert_eq!(taken.path().parent(), Some(root.as_path()));
}

/// `write` panics if `path` already exists.
fn write(path: &Path, text: &str) {
    use std::io::Write;
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path);
    let mut file = file.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file.write_all(text.as_bytes())
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn directory(path: &Path) {
    fs::create_dir_all(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `base64` encodes `bytes` in the standard alphabet of RFC 4648 with `=` padding.
pub(crate) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::new();
    for group in bytes.chunks(3) {
        let word = group.iter().enumerate().fold(0_u32, |word, (at, &byte)| {
            word | u32::from(byte) << (16 - 8 * at)
        });
        for at in 0..4 {
            if at <= group.len() {
                let index = (word >> (18 - 6 * at)) & 0x3f;
                encoded.push(char::from(ALPHABET[index as usize]));
            } else {
                encoded.push('=');
            }
        }
    }
    encoded
}

#[test]
fn base64_encodes_the_vectors_of_the_standard() {
    assert_eq!(
        [base64(b"f"), base64(b"fo"), base64(b"foobar")],
        ["Zg==", "Zm8=", "Zm9vYmFy"]
    );
}

/// `guidance` returns `REVIEW.md` first, `AGENTS.md` second, then every entry named `*.md` at any depth
/// under `docs/agents/` of the working tree, sorted by path. The walk starts where the status read of
/// `docs/agents/` finds a directory, which may stand behind a link, and descends into the
/// [`directories`] of each listing.
///
/// # Panics
///
/// `guidance` panics where the status read of `docs/agents/` fails with an error other than `ENOENT`,
/// `ENOTDIR`, `EBADF` or `ELOOP`, or where [`listed`] or [`linked_dir`] panics.
fn guidance(root: &Path) -> Vec<PathBuf> {
    let start = root.join("docs/agents");
    let status = ownership::status(&start).unwrap_or_else(|error| panic!("{error}"));
    let mut pending = Vec::new();
    if status.is_some_and(|status| status.is_dir()) {
        pending.push(start);
    }
    let mut found = Vec::new();
    while let Some(at) = pending.pop() {
        let Some(entries) = listed(&at) else {
            continue;
        };
        for (path, _) in &entries {
            if path.as_os_str().as_encoded_bytes().ends_with(b".md") {
                found.push(path.clone());
            }
        }
        pending.extend(directories(&entries, false, linked_dir));
    }
    found.sort();
    [root.join("REVIEW.md"), root.join("AGENTS.md")]
        .into_iter()
        .chain(found)
        .collect()
}

/// The type of a listed entry as its own type read found it, links unfollowed. `Absent` stands for a
/// read that failed by [`absent`], and `Refused` for one that failed by [`refused`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Directory,
    Link,
    Other,
    Absent,
    Refused,
}

fn absent(error: &std::io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::ENOENT | libc::ENOTDIR | libc::EBADF | libc::ELOOP)
    )
}

fn refused(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::EACCES | libc::EPERM))
}

/// `listed` returns each entry of `directory` with its [`Kind`], and `None` where `fs::read_dir` fails
/// by [`absent`] or [`refused`].
///
/// # Panics
///
/// `listed` panics on any error reading an entry, when `fs::read_dir` fails with another error, or when
/// an entry's type read fails by neither.
fn listed(directory: &Path) -> Option<Vec<(PathBuf, Kind)>> {
    let listing = match fs::read_dir(directory) {
        Ok(listing) => listing,
        Err(error) if absent(&error) || refused(&error) => return None,
        Err(error) => panic!("{}: {error}", directory.display()),
    };
    let mut entries = Vec::new();
    for entry in listing {
        let entry = entry.unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
        let kind = match entry.file_type() {
            Ok(kind) if kind.is_dir() => Kind::Directory,
            Ok(kind) if kind.is_symlink() => Kind::Link,
            Ok(_) => Kind::Other,
            Err(error) if absent(&error) => Kind::Absent,
            Err(error) if refused(&error) => Kind::Refused,
            Err(error) => panic!("{}: {error}", entry.path().display()),
        };
        entries.push((entry.path(), kind));
    }
    Some(entries)
}

/// `directories` returns, in listing order, the entries to descend into, up to the first entry whose
/// type read was refused or whose link `linked` reads as refused (`None`). A directory counts, and a
/// link counts when `follow` is true and `linked` returns `Some(true)`.
fn directories(
    entries: &[(PathBuf, Kind)],
    follow: bool,
    linked: impl Fn(&Path) -> Option<bool>,
) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for (path, kind) in entries {
        match kind {
            Kind::Directory => found.push(path.clone()),
            Kind::Link => match linked(path) {
                None => break,
                Some(true) if follow => found.push(path.clone()),
                Some(_) => {}
            },
            Kind::Refused => break,
            Kind::Other | Kind::Absent => {}
        }
    }
    found
}

/// `linked_dir` reads the status behind the link `path`: `Some(true)` for a directory, `Some(false)` for
/// anything else or an absent target, and `None` where the read fails by [`refused`].
///
/// # Panics
///
/// `linked_dir` panics if the read fails with another error.
fn linked_dir(path: &Path) -> Option<bool> {
    match ownership::status(path) {
        Ok(found) => Some(found.is_some_and(|found| found.is_dir())),
        Err(error) if refused(error.error()) => None,
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn review_uses_the_isolated_runner_for_same_repository_prs() {
    isolated_runner(&Workflow::read());
}

fn isolated_runner(workflow: &Workflow) {
    assert!(workflow.text.contains("    runs-on: ubuntu-24.04\n"));
    let limits = workflow.job().iter();
    let limits = limits.filter(|line| workflow::rstrip(line) == "    timeout-minutes: 30");
    assert_eq!(
        (
            limits.count(),
            workflow.text.matches("timeout-minutes").count()
        ),
        (1, 1),
        "one line of the job is `    timeout-minutes: 30`, and the workflow names no other timeout"
    );
    assert_eq!(workflow.condition(), CONDITION, "the job's condition");
    assert!(!workflow.text.contains("allowed_non_write_users:"));
    let keys = workflow.input_keys();
    assert!(
        !keys.iter().any(|key| key == "allowed_non_write_users"),
        "the action's inputs hold the key `allowed_non_write_users`: {keys:?}"
    );
    let admitted = "          allowed_bots: kestrike-swarm";
    let named: Vec<&str> = workflow
        .lines
        .iter()
        .filter(|line| line.to_lowercase().contains("allowed_bots"))
        .map(String::as_str)
        .collect();
    let inputs = workflow.action_inputs();
    let counted = inputs.iter().filter(|line| *line == admitted).count();
    assert_eq!(
        (named, counted),
        (vec![admitted; 2], 1),
        "each action step's inputs name one GitHub App whose events start the review"
    );
}

#[test]
fn review_runs_on_a_hosted_runner_without_a_shared_job_lock() {
    unlocked(&Workflow::read());
}

/// GitHub reads a quoted key as the name it spells, and the search below matches the bare spelling
/// of `concurrency:` alone. [`Workflow::job`] compares the frame, which holds each key line of the job.
fn unlocked(workflow: &Workflow) {
    workflow.job();
    let (_, job) = workflow
        .text
        .split_once("\njobs:\n")
        .expect("the workflow holds `jobs:`");
    assert!(!compiled(r"(?m)^    concurrency:").is_match(job), "{job}");
    assert!(job.contains("runs-on: ubuntu-24.04\n"));
    assert!(!job.contains("self-hosted"));
}

/// A run of the trigger reads the workflow as the default branch holds it, the job runs for pull requests
/// into the default branch, and the token is a secret of an environment that admits a job whose ref is
/// the branch `main`.
#[test]
fn the_model_token_is_reachable_only_from_the_default_branchs_copy_of_the_workflow() {
    token_reach(&Workflow::read());
}

fn token_reach(workflow: &Workflow) {
    let text = &workflow.text;
    let header = text
        .split_once("\njobs:\n")
        .map_or(text.as_str(), |(header, _)| header);
    assert!(header.contains("\non:\n  pull_request_target:\n"));
    assert!(
        !compiled(r"(?m)^  pull_request:").is_match(header),
        "{header}"
    );
    assert!(text.contains("    environment: claude-review\n"));
    assert!(
        workflow.condition().contains(
            "github.event.pull_request.base.ref == github.event.repository.default_branch"
        ),
        "the job's condition holds the clause that compares the base branch's name with the default \
         branch's"
    );
    let inputs = workflow.action_inputs();
    let token = "          claude_code_oauth_token: ${{ secrets.CLAUDE_CODE_OAUTH_TOKEN }}";
    assert!(inputs.iter().any(|line| line == token), "{inputs:?}");
    // The `prompt: |` input introduces the review action's prompt block.
    assert_eq!(
        text.matches("prompt: |").count(),
        2,
        "the text `prompt: |` stands twice in the workflow"
    );
    // GitHub evaluates an expression of the prompt and reads its other words as text, so a word
    // `secrets` outside an expression is literal text.
    let prompts = workflow.prompt_blocks();
    let outside: Vec<&str> = (0..workflow.lines.len())
        .filter(|at| !prompts.iter().any(|prompt| prompt.contains(at)))
        .map(|at| workflow.lines[at].as_str())
        .collect();
    let model_token = outside
        .iter()
        .map(|line| line.matches("secrets.CLAUDE_CODE_OAUTH_TOKEN").count());
    assert_eq!(
        model_token.sum::<usize>(),
        2,
        "the model token's name stands twice outside the prompts"
    );
    let named = compiled(&format!(r"secrets\.({WORD}+)"));
    let secrets: HashSet<&str> = outside
        .iter()
        .flat_map(|line| named.captures_iter(line))
        .map(|found| found.get(1).expect("the group matched").as_str())
        .collect();
    assert_eq!(
        secrets,
        HashSet::from(["GITHUB_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN"]),
        "the secrets that the lines outside the prompt name"
    );
    // `secrets['NAME']` and `toJSON(secrets)` reach a secret without the dotted form, and GitHub reads
    // the context's name without regard to case.
    let words = outside
        .iter()
        .map(|line| line.to_lowercase().matches("secrets").count());
    let dotted = outside.iter().map(|line| named.find_iter(line).count());
    assert_eq!(
        words.sum::<usize>(),
        dotted.sum::<usize>(),
        "the workflow's lines outside the prompt name `secrets` in the form `secrets.<NAME>` alone"
    );
    // Each line outside the prompt that names a secret is an entry of a step's `env` or an input of
    // the action.
    let job_token = "          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}";
    let action_token = "          github_token: ${{ secrets.GITHUB_TOKEN }}";
    let naming: Vec<&str> = outside
        .into_iter()
        .filter(|line| line.to_lowercase().contains("secrets"))
        .collect();
    assert_eq!(
        naming,
        [
            job_token,
            job_token,
            token,
            action_token,
            job_token,
            token,
            action_token,
            job_token
        ],
        "the lines outside the prompt that name a secret are the committed eight, each whole"
    );
    // `github.token` and `toJSON(github)` both expose the job's token.
    for prompt in prompts {
        let rendered = workflow::render(&workflow.lines[prompt].join("\n"));
        assert!(
            !rendered.contains("${{"),
            "the prompt holds an expression beside the ones the cases render: {rendered}"
        );
    }
}

#[test]
fn model_and_action_remain_pinned() {
    pinned(&Workflow::read());
}

fn pinned(workflow: &Workflow) {
    let arguments = workflow.arguments();
    assert_eq!(
        arguments.value("--model"),
        (Quote::Bare, "claude-opus-5-6"),
        "the whole value of --model"
    );
    assert_eq!(
        arguments.value("--fallback-model"),
        (Quote::Bare, "claude-opus-5-5"),
        "the whole value of --fallback-model"
    );
    assert_eq!(
        arguments.value("--effort"),
        (Quote::Bare, "xhigh"),
        "the whole value of --effort"
    );
    let pin =
        "      - uses: anthropics/claude-code-action@92108e372b32161ccd627db3f850fe4b36e58a10";
    for action in workflow.actions() {
        assert_eq!(
            action.split('\n').next(),
            Some(pin),
            "the first line of the action's step, whole"
        );
    }
    // Inputs such as `settings` or `additional_permissions` can expand the permissions set by
    // `claude_args`. Changing `allowed_bots` can also grant access to additional bots.
    assert_eq!(
        workflow.action_inputs(),
        [
            "          claude_code_oauth_token: ${{ secrets.CLAUDE_CODE_OAUTH_TOKEN }}",
            "          github_token: ${{ secrets.GITHUB_TOKEN }}",
            "          allowed_bots: kestrike-swarm",
            "          classify_inline_comments: \"false\"",
            "          prompt: |",
            "          claude_args: |"
        ],
        "the key lines of the action's inputs, each whole"
    );
}

/// The action takes a list word that starts with `--` as a flag of its own and cuts a list at every
/// comma, inside parentheses or outside, so the cases compare the list's whole text.
const DENIED: (Quote, &str) = (Quote::Double, "Bash,Read(./.git/**),Read(//proc/**)");

/// Claude Code permits its built-in read-only Bash commands by default, and the action leaves its token
/// in `.git/config` and the job environment, so the workflow denies `Bash` to block shell access to the
/// token.
#[test]
fn model_has_no_shell() {
    no_shell(&Workflow::read());
}

fn no_shell(workflow: &Workflow) {
    let arguments = workflow.arguments();
    assert_eq!(
        arguments.value("--allowedTools"),
        (
            Quote::Double,
            "Read,Grep,Glob,mcp__github_inline_comment__create_inline_comment"
        ),
        "the whole value of --allowedTools"
    );
    assert_eq!(
        workflow.rules(),
        [
            "Read",
            "Grep",
            "Glob",
            "mcp__github_inline_comment__create_inline_comment"
        ],
        "the rules of --allowedTools"
    );
    assert_eq!(
        arguments.value("--disallowedTools"),
        DENIED,
        "the whole value of --disallowedTools"
    );
    let denied = workflow.denied();
    assert!(
        denied.iter().any(|rule| rule == "Bash"),
        "--disallowedTools names `Bash`: {denied:?}"
    );
    let shell = compiled(r"`(gh|git|cargo|rustup|rustfmt) ");
    // The workflow steps write the diff and comments to files for the model to read.
    assert!(!shell.is_match(&workflow.prompt), "{}", workflow.prompt);
}

/// `.git/config` holds the action's token, and `/etc`, `$HOME` and runner files hold other credentials,
/// so reads stop at the checkout plus the directory of inputs the workflow writes.
#[test]
fn file_reads_are_fenced_to_the_checkout_and_the_review_directory() {
    fenced_reads(&Workflow::read());
}

fn fenced_reads(workflow: &Workflow) {
    let arguments = workflow.arguments();
    assert_eq!(
        arguments.value("--disallowedTools"),
        DENIED,
        "the whole value of --disallowedTools"
    );
    let denied = workflow.denied();
    assert!(denied.iter().any(|rule| rule == "Read(./.git/**)"));
    assert!(denied.iter().any(|rule| rule == "Read(//proc/**)"));
    assert_eq!(
        arguments.value("--settings"),
        (
            Quote::Single,
            r#"{"permissions":{"blockReadsOutsideWorkingDirectories":true}}"#
        ),
        "the whole value of --settings"
    );
    assert_eq!(
        arguments.value("--add-dir"),
        (Quote::Bare, "${{ runner.temp }}/review"),
        "the whole value of --add-dir"
    );
}

/// `after_run` returns the body of `step`: the lines of [`run_block`], less an empty line that ends
/// `step`.
///
/// # Panics
///
/// `after_run` panics where [`run_block`] does.
fn after_run(step: &str) -> String {
    let lines = workflow::lines(step);
    lines[run_block(&lines)].join("\n")
}

/// `run_block` returns the indices of the lines of the [`workflow::scalar`] under the one line
/// `run: |` among the keys of the step that `lines` hold, which stand two spaces deeper than the step's
/// first line.
///
/// # Panics
///
/// The step has no line, its keys hold other than one line `run: |`, trailing white space ignored, or
/// [`workflow::scalar`] panics on the block.
fn run_block(lines: &[String]) -> std::ops::Range<usize> {
    let keys = workflow::indent(&lines[0]) + 2;
    let header = workflow::only(lines, &format!("{}run: |", " ".repeat(keys)));
    workflow::scalar(lines, header)
}

/// The step's `env:` passes event values to the shell as data, keeping them separate from the shell
/// text. `commands` panics if any `run: |` body line contains `${{`, even a comment line. `commands`
/// keeps blank lines and every other body line except those it treats as shell comments. A body line
/// whose first character after its indentation is `#` is a shell comment, and the full `step` can also
/// match command text in a YAML comment among its keys. Such a line can also continue a quoted text
/// that the shell expands, so a check that counts a command or holds a text out of a body reads
/// [`after_run`], which keeps it.
fn commands(step: &str) -> String {
    let body = after_run(step);
    assert!(
        !body.contains("${{"),
        "the body of the step holds an expression: {body}"
    );
    let run: Vec<&str> = body
        .split('\n')
        .filter(|line| !workflow::lstrip(line).starts_with('#'))
        .collect();
    run.join("\n")
}

/// The test treats every non-comment line at eight-space indentation as a step key.
fn keys(step: &str) -> Vec<String> {
    let lines = workflow::lines(step);
    let lines = lines.iter().map(|line| workflow::rstrip(line));
    let keys = lines
        .filter(|line| workflow::indent(line) == 8 && !workflow::lstrip(line).starts_with('#'));
    keys.map(str::to_owned).collect()
}

/// `entry` holds that one whole line of `step` is `text` at the indentation of an entry of the step's
/// `env` or `with`. A comment line that quotes an entry holds its text and is no such line.
///
/// # Panics
///
/// No line of `step` is that line, trailing white space ignored, or several are.
fn entry(step: &str, text: &str) {
    workflow::only(&workflow::lines(step), &format!("          {text}"));
}

/// The workflow's own reader reports a changed frame ahead of any check of an entry, so these step
/// lines are written by hand: the live entry holds another value, and the committed one stands on a
/// comment line above it, behind the entry's indentation and bare.
#[test]
fn an_entry_on_a_comment_line_beside_a_live_one_of_another_value_is_refused() {
    let committed = format!("HEAD_SHA: {HEAD_SHA_EXPR}");
    let step = |lines: &str| format!("      - name: Step\n        env:\n{lines}        run: |\n");
    let live = "          HEAD_SHA: ${{ github.sha }}\n";
    entry(&step(&format!("          {committed}\n")), &committed);
    for noted in ["          # ", "# "] {
        let step = step(&format!("{noted}{committed}\n{live}"));
        assert!(step.contains(&committed));
        let read = std::panic::catch_unwind(|| entry(&step, &committed));
        assert!(read.is_err(), "{step}");
    }
}

/// `conditions` returns each `if` among the keys of the steps that `lines` hold, the whole line of the
/// key, behind the first line of its step. It reads the key in each spelling that this workflow uses or
/// that the control below plants, a quoted one among them, which GitHub reads as the name it spells.
fn conditions(lines: &[String]) -> Vec<(&str, &str)> {
    let condition = compiled(r#"\A(?:      - |        )["']?if["']? *:"#);
    let mut first = "";
    let mut found = Vec::new();
    for line in lines.iter().map(|line| workflow::rstrip(line)) {
        if line.starts_with("      - ") {
            first = line;
        }
        if condition.is_match(line) {
            found.push((first, line));
        }
    }
    found
}

/// A step-level `if` decides whether its step runs, and one that reads `always()` runs its step behind
/// a failed one. Four steps of the job hold one, each the committed line.
#[test]
fn the_jobs_steps_hold_the_four_committed_conditions_and_no_other() {
    let limited = "        if: steps.class.outputs.rate_limited == 'true'";
    assert_eq!(
        conditions(Workflow::read().job()),
        [
            (
                "      - name: Class of a failed model call",
                "        if: steps.review.outcome == 'failure'"
            ),
            (
                "      - name: Review comments behind the first run",
                limited
            ),
            (
                "      - uses: anthropics/claude-code-action@92108e372b32161ccd627db3f850fe4b36e58a10",
                limited
            ),
            (
                "      - name: Failed review without a second run",
                "        if: steps.review.outcome == 'failure' && steps.fallback.outcome == 'skipped'"
            ),
        ]
    );
}

/// The lines are written by hand, since the workflow's reader reports a changed frame first. A key
/// behind the step's first line, a quoted key and a step that opens with its `if` each count; a comment
/// line, a key of another name and a line of a body do not.
#[test]
fn a_steps_condition_is_read_in_each_planted_spelling_of_its_key() {
    let lines = workflow::lines(
        "      - name: One\n        if: always()\n        run: |\n          if: x\n      \
         - name: Two\n        # if: always()\n        \"if\": always()\n        ifs: x\n      \
         - if: always()\n        name: Three\n",
    );
    assert_eq!(
        conditions(&lines),
        [
            ("      - name: One", "        if: always()"),
            ("      - name: Two", "        \"if\": always()"),
            ("      - if: always()", "      - if: always()"),
        ]
    );
}

const EXACT_BASE_BODY: &str = "9c2e553e6dd0b49d8fd3398993fb0d054345bde8f83f9d4a794d56497b7eb335";
const DIFF_BODY: &str = "e11fa6a26ba025ccaf653140563c24ada301ea2aff3e8d3410d5e1e578e2d72c";
const COMMENTS_BODY: &str = "00a5c8062076c2e242a448e72e1d7ab3a74ed9e994981d9d030b74b9ac6ba7bf";
const FORMAT_BODY: &str = "81020d41601259886783ec0971a7f725ddd2d9152e3e310b82347d12414e00b9";
const CLASS_BODY: &str = "46bcc77f315919ee3dad0a1bea791431ea45f281f9950d985634e12f10ef3f25";
const SUMMARY_BODY: &str = "6d560c7e3926cc1ace138545a64f7d3857683e5290eaa18d9a35009011603df4";

/// The command cases search a body for the texts they name, and a guard around a command or a further
/// line keeps those texts. `held_bodies` compares the SHA-256 of each listed step's whole body, shell
/// comments included, with the step's constant.
#[test]
fn each_run_body_has_the_digest_the_case_holds() {
    held_bodies(&Workflow::read());
}

fn held_bodies(workflow: &Workflow) {
    let steps = [
        (EXACT_BASE, EXACT_BASE_BODY),
        ("Diff of the reviewed commits", DIFF_BODY),
        ("Existing review comments", COMMENTS_BODY),
        ("Rust format check", FORMAT_BODY),
        ("Class of a failed model call", CLASS_BODY),
        ("Post review summary", SUMMARY_BODY),
    ];
    for (name, digest) in steps {
        let body = after_run(&workflow.step_named(name));
        assert_eq!(
            kestrike_tools::measure::sha256::hex(body.as_bytes()),
            digest,
            "the body of the step `{name}` changed; set its digest again in the same pull request as \
             the workflow's edit"
        );
    }
}

const PROMPT: &str = "89b1d087a22043aa429e3a0ee0cb9bbeef16d96a106bbe467681dc87c217c68c";

/// The prompt cases search the prompt for the texts they name, and a further sentence keeps those
/// texts. `held_prompt` compares the SHA-256 of the lines under the action's `prompt: |`, as the
/// workflow writes them, with its constant.
#[test]
fn the_prompt_has_the_digest_the_case_holds() {
    held_prompt(&Workflow::read());
}

fn held_prompt(workflow: &Workflow) {
    for block in workflow.prompt_blocks() {
        let written = &workflow.lines[block];
        assert_eq!(
            kestrike_tools::measure::sha256::hex(written.join("\n").as_bytes()),
            PROMPT,
            "the prompt changed; set its digest again in the same pull request as the workflow's edit"
        );
    }
}

/// `gh pr diff` follows the live pull request and the API diff stops at 300 files, so a step of the
/// workflow diffs the merge base against the event's head with git and fails on a failed command. The
/// event's base commit can lag the base branch, so the step reads that branch's tip once, by the
/// branch's full name, and every base of the run's diff descends from that one id: the compare takes
/// the merge base from it, and the step writes the merge base under the review directory, where the
/// format step reads it. Where the merge base is the head, the tip holds the head and the step ends
/// ahead of its fetch, which takes `--no-recurse-submodules`. The step reads the path of git's info
/// directory in an assignment of its own, whose failure ends it, and writes the stat, the list of
/// the diff's paths and the patch, each with `--ignore-submodules=none` and each with `--` behind
/// its revisions.
#[test]
fn diff_is_generated_by_the_workflow_from_the_base_tip_and_the_event_head() {
    generated_diff(&Workflow::read());
}

fn generated_diff(workflow: &Workflow) {
    let step = workflow.step_named("Diff of the reviewed commits");
    entry(&step, &format!("BASE_REF: {BASE_REF_EXPR}"));
    entry(&step, &format!("HEAD_SHA: {HEAD_SHA_EXPR}"));
    let body = commands(&step);
    // A line of the body that starts with `#` can stand inside a quoted text that the shell expands.
    // The place of the first read, the counts of the reads and of the diffs and the search for each
    // refused text therefore take the body under `run: |` whole, such lines among it. The frame holds
    // the step's keys, and a comment above the next step runs nothing, so one that names such a text
    // there is no read.
    let raw = after_run(&step);
    // The reference endpoint and the client read `#`, `%` and braces in their argument as more than a
    // name, so no such name reaches a call: the refusal stands ahead of the body's first read.
    let refusal = "          case \"$BASE_REF\" in\n            '' | *[!A-Za-z0-9._/-]*) echo \"the base branch's name is empty or holds a character outside letters, digits, '.', '_', '-' and '/'\" >&2; exit 1 ;;\n          esac\n";
    let refused = raw.find(refusal);
    assert!(
        refused.is_some() && refused < raw.find("gh api"),
        "the body ends on a name of the base ref that the endpoint could read as more than a name, \
         ahead of its first read of the code host: {raw}"
    );
    let tip =
        r#"base_tip=$(gh api "repos/$GITHUB_REPOSITORY/git/ref/heads/$BASE_REF" --jq .object.sha)"#;
    let compare = r#"merge_base=$(gh api "repos/$GITHUB_REPOSITORY/compare/$base_tip...$HEAD_SHA" --jq .merge_base_commit.sha)"#;
    assert!(
        body.contains(tip) && body.contains(compare) && raw.matches("gh api").count() == 2,
        "the body reads the tip of the base ref once and compares that id with the head: {raw}"
    );
    // The format step reads the merge base from its file.
    let written = r#"printf '%s\n' "$merge_base" > "$RUNNER_TEMP/review/merge-base""#;
    assert!(body.contains(written), "the body writes merge-base: {body}");
    // The event's base commit and `GITHUB_SHA`, the default branch's commit at the event, can both lag
    // the base branch. A deeper fetch with git's own merge base would be a second way to the diff's
    // base.
    let other = [
        "BASE_SHA",
        "base.sha",
        "GITHUB_SHA",
        "--unshallow",
        "git merge-base",
    ];
    let named: Vec<&str> = other
        .into_iter()
        .filter(|text| raw.contains(text))
        .collect();
    assert!(
        named.is_empty(),
        "the body reads a base of the event or takes another way to the merge base: {named:?}"
    );
    // Behind a pull request's merge the base branch's tip holds the head, the merge base is the head
    // and a diff from it is empty for a change that the run did not read.
    let contained = "          if [ \"$merge_base\" = \"$HEAD_SHA\" ]; then\n            echo \"the base branch's tip holds the head, so the merge base is the head and the run has no change to review\" >&2\n            exit 1\n          fi\n";
    let ended = raw.find(contained);
    // git's fetch takes its setting for submodules from the checked-out `.gitmodules`, which is the
    // head's, unless the command line names it.
    let fetch = r#"git fetch --depth=1 --no-recurse-submodules origin "$merge_base""#;
    assert!(
        body.contains(fetch),
        "the body fetches the merge base and no submodule: {body}"
    );
    assert!(
        ended.is_some() && ended < raw.find(fetch),
        "the body ends where the merge base is the head, ahead of its fetch: {raw}"
    );
    // `.git/info/attributes` outranks the checked-out `.gitattributes`, so `* !diff` keeps a `-diff`
    // attribute of the pull request from hiding source lines, while git still shows a binary as a marker.
    // The shell passes over a failed command substitution in the word of a redirection, so the body
    // reads the directory's path in an assignment of its own, whose failure ends the step.
    let lookup = "          info=$(git rev-parse --git-path info)\n          printf '* !diff\\n' > \"$info/attributes\"\n";
    assert!(
        raw.contains(lookup) && raw.matches("git rev-parse").count() == 1,
        "the body reads the path of git's info directory once, in an assignment of its own ahead \
         of the attributes' write: {raw}"
    );
    // The head's `.gitmodules` can set `ignore = all` for a path, and git then leaves a moved gitlink
    // out of a diff unless the command line overrides the setting.
    let diffs = raw.matches("git diff ").count();
    assert!(
        diffs == raw.matches("git diff --ignore-submodules=none ").count(),
        "each diff takes `--ignore-submodules=none`: {raw}"
    );
    // An empty diff from a merge base other than the head is a valid input, so the step's exit
    // status alone judges it.
    let patch = r#"git diff --ignore-submodules=none "$merge_base" "$HEAD_SHA" -- > "$RUNNER_TEMP/review/pr.diff""#;
    assert!(
        body.contains(patch),
        "the body diffs the merge base against the head: {body}"
    );
    // git shortens a long path in the stat, so the list of the changed files is a diff of its own.
    // With rename detection that list would hold a renamed file's new name alone.
    let list = r#"git diff --ignore-submodules=none --name-only --no-renames "$merge_base" "$HEAD_SHA" -- > "$RUNNER_TEMP/review/pr.files""#;
    assert!(
        body.contains(list),
        "the body lists every path the diff touches, none shortened: {body}"
    );
    // Without `--` git refuses a revision that is also the name of a file in the checkout, and the
    // step would end with no diff.
    let stat = r#"git diff --ignore-submodules=none --stat "$merge_base" "$HEAD_SHA" -- > "$RUNNER_TEMP/review/pr.diffstat""#;
    assert!(
        body.contains(stat) && diffs == 3,
        "each diff ends its revisions with `--`: {raw}"
    );
    assert!(body.contains("set -euo pipefail"));
    assert!(!raw.contains("--text"), "the body holds `--text`: {raw}");
    assert!(!raw.contains("test -s"), "the body holds `test -s`: {raw}");
    assert!(
        workflow
            .prompt
            .contains(&format!("`{RUNNER_TEMP}/review/pr.diff`")),
        "the prompt names pr.diff"
    );
    // The prompt names the list as the list and says how a renamed file and a quoted name stand in it.
    let listed = format!(
        "`{RUNNER_TEMP}/review/pr.files` lists every path the diff touches, one on each line and none \
         shortened: a renamed file stands under both of its names, and a name with a byte outside \
         ASCII, a control character, a double quote or a backslash stands in git's quoted form, as \
         in the diff's headers. `{RUNNER_TEMP}/review/pr.diffstat` holds the diff's stat, which \
         shortens a long path."
    );
    assert!(
        workflow.prompt.contains(&listed),
        "the prompt names pr.files as the list of the diff's paths and the stat as a stat: {}",
        workflow.prompt
    );
}

#[cfg(target_os = "linux")]
fn diff_body(workflow: &Workflow) -> String {
    shell_text(&workflow.step_source("Diff of the reviewed commits"))
}

/// `shell_text` returns the text that Bash gets for the body of `step`, a step's source with its line
/// feeds: the lines of [`run_block`], each less the block's own depth, the [`workflow::content_depth`]
/// of those lines. A line of fewer spaces than that depth is an empty line of the block. The header
/// `run: |` clips the block's end (YAML 1.2.2, section 8.1.1.2): the line feed of the last content line
/// stays, where the source holds one, and the empty lines behind it go, so a block of blank lines alone
/// is an empty text. A line of more spaces than the depth holds content and stays. This is a cut of the
/// block under `run: |` and no YAML parser.
///
/// # Panics
///
/// [`run_block`] panics; a line of a block with content holds another character than a space within the
/// block's depth; or a line of a block with none holds another character than a space.
#[cfg(target_os = "linux")]
fn shell_text(step: &str) -> String {
    let lines = workflow::lines(step);
    let block = run_block(&lines);
    let depth = workflow::content_depth(&lines[block.clone()]);
    let source: Vec<&str> = step.split_inclusive('\n').collect();
    let mut text = String::new();
    for line in &source[block] {
        let blank = line.trim_end_matches('\n').bytes().all(|byte| byte == b' ');
        let cut = match depth {
            Some(depth) => line.strip_prefix(&" ".repeat(depth)).unwrap_or_else(|| {
                assert!(
                    blank,
                    "the body's line {line:?} starts with the {depth} spaces of its block"
                );
                line.trim_start_matches(' ')
            }),
            None => {
                assert!(
                    blank,
                    "the line {line:?} of a body with no nonblank line holds spaces alone"
                );
                ""
            }
        };
        text.push_str(cut);
    }
    let content = text.trim_end_matches('\n').len();
    let feed = usize::from(content > 0 && text.len() > content);
    text.truncate(content + feed);
    text
}

/// Under a header with no indentation indicator, as `run: |`, YAML cuts the indentation of a block's
/// first nonblank line from each of its lines (YAML 1.2.2, section 8.1.1.1). This block stands twelve
/// spaces deep. A cut of ten, the depth of the committed bodies, leaves two spaces ahead of `END`,
/// and the shell then reads the here-document past it. The line that stands two spaces deeper than
/// the block keeps those two.
#[cfg(target_os = "linux")]
#[test]
fn a_body_that_stands_deeper_than_ten_spaces_is_cut_by_its_own_depth() {
    let step = "      - name: Deeper
        run: |
            cat <<END
              two deeper
            END";
    assert_eq!(shell_text(step), "cat <<END\n  two deeper\nEND");
}

/// A blank line with fewer spaces than the block's depth is an empty line of the block, and one with
/// more, behind the first nonblank line, keeps those beyond the depth (YAML 1.2.2, sections 6.4 and
/// 8.1.2). The first nonblank line `one` sets the depth, and the blank lines ahead of it do not.
/// The header `run: |` clips the block (section 8.1.1.2): behind the line `one` its text ends with that
/// line's line feed alone, whether no empty line or two stand ahead of the key that ends the block, and
/// a block of blank lines alone is an empty text. At the end of the source a last line keeps its line
/// feed where it has one and gains none.
#[cfg(target_os = "linux")]
#[test]
fn a_blank_line_of_fewer_spaces_than_the_bodys_depth_is_an_empty_line() {
    let step = "      - name: Blank\n        run: |\n    \n          \n          one\n\n  \n            \n          two";
    assert_eq!(shell_text(step), "\n\none\n\n\n  \ntwo");
    let one = "      - name: Clip\n        run: |\n          one";
    for (behind, clipped) in [
        ("\n        env:\n", "one\n"),
        ("\n\n          \n        env:\n", "one\n"),
        ("\n\n\n", "one\n"),
        ("\n", "one\n"),
        ("", "one"),
    ] {
        let step = format!("{one}{behind}");
        assert_eq!(shell_text(&step), clipped, "{step:?}");
    }
    let blank = "      - name: Blank\n        run: |\n    \n            \n        env:\n";
    assert_eq!(shell_text(blank), "", "a block of blank lines alone");
}

/// The job's last step ends where the file does. A text of the workflow that ends with a line feed gives
/// that step's body one, and a text without it gives the body none.
#[cfg(target_os = "linux")]
#[test]
fn the_last_steps_body_ends_with_a_line_feed_where_the_file_does() {
    let text = Workflow::read().text;
    let cut = text.strip_suffix('\n');
    let cut = cut.expect("the committed workflow ends with a line feed");
    let ended = [&text, cut].map(|text| {
        let workflow = Workflow::of(text.to_owned());
        shell_text(&workflow.step_source("Post review summary")).ends_with('\n')
    });
    assert_eq!(ended, [true, false]);
}

/// A block that holds no nonblank line has no depth, so its refusal of a tab names the line and what it
/// holds and no count of spaces that the line lacks. The tab is refused by this suite's rule on tabs:
/// YAML would take the spaces ahead of it as the block's indentation and the tab as content.
#[cfg(target_os = "linux")]
#[test]
#[should_panic(
    expected = r#"the line "         \t\n" of a body with no nonblank line holds spaces alone"#
)]
fn a_line_with_a_tab_in_a_body_of_blank_lines_alone_is_refused() {
    shell_text("      - name: Tab\n        run: |\n    \n         \t\n        env:\n");
}

/// The counts are worked by hand. YAML indents by spaces alone, so a tab behind twelve of them ends the
/// indentation. A first line with no indentation has the depth zero, and lines with no content have no
/// depth, which is another answer.
#[test]
fn a_content_depth_counts_spaces_alone_and_is_none_without_content() {
    let depth = |text: &str| workflow::content_depth(&workflow::lines(text));
    let read = ["            \tword", "\n  \nword", "", "  \n\n    "].map(depth);
    assert_eq!(read, [Some(12), Some(0), None, None]);
}

/// YAML counts spaces alone as indentation. A tab inside the block's depth is therefore another
/// character than indentation, and the cut refuses its line and reads no empty line there. The block
/// stands twelve spaces deep and the tab behind eleven: a cut of ten, the depth of the committed bodies,
/// takes the line.
#[cfg(target_os = "linux")]
#[test]
#[should_panic(expected = "starts with the 12 spaces of its block")]
fn a_line_with_a_tab_inside_the_bodys_depth_is_refused() {
    shell_text(
        "      - name: Tab\n        run: |\n            one\n           \t\n            two",
    );
}

/// A block scalar holds no comment: YAML reads each line of it as content, one that starts with `#`
/// as any other (YAML 1.2.2, sections 6.6 and 8.1.2). Such a line is the first nonblank one here, so
/// it sets the block's depth of twelve spaces, and the line behind it keeps the two by which it stands
/// deeper. A cut that takes its depth from the first line that is no comment reads no line of this
/// block, and a cut of ten leaves two spaces ahead of the `#`.
#[cfg(target_os = "linux")]
#[test]
fn a_comment_as_the_first_line_of_a_body_sets_the_bodys_depth() {
    let step = "      - name: Note\n        run: |\n            # one\n              two";
    assert_eq!(shell_text(step), "# one\n  two");
}

#[cfg(target_os = "linux")]
fn bytes(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

/// # Panics
///
/// `holds` panics where `needle` is empty.
#[cfg(target_os = "linux")]
fn holds(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

#[cfg(target_os = "linux")]
fn joined(call: &children::Call) -> Vec<u8> {
    call.argv.join(&b' ')
}

/// `diff_calls` returns the arguments of each `git` call that the diff step's body makes, in the
/// body's order: the fetch, which names its setting for submodules, the lookup of the info
/// directory, and the stat, the list and the patch, each with the option that outranks the head's
/// submodule settings.
#[cfg(target_os = "linux")]
fn diff_calls(merge_base: &str, head: &str) -> Vec<Vec<String>> {
    const OVERRIDE: &str = "--ignore-submodules=none";
    let calls = [
        vec![
            "fetch",
            "--depth=1",
            "--no-recurse-submodules",
            "origin",
            merge_base,
        ],
        vec!["rev-parse", "--git-path", "info"],
        vec!["diff", OVERRIDE, "--stat", merge_base, head, "--"],
        vec![
            "diff",
            OVERRIDE,
            "--name-only",
            "--no-renames",
            merge_base,
            head,
            "--",
        ],
        vec!["diff", OVERRIDE, merge_base, head, "--"],
    ];
    calls
        .into_iter()
        .map(|argv| argv.into_iter().map(str::to_owned).collect())
        .collect()
}

/// `recorded` returns the arguments of each call with a byte outside UTF-8 read as U+FFFD, so an
/// argument equals an ASCII text only where its bytes are that text.
#[cfg(target_os = "linux")]
fn recorded(calls: &[children::Call]) -> Vec<Vec<String>> {
    let text = |word: &Vec<u8>| String::from_utf8_lossy(word).into_owned();
    calls
        .iter()
        .map(|call| call.argv.iter().map(text).collect())
        .collect()
}

/// `diff_requests` returns the lines the `gh` stand-in records for the two calls that the diff step's
/// body makes, in the body's order: the reference of the base ref by its full name, then the compare
/// of `BASE_TIP` and `HEAD_SHA`, each a call of four arguments.
#[cfg(target_os = "linux")]
fn diff_requests() -> [String; 2] {
    use children::BASE_TIP;
    let (branch, filter) = (workflow::BASE_REF, ".merge_base_commit.sha");
    [
        format!("4 api repos/{REPO}/git/ref/heads/{branch} --jq .object.sha"),
        format!("4 api repos/{REPO}/compare/{BASE_TIP}...{HEAD_SHA} --jq {filter}"),
    ]
}

/// `rewritten` returns `body` with its one line that starts with `start` replaced by `to` of that line.
///
/// # Panics
///
/// No line of `body` starts with `start`, or several do.
#[cfg(target_os = "linux")]
fn rewritten(body: &str, start: &str, to: impl Fn(&str) -> String) -> String {
    let lines: Vec<&str> = body.split('\n').collect();
    let live = lines.iter().filter(|line| line.starts_with(start)).count();
    assert_eq!(live, 1, "one line starts with {start:?}: {body}");
    let made: Vec<String> = lines
        .iter()
        .map(|line| {
            if line.starts_with(start) {
                to(line)
            } else {
                (*line).to_owned()
            }
        })
        .collect();
    made.join("\n")
}

/// The start of the body's line that reads the tip of the base ref.
#[cfg(target_os = "linux")]
const TIP_READ: &str = "base_tip=$(gh api ";

/// The `gh` stand-in prints `BASE_TIP` for the reference of the base branch and `MERGE_BASE` for the
/// compare of that tip and `HEAD_SHA`, three distinct commit ids, so the body's `git` calls name the
/// merge base only where the compare took its base from the first answer and they pass on the second.
/// The stand-in's record holds the body's requests as they ran: the tip's read once, then the compare.
/// The body's standard output is its one line for the job's log, which names both ids.
/// A second run prefixes the body with a shell comment quoting the last `git diff` and substitutes
/// `$base_tip` for `$merge_base` in that command. Its record names `BASE_TIP` in the last call alone.
/// A third run puts the line of the tip's read in a loop of two rounds. Its text still names the
/// reference endpoint once, and its record of requests holds the read twice, so the record counts the
/// reads that ran.
///
/// The control run starts a fixed script whose `git` calls and output carry the token and its header
/// value and whose second call holds a `GIT_CONFIG_*` variable; its record and captured output show that
/// each of the case's assertions of an absence can fail.
#[cfg(target_os = "linux")]
#[test]
fn fetch_auth_is_environment_only_and_scoped_to_fetch() {
    use children::{BASE_TIP, Call, MERGE_BASE, fetch};
    assert!(
        BASE_TIP != MERGE_BASE && ![BASE_TIP, MERGE_BASE].contains(&HEAD_SHA),
        "the tip of the base branch, the merge base and the head are three commit ids"
    );
    let token = "workflow-regression-token";
    let auth = &base64(format!("x-access-token:{token}").as_bytes());
    let body = diff_body(&Workflow::read());
    let (result, transcript) = fetch(&body, token);
    assert_eq!(result.code, Some(0), "{}", result.stderr);
    assert_eq!(
        result.stdout,
        format!("base tip {BASE_TIP}, merge base {MERGE_BASE}\n"),
        "the body's one line for the job's log names both ids"
    );
    let [tip, compare] = diff_requests();
    assert_eq!(
        transcript.requests,
        [tip.clone(), compare.clone()],
        "the body asks the code host for the tip once and then for the compare of that id and the head"
    );
    let calls = transcript.complete();
    let expected = diff_calls(MERGE_BASE, HEAD_SHA);
    assert_eq!(
        recorded(&calls),
        expected,
        "the body's `git` calls, each with its arguments whole, in the body's order"
    );
    let config = std::collections::BTreeMap::from([
        (bytes("GIT_CONFIG_COUNT"), bytes("1")),
        (
            bytes("GIT_CONFIG_KEY_0"),
            bytes("http.https://github.com/.extraheader"),
        ),
        (
            bytes("GIT_CONFIG_VALUE_0"),
            bytes(&format!("AUTHORIZATION: basic {auth}")),
        ),
    ]);
    let fetched = [
        "fetch",
        "--depth=1",
        "--no-recurse-submodules",
        "origin",
        MERGE_BASE,
    ]
    .map(bytes);
    assert_eq!(
        calls[0],
        Call {
            argv: fetched.to_vec(),
            config
        }
    );
    assert!(calls.len() > 1, "{calls:?}");
    for call in &calls {
        assert!(!holds(&joined(call), token), "{call:?}");
        assert!(!holds(&joined(call), auth), "{call:?}");
    }
    for call in &calls[1..] {
        assert!(call.config.is_empty(), "{call:?}");
    }
    let streams = format!("{}{}", result.stdout, result.stderr);
    assert!(!streams.contains(token), "{streams}");
    assert!(!streams.contains(auth), "{streams}");

    let diff = r#"git diff --ignore-submodules=none "$merge_base" "$HEAD_SHA" -- > "#;
    let quoting = format!("# {diff}/dev/null\n{body}");
    let made = rewritten(&quoting, diff, |line| {
        line.replacen("$merge_base", "$base_tip", 1)
    });
    let (other, transcript) = fetch(&made, token);
    assert_eq!(other.code, Some(0), "{}", other.stderr);
    let mut moved = expected;
    let last = moved.len() - 1;
    moved[last] = diff_calls(BASE_TIP, HEAD_SHA).swap_remove(last);
    assert_eq!(
        recorded(&transcript.complete()),
        moved,
        "the record of a body whose last call names the tip of the base branch"
    );

    let twice = rewritten(&body, TIP_READ, |line| {
        format!("for _ in 1 2; do {line}; done")
    });
    assert_eq!(twice.matches("gh api").count(), 2, "{twice}");
    let (again, transcript) = fetch(&twice, token);
    assert_eq!(again.code, Some(0), "{}", again.stderr);
    assert_eq!(
        transcript.requests,
        [tip.clone(), tip, compare],
        "the requests of a body that runs its one line of the tip's read twice"
    );

    let shown = format!(
        "git log '{token}' '{auth}'\nGIT_CONFIG_COUNT=1 git status\nprintf '%s\\n' '{token}' '{auth}'\n"
    );
    let (control, transcript) = fetch(&shown, token);
    assert_eq!(control.code, Some(0), "{control:?}");
    let shown = transcript.complete();
    let argv = joined(&shown[0]);
    assert!(holds(&argv, token) && holds(&argv, auth), "{shown:?}");
    assert!(!shown[1].config.is_empty(), "{shown:?}");
    assert!(
        control.stdout.contains(token) && control.stdout.contains(auth),
        "{control:?}"
    );
}

/// What one run of a body through [`children::fetch`] or [`children::first_step`] left: its status,
/// the requests the `gh` stand-in recorded, the arguments of each `git` call, and both output streams.
#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq, Eq)]
struct End {
    code: Option<i32>,
    requests: Vec<String>,
    git: Vec<Vec<String>>,
    stdout: String,
    stderr: String,
}

/// `ended` runs `body` behind the line `first` and returns what the run left.
#[cfg(target_os = "linux")]
fn ended(first: &str, body: &str) -> End {
    left(children::fetch(&format!("{first}\n{body}"), "token"))
}

/// `left` returns what a run left. A run that started no `git` call needs no record of one, and a record
/// that stands beside no start holds no call.
///
/// # Panics
///
/// `left` panics where [`children::Transcript::complete`] does: the record is malformed or holds another
/// count of calls than the starts.
#[cfg(target_os = "linux")]
fn left((run, transcript): (Run, children::Transcript)) -> End {
    End {
        code: run.code,
        git: recorded(&transcript.complete()),
        requests: transcript.requests,
        stdout: run.stdout,
        stderr: run.stderr,
    }
}

/// `panic_of` returns the message of the panic that ends `run`, and `None` where `run` returns.
#[cfg(target_os = "linux")]
fn panic_of<T>(run: impl FnOnce() -> T + std::panic::UnwindSafe) -> Option<String> {
    let payload = std::panic::catch_unwind(run).err()?;
    let said = payload.downcast_ref::<String>().cloned();
    said.or_else(|| {
        payload
            .downcast_ref::<&str>()
            .map(|said| (*said).to_owned())
    })
}

/// Each body changes a file of the stand-ins' records behind the calls that it makes, and the harness
/// refuses the run by what it reads there. A marker of starts that is cut or removed is found by the
/// record of the call, which survives beside it; a body that takes both leaves nothing that tells. A
/// marker or a record behind a link is refused where the link has a target, which a read that follows it
/// would take, and where it has none: such a link at the record of `gh` is no run without a request, and
/// one at the marker is no run without a start.
#[cfg(target_os = "linux")]
#[test]
fn a_marker_lost_beside_its_record_or_a_record_behind_a_link_is_refused() {
    let behind = |name: &str| format!("mv -- \"{name}\" kept\nln -s kept \"{name}\"");
    let (asked, marks) = ("$GH_CALLS", "$GIT_CALLS.started");
    let unanswered = "gh api none 2> /dev/null || :\n";
    let rows = [
        (format!("git one\n: > \"{marks}\""), "one record for each"),
        (format!("git one\nrm -- \"{marks}\""), "one record for each"),
        (
            format!("git one\nrm -- \"{marks}\"\nln -s absent \"{marks}\""),
            "git-calls.started: ",
        ),
        (
            format!("git one\nprintf y >> \"{marks}\""),
            "one `x` for each",
        ),
        (format!("git one\n{}", behind(marks)), "git-calls.started: "),
        (format!("git one\n{}", behind("$GIT_CALLS")), "git-calls: "),
        (format!("{unanswered}{}", behind(asked)), "gh-calls: "),
        (format!("ln -s absent \"{asked}\""), "gh-calls: "),
    ];
    for (body, said) in rows {
        let refused = panic_of(|| left(children::fetch(&body, "token")));
        let refused = refused.unwrap_or_else(|| panic!("a run of {body:?} was taken"));
        assert!(refused.contains(said), "{body:?}: {refused}");
    }
}

/// Each failed call ends the diff step ahead of a review: a failed read of the tip, a failed compare, a
/// failed fetch, a failed lookup of git's info directory and a failed diff. Each row has a stand-in
/// fail one call of the committed body behind its answer or its record, so that call's status alone
/// ends the body: the code host gets no further request, `git` starts no further call, and the body's
/// line for the log stands only where both ids were read. The lookup prints its path ahead of its
/// failure, so the row of the lookup holds only where the body ends on the lookup's status and not on a
/// missing path: no `diff` call follows it. The row of the diff ends the body at the stat, the first of
/// the three. In the last run the tip's read passes over its status with `|| true`; that body goes on
/// to every diff and exits 0, so the first row's expectations fail on a body that swallows the status
/// of the read.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_read_of_the_tip_a_failed_compare_fetch_or_lookup_ends_the_diff_step() {
    use children::{BASE_TIP, MERGE_BASE};
    let body = diff_body(&Workflow::read());
    let [tip, compare] = diff_requests();
    let calls = diff_calls(MERGE_BASE, HEAD_SHA);
    let logged = format!("base tip {BASE_TIP}, merge base {MERGE_BASE}\n");
    let both = vec![tip.clone(), compare];
    let rows = [
        ("export GH_FAILS=1", vec![tip], Vec::new(), String::new()),
        ("export GH_FAILS=2", both.clone(), Vec::new(), String::new()),
        (
            "export GIT_FAILS=fetch",
            both.clone(),
            calls[..1].to_vec(),
            logged.clone(),
        ),
        (
            "export GIT_FAILS=rev-parse",
            both.clone(),
            calls[..2].to_vec(),
            logged.clone(),
        ),
        (
            "export GIT_FAILS=diff",
            both.clone(),
            calls[..3].to_vec(),
            logged.clone(),
        ),
    ];
    for (failure, requests, git, stdout) in rows {
        let failed = End {
            code: Some(1),
            requests,
            git,
            stdout,
            stderr: String::new(),
        };
        assert_eq!(ended(failure, &body), failed, "under `{failure}`");
    }
    let swallowed = rewritten(&body, TIP_READ, |line| format!("{line} || true"));
    let ran_on = End {
        code: Some(0),
        requests: both,
        git: calls,
        stdout: logged,
        stderr: String::new(),
    };
    assert_eq!(
        ended("export GH_FAILS=1", &swallowed),
        ran_on,
        "a body that passes over the status of the tip's read runs on to every diff"
    );
}

/// The base branch's tip holds this head, so the code host names the head itself as the merge base. The
/// body ends there with the status 1 and its sentence behind both requests and ahead of any `git` call.
/// The case on real git holds that nothing is written on standard error beside the sentence, which a
/// fetch that runs quietly ahead of the end passes; the stand-in records that fetch.
#[cfg(target_os = "linux")]
#[test]
fn a_head_that_the_tip_holds_ends_the_diff_step_ahead_of_any_git_call() {
    use children::{BASE_TIP, MERGE_BASE};
    let [tip, compare] = diff_requests();
    let contained = End {
        code: Some(1),
        requests: vec![tip, compare.replace(HEAD_SHA, MERGE_BASE)],
        git: Vec::new(),
        stdout: format!("base tip {BASE_TIP}, merge base {MERGE_BASE}\n"),
        stderr:
            "the base branch's tip holds the head, so the merge base is the head and the run has \
                 no change to review\n"
                .to_owned(),
    };
    let body = diff_body(&Workflow::read());
    assert_eq!(ended(&format!("HEAD_SHA={MERGE_BASE}"), &body), contained);
}

/// The exit rules of the `gh` and `git` stand-ins, each row on a call that its rule alone decides,
/// with the requests and the `git` calls that the stand-ins recorded held beside each status. The `gh`
/// stand-in refuses the compare of another head than the run's own, and one call whose argument holds a
/// line feed is one request. A
/// stand-in whose answer cannot be written exits 1: behind a status of 0 a body would go on with an
/// empty id. Each of the three write rows gives the stand-in a standard output that is open for
/// reading alone, and stands beside a row that sends the same call to a pipe and holds its answer,
/// so the call is one the stand-in answers. The `git` stand-in fails a call by its switch only where
/// `GIT_FAILS` is set and is the call's first argument: an empty first argument passes with the
/// switch unset and fails with the switch set and empty, and a switch that names `fetch` fails a
/// `fetch` and passes a `diff`. A `rev-parse` that the switch fails has printed its path: the row
/// holds the answer of the failed call and its status, so a body that passes over the lookup's
/// status goes on with a usable path, which the table's row of the lookup rests on. The `gh`
/// stand-in counts its record only where `GH_FAILS` is set and not empty: with the stand-ins'
/// directory alone on its `PATH`, where no `grep` stands, a call with the switch unset or set and
/// empty passes and leaves its standard error empty, and a call with the switch set exits 1 on the
/// failed count though the switch names a later call. The status of the count decides and its
/// output does not: under a `grep` that prints a count and exits 1 the call exits 1, and under a `grep`
/// that prints nothing and exits 0 it passes. No row creates or cuts a file by a redirection: the
/// one output that a row redirects is a standard error that holds a line of the stand-in's shell,
/// which names the stand-in by its path, and it goes to the null device.
#[cfg(target_os = "linux")]
#[test]
fn a_stand_in_exits_1_where_its_answer_or_its_count_fails_and_by_a_set_switch_alone() {
    use children::{BASE_TIP, MERGE_BASE};
    let read = r#"gh api "repos/$GITHUB_REPOSITORY/git/ref/heads/$BASE_REF" --jq .object.sha"#;
    let compare = format!(
        r#"gh api "repos/$GITHUB_REPOSITORY/compare/{BASE_TIP}...$HEAD_SHA" --jq .merge_base_commit.sha"#
    );
    let info = "git rev-parse --git-path info";
    let unwritable = "1< /dev/null 2> /dev/null";
    let alone = r#"PATH="${PATH%%:*}""#;
    let counted = |count: &str| {
        format!(
            "mkdir counts\n\
             printf '%s\\n' '#!/bin/sh' {count} | install -m 0755 /dev/stdin counts/grep\n\
             export GH_FAILS=2\n\
             PATH=\"${{PATH%%:*}}:$PWD/counts\" {read}"
        )
    };
    let requests = diff_requests();
    let other_head = requests[1].replace(HEAD_SHA, MERGE_BASE);
    let [tip_asked, compare_asked] = requests.each_ref().map(Some);
    let row = |body: String, code: i32, stdout: &str, request: Option<&String>, git: &[&str]| {
        let call: Vec<String> = git.iter().map(|&word| word.to_owned()).collect();
        let held = End {
            code: Some(code),
            requests: request.into_iter().cloned().collect(),
            git: if call.is_empty() {
                Vec::new()
            } else {
                vec![call]
            },
            stdout: stdout.to_owned(),
            stderr: String::new(),
        };
        (body, held)
    };
    let (tip, base) = (format!("{BASE_TIP}\n"), format!("{MERGE_BASE}\n"));
    let parsed = ["rev-parse", "--git-path", "info"];
    let answered = format!("answer=$({info})\n[ \"$answer\" = \"$PWD/info\" ]\necho answered");
    let printed = format!(
        "status=0\nanswer=$(GIT_FAILS=rev-parse {info}) || status=$?\n\
         [ \"$answer\" = \"$PWD/info\" ]\necho \"answered, status $status\""
    );
    let rows = [
        row(format!("{read} {unwritable}"), 1, "", tip_asked, &[]),
        row(read.to_owned(), 0, &tip, tip_asked, &[]),
        row(format!("{compare} {unwritable}"), 1, "", compare_asked, &[]),
        row(compare.clone(), 0, &base, compare_asked, &[]),
        row(
            format!("{} 2> /dev/null", compare.replace("$HEAD_SHA", MERGE_BASE)),
            1,
            "",
            Some(&other_head),
            &[],
        ),
        row(
            "gh api $'a\\nb' 2> /dev/null".to_owned(),
            1,
            "",
            Some(&"2 api a\nb".to_owned()),
            &[],
        ),
        row(format!("{info} {unwritable}"), 1, "", None, &parsed),
        row(answered, 0, "answered\n", None, &parsed),
        row(printed, 0, "answered, status 1\n", None, &parsed),
        row("git ''".to_owned(), 0, "", None, &[""]),
        row("GIT_FAILS= git ''".to_owned(), 1, "", None, &[""]),
        row(
            "GIT_FAILS=fetch git diff".to_owned(),
            0,
            "",
            None,
            &["diff"],
        ),
        row(
            "GIT_FAILS=fetch git fetch".to_owned(),
            1,
            "",
            None,
            &["fetch"],
        ),
        row(format!("{alone} {read}"), 0, &tip, tip_asked, &[]),
        row(
            format!("export GH_FAILS=\n{alone} {read}"),
            0,
            &tip,
            tip_asked,
            &[],
        ),
        row(
            format!("export GH_FAILS=2\n{alone} {read} 2> /dev/null"),
            1,
            &tip,
            tip_asked,
            &[],
        ),
        row(counted("'echo 1' 'exit 1'"), 1, &tip, tip_asked, &[]),
        row(counted("'exit 0'"), 0, &tip, tip_asked, &[]),
    ];
    let elsewhere: Vec<&String> = rows
        .iter()
        .map(|(body, _)| body)
        .filter(|body| body.matches('>').count() != body.matches("2> /dev/null").count())
        .collect();
    assert!(
        elsewhere.is_empty(),
        "the rows {elsewhere:#?} redirect an output to another place than the null device"
    );
    let failed: Vec<_> = rows
        .into_iter()
        .filter_map(|(body, held)| {
            let left = left(children::fetch(&body, "token"));
            (left != held).then_some((body, left))
        })
        .collect();
    assert!(failed.is_empty(), "the rows {failed:#?} failed");
}

/// The body ends on a name of the base ref that is empty or holds a character outside letters, digits,
/// `.`, `_`, `-` and `/`, with the rule on standard error and before any request: the endpoint would
/// cut a name at `#`, read `%` as an escape, and the client would fill `{repo}` in. A name of every
/// kind of character the rule takes passes the refusal and reaches the stand-in, which knows no such
/// branch and refuses the one request by its own line.
#[cfg(target_os = "linux")]
#[test]
fn a_base_ref_whose_name_the_endpoint_could_read_as_more_than_a_name_gets_no_request() {
    let body = diff_body(&Workflow::read());
    let rule = "the base branch's name is empty or holds a character outside letters, digits, '.', \
                '_', '-' and '/'\n";
    let refused = |stderr: String, requests: Vec<String>| End {
        code: Some(1),
        requests,
        git: Vec::new(),
        stdout: String::new(),
        stderr,
    };
    for name in [
        "release#2/{repo}",
        "release#2",
        "release/{repo}",
        "rel%41",
        "rel?1",
        "release 2",
        "",
    ] {
        let named = format!("BASE_REF='{name}'");
        assert_eq!(
            ended(&named, &body),
            refused(rule.to_owned(), Vec::new()),
            "under `{named}`"
        );
    }
    let taken = "Release/v1.2_x-y";
    let asked = format!("api repos/{REPO}/git/ref/heads/{taken} --jq .object.sha");
    assert_eq!(
        ended(&format!("BASE_REF='{taken}'"), &body),
        refused(
            format!("gh: the stand-in answers no call of: {asked}\n"),
            vec![format!("4 {asked}")]
        ),
        "a name of letters, digits, `.`, `_`, `-` and `/` reaches the code host"
    );
}

/// The name of the job's first step, which compares the base branch's name with the default
/// branch's.
const EXACT_BASE: &str = "Exact name of the base branch";

/// What a run of the first step's body leaves: the status `code` and `stderr`, with no request,
/// no `git` call and nothing on standard output.
#[cfg(target_os = "linux")]
fn compared(code: i32, stderr: &str) -> End {
    End {
        code: Some(code),
        requests: Vec::new(),
        git: Vec::new(),
        stdout: String::new(),
        stderr: stderr.to_owned(),
    }
}

/// An expression's `==` compares two texts without regard to case, so the job's condition passes a
/// base branch under each spelling of the default branch's name in upper and lower case. The first
/// step's body compares the two names as the shell's `=` does, byte for byte: under each of the
/// fifteen spellings of `main` that hold a capital, against a default branch named `main`, it ends
/// at exit 1 with its rule on standard error, ahead of any request and any `git` call. A body whose
/// compare folds case exits 0 under `Main`, one that takes `MAIN` as a second name exits 0 under
/// that spelling, and one that leaves a byte of the names out of its compare exits 0 under the
/// spelling whose one capital stands at that byte. The last pair turns the two names: a body that
/// takes a fixed `main` beside the default branch's name exits 0 under it.
#[cfg(target_os = "linux")]
#[test]
fn a_base_branch_whose_name_differs_from_the_default_branchs_in_case_ends_the_first_step() {
    let body = shell_text(&Workflow::read().step_source(EXACT_BASE));
    let rule = "the base branch's name is not the default branch's name, compared byte for byte\n";
    let mut pairs: Vec<(String, &str)> = (1..16_u32)
        .map(|capitals| {
            let cased = |(at, letter): (usize, char)| match (capitals >> at) & 1 {
                1 => letter.to_ascii_uppercase(),
                _ => letter,
            };
            ("main".chars().enumerate().map(cased).collect(), "main")
        })
        .collect();
    pairs.push(("main".to_owned(), "Main"));
    for (base, default) in pairs {
        assert_eq!(
            left(children::first_step(&body, &base, default)),
            compared(1, rule),
            "under `{base}` against `{default}`"
        );
    }
}

/// Under two equal names the first step's body ends at exit 0 with nothing on either stream, so
/// the step ends no job of a pull request into the default branch. The second pair is equal and is
/// not `main`: a body that compares the base branch's name with a fixed `main` exits 1 under it.
#[cfg(target_os = "linux")]
#[test]
fn a_base_branch_named_as_the_default_branch_passes_the_first_step() {
    let body = shell_text(&Workflow::read().step_source(EXACT_BASE));
    for name in ["main", "Main"] {
        assert_eq!(
            left(children::first_step(&body, name, name)),
            compared(0, ""),
            "under two names `{name}`"
        );
    }
}

/// The step's `env` stands in the environment of the body's process, so a child process reads both
/// names. The body is one command: it starts `sh` with the process id of the Bash that runs the body as
/// its operand. `sh` holds the id of the process that started it in `PPID`, prints its line where
/// the two ids are equal, and becomes `printenv` by `exec`, so the process that reads the names is
/// a child of that Bash. Where Bash becomes the command in its own process, as it does for the one
/// command of a command string, the reader's parent is the test process and the line is missing.
/// `printenv` prints the value of each of its two operands that it finds, in their order, and exits 1
/// where it misses one, so the case holds the parent's line and the two values and prints no other
/// value. Ahead of that `sh` asks its own environment for each of the diff step's three names and prints
/// the name of one that stands there: a step's `env` reaches that step alone. Neither name is `main`,
/// the diff step's `BASE_REF`, so each printed value tells its
/// variable. The base branch's name holds a `$`, as a branch's name may, and the child reads it whole:
/// the environment hands a name over as data. In the text of a body the same name would keep its `$`
/// in single quotes or behind a backslash alone; bare or in double quotes the shell would expand it.
#[cfg(target_os = "linux")]
#[test]
fn a_child_process_of_the_first_steps_body_reads_both_names() {
    let body = concat!(
        r#"sh -c '[ "$PPID" = "$1" ] && echo "a child of the shell that runs the body"; "#,
        r#"for name in GH_TOKEN BASE_REF HEAD_SHA; do "#,
        r#"printenv "$name" > /dev/null && echo "the child holds $name"; done; "#,
        r#"exec printenv BASE_BRANCH DEFAULT_BRANCH' sh "$$""#,
    );
    let read = End {
        stdout: "a child of the shell that runs the body\nre$lease\ntrunk\n".to_owned(),
        ..compared(0, "")
    };
    assert_eq!(left(children::first_step(body, "re$lease", "trunk")), read);
}

/// A step's `env` reaches that step alone, and the harness clears the environment ahead of the
/// variables it sets. Bash therefore starts the first step's body with that step's two names and the
/// diff step's body with that step's three, each beside the job's `STABLE`, `PATH`, the runner's three
/// variables and the stand-ins' three, and with no variable of the test process. The body reads the
/// names it was started with from `/proc/self/environ`, which Bash opens itself, up to the first `=` of
/// each entry, and prints no value of them. `compgen -e` then prints the name of each variable that the
/// running Bash exports: Bash adds `PWD` and `SHLVL` by itself, so this list cannot tell a harness that
/// set either. Last the body prints the pin, which is the one that the workflow's `env` gives the job.
#[cfg(target_os = "linux")]
#[test]
fn the_first_and_diff_shells_receive_the_job_step_and_fixture_environment() {
    let body = concat!(
        "exec 3< /proc/self/environ\n",
        "while IFS= read -r -d '' entry <&3; do printf 'started %s\\n' \"${entry%%=*}\"; done\n",
        "compgen -e | sed 's/^/exports /'\n",
        "printf 'pin %s\\n' \"$STABLE\"\n",
    );
    let pin = job_pin();
    let read = |run: (Run, children::Transcript)| {
        let End {
            code,
            stdout,
            stderr,
            ..
        } = left(run);
        let mut lines: Vec<String> = stdout.lines().map(str::to_owned).collect();
        lines.sort_unstable();
        (code, lines, stderr)
    };
    let held = |step: &[&str]| {
        let runner = ["GITHUB_REPOSITORY", "GITHUB_SERVER_URL", "RUNNER_TEMP"];
        let stand_ins = ["GH_CALLS", "GIT_CALLS", "GIT_INFO"];
        let started = [step, &runner, &stand_ins, &["PATH", "STABLE"]].concat();
        let exports = [&started[..], &["SHLVL", "PWD"]].concat();
        let started = started.iter().map(|name| format!("started {name}"));
        let exports = exports.iter().map(|name| format!("exports {name}"));
        let mut lines: Vec<String> = started.chain(exports).collect();
        lines.push(format!("pin {pin}"));
        lines.sort_unstable();
        (Some(0), lines, String::new())
    };
    assert_eq!(
        read(children::first_step(body, "release", "trunk")),
        held(&["BASE_BRANCH", "DEFAULT_BRANCH"]),
        "the first step's body"
    );
    assert_eq!(
        read(children::fetch(body, "token")),
        held(&["GH_TOKEN", "BASE_REF", "HEAD_SHA"]),
        "the diff step's body"
    );
}

/// The runner starts a step as `bash -e <file>`, without `pipefail`, where neither the step names a
/// `shell` nor the workflow or the job sets `defaults.run.shell`. [`Workflow::job`] holds the lines that
/// would set such a default, and the case on the job's first step holds that step's keys. A compare
/// that fails left of a pipeline's last command does not end the body; the same compare as a command
/// of its own does.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_compare_left_of_a_pipeline_passes_and_one_on_its_own_ends_the_first_steps_body() {
    let compare = r#"[ "$BASE_BRANCH" = "$DEFAULT_BRANCH" ]"#;
    let body = format!("{compare} | cat\necho piped\n{compare}\necho alone");
    let ended = End {
        stdout: "piped\n".to_owned(),
        ..compared(1, "")
    };
    assert_eq!(left(children::first_step(&body, "Main", "main")), ended);
}

/// `SHELLOPTS` holds the name of each option that `set -o` reports as on. The runner's `bash -e` adds
/// `errexit` alone to what a noninteractive Bash turns on by itself, so each body of these cases starts
/// under the options that [`children::errexit_options`] reads from the same Bash, the first step's and
/// the diff step's, and a body that needs `pipefail` or `nounset` sets it itself. Under a startup
/// `nounset` a noninteractive Bash would end a body at an expansion of a variable that is not set, where
/// the expansion gives no default; a name that the body never expands ends nothing.
#[cfg(target_os = "linux")]
#[test]
fn the_first_step_and_fetch_shells_start_with_only_errexit_added() {
    let body = r#"echo "$SHELLOPTS""#;
    let on = End {
        stdout: children::errexit_options(),
        ..compared(0, "")
    };
    assert_eq!(left(children::first_step(body, "main", "main")), on);
    assert_eq!(left(children::fetch(body, "token")), on);
}

/// A body that both of the suite's launches of a later step run: [`children::fetch`] and the cases on
/// real git. It prints the script's path below `RUNNER_TEMP`, the options that are on and the job's pin,
/// and goes on only where `$0` names a regular file that is the body's source. It sets no option, so a
/// failure left of a pipeline's last command passes, and the next one ends the body at 1 with
/// [`launched`] on standard output. A body that is the operand of `-c` ends ahead of `piped`, and so
/// does one under a startup `pipefail`; one with no `-e` prints `late` as well, and any further option
/// shows by its name.
#[cfg(target_os = "linux")]
const LAUNCH: &str = r#"printf '%s\n' "${0#"$RUNNER_TEMP"/}" "$SHELLOPTS" "${STABLE-unset}"
[ -f "$0" ]
[ "${BASH_SOURCE[0]}" = "$0" ]
false | true
echo piped
false
echo late
"#;
/// `launched` returns what [`LAUNCH`] prints under the runner's start.
#[cfg(target_os = "linux")]
fn launched() -> String {
    let options = children::errexit_options();
    format!("step.sh\n{options}{}\npiped\n", job_pin())
}

/// `job_pin` returns the value that the workflow's `env` gives the job's `STABLE`, without its quotes.
#[cfg(target_os = "linux")]
fn job_pin() -> String {
    let pin = Workflow::read().job_env().remove("STABLE");
    let pin = pin.expect("the job's `env` holds `STABLE`");
    pin.trim_matches('"').to_owned()
}

#[cfg(target_os = "linux")]
#[test]
fn the_diff_steps_body_starts_as_a_script_file_under_errexit_alone() {
    let ended = End {
        stdout: launched(),
        ..compared(1, "")
    };
    assert_eq!(left(children::fetch(LAUNCH, "token")), ended);
}

/// The runner's `bash -e` gets the path of a file that holds the step's commands, so Bash runs the body
/// as a script: `$0` and `BASH_SOURCE[0]` name the file, and `$-` holds `e` and no `c`. Where the body
/// is the operand of `-c`, `$0` is the name Bash was started under, `BASH_SOURCE[0]` is unset and `$-`
/// holds a `c`, so a body that reads its own file ends at another status there. The body prints `$0`
/// without the working directory, which is the scratch tree, whether `BASH_SOURCE[0]` is set, and
/// the letters `c` and `e` of `$-`, since the other options that Bash turns on by itself are no part of
/// the runner's start. It then ends at exit 0 only where `$0` names a regular file and `BASH_SOURCE[0]`
/// equals it. The first line is `step.sh`: the file stands in the scratch tree and outside its `bin/`.
#[cfg(target_os = "linux")]
#[test]
fn the_first_steps_body_runs_as_a_script_file_of_its_scratch_tree_and_as_no_command_string() {
    let body = concat!(
        r#"printf '%s\n' "${0#"$PWD"/}" "${BASH_SOURCE[0]+set}" "${-//[^ce]/}""#,
        "\n",
        r#"[ -f "$0" ]"#,
        "\n",
        r#"[ "${BASH_SOURCE[0]}" = "$0" ]"#,
    );
    let script = End {
        stdout: "step.sh\nset\ne\n".to_owned(),
        ..compared(0, "")
    };
    assert_eq!(left(children::first_step(body, "main", "main")), script);
}

/// Git records a linked directory as a link, so the code host finds no workflow at the path where it
/// looks and no review runs, while an open by that path reaches the regular file behind the link. Each
/// row puts one directory above the workflow behind a link, and the refusal names that directory. The
/// same text in directories of the tree's own is taken.
#[cfg(target_os = "linux")]
#[test]
fn a_workflow_behind_a_linked_directory_is_refused_by_the_directorys_name() {
    let text = Workflow::read().text;
    for linked in [None, Some(".github"), Some(".github/workflows")] {
        let tree = Tree::new();
        let root = tree.path();
        let workflows = root.join(".github/workflows");
        directory(&workflows);
        write(&workflows.join("claude-code-review.yml"), &text);
        if let Some(linked) = linked {
            let (at, elsewhere) = (root.join(linked), root.join("elsewhere"));
            fs::rename(&at, &elsewhere).expect("the directory moves");
            std::os::unix::fs::symlink(&elsewhere, &at).expect("the link is made");
        }
        let refused = panic_of(|| assert_eq!(Workflow::under(root).text, text));
        match linked {
            None => assert_eq!(refused, None, "the workflow in the tree's own directories"),
            Some(linked) => {
                let refused = refused.unwrap_or_else(|| panic!("{linked} behind a link was taken"));
                assert!(
                    refused.ends_with(&format!("/{linked} is a link")),
                    "{refused}"
                );
            }
        }
    }
}

/// A step's body can write without end into a file that a case reads behind it. Each of the three readers
/// that refuse a link takes a file of 512 KiB whole and refuses one that holds a byte more by an error that
/// names the bound.
#[cfg(target_os = "linux")]
#[test]
fn each_reader_that_refuses_a_link_takes_a_file_at_the_bound_whole_and_refuses_one_byte_more() {
    type Reader = fn(&Path) -> Vec<u8>;
    let readers: [(&str, Reader); 3] = [
        ("regular", |path| {
            regular(path).unwrap_or_else(|error| panic!("{error}"))
        }),
        ("regular_below", |path| {
            let root = path.parent().expect("the file stands in a directory");
            workflow::regular_below(root, path).unwrap_or_else(|error| panic!("{error}"))
        }),
        ("recorded", |path| {
            children::recorded(path).expect("the file stands")
        }),
    ];
    let scratch = Tree::new();
    let (at, past) = (scratch.path().join("at"), scratch.path().join("past"));
    let whole = "x".repeat(524_288);
    write(&at, &whole);
    write(&past, &format!("{whole}x"));
    for (name, reader) in readers {
        assert!(
            reader(&at) == whole.as_bytes(),
            "{name}: a file at the bound"
        );
        let refused = panic_of(|| reader(&past));
        let refused = refused.unwrap_or_else(|| panic!("{name} took a file past the bound"));
        assert!(
            refused.ends_with(" holds more than 524288 bytes"),
            "{name}: {refused}"
        );
    }
}

/// The compare of the base branch's name is the job's first step, so it ends the job ahead of the
/// checkout and of every step that reads the pull request's commit or asks the code host. The
/// step's keys are `name`, `env` and `run` alone: the job skips a step whose `if` reads false, and
/// it goes on behind a failed step whose `continue-on-error` reads true.
#[test]
fn the_compare_of_the_base_branchs_name_is_the_jobs_first_step() {
    let workflow = Workflow::read();
    let job = workflow.job();
    let steps = &job[workflow::only(job, "    steps:") + 1..];
    let first = steps.iter().find(|line| line.starts_with("      - "));
    assert_eq!(
        first.map(|line| workflow::rstrip(line)),
        Some(format!("      - name: {EXACT_BASE}").as_str()),
        "the first step under `    steps:` is the compare of the base branch's name"
    );
    let step = workflow.step_named(EXACT_BASE);
    assert_eq!(
        keys(&step),
        ["        env:", "        run: |"],
        "the keys of the first step beside its `name`"
    );
}

/// GitHub writes an expression's value into a body's text ahead of the shell, so a branch's name
/// in the body would be program text. The step's `env` hands the shell the base branch's name and
/// the default branch's name of the event, and nothing else: between the step's `env:` and its `run: |`
/// stand those two entries alone, since a further one can be a variable that Bash acts on, as
/// `SHELLOPTS` with `noexec` is. [`commands`] refuses a body that holds an expression.
#[test]
fn the_first_step_reads_both_names_from_its_environment_and_its_body_holds_no_expression() {
    let step = Workflow::read().step_named(EXACT_BASE);
    let lines = workflow::lines(&step);
    let env = workflow::only(&lines, "        env:") + 1;
    let run = workflow::only(&lines, "        run: |");
    assert_eq!(
        lines[env..run],
        [
            format!("          BASE_BRANCH: {BASE_REF_EXPR}"),
            "          DEFAULT_BRANCH: ${{ github.event.repository.default_branch }}".to_owned(),
        ],
        "the first step's `env`, each line whole"
    );
    commands(&step);
}

/// The stand-in's record holds each argument and each `GIT_CONFIG_` value as its bytes, a carriage
/// return, a line feed, an empty word and a byte outside UTF-8 among them. The third call runs the
/// stand-in under a `bash` with `noclobber`, as a command of its own whose status ends the body,
/// with its standard output in the file `printed` of the tree. The body then holds that `info`
/// under its working directory is a directory, the one the harness made, compares `printed` byte
/// for byte with that path and one line feed, and prints a fixed mark behind the comparison: the
/// path can hold a byte outside UTF-8, and the case reads the child's output as text. The last call
/// has no argument, and the body prints the status it ends with. Three further runs put a program in
/// the stand-in's place that prints `GIT_INFO` and one line feed: with the status 0 the mark is
/// printed, with the status 1 the body ends with that status ahead of the mark, and with a NUL ahead of
/// the line feed `cmp` finds two texts that differ and the body ends at 1. A comparison through a
/// command substitution, which drops a NUL and the line feeds at the end, passes that program.
#[cfg(target_os = "linux")]
#[test]
fn the_git_stand_in_records_each_value_whole() {
    whole_values_under(scratch_root());
}

/// `whole_values_under` runs the case of the stand-in's record with its scratch trees under `root`
/// and returns the tree of each run.
#[cfg(target_os = "linux")]
fn whole_values_under(root: &Path) -> Vec<PathBuf> {
    use children::{Call, fetch_under};
    let mark = "rev-parse printed the info directory and one line feed";
    let probe = |program: &str| {
        format!(
            "bash -C -o errexit -o pipefail -o posix {program} rev-parse --git-path info > printed\n\
             [ -d \"$PWD/info\" ]\n\
             printf '%s\\n' \"$PWD/info\" | cmp -s - printed\n\
             echo '{mark}'\n"
        )
    };
    let ended = "the call with no argument ended with";
    let body = format!(
        "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=$'k\\r' GIT_CONFIG_VALUE_0=$'v\\nw=' git one $'x\\r' $'a\\nb' '' $'\\xff'\n\
         LC_ALL=C.UTF-8 env 'GIT_CONFIG_x-y=1' $'GIT_CONFIG_Z=\\xff' git two\n\
         {}git || echo \"{ended} $?\"\n",
        probe("\"${PATH%%:*}/git\"")
    );
    let (run, transcript) = fetch_under(root, &body, "token");
    assert_eq!(run.code, Some(0), "{run:?}");
    assert_eq!(run.stdout, format!("{mark}\n{ended} 1\n"), "{run:?}");
    let argv = |words: &[&[u8]]| words.iter().map(|word| word.to_vec()).collect();
    let config = |entries: &[(&[u8], &[u8])]| {
        entries
            .iter()
            .map(|(name, value)| (name.to_vec(), value.to_vec()))
            .collect()
    };
    assert_eq!(
        transcript.complete(),
        [
            Call {
                argv: argv(&[b"one", b"x\r", b"a\nb", b"", b"\xff"]),
                config: config(&[
                    (b"GIT_CONFIG_COUNT", b"1"),
                    (b"GIT_CONFIG_KEY_0", b"k\r"),
                    (b"GIT_CONFIG_VALUE_0", b"v\nw="),
                ]),
            },
            Call {
                argv: argv(&[b"two"]),
                config: config(&[(b"GIT_CONFIG_Z", b"\xff"), (b"GIT_CONFIG_x-y", b"1")]),
            },
            Call {
                argv: argv(&[b"rev-parse", b"--git-path", b"info"]),
                config: config(&[]),
            },
            Call {
                argv: argv(&[]),
                config: config(&[]),
            },
        ]
    );
    let mut trees = vec![transcript.tree];
    for (end, status, code, stdout) in [
        ("\\n", 0, 0, format!("{mark}\n")),
        ("\\n", 1, 1, String::new()),
        ("\\0\\n", 0, 1, String::new()),
    ] {
        let planted = format!(
            "printf '%s\\n' 'printf \"%s{end}\" \"$GIT_INFO\"' 'exit {status}' > planted\n{}",
            probe("planted")
        );
        let (run, transcript) = fetch_under(root, &planted, "token");
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (Some(code), stdout.as_str()),
            "a program that prints the info directory and `{end}` and exits {status}: {run:?}"
        );
        trees.push(transcript.tree);
    }
    trees
}

#[cfg(target_os = "linux")]
#[test]
fn the_git_stand_in_keeps_concurrent_records_whole() {
    let body = "big=$(head -c 70000 /dev/zero | tr '\\0' a)\n\
        git first \"$big\" & git second \"$big\" & wait\n";
    let (run, transcript) = children::fetch(body, "token");
    assert_eq!(run.code, Some(0), "{run:?}");
    let mut argv: Vec<Vec<Vec<u8>>> = transcript
        .complete()
        .into_iter()
        .map(|call| call.argv)
        .collect();
    argv.sort();
    let big = vec![b'a'; 70_000];
    assert_eq!(
        argv,
        [
            vec![bytes("first"), big.clone()],
            vec![bytes("second"), big]
        ]
    );
}

/// When the second call's `PATH` lacks `grep` or `od`, the stand-in exits 1 before recording the call,
/// so the record holds the first call while the starts count two; the transcript refuses the run whether
/// the step fails or `|| true` hides the failure. A missing `grep` ends the stand-in at its read of
/// the environment and a missing `od` at the encoding of its arguments. In the third pair of rows
/// `od` is a program that removes itself and then runs the `od` that the body finds on its own
/// `PATH`, so the stand-in first misses it at the encoding of the configuration and ends there as
/// well. In the last two rows the same `PATH` holds every program: the second call passes and the record
/// holds both calls, so no row fails by that `PATH` alone. In the first of the two `od` is the program of
/// the third pair without its removal, and the body finds `od` under a directory whose name holds an
/// apostrophe: the program reaches it through a link, so no text of a script quotes that name, and the
/// third pair ends by the removal and not by a program that cannot run. The shell's line on the missing
/// program names the stand-in by its path, which is the scratch tree's and can hold a byte outside
/// UTF-8, so the body drops that call's standard error.
#[cfg(target_os = "linux")]
#[test]
fn the_git_stand_in_refuses_a_call_whose_environment_it_cannot_read() {
    unread_environment_under(scratch_root());
}

/// `unread_environment_under` runs the case of the withheld programs with each scratch tree under
/// `root` and returns the tree of each row.
#[cfg(target_os = "linux")]
fn unread_environment_under(root: &Path) -> Vec<PathBuf> {
    let wrapped = |removal: &str| {
        format!(
            "mkdir behind\nln -s \"$(command -v od)\" behind/od\n\
             printf '%s\\n' '#!/bin/sh' '{removal}' 'exec \"${{0%/tools/od}}/behind/od\" \"$@\"' > tools/od\n\
             chmod +x tools/od\n"
        )
    };
    let once = wrapped("rm -- \"$0\"");
    let quoted = format!(
        "mkdir \"it's\"\nln -s \"$(command -v od)\" \"it's/od\"\n\
         PATH=\"${{PATH%%:*}}:$PWD/it's:${{PATH#*:}}\"\n{}",
        wrapped(":")
    );
    let (once, quoted) = (once.as_str(), quoted.as_str());
    let rows = [
        ("grep", "", "", 1, false),
        ("grep", "", " || true", 0, false),
        ("od", "", "", 1, false),
        ("od", "", " || true", 0, false),
        ("od", once, "", 1, false),
        ("od", once, " || true", 0, false),
        ("od", quoted, "", 0, true),
        ("", "", "", 0, true),
    ];
    let mut trees = Vec::new();
    let failed: Vec<_> = rows
        .into_iter()
        .filter(|&(withheld, further, tail, code, both)| {
            let body = format!(
                "mkdir tools\n\
                 for tool in od tr grep rm cat flock; do [ \"$tool\" = '{withheld}' ] || ln -s \"$(command -v \"$tool\")\" \"tools/$tool\"; done\n\
                 {further}git first\n\
                 PATH=\"${{PATH%%:*}}:$PWD/tools\" git second 2> /dev/null{tail}\n"
            );
            let (run, transcript) = children::fetch_under(root, &body, "token");
            trees.push(transcript.tree.clone());
            let record = transcript.record.as_deref().unwrap_or_default();
            let argv: Vec<Vec<Vec<u8>>> = children::calls(record)
                .into_iter()
                .map(|call| call.argv)
                .collect();
            let refused = std::panic::catch_unwind(|| transcript.complete()).is_err();
            let recorded = if both { &["first", "second"][..] } else { &["first"] };
            let recorded = recorded.iter().map(|word| vec![bytes(word)]).collect();
            (run.code, argv, transcript.started, refused) != (Some(code), recorded, 2, !both)
        })
        .collect();
    assert!(failed.is_empty(), "the rows {failed:?} failed");
    trees
}

#[cfg(target_os = "linux")]
#[test]
fn the_record_reader_refuses_a_malformed_record() {
    let refused: [&[u8]; 8] = [
        b"\n",
        b"call\nargs \nconfig 00\nend\n",
        b"call\nargs 61\nconfig \nend\n",
        b"call\nargs \nconfig \n",
        b"call\nconfig \nargs \nend\n",
        b"call\nargs 6\nconfig \nend\n",
        b"call\nargs \nconfig 613d00613d00\nend\n",
        b"call\nargs \nconfig \nend",
    ];
    let read: Vec<&[u8]> = refused
        .into_iter()
        .filter(|record| std::panic::catch_unwind(|| children::calls(record)).is_ok())
        .collect();
    assert!(read.is_empty(), "{read:?}");
    let empty = children::calls(b"");
    let valid = children::calls(b"call\nargs \nconfig \nend\ncall\nargs 00\nconfig 613d00\nend\n");
    let shapes: Vec<(usize, usize)> = valid
        .iter()
        .map(|call| (call.argv.len(), call.config.len()))
        .collect();
    assert_eq!((empty.len(), shapes), (0, vec![(0, 0), (1, 1)]));
    assert_eq!(valid[1].config.get(b"a".as_slice()), Some(&Vec::new()));
}

/// `:` separates the entries of `PATH`, so a directory name that holds `:` would split into two entries.
#[cfg(target_os = "linux")]
#[test]
fn a_stand_in_directory_that_holds_a_colon_stands_on_no_path() {
    let refused = std::panic::catch_unwind(|| children::on_path(Path::new("/scratch/a:b/bin")));
    assert!(refused.is_err());
    let path = children::on_path(Path::new("/scratch/ab/bin"));
    let first = std::env::split_paths(&path).next();
    assert_eq!(first.as_deref(), Some(Path::new("/scratch/ab/bin")));
}

/// A relative and an empty entry of a caller's `PATH` name directories by the caller's own working
/// directory. The child of a case runs in a scratch directory, so the entries reach it absolute.
#[cfg(target_os = "linux")]
#[test]
fn a_relative_entry_of_the_callers_path_keeps_the_directory_it_names() {
    let own = std::env::current_dir().expect("the test process has a working directory");
    let path = children::ahead_of(Path::new("/scratch/bin"), ":tools:/usr/bin".as_ref());
    let entries: Vec<PathBuf> = std::env::split_paths(&path).collect();
    let held = [
        "/scratch/bin".into(),
        own.clone(),
        own.join("tools"),
        "/usr/bin".into(),
    ];
    assert_eq!(entries, held);
}

/// The render's working directory holds programs named `bash` and `planted`, and the caller's `PATH`
/// opens with an empty entry. A child that looked that entry up itself would be the planted `bash`, or
/// would find that `planted`. A host may hold a program of that name elsewhere.
#[cfg(target_os = "linux")]
#[test]
fn a_child_finds_no_program_in_its_scratch_directory_by_an_entry_of_the_callers_path() {
    use children::{Claim, render_from, tree};
    let scratch = tree(Claim::Plain);
    for name in ["bash", "planted"] {
        let program = "#!/bin/sh\necho planted\n";
        crate::restart::executable(&scratch.path().join(name), program);
    }
    let own = std::env::var_os("PATH").expect("the test process has a PATH");
    let mut caller = std::ffi::OsString::from(":");
    caller.push(own);
    let script = "found=$(command -v planted || :)\n\
                  [ -n \"$found\" ] && [ \"$found\" -ef \"$PWD/planted\" ] && echo planted || echo other";
    let done = render_from(&scratch, script, false, &caller);
    assert_eq!((done.code, done.stdout.as_str()), (Some(0), "other\n"));
}

/// `outside_utf8` makes under `own` a directory of mode 0700 whose name holds a byte outside UTF-8 and
/// a link `tmp` to it, and returns the link, which resolves to a path that is no text.
#[cfg(target_os = "linux")]
fn outside_utf8(own: &Path) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    let named = own.join(std::ffi::OsStr::from_bytes(b"private-\xff"));
    crate::pre_push_checks::push::directory(&named, 0o700);
    let link = own.join("tmp");
    std::os::unix::fs::symlink(&named, &link)
        .unwrap_or_else(|error| panic!("{}: {error}", link.display()));
    link
}

/// Cargo's spelling of the scratch root can be text where the root it resolves to is none:
/// `target/tmp` may be a link to a directory named outside UTF-8, and [`judged`] returns the
/// resolved path. Through such a link the case on real git, the two cases of the `git` stand-in that
/// meet a path of their tree and the case of the render's environment run to their assertions: a
/// path of the tree reaches git and each child as the file system holds it, and no case reads one as
/// text. Each of the four returns the directories it made, and the case holds that each one stands
/// directly under the resolved root, which is no text: a helper that made a tree under another root
/// fails here.
#[cfg(target_os = "linux")]
#[test]
fn no_case_reads_a_path_under_a_root_named_outside_utf8_as_text() {
    let own = Tree::new();
    let link = outside_utf8(own.path());
    let root = judged(&link);
    assert!(
        root.to_str().is_none(),
        "the root that the link resolves to is no text"
    );
    let made = [
        ("the case on real git", own_change::own_change_under(&link)),
        (
            "the case of the stand-in's record",
            whole_values_under(&link),
        ),
        (
            "the case of the withheld programs",
            unread_environment_under(&link),
        ),
        (
            "the case of the render's environment",
            render_environment_under(&link),
        ),
    ];
    for (case, made) in &made {
        let roots: HashSet<Option<&Path>> = made.iter().map(|made| made.parent()).collect();
        assert_eq!(
            roots,
            HashSet::from([Some(root.as_path())]),
            "the roots of the directories that {case} made"
        );
    }
}

/// GitHub returns 30 comments a page, so a finding past the first page would be posted again on a later
/// run.
#[test]
fn existing_comments_are_listed_by_the_workflow_with_pagination() {
    listed_comments(&Workflow::read());
}

fn listed_comments(workflow: &Workflow) {
    let step = workflow.step_named("Existing review comments");
    let comments = format!("repos/{REPO}/pulls/{NUMBER}/comments");
    let body = commands(&step);
    assert!(
        body.contains(
            r#"gh api --paginate --slurp "repos/$GITHUB_REPOSITORY/pulls/$PR_NUMBER/comments" | jq "$trusted""#
        ),
        "the body lists the inline comments with pagination: {body}"
    );
    assert!(body.contains(
        r#"gh api --paginate --slurp "repos/$GITHUB_REPOSITORY/issues/$PR_NUMBER/comments" | jq "$trusted""#
    ));
    entry(&step, "PR_NUMBER: ${{ github.event.pull_request.number }}");
    assert!(body.contains(
        r#"trusted='[.[][] | select(.user.type == "Bot" or (.author_association | IN("OWNER", "MEMBER", "COLLABORATOR")))]'"#
    ));
    let prompt = &workflow.prompt;
    assert!(prompt.contains(&format!("{RUNNER_TEMP}/review/review-comments.json")));
    assert!(prompt.contains(&format!("{RUNNER_TEMP}/review/issue-comments.json")));
    assert!(!prompt.contains(&comments));
}

/// `manifests` returns the paths `crates/*/Cargo.toml` in sorted order: each of the [`directories`] of
/// `crates/`, links to directories among them, with a `Cargo.toml` that `ownership::status` finds.
///
/// # Panics
///
/// `manifests` panics where [`listed`] or [`linked_dir`] panics, or where a read of a `Cargo.toml` fails
/// with another error.
fn manifests(root: &Path) -> Vec<PathBuf> {
    let entries = listed(&root.join("crates")).unwrap_or_default();
    let mut found = Vec::new();
    for directory in directories(&entries, true, linked_dir) {
        let manifest = directory.join("Cargo.toml");
        match ownership::status(&manifest) {
            Ok(Some(_)) => found.push(manifest),
            Ok(None) => {}
            Err(error) if refused(error.error()) => {}
            Err(error) => panic!("{error}"),
        }
    }
    found.sort();
    found
}

/// `cargo fmt` runs `cargo metadata`, which executes the rustc a `.cargo/config.toml` of the pull request
/// names, so the step calls rustfmt itself on the changed files with the toolchain the lanes pin, before
/// the action, in an environment isolated from workflow secrets. The list of those files is one diff
/// that takes `--ignore-submodules=all`, so no moved and no added gitlink is listed, whatever the
/// head's `.gitmodules` says of it.
#[test]
fn rust_format_check_runs_rustfmt_alone_with_the_pinned_toolchain() {
    rustfmt_alone(&Workflow::read());
}

fn rustfmt_alone(workflow: &Workflow) {
    let step = workflow.step_named("Rust format check");
    let body = commands(&step);
    assert!(
        body.contains(r#"rustup run "$STABLE" rustfmt --check --edition 2024"#),
        "the body runs rustfmt with the pinned toolchain: {body}"
    );
    // rustfmt reads a name that opens with a hyphen as an option unless `--` ends its own arguments,
    // and `xargs` puts the changed files' names behind the command's last word.
    assert!(
        body.contains(r#"rustfmt --check --edition 2024 -- > "$RUNNER_TEMP/review/rustfmt.txt""#),
        "the body ends rustfmt's own arguments with `--`: {body}"
    );
    // rustfmt follows a symbolic link and answers a directory with an error, so the list holds the
    // regular files among the changed paths, by each entry's mode at the head: a symbolic link, a
    // gitlink and a path that the head turns from a file into a gitlink stay out. git takes its
    // handling of a gitlink in a diff from the checked-out `.gitmodules`, which is the head's,
    // unless the command line names it. `-z` with `xargs -0` passes a name as it is, and a count of
    // the diffs reads the body whole, since a line that starts with `#` can stand inside a quoted
    // text that the shell expands.
    let listed = r#"git diff -z --raw --no-renames --ignore-submodules=all --diff-filter=d "$merge_base" "$GITHUB_SHA_HEAD" -- '*.rs' | sed -z -n -E '/^:[0-7]+ 100(644|755) /{n;p;d};n' > "$RUNNER_TEMP/review/changed-rust-files""#;
    let raw = after_run(&step);
    assert!(
        body.contains(listed) && raw.matches("git diff ").count() == 1,
        "the body lists the regular Rust files that the head changes, from one diff, which takes \
         `--ignore-submodules=all`: {raw}"
    );
    assert!(body.contains("xargs -0"));
    assert!(!step.contains("cargo"));
    assert!(!step.contains("secrets."));
    let lanes = read(&root().join(".github/workflows/agent-checks.yml"));
    let pin = compiled(&format!(
        r#"(?m)^{}*STABLE: "([^"]+)""#,
        kestrike_tools::classes::SPACE
    ));
    let pin = pin.captures(&lanes);
    let pin = pin.expect("rust lanes workflow lacks a STABLE pin");
    let env = workflow.job_env();
    // The action's step hands variables of the job's environment on to the model's process.
    assert_eq!(
        env.keys().collect::<Vec<_>>(),
        ["STABLE"],
        "the job's environment holds `STABLE` alone"
    );
    assert_eq!(env.get("STABLE"), Some(&format!("\"{}\"", &pin[1])));
    // The job's entry, the install step and the format step each name `STABLE` once. A step's own
    // `env` entry and an assignment in a body would name it again, and a line appended to the file
    // `GITHUB_ENV` or `GITHUB_PATH` names sets a variable or a path for each later step.
    let named = |name| workflow.text.matches(name).count();
    assert_eq!(
        (named("STABLE"), named("GITHUB_ENV"), named("GITHUB_PATH")),
        (3, 0, 0),
        "the workflow names `STABLE` three times and neither `GITHUB_ENV` nor `GITHUB_PATH`"
    );
    let install = r#"rustup toolchain install "\$STABLE" --profile minimal --component rustfmt"#;
    assert!(compiled(install).is_match(&workflow.text));
    let manifests = manifests(&root());
    assert!(!manifests.is_empty());
    let older: Vec<&Path> = manifests
        .iter()
        .filter(|manifest| {
            let read = std::panic::catch_unwind(|| read(manifest));
            !read.is_ok_and(|text| text.contains(r#"edition = "2024""#))
        })
        .map(PathBuf::as_path)
        .collect();
    let later = std::panic::catch_unwind(|| {
        let prompt = &workflow.prompt;
        assert!(prompt.contains(&format!("{RUNNER_TEMP}/review/rustfmt.txt")));
        let order = workflow
            .lines
            .iter()
            .position(|line| line == "      - name: Rust format check");
        let order = order.expect("the line `      - name: Rust format check` stands");
        let uses = format!("uses: {ACTION}");
        let action = workflow.lines.iter().position(|line| line.contains(&uses));
        let action = action.expect("a line uses the action");
        assert!(order < action, "{order} < {action}");
    });
    assert!(older.is_empty() && later.is_ok(), "{older:?}");
}

#[test]
fn inline_findings_name_the_head_commit_and_deleted_lines() {
    anchored(&Workflow::read());
}

fn anchored(workflow: &Workflow) {
    let classify = compiled(r#"classify_inline_comments: "false""#);
    for action in workflow.actions() {
        assert!(classify.is_match(&action), "{action}");
    }
    assert!(workflow.prompt.contains(&format!("commit_id {HEAD_SHA}")));
    assert!(workflow.prompt.contains("side LEFT"));
    // The code host's own diff of a pull request can start from an older commit of the base branch
    // than the workflow's diff, so it can refuse an old-file line of a file a landed commit changed.
    // It can refuse a line at the head for the same cause, and a file can have no line at the head,
    // no other changed line or no line on either side of the diff. A finding's first anchor has one
    // fallback, which is another line than the refused one. The summary takes a finding whose
    // left-side anchor is refused in a file with no line at the head, one whose head-side fallback
    // has no target, and one whose fallback anchor is refused as well, so no finding waits on a
    // line that takes an anchor and no refusal has two places. A finding on a change that the diff
    // shows with no line on either side, which is no finding in unchanged code and none on a file
    // the diff leaves out, goes into the summary with no inline call, and the summary gives each
    // finding it takes the fields of an inline comment.
    let refused = [
        "Where a LEFT anchor is refused, the finding anchors to the nearest line of the same file \
         that exists at the head commit and names the deleted line.",
        "Where a finding's first anchor is on a line that exists at the head commit and is \
         refused, the finding anchors to the nearest other changed line of the same file at that \
         commit and names its own line.",
        "Where a LEFT anchor is refused and the file has no line at the head commit, as a deleted \
         file has none, the finding goes into the summary of step 5.",
        "So does a finding whose refused first anchor is on a line at the head commit where the \
         file has no other changed line, and a finding whose fallback anchor is refused too.",
        "A finding on a change that the diff shows with no line on either side, such as an empty \
         file that the diff adds or deletes or a binary file, goes into that summary with no \
         inline call.",
        "The summary gives each finding it takes this way its file, its own line where it has \
         one, named as a deleted line where it is one, and the severity, evidence, consequence \
         and smallest fix that an inline comment carries.",
    ];
    let rule = refused.join(" ");
    assert!(
        workflow.prompt.contains(&rule),
        "the prompt states the anchor rule, each sentence as the case holds it: {}",
        workflow.prompt
    );
}

/// The action restores its configuration paths from the base branch and keeps the pull request's
/// copies under `.claude-pr/`. The prompt names each of the nine paths that the action's source
/// lists at the commit the workflow pins, so a reader of the checkout knows which files are the base
/// branch's and where a line of such a file at the head stands. The case holds the pin beside the
/// list: a change of the pin fails it until the list is read again in the action's source.
#[test]
fn prompt_points_at_the_pr_copies_of_restored_configuration() {
    restored_paths(&Workflow::read());
}

fn restored_paths(workflow: &Workflow) {
    let restored = "except that `.claude/`, `.mcp.json`, `.claude.json`, `.gitmodules`, `.ripgreprc`, \
                    `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md` and `.husky/` come from the base \
                    branch; the PR's versions of those paths, when it changes them, are under \
                    `.claude-pr/`.";
    assert!(
        workflow.prompt.contains(restored),
        "the prompt names the nine restored paths: {}",
        workflow.prompt
    );
    // The list is a copy of the action's own at one commit, so the case holds the commit that the
    // action's step uses beside it: the line that starts that step, which no comment line can be.
    let uses: Vec<&str> = workflow
        .lines
        .iter()
        .map(String::as_str)
        .filter(|line| line.starts_with(&format!("      - uses: {ACTION}")))
        .collect();
    assert_eq!(
        uses,
        ["      - uses: anthropics/claude-code-action@92108e372b32161ccd627db3f850fe4b36e58a10"; 2],
        "the action's pin moved: read `SENSITIVE_PATHS` of `src/github/operations/restore-config.ts` \
         at the new commit, and bring the prompt's list and this case to it"
    );
}

/// The execution file of a failed review holds the prompt, the model's answer, each error message
/// and the model call's failure class.
#[test]
fn the_class_of_a_failed_model_call_is_printed_from_checked_scalar_values_alone() {
    failed_class(&Workflow::read());
}

fn failed_class(workflow: &Workflow) {
    let step = workflow.step_named("Class of a failed model call");
    let body = after_run(&step);
    assert!(
        !body.contains("${{"),
        "the body of the step holds an expression: {body}"
    );
    // jq's error text can quote a value of the file. Under `-s` the program's input is the list of
    // the file's JSON documents, and the program can require exactly one.
    let call = compiled(
        r#"\n {12}if line=\$\(jq -rs '([^']*)' "\$file" 2>/dev/null\) && \[ -n "\$line" \]; then\n {14}class="execution_file=read \$line"\n"#,
    );
    let calls: Vec<&str> = call
        .captures_iter(&body)
        .map(|found| found.get(1).expect("the group matched").as_str())
        .collect();
    assert_eq!(
        (calls.len(), body.matches("jq").count()),
        (1, 1),
        "the body names jq once, in a call whose error text it discards and whose output it takes \
         as a read where jq exits 0 and printed a line: {body}"
    );
    let program = calls[0];
    let reads = [
        "api_error_status",
        "error",
        "error_status",
        "is_error",
        "num_turns",
        "subtype",
        "type",
    ];
    let named = compiled(r"\.([a-z_]+)");
    let read: HashSet<&str> = named
        .captures_iter(program)
        .map(|found| found.get(1).expect("the group matched").as_str())
        .collect();
    assert_eq!(
        read,
        HashSet::from(reads),
        "the fields the program reads by name"
    );
    // `\z` matches at the end of the string alone, so `word` gives `other` for a word followed by
    // a line feed.
    let filters = [
        r#"def word: if type == "string" and test("^[a-z][a-z0-9_]{0,63}\\z") then . elif . == null then "none" else "other" end;"#,
        r#"def flag: if type == "boolean" then tostring elif . == null then "none" else "other" end;"#,
        r#"def count: if type == "number" and . >= 0 and . == floor then tostring elif . == null then "none" else "other" end;"#,
        r#"def status: if type == "number" and . >= 100 and . <= 599 and . == floor then tostring elif . == null then "none" else "other" end;"#,
    ];
    let defined = filters.map(|filter| program.matches(filter).count());
    assert_eq!(
        (defined, program.matches("def ").count()),
        ([1; 4], 4),
        "the program defines the four filters the case holds, and no other: {program}"
    );
    let printed = program.lines().rev().find(|line| !line.trim().is_empty());
    let printed = printed.and_then(|line| line.trim().strip_prefix("| \""));
    let printed = printed.and_then(|line| line.strip_suffix('"'));
    let printed = printed.expect("the program's last line prints one string");
    let pair = compiled(r"([a-z_]+)=\\\((?:[^()]|\([^()]*\))* \| ([a-z]+)\)");
    let pairs: Vec<(&str, &str)> = pair
        .captures_iter(printed)
        .map(|found| found.extract())
        .map(|(_, [name, filter])| (name, filter))
        .collect();
    let expected = [
        ("subtype", "word"),
        ("is_error", "flag"),
        ("num_turns", "count"),
        ("api_error_status", "status"),
        ("error_type", "word"),
    ];
    assert_eq!(
        (pairs.as_slice(), pair.replace_all(printed, "").as_ref()),
        (expected.as_slice(), "    "),
        "the line the program prints holds the five pairs, each value through its filter, one \
         space between two pairs, and nothing else: {printed}"
    );
    // In the C locale the ranges of the pattern are ASCII ranges.
    let end = r#"          case "$class" in
            *[!a-z0-9_=\ ]*) class=execution_file=unreadable ;;
          esac
          case "$class" in
            'execution_file=read '*' is_error=true '*' error_type=rate_limit') limited=true ;;
            *) limited=false ;;
          esac
          printf '::notice title=model-call-class::%s\n' "$class"
          printf '### Class of the failed model call\n\n%s\n' "$class" >> "$GITHUB_STEP_SUMMARY" || true
          printf 'rate_limited=%s\n' "$limited" >> "$GITHUB_OUTPUT"
          exit 0"#;
    assert!(
        body.starts_with("          export LC_ALL=C\n") && body.trim_end().ends_with(end),
        "the body's first line sets the C locale, and the body ends with the check of the line's \
         characters, the choice of `rate_limited` from the checked line, the two prints of \
         `$class`, the write of the output and `exit 0`: {body}"
    );
}

const SUMMARY_OUTPUT: &str = "STRUCTURED_OUTPUT: ${{ steps.review.outcome == 'success' && \
    steps.review.outputs.structured_output || steps.fallback.outputs.structured_output }}";

/// The model returns the summary as structured output, and the step `Post review summary` posts it and
/// refuses a body that carries the job token.
#[test]
fn summary_is_structured_output_posted_by_the_workflow() {
    posted_summary(&Workflow::read());
}

fn posted_summary(workflow: &Workflow) {
    assert_eq!(
        workflow.arguments().value("--json-schema"),
        (
            Quote::Single,
            r#"{"type":"object","properties":{"summary":{"type":"string"}},"required":["summary"]}"#
        ),
        "the whole value of --json-schema"
    );
    assert!(workflow.prompt.contains("`summary` field"));
    let [review, fallback] = workflow.actions();
    assert!(review.contains("id: review") && fallback.contains("id: fallback"));
    let post = workflow.step_named("Post review summary");
    entry(&post, SUMMARY_OUTPUT);
    entry(&post, "PR_NUMBER: ${{ github.event.pull_request.number }}");
    let body = commands(&post);
    let refused = r#"if grep -qF -- "\$GH_TOKEN" "\$RUNNER_TEMP/review-summary\.md"; then"#;
    assert!(compiled(refused).is_match(&body), "{body}");
    assert!(body.contains("exit 1"));
    let comment = r#"gh pr comment "\$PR_NUMBER" --repo "\$GITHUB_REPOSITORY" --body-file "#;
    assert!(
        compiled(comment).is_match(&body),
        "the body posts the summary from a file: {body}"
    );
}

const GATE: &str = "Failed review without a second run";
const RELISTING: &str = "Review comments behind the first run";

#[test]
fn a_review_that_ends_on_a_rate_limit_runs_once_more_on_the_fallback_model() {
    second_run(&Workflow::read());
}

fn second_run(workflow: &Workflow) {
    let uses =
        "      - uses: anthropics/claude-code-action@92108e372b32161ccd627db3f850fe4b36e58a10";
    let gate = format!("      - name: {GATE}");
    let relisting = format!("      - name: {RELISTING}");
    let order = [
        uses,
        "      - name: Class of a failed model call",
        &relisting,
        uses,
        &gate,
        "      - name: Post review summary",
    ];
    let job = workflow.job();
    let starts = job.iter().filter(|line| line.starts_with("      - "));
    let starts: Vec<&str> = starts.map(|line| workflow::rstrip(line)).collect();
    assert!(
        starts.ends_with(&order),
        "the job ends with the first run, the class step, the second listing of the comments, the \
         second run, the step that fails the job behind a skipped second run, and the summary: \
         {starts:?}"
    );
    let [review, fallback] = workflow.actions();
    assert_eq!(
        keys(&review),
        [
            "        id: review",
            "        continue-on-error: true",
            "        with:"
        ],
        "the first run continues on error"
    );
    assert_eq!(
        keys(&fallback),
        [
            "        id: fallback",
            "        if: steps.class.outputs.rate_limited == 'true'",
            "        with:"
        ],
        "the second run starts where the class step's output is `true`, and its failure fails \
         the job"
    );
    workflow.action_inputs();
    workflow.arguments();
    let class = workflow.step_named("Class of a failed model call");
    assert_eq!(
        keys(&class),
        [
            "        id: class",
            "        if: steps.review.outcome == 'failure'",
            "        continue-on-error: true",
            "        env:",
            "        run: |"
        ],
        "the class step runs behind a failed first run and fails nothing"
    );
    let relisting = workflow.step_named(RELISTING);
    assert_eq!(
        keys(&relisting),
        [
            "        if: steps.class.outputs.rate_limited == 'true'",
            "        env:",
            "        run: |"
        ],
        "the second listing runs where the second run starts, and its failure fails the job"
    );
    assert_eq!(
        after_run(&relisting),
        after_run(&workflow.step_named("Existing review comments")),
        "the second listing has the body of the first"
    );
    let gate = workflow.step_named(GATE);
    assert_eq!(
        keys(&gate),
        [
            "        if: steps.review.outcome == 'failure' && steps.fallback.outcome == 'skipped'",
            "        run: |"
        ],
        "the step runs for a failed first run with a skipped second run"
    );
    let ends = "          echo \"the review failed and the class step read no rate limit, so the job ends without a second run\" >&2\n          exit 1";
    assert_eq!(
        after_run(&gate).trim_end(),
        ends,
        "the step's body names its cause on standard error and exits 1"
    );
    let summary = workflow::lines(&workflow.step_named("Post review summary"));
    workflow::only(&summary, &format!("          {SUMMARY_OUTPUT}"));
}

#[cfg(target_os = "linux")]
#[test]
fn the_class_step_writes_rate_limited_true_for_a_rate_limit_alone() {
    use children::{Execution, classed};
    let body = own_change::committed_body("      - name: Class of a failed model call");
    let recovered =
        "subtype=success is_error=false num_turns=6 api_error_status=429 error_type=rate_limit";
    let read = [
        (
            "subtype=success is_error=true num_turns=1 api_error_status=429 error_type=rate_limit",
            true,
        ),
        (
            "subtype=success is_error=true num_turns=1 api_error_status=none error_type=none",
            false,
        ),
        (
            "subtype=success is_error=false num_turns=4 api_error_status=none error_type=none",
            false,
        ),
        (
            "subtype=success is_error=true num_turns=1 api_error_status=529 error_type=server_error",
            false,
        ),
        (
            "subtype=success is_error=true num_turns=1 api_error_status=none error_type=authentication_failed",
            false,
        ),
        (
            "subtype=success is_error=true num_turns=1 api_error_status=none error_type=billing_error",
            false,
        ),
        (
            "subtype=success is_error=true num_turns=1 api_error_status=none error_type=invalid_request",
            false,
        ),
        (recovered, false),
        (
            "subtype=none is_error=none num_turns=none api_error_status=429 error_type=rate_limit",
            false,
        ),
        (
            "subtype=success is_error=true num_turns=1 api_error_status=429 error_type=rate_limited",
            false,
        ),
    ];
    let read = read.map(|(line, limited)| {
        let class = format!("execution_file=read {line}");
        (Execution::Read(line), class, limited)
    });
    let fraction =
        "subtype=success is_error=true num_turns=1 api_error_status=429.0 error_type=rate_limit";
    let other = [
        (Execution::Missing, "execution_file=missing"),
        (Execution::Unreadable, "execution_file=unreadable"),
        (Execution::Read(fraction), "execution_file=unreadable"),
    ];
    let other = other.map(|(execution, class)| (execution, class.to_owned(), false));
    for (execution, class, limited) in read.into_iter().chain(other) {
        let (run, output) = classed(&body, execution);
        assert_eq!(
            (run.code, run.stdout, run.stderr),
            (
                Some(0),
                format!("::notice title=model-call-class::{class}\n"),
                String::new()
            ),
            "under {execution:?}"
        );
        assert_eq!(
            output,
            format!("rate_limited={limited}\n"),
            "under {execution:?}"
        );
    }
    let loose = rewritten(&body, "  'execution_file=read '", |line| {
        line.replacen("*' is_error=true '", "", 1)
    });
    assert_eq!(
        classed(&loose, Execution::Read(recovered)).1,
        "rate_limited=true\n",
        "a body whose pattern leaves `is_error=true` out takes an error-free result for a rate limit"
    );
}

/// GitHub Actions' default Bash invocation on Linux is `bash -e <file>` with the step's body as the
/// file, so `$0` names the step's script file. The step's shell holds the job's pin.
#[cfg(target_os = "linux")]
#[test]
fn the_class_step_s_body_runs_as_a_script_file() {
    use children::{Execution, classed};
    let body = "printf '%s\\n' \"${0##*/}\" \"${STABLE-unset}\"\nfalse | true\nprintf 'piped\\n'\nfalse\nprintf 'late\\n'\n";
    let (run, _) = classed(body, Execution::Missing);
    assert_eq!(
        (run.code, run.stdout, run.stderr.as_str()),
        (Some(1), format!("step.sh\n{}\npiped\n", job_pin()), "")
    );
}

/// The action parses `claude_args` as shell words. Inside a double-quoted word its parser gives a
/// meaning to three code points: `"` closes the word, `\` takes the next code point as written, and `$`
/// starts a variable's name; GitHub writes an expression that starts with `$` into the word first. A
/// list that holds none of the three is one word whose text is the text between the quotes.
#[test]
fn allowlist_contains_no_nested_quotes() {
    no_nested_quotes(&Workflow::read());
}

fn no_nested_quotes(workflow: &Workflow) {
    let arguments = workflow.arguments();
    for flag in ["--allowedTools", "--disallowedTools"] {
        let (quote, list) = arguments.value(flag);
        assert!(
            quote == Quote::Double && !list.starts_with('-') && !list.contains(['"', '\\', '$']),
            "the list of {flag} stands in double quotes, starts with no `-` and holds no double quote, \
             backslash or dollar sign: {list}"
        );
    }
}

/// A newer pending run cancels an older pending run in its group even when its own job is skipped, so an
/// edit that leaves the base unchanged runs in the group with the suffix `-noop`.
#[test]
fn draft_close_and_retarget_cancel_a_running_review() {
    superseded(&Workflow::read());
}

/// `superseded` reads the events of the `types:` line, the job's condition, and the group and the
/// cancellation as text of the workflow. [`Workflow::condition`] takes the job's lines from
/// [`Workflow::job`], which panics on a frame that differs from the committed one; the frame holds
/// the line of `types:` and both entries of `concurrency:`.
fn superseded(workflow: &Workflow) {
    let start = workflow
        .lines
        .iter()
        .position(|line| strip_str(line) == "pull_request_target:");
    let start = start.expect("a line is `pull_request_target:`");
    let types = strip_str(&workflow.lines[start + 1]);
    assert!(types.starts_with("types:"), "{types}");
    for event in ["converted_to_draft", "closed", "edited"] {
        assert!(types.contains(event), "{event} in {types}");
    }
    let condition = workflow.condition();
    assert!(
        condition.contains(
            "github.event.action != 'closed' && \
             (github.event.action != 'edited' || github.event.changes.base != null) && \
             github.event.pull_request.draft == false"
        ),
        "{condition}"
    );
    assert!(workflow.text.contains(
        "group: claude-code-review-${{ github.event.pull_request.number }}\
         ${{ github.event.action == 'edited' && github.event.changes.base == null && '-noop' || '' }}"
    ));
    assert!(workflow.text.contains("cancel-in-progress: true"));
}

#[test]
fn model_reachable_token_cannot_write_repository_contents() {
    token_writes(&Workflow::read());
}

fn token_writes(workflow: &Workflow) {
    let inputs = workflow.action_inputs();
    let token = "          github_token: ${{ secrets.GITHUB_TOKEN }}";
    assert!(
        inputs.iter().any(|line| line == token),
        "the action's token is the job's own: {inputs:?}"
    );
    let grants = workflow.job_permissions();
    assert!(!grants.contains_key("id-token"), "{grants:?}");
    let writes: HashSet<&str> = grants
        .iter()
        .filter(|(_, level)| *level == "write")
        .map(|(scope, _)| scope.as_str())
        .collect();
    assert_eq!(
        writes,
        HashSet::from(["pull-requests"]),
        "the scopes the job's token may write"
    );
    assert_eq!(grants.get("contents").map(String::as_str), Some("read"));
    let mut all: Vec<(&str, &str)> = grants
        .iter()
        .map(|(scope, level)| (scope.as_str(), level.as_str()))
        .collect();
    all.sort_unstable();
    assert_eq!(
        all,
        [
            ("contents", "read"),
            ("issues", "read"),
            ("pull-requests", "write")
        ],
        "the job's grants, whole"
    );
}

#[test]
fn prompt_overrides_review_policy_posting_bans() {
    let workflow = Workflow::read();
    let policy = spaced(&read(&root().join("REVIEW.md")));
    let unheld: Vec<&str> = POLICY_POSTING_BANS
        .into_iter()
        .filter(|sentence| {
            !policy.contains(sentence) || !workflow.prompt.contains(&format!("\"{sentence}\""))
        })
        .collect();
    assert!(unheld.is_empty(), "{unheld:?}");
}

#[test]
fn checkout_matches_reviewed_head_commit() {
    let workflow = Workflow::read();
    let checkout = workflow.step("actions/checkout@");
    entry(&checkout, &format!("ref: {HEAD_SHA_EXPR}"));
    entry(&checkout, "persist-credentials: false");
    assert!(workflow.prompt.contains(&format!("head commit {HEAD_SHA}")));
}

#[test]
fn review_policy_fits_the_kilo_guidance_limit() {
    let length = guidance_length(&read(&root().join("REVIEW.md")));
    assert!(
        length <= KILO_GUIDANCE_LIMIT,
        "REVIEW.md has {length} characters; Kilo truncates past {KILO_GUIDANCE_LIMIT}"
    );
}

#[test]
fn length_counts_utf16_units() {
    assert_eq!(guidance_length("ab"), 2);
    assert_eq!(guidance_length("\u{1F600}"), 2);
}

/// `agent_rules` returns `AGENTS.md` of the checkout with its line endings as stored.
///
/// # Panics
///
/// `agent_rules` panics where [`regular`] fails or on invalid UTF-8.
fn agent_rules() -> String {
    let path = root().join("AGENTS.md");
    let bytes = regular(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    String::from_utf8(bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// `rules` returns each list item at the left margin of `text` as its size in bytes and its first
/// words, the longest first and equal sizes in the text's order. An item is a line that starts with
/// `- ` and the following lines that start with a space or a tab. Its first words are at most eight
/// words of its first line behind the marker.
fn rules(text: &str) -> Vec<(usize, String)> {
    let mut found: Vec<(usize, String)> = Vec::new();
    let mut open = false;
    for line in text.split_inclusive('\n') {
        if line.starts_with("- ") {
            let words: Vec<&str> = line.split_whitespace().skip(1).take(8).collect();
            found.push((line.len(), words.join(" ")));
            open = true;
        } else if let (true, Some((size, _))) =
            (open && line.starts_with([' ', '\t']), found.last_mut())
        {
            // An item's lines are lines of `text`, so the sum stays at or below `text.len()`.
            *size += line.len();
        } else {
            open = false;
        }
    }
    found.sort_by_key(|(size, _)| std::cmp::Reverse(*size));
    found
}

/// `oversize` returns `None` when `text.len() <= limit` and a report otherwise. The report gives the
/// size, the bytes over `limit`, up to five items of [`rules`] in descending size, each with its size
/// and first words, and the guide that states how a change makes room.
fn oversize(text: &str, limit: usize) -> Option<String> {
    let over = text.len().checked_sub(limit).filter(|&over| over > 0)?;
    let longest: Vec<String> = rules(text)
        .iter()
        .take(5)
        .map(|(size, words)| format!("  {size} bytes: {words}"))
        .collect();
    Some(format!(
        "AGENTS.md holds {} bytes, {over} over the {limit} bytes a loader reads. Its longest rules:\n{}\n\
         docs/agents/writing.md states under \"Agent instructions\" how a change makes room.",
        text.len(),
        longest.join("\n")
    ))
}

/// `long_lines` returns the number and length of each line of `text` longer than `limit` UTF-16 code
/// units. Line feeds separate lines, and `long_lines` also measures the final unterminated line.
/// `long_lines` strips one trailing carriage return, if present, before calling [`guidance_length`].
fn long_lines(text: &str, limit: usize) -> Vec<(usize, usize)> {
    text.split('\n')
        .map(|line| guidance_length(line.strip_suffix('\r').unwrap_or(line)))
        .zip(1..)
        .filter(|(length, _)| *length > limit)
        .map(|(length, number)| (number, length))
        .collect()
}

/// The loader reads the first 32 KiB of `AGENTS.md`.
#[test]
fn the_agent_rules_fit_the_32_kib_a_loader_reads() {
    let planted =
        "# T\n\n- a\n- bb\n- ccc two\n  caf\u{e9}\n\tfour\n- dddd\n- eeeee\n- ffffff\n\ntail\n";
    assert_eq!(planted.len(), 68);
    assert_eq!(planted.chars().count(), 67);
    assert_eq!(oversize(planted, 68), None);
    assert_eq!(
        oversize(planted, 67).as_deref(),
        Some(
            "AGENTS.md holds 68 bytes, 1 over the 67 bytes a loader reads. Its longest rules:\n  \
             24 bytes: ccc two\n  9 bytes: ffffff\n  8 bytes: eeeee\n  7 bytes: dddd\n  5 bytes: bb\n\
             docs/agents/writing.md states under \"Agent instructions\" how a change makes room."
        )
    );
    if let Some(report) = oversize(&agent_rules(), AGENTS_SIZE_LIMIT) {
        panic!("{report}");
    }
}

/// The loader keeps the first 2,000 UTF-16 code units of each line of `AGENTS.md`.
#[test]
fn each_line_of_the_agent_rules_fits_the_2000_characters_a_loader_keeps() {
    let at_bound = "\u{e9}".repeat(AGENTS_LINE_LIMIT);
    assert_eq!(at_bound.len(), 2 * AGENTS_LINE_LIMIT);
    let kept = format!("first\n{at_bound}\r\n{at_bound}\n{at_bound}");
    assert_eq!(long_lines(&kept, AGENTS_LINE_LIMIT), []);
    let cut = format!(
        "first\n{at_bound}x\n{at_bound}\n\u{1F600}{}",
        &at_bound[2..]
    );
    assert_eq!(
        long_lines(&cut, AGENTS_LINE_LIMIT),
        [(2, AGENTS_LINE_LIMIT + 1), (4, AGENTS_LINE_LIMIT + 1)]
    );
    let long = long_lines(&agent_rules(), AGENTS_LINE_LIMIT);
    assert!(
        long.is_empty(),
        "AGENTS.md holds lines of more than {AGENTS_LINE_LIMIT} characters, counted as UTF-16 code \
         units, each as (line, length): {long:?}. Break each at the end of a sentence."
    );
}

fn broken(root: &Path, docs: Vec<PathBuf>) -> Vec<(PathBuf, Result<Vec<Text>, String>)> {
    docs.into_iter()
        .map(|doc| {
            let missing = std::panic::catch_unwind(|| unresolved(&doc, root));
            let missing = missing.map_err(|_| "the check panicked".to_owned());
            let shown = doc
                .strip_prefix(root)
                .expect("a document stands under the root");
            (shown.to_path_buf(), missing)
        })
        .filter(|(_, missing)| !missing.as_ref().is_ok_and(Vec::is_empty))
        .collect()
}

#[test]
fn guidance_references_resolve() {
    let root = root();
    let broken = broken(&root, guidance(&root));
    assert!(broken.is_empty(), "{broken:?}");
}

#[test]
fn runbook_references_resolve_but_for_the_readmes_placeholders() {
    let root = root();
    let entries = listed(&root.join("docs/runbooks/failover")).expect("the runbooks are listed");
    let pages: Vec<PathBuf> = entries
        .into_iter()
        .map(|(path, _)| path)
        .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
        .collect();
    let regular = |page: &PathBuf| {
        matches!(
            ownership::open_regular(page),
            Ok(ownership::Opened::File(_))
        )
    };
    assert!(pages.iter().all(regular), "{pages:?}");
    let placeholders = [
        "destination",
        "destination",
        "RB-name.md#anchor",
        "crates/.../restart.rs",
    ];
    assert_eq!(
        broken(&root, pages),
        [(
            PathBuf::from("docs/runbooks/failover/README.md"),
            Ok(placeholders.map(Text::from).to_vec())
        )]
    );
}

/// `user_pages` returns `README.md`, `SECURITY.md` and each entry named `*.md` directly under `docs/`,
/// whether `README.md` links to it or not, sorted by path. It leaves out `docs/DECISIONS.md`, whose
/// entries name files that later changes removed. Its caller is the one case that holds these pages to
/// the reference check.
///
/// # Panics
///
/// `user_pages` panics where `docs/` cannot be listed.
fn user_pages(root: &Path) -> Vec<PathBuf> {
    let record = root.join("docs/DECISIONS.md");
    let mut pages: Vec<PathBuf> = listed(&root.join("docs"))
        .expect("docs is listed")
        .into_iter()
        .map(|(path, _)| path)
        .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
        .filter(|path| *path != record)
        .collect();
    pages.extend([root.join("README.md"), root.join("SECURITY.md")]);
    pages.sort();
    pages
}

#[test]
fn user_page_references_resolve_but_for_the_script_of_another_tree() {
    let root = root();
    let pages = user_pages(&root);
    assert!(
        pages.contains(&root.join("docs/sizing.md")),
        "the walk of docs/ finds its pages: {pages:?}"
    );
    // README names the path of a script in an SPDK tree, which a clone of this repository does not hold.
    assert_eq!(
        broken(&root, pages),
        [(
            PathBuf::from("README.md"),
            Ok(vec![Text::from("scripts/pkgdep.sh")])
        )]
    );
}

#[test]
fn reference_check_reports_each_broken_or_local_reference() {
    let scratch = Tree::new();
    let root = scratch.path();
    directory(&root.join("scripts"));
    write(&root.join("scripts/real.py"), "");
    directory(&root.join("docs/policies"));
    write(&root.join("docs/policies/rules.md"), "# Rules\n");
    write(
        &root.join("other.md"),
        "# Other\n\n## Kept `section`\n\n## Kept `section`\n\n\
         ```text\n# Fenced\n```\n\n## Caf\u{e9} [linked](x.md) ##\n",
    );
    let doc = root.join("guide.md");
    write(
        &doc,
        "# Guide\n\n\
         [a](missing.md) [b](#absent) [c](other.md#gone) [d](other.md#fenced)\n\
         [e](other.md#kept-section) [f](other.md#kept-section-1) [g](#guide)\n\
         [h](other.md#caf\u{e9}-linked) [i](<other.md>) [j](https://example.com/x)\n\
         [k](titled.md \"Title\") [l](docs/policies/rules.md)\n\n\
         [ref]: referenced.md\n\n\
         Read `scripts/real.py`, `scripts/gone.py`, `scripts/real.py:3`,\n\
         `docs/policies/rules.md` and `docs/policies/`.\n\n\
         ```text\n[z](fenced-link.md) `scripts/fenced.py`\n```\n",
    );
    let rules = format!("{LOCAL_ONLY_MARK}docs/policies/rules.md");
    assert_eq!(
        unresolved(&doc, root),
        [
            "missing.md",
            "#absent",
            "other.md#gone",
            "other.md#fenced",
            "titled.md",
            &rules,
            "referenced.md",
            "scripts/gone.py",
            &rules,
        ]
    );
}

#[test]
fn reference_check_reports_a_missing_chaos_path_and_a_missing_bare_root() {
    let scratch = Tree::new();
    let root = scratch.path();
    directory(&root.join("scripts"));
    let doc = root.join("guide.md");
    write(
        &doc,
        "# Guide\n\nRead `chaos/gone.md` under `chaos/`, beside `scripts/`.\n",
    );
    assert_eq!(unresolved(&doc, root), ["chaos/gone.md", "chaos/"]);
}

/// `claim_block` returns the text after the first `sh` fence under `## The readiness claim` of
/// `docs/agents/chaos.md`, up to and with the first line `)`.
#[cfg(target_os = "linux")]
fn claim_block() -> String {
    let guide = read(&root().join("docs/agents/chaos.md"));
    let at = guide
        .find("## The readiness claim")
        .expect("the guide holds the section");
    let section = &guide[at..];
    let fence = section
        .find("```sh\n")
        .expect("the section holds an `sh` fence");
    let block = &section[fence + "```sh\n".len()..];
    let end = block.find("\n)\n").expect("the block holds a line `)`");
    block[..end + "\n)\n".len()].to_owned()
}

#[cfg(target_os = "linux")]
fn names(directory: &Path) -> Vec<String> {
    let listed = fs::read_dir(directory);
    let listed = listed.unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
    let mut names: Vec<String> = listed
        .map(|entry| {
            let entry = entry.expect("an entry reads");
            let name = entry.file_name().into_string();
            name.expect("an entry's name reads as UTF-8")
        })
        .collect();
    names.sort();
    names
}

/// The four rows render the guide's block on a plain claim, a link, a directory and a failing
/// validator; a failed row's assertion names the row. [`a_failed_render_leaves_its_file`] and
/// [`a_move_into_a_directory_fills_the_claim`] show that the rows' listings can fail.
#[cfg(target_os = "linux")]
#[test]
fn the_guide_renders_the_claim_in_place_of_the_claim_entry() {
    use children::{Claim, render, tree};
    let block = claim_block();
    assert!(block.starts_with("(\n"), "{block}");
    let row = |case: &str, claim: Claim, fail: bool| {
        let scratch = tree(claim);
        let root = scratch.path();
        let entry = root.join("chaos/READINESS.md");
        let before = fs::symlink_metadata(&entry).expect("the claim's status reads");
        assert_eq!(
            before.file_type().is_symlink(),
            claim == Claim::Link,
            "{case}"
        );
        let done = render(&scratch, &block, fail);
        let refused = claim == Claim::Directory || fail;
        assert_eq!(
            done.code,
            Some(i32::from(refused)),
            "{case}: {}",
            done.stderr
        );
        assert_eq!(
            (read(&root.join("target.md")), read(&root.join("staged.md"))),
            ("target\n".to_owned(), "staged\n".to_owned()),
            "{case}"
        );
        assert_eq!(names(&root.join("chaos")), CHAOS, "{case}");
        if claim == Claim::Directory {
            assert_eq!(names(&entry), Vec::<String>::new(), "{case}");
        } else {
            let status = fs::symlink_metadata(&entry).expect("the claim's status reads");
            assert!(!status.file_type().is_symlink(), "{case}");
            let expected = if fail { "old\n" } else { "rendered\n" };
            assert_eq!(read(&entry), expected, "{case}");
            if !fail {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(status.permissions().mode() & 0o777, 0o644, "{case}");
            }
        }
    };
    let rows = [
        ("plain", Claim::Plain, false),
        ("link", Claim::Link, false),
        ("directory", Claim::Directory, false),
        ("failing", Claim::Plain, true),
    ];
    let failed: Vec<&str> = rows
        .into_iter()
        .filter(|&(case, claim, fail)| {
            let run = std::panic::AssertUnwindSafe(|| row(case, claim, fail));
            std::panic::catch_unwind(run).is_err()
        })
        .map(|(case, _, _)| case)
        .collect();
    assert!(failed.is_empty(), "the rows {failed:?} failed");
    a_failed_render_leaves_its_file();
    a_move_into_a_directory_fills_the_claim();
}

/// The entries of `chaos/` in a scratch tree of [`children::tree`].
#[cfg(target_os = "linux")]
const CHAOS: [&str; 3] = ["READINESS.md", "READINESS.md.new", "tools"];

/// When validation fails, the fixed script leaves one temporary file in `chaos/` that holds
/// `rendered`, and the claim keeps `old`.
#[cfg(target_os = "linux")]
fn a_failed_render_leaves_its_file() {
    let scratch = children::tree(children::Claim::Plain);
    let chaos = scratch.path().join("chaos");
    let script = "new=$(mktemp chaos/.READINESS.XXXXXX) || exit 1\n\
        python3 -I chaos/tools/validate_contract.py > \"$new\" && mv -T -- \"$new\" chaos/READINESS.md\n";
    let done = children::render(&scratch, script, true);
    let left = names(&chaos);
    let kept: Vec<&String> = left
        .iter()
        .filter(|name| !CHAOS.contains(&name.as_str()))
        .collect();
    let held = kept.first().map(|name| read(&chaos.join(name)));
    assert_eq!(
        (kept.len(), held.as_deref()),
        (1, Some("rendered\n")),
        "{left:?} {done:?}"
    );
    assert_eq!(read(&chaos.join("READINESS.md")), "old\n");
}

/// When `chaos/READINESS.md` is a directory, `mv -- "$new" chaos/READINESS.md` exits 0 and moves the
/// temporary file into that directory.
#[cfg(target_os = "linux")]
fn a_move_into_a_directory_fills_the_claim() {
    let scratch = children::tree(children::Claim::Directory);
    let script = "new=$(mktemp chaos/.READINESS.XXXXXX) || exit 1\n\
        python3 -I chaos/tools/validate_contract.py > \"$new\" && mv -- \"$new\" chaos/READINESS.md\n";
    let done = children::render(&scratch, script, false);
    let inside = names(&scratch.path().join("chaos/READINESS.md"));
    assert!(
        done.code == Some(0) && inside.len() == 1,
        "{done:?} {inside:?}"
    );
}

/// Each row runs one shell script in a fresh tree from [`children::tree`] and checks its exit code and
/// standard output. A stand-in of mode 0644 stops [`children::render`] before its child starts.
#[cfg(target_os = "linux")]
#[test]
fn the_python3_stand_in_runs_the_validator_alone() {
    use children::{Claim, render, tree};
    let rows: [(&str, bool, i32, &str); 12] = [
        (
            "python3 -I chaos/tools/validate_contract.py",
            false,
            0,
            "rendered\n",
        ),
        (
            "python3 -X utf8 -W error -I -- ./chaos/tools/validate_contract.py",
            false,
            0,
            "rendered\n",
        ),
        ("python3 -V chaos/tools/validate_contract.py", false, 2, ""),
        (
            "python3 -c pass chaos/tools/validate_contract.py",
            false,
            2,
            "",
        ),
        ("python3 -I chaos/tools/validate_contract.py", true, 2, ""),
        ("python3 -I target.md", false, 1, ""),
        ("python3 -I chaos/tools", false, 1, ""),
        ("python3 -I missing.py", false, 2, ""),
        ("python3 -I", false, 0, ""),
        (
            "VALIDATOR=staged.md; python3 -I \"$VALIDATOR\"",
            false,
            1,
            "",
        ),
        ("unset VALIDATOR; python3 -I \"$VALIDATOR\"", false, 2, ""),
        (
            "cd chaos && python3 -I tools/validate_contract.py",
            false,
            0,
            "rendered\n",
        ),
    ];
    let failed: Vec<(&str, bool, Option<i32>, String)> = rows
        .into_iter()
        .filter_map(|(script, removed, code, stdout)| {
            let scratch = tree(Claim::Plain);
            if removed {
                let validator = scratch.path().join("chaos/tools/validate_contract.py");
                fs::remove_file(&validator).expect("the validator's file is removed");
            }
            let done = render(&scratch, script, false);
            let held = (done.code, done.stdout.as_str()) == (Some(code), stdout);
            (!held).then_some((script, removed, done.code, done.stdout))
        })
        .collect();
    assert!(failed.is_empty(), "{failed:?}");
    let scratch = tree(Claim::Plain);
    use std::os::unix::fs::PermissionsExt;
    let stand_in = scratch.path().join("bin/python3");
    fs::set_permissions(&stand_in, fs::Permissions::from_mode(0o644))
        .expect("the stand-in's mode is set");
    let started = std::panic::catch_unwind(|| render(&scratch, "exit 0", false));
    assert!(started.is_err(), "{started:?}");
}

/// A render's child starts with `PATH` and `FAIL` and no variable of the test process. The script's
/// shell opens `/proc/self/environ`, the environment its own process started with, and hands the
/// open descriptor to `cat`, which copies the bytes unchanged to the file `started` of the tree. The
/// case splits that file at each NUL and takes an entry's name up to its first `=`, so a line feed
/// inside a value stays in that value: the second row's caller holds one in its `PATH`. An exported
/// function of the test process named for a program of the render would stand in that listing;
/// `bash` runs such a function ahead of the stand-in of that name on `PATH`. The first assertion
/// compares names alone, so where it fails it prints the names of the test process's variables and
/// none of their values. The second holds each value: `PATH` as the render builds it from its
/// caller's, and `FAIL` as `1` for a render that fails and as `0` for one that passes.
#[cfg(target_os = "linux")]
#[test]
fn a_render_starts_its_child_with_path_and_fail_alone() {
    render_environment_under(scratch_root());
}

/// `variable` cuts one entry of an environment at its first `=` into its name and its value. An
/// entry that holds no `=` is a name with an empty value.
#[cfg(target_os = "linux")]
fn variable(entry: &[u8]) -> (&[u8], &[u8]) {
    let name = entry.iter().position(|&byte| byte == b'=');
    let name = name.unwrap_or(entry.len());
    (&entry[..name], entry.get(name + 1..).unwrap_or_default())
}

/// `render_environment_under` runs the case of the render's environment with its trees under `root`
/// and returns the tree of each row.
#[cfg(target_os = "linux")]
fn render_environment_under(root: &Path) -> Vec<PathBuf> {
    use children::{Claim, ahead_of, render_from, tree_under};
    let own = std::env::var_os("PATH").expect("the test process has a PATH");
    let mut fed = own.clone();
    fed.push(":/a line\nfeed");
    let mut trees = Vec::new();
    for (caller, fail, value) in [(&own, true, "1"), (&fed, false, "0")] {
        let scratch = tree_under(root, Claim::Plain);
        trees.push(scratch.path().to_path_buf());
        let script = "exec 3< /proc/self/environ\ncat <&3 > started";
        let done = render_from(&scratch, script, fail, caller);
        assert_eq!(done.code, Some(0), "{}", done.stderr);
        let listing = fs::read(scratch.path().join("started")).expect("the child's listing reads");
        let entries = listing.strip_suffix(b"\0");
        let entries = entries.expect("the child's listing ends with a NUL");
        let mut started: Vec<(&[u8], &[u8])> =
            entries.split(|&byte| byte == 0).map(variable).collect();
        started.sort_unstable();
        let name = |(name, _): &(&[u8], &[u8])| String::from_utf8_lossy(name).into_owned();
        let names: Vec<String> = started.iter().map(name).collect();
        assert_eq!(names, ["FAIL", "PATH"], "the child's variables");
        let path = ahead_of(&scratch.path().join("bin"), caller);
        let held: [(&[u8], &[u8]); 2] = [
            (b"FAIL", value.as_bytes()),
            (b"PATH", path.as_encoded_bytes()),
        ];
        assert_eq!(started, held, "the child's values");
    }
    trees
}

#[test]
fn reference_check_reports_a_file_where_a_reference_names_a_directory() {
    let scratch = Tree::new();
    let root = scratch.path();
    write(&root.join("chaos"), "");
    directory(&root.join("scripts"));
    write(&root.join("scripts/real.py"), "");
    let doc = root.join("guide.md");
    write(
        &doc,
        "# Guide\n\n`chaos/` `scripts/` `scripts/real.py/` [a](chaos/) [b](scripts/) [c](chaos)\n",
    );
    assert_eq!(
        unresolved(&doc, root),
        ["chaos/", "chaos/", "scripts/real.py/"]
    );
}

/// A shorter run or a run with an info string lies inside the block. Taking either as the close would
/// make the real closing fence open a new block, which would hide the references behind it.
#[test]
fn reference_check_closes_a_fence_only_on_a_matching_fence() {
    let scratch = Tree::new();
    let doc = scratch.path().join("guide.md");
    write(
        &doc,
        "# Guide\n\n\
         ````markdown\n```\n[a](inside-long.md)\n````\n\n\
         [b](after-long.md)\n\n\
         ```markdown\n```text\n[c](inside-info.md)\n```\n\n\
         [d](after-info.md)\n",
    );
    assert_eq!(
        unresolved(&doc, scratch.path()),
        ["after-long.md", "after-info.md"]
    );
}

#[test]
fn reference_check_reports_targets_outside_the_repository() {
    let scratch = Tree::new();
    let root = scratch.path().join("repo");
    directory(&root.join("scripts"));
    write(&root.join("scripts/real.py"), "");
    write(&scratch.path().join("host.md"), "# Host\n");
    directory(&root.join("docs"));
    let doc = root.join("docs/guide.md");
    write(
        &doc,
        "# Guide\n\n[up](../../host.md) [abs](/scripts/real.py) [gone](/scripts/gone.py)\n",
    );
    let up = format!("{OUTSIDE_MARK}../../host.md");
    assert_eq!(unresolved(&doc, &root), [up.as_str(), "/scripts/gone.py"]);
}

#[test]
fn reference_check_resolves_a_root_reached_through_a_symlink() {
    let scratch = Tree::new();
    let real = scratch.path().join("real");
    directory(&real.join("scripts"));
    write(&real.join("scripts/real.py"), "");
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&real, &link).expect("the link is made");
    write(
        &real.join("guide.md"),
        "# Guide\n\n[a](scripts/real.py) `scripts/real.py`\n",
    );
    assert_eq!(
        unresolved(&link.join("guide.md"), &link),
        Vec::<Text>::new()
    );
}

/// The reference check treats footnote text as prose and checks the links within it.
#[test]
fn reference_check_reads_footnotes_as_footnotes() {
    let scratch = Tree::new();
    let doc = scratch.path().join("guide.md");
    write(
        &doc,
        "# Guide\n\nText[^1] and more[^note].\n\n\
         [^1]: Some note\n\
         [^note]: See [x](gone.md).\n\
         [ref]: referenced.md\n",
    );
    assert_eq!(
        unresolved(&doc, scratch.path()),
        ["gone.md", "referenced.md"]
    );
}

/// A clean clone supplies the repository's files alone, so the reference check requires each target to
/// lie inside the root.
#[test]
fn reference_check_rejects_a_target_outside_the_root() {
    let scratch = Tree::new();
    let root = scratch.path().join("repo");
    directory(&root.join("docs"));
    write(&scratch.path().join("outside.md"), "# Outside\n");
    let doc = root.join("docs/guide.md");
    write(
        &doc,
        "# Guide\n\n[a](../../outside.md) [b](../../outside.md#outside)\n",
    );
    assert_eq!(
        unresolved(&doc, &root),
        [
            Text::from(format!("{OUTSIDE_MARK}../../outside.md")),
            Text::from(format!("{OUTSIDE_MARK}../../outside.md#outside")),
        ]
    );
}

#[test]
fn reference_check_reads_an_angle_bracket_destination_with_spaces() {
    let scratch = Tree::new();
    let root = scratch.path();
    write(&root.join("present guide.md"), "# There\n");
    let doc = root.join("guide.md");
    write(
        &doc,
        "# Guide\n\n[a](<missing guide.md>) [b](<present guide.md#there>)\n\
         [c](<present guide.md#gone> \"Title\")\n\n\
         [r]: <present guide.md#there>\n[s]: <missing guide.md>\n",
    );
    assert_eq!(
        unresolved(&doc, root),
        [
            "missing guide.md",
            "present guide.md#gone",
            "missing guide.md"
        ]
    );
}

/// GitHub suffixes a repeated slug until the result is unused anywhere, so a literal `Foo-1` behind two
/// `Foo` headings becomes `foo-1-1`, and a third `Foo` continues its own counter to `foo-2`.
#[test]
fn heading_anchors_disambiguate_against_every_earlier_anchor() {
    let scratch = Tree::new();
    let doc = scratch.path().join("guide.md");
    write(
        &doc,
        "# Foo\n\n# Foo\n\n# Foo-1\n\n# Bar-1\n\n# Bar\n\n# Bar\n\n# Foo\n",
    );
    let expected = ["foo", "foo-1", "foo-1-1", "bar-1", "bar", "bar-2", "foo-2"];
    assert_eq!(
        heading_anchors(&doc),
        expected.map(String::from).into_iter().collect()
    );
}

/// A destination may hold one level of balanced parentheses, so the slug keeps the link text alone; an
/// unbalanced `(` leaves the brackets as literal text.
#[test]
fn heading_anchors_drop_a_link_destination_with_balanced_parentheses() {
    let scratch = Tree::new();
    let doc = scratch.path().join("guide.md");
    write(
        &doc,
        "## [Restore](manual_(ops))\n## [Release](manual_(staging).md) now\n## [Open](x(y) end\n",
    );
    let expected = ["restore", "release-now", "openxy-end"];
    assert_eq!(
        heading_anchors(&doc),
        expected.map(String::from).into_iter().collect()
    );
}

/// U+0661 and U+11950 are decimal digits of Unicode 13.0, U+16AC0 one of Unicode 14.0: the check strips
/// a line or column of the first two and reports each path whose suffix holds U+16AC0 in full.
#[test]
fn reference_check_cuts_a_position_of_unicode_13_digits_alone() {
    let scratch = Tree::new();
    let root = scratch.path();
    directory(&root.join("docs"));
    write(&root.join("docs/a.md"), "# A\n");
    let doc = root.join("guide.md");
    write(
        &doc,
        "`docs/a.md:\u{661}` `docs/a.md:\u{11950}` `docs/a.md:\u{16ac0}` `docs/a.md:12:\u{16ac0}`\n\
         `docs/a.md:12:\u{11950}` `docs/a.md:12:3`\n",
    );
    assert_eq!(
        unresolved(&doc, root),
        ["docs/a.md:\u{16ac0}", "docs/a.md:12:\u{16ac0}"]
    );
}

/// The walk looks each component up before it takes the `..` behind it: a NUL makes the lookup panic,
/// and a missing component lets the walk go on through the `..`.
#[test]
fn reference_check_refuses_a_nul_in_a_component_it_looks_up() {
    let scratch = Tree::new();
    let root = scratch.path();
    write(&root.join("real.md"), "# Real\n");
    let passing = root.join("passing.md");
    write(&passing, "[a](missing/../real.md)\n");
    assert_eq!(unresolved(&passing, root), Vec::<Text>::new());
    let refused = root.join("refused.md");
    write(&refused, "[a](x\0/../real.md)\n");
    let walked = std::panic::catch_unwind(|| unresolved(&refused, root));
    assert!(walked.is_err(), "{walked:?}");
}

#[test]
fn reference_check_reads_a_target_whose_name_is_no_utf8() {
    use std::os::unix::ffi::OsStrExt;
    let scratch = Tree::new();
    let root = scratch.path();
    let named = root.join(std::ffi::OsStr::from_bytes(b"\xffname.md"));
    write(&named, "# Head\n");
    std::os::unix::fs::symlink(&named, root.join("ascii.md")).expect("the link is made");
    let doc = root.join("guide.md");
    write(
        &doc,
        "[a](ascii.md) [b](ascii.md#head) [c](ascii.md#gone)\n",
    );
    assert_eq!(unresolved(&doc, root), ["ascii.md#gone"]);
}

/// The walk collects `*.md` entries at any depth below `docs/agents/`.
#[test]
fn the_guide_walk_descends_into_directories_and_not_into_links() {
    let scratch = Tree::new();
    let root = scratch.path();
    let agents = root.join("docs/agents");
    directory(&agents.join("sub"));
    directory(&root.join("outer"));
    for name in [
        "docs/agents/a.md",
        "docs/agents/sub/b.md",
        "docs/agents/sub/note.txt",
    ] {
        write(&root.join(name), "");
    }
    write(&root.join("outer/c.md"), "");
    std::os::unix::fs::symlink(root.join("outer"), agents.join("linked"))
        .expect("the link is made");
    let expected = [
        "REVIEW.md",
        "AGENTS.md",
        "docs/agents/a.md",
        "docs/agents/sub/b.md",
    ];
    assert_eq!(guidance(root), expected.map(|name| root.join(name)));
}

/// A link whose target holds a component of 256 bytes fails its status read with `ENAMETOOLONG`, which
/// makes both `guidance` and `manifests` panic.
#[test]
fn the_guide_walk_and_the_manifest_scan_refuse_a_status_they_cannot_read() {
    let scratch = Tree::new();
    let root = scratch.path();
    let long = "x".repeat(256);
    for at in ["docs/agents", "crates"] {
        directory(&root.join(at));
        std::os::unix::fs::symlink(&long, root.join(at).join("long")).expect("the link is made");
    }
    assert!(std::panic::catch_unwind(|| guidance(root)).is_err());
    assert!(std::panic::catch_unwind(|| manifests(root)).is_err());
}

/// U+18B00 is a letter of Unicode 13.0 and U+1E290 one of Unicode 14.0.
#[test]
fn the_word_class_holds_the_letters_of_unicode_13_alone() {
    let word = compiled(&format!(r"\A{WORD}\z"));
    assert_eq!(
        (word.is_match("\u{18b00}"), word.is_match("\u{1e290}")),
        (true, false)
    );
    let scratch = Tree::new();
    let doc = scratch.path().join("guide.md");
    write(&doc, "## A\u{18b00}\n## B\u{1e290}\n");
    let expected = ["a\u{18b00}", "b"];
    assert_eq!(
        heading_anchors(&doc),
        expected.map(String::from).into_iter().collect()
    );
}

/// The three assigned code points of `CASED_APART` come from two probes of each scalar value `c`,
/// lowercased whole with Python 3.9.25, whose tables are Unicode 13.0.0, and with the toolchain:
/// `AΣcA`, where the sigma is final only if `c` is uncased and ends the scan, and `cΣ`, where it is
/// final only if `c` is cased and ends the scan. `CASED_APART` includes a code point when the sigma of
/// either probe takes another form and Unicode 13.0 assigns the code point. The probes find a
/// difference that changes a lowercase result; a code point that both tables skip shows none.
#[test]
fn the_casing_exceptions_stand_for_the_toolchains_unicode_version() {
    assert_eq!(
        char::UNICODE_VERSION,
        (17, 0, 0),
        "the toolchain's tables are of another Unicode version than the one `CASED_APART` was derived \
         for: lowercase `AΣcA` and `cΣ` for each scalar value `c` with Python 3.9.25 (Unicode 13.0.0) \
         and with this toolchain, write each code point of Unicode 13.0 beside which a sigma takes \
         another form into `CASED_APART`, and give each a row in \
         `heading_anchors_refuse_a_title_that_unicode_13_lowercases_apart`"
    );
}

/// U+1ACE, a mark of Unicode 14.0, and U+1734, U+0295 and U+1171E can have Cased or Case_Ignorable
/// values that differ from those in Unicode 13.0, so `heading_anchors` panics and names the file and the
/// heading when a title holds a capital sigma and one of the four. U+A7CB, a capital of Unicode 16.0,
/// lowercases to U+0264,
/// a letter of Unicode 13.0, so `heading_anchors` refuses a title that holds U+A7CB. It drops U+1E290, a
/// letter of Unicode 14.0 that lowercases to itself. For the Greek title of `plain.md`, the anchor takes
/// the forms of sigma that Python 3.9.25's `str.lower` gives: `ΟΔΟΣ`, `ΣΟΦΟΣ` and `ΑΣ\u{301}` end
/// in U+03C2, and `ΑΣ\u{301}Β` and the first sigma of `ΣΟΦΟΣ` take U+03C3.
#[test]
fn heading_anchors_refuse_a_title_that_unicode_13_lowercases_apart() {
    let scratch = Tree::new();
    for (name, title, refusal) in [
        (
            "mark.md",
            "\u{391}\u{3a3}\u{1ace}\u{392}",
            "holds a capital sigma",
        ),
        (
            "sign.md",
            "\u{391}\u{3a3}\u{1734}\u{392}",
            "holds a capital sigma",
        ),
        (
            "letter.md",
            "\u{391}\u{3a3}\u{295}\u{392}",
            "holds a capital sigma",
        ),
        (
            "medial.md",
            "\u{391}\u{3a3}\u{1171e}\u{392}",
            "holds a capital sigma",
        ),
        (
            "capital.md",
            "A\u{a7cb}B",
            "holds \"\u{a7cb}\", a code point",
        ),
    ] {
        let doc = scratch.path().join(name);
        write(&doc, &format!("# Head\n\n## {title}\n"));
        let refused = std::panic::catch_unwind(|| heading_anchors(&doc))
            .expect_err("a title whose lowercase Unicode 13.0 reads apart is refused");
        let message = refused
            .downcast_ref::<String>()
            .expect("the refusal's payload is a formatted message");
        let named = format!("{}: the heading {title:?} {refusal}", doc.display());
        assert!(message.starts_with(&named), "{message}");
    }
    let doc = scratch.path().join("later.md");
    write(&doc, "## A\u{1e290}B\n");
    assert_eq!(heading_anchors(&doc), HashSet::from(["ab".to_owned()]));
    let doc = scratch.path().join("plain.md");
    write(
        &doc,
        "## \u{39f}\u{394}\u{39f}\u{3a3} \u{3a3}\u{39f}\u{3a6}\u{39f}\u{3a3} \
         \u{391}\u{3a3}\u{301}\u{392} \u{391}\u{3a3}\u{301}\n",
    );
    let expected = [
        "\u{3bf}\u{3b4}\u{3bf}\u{3c2}-\u{3c3}\u{3bf}\u{3c6}\u{3bf}\u{3c2}-\u{3b1}\u{3c3}\u{3b2}-\u{3b1}\u{3c2}",
    ];
    assert_eq!(
        heading_anchors(&doc),
        expected.map(String::from).into_iter().collect()
    );
}

#[test]
fn reference_check_keeps_a_byte_outside_utf8_apart_from_its_escape() {
    use std::os::unix::ffi::OsStrExt;
    let scratch = Tree::new();
    let root = scratch.path();
    directory(&root.join("docs/policies"));
    let byte = root.join(std::ffi::OsStr::from_bytes(b"docs/policies/\xffx.md"));
    let escape = root.join("docs/policies/\\udcffx.md");
    for (target, link) in [(&byte, "one.md"), (&escape, "two.md")] {
        write(target, "# X\n");
        std::os::unix::fs::symlink(target, root.join(link)).expect("the link is made");
    }
    let doc = root.join("guide.md");
    write(&doc, "[a](one.md) [b](two.md)\n");
    let mut first = Text::from(LOCAL_ONLY_MARK);
    first.push_text(&Text::from_os(std::ffi::OsStr::from_bytes(
        b"docs/policies/\xffx.md",
    )));
    let second = Text::from(format!("{LOCAL_ONLY_MARK}docs/policies/\\udcffx.md"));
    assert_ne!(first, second);
    assert_eq!(unresolved(&doc, root), [first, second]);
}

/// `directories` stops at a refused type read and at a refused link, and takes a link to a directory
/// where `follow` holds.
#[test]
fn the_descent_stops_at_the_first_refused_entry() {
    let rows = |kinds: &[(&str, Kind)]| -> Vec<(PathBuf, Kind)> {
        kinds
            .iter()
            .map(|&(name, kind)| (PathBuf::from(name), kind))
            .collect()
    };
    let linked = |path: &Path| match path.to_str() {
        Some("to-dir") => Some(true),
        Some("to-file") => Some(false),
        _ => None,
    };
    let names = |found: Vec<PathBuf>| -> Vec<String> {
        found
            .into_iter()
            .map(|path| path.display().to_string())
            .collect()
    };
    let listing = rows(&[
        ("a", Kind::Directory),
        ("to-dir", Kind::Link),
        ("to-file", Kind::Link),
        ("file", Kind::Other),
        ("gone", Kind::Absent),
        ("b", Kind::Directory),
        ("closed", Kind::Refused),
        ("c", Kind::Directory),
    ]);
    assert_eq!(names(directories(&listing, false, linked)), ["a", "b"]);
    assert_eq!(
        names(directories(&listing, true, linked)),
        ["a", "to-dir", "b"]
    );
    let link = rows(&[
        ("a", Kind::Directory),
        ("denied", Kind::Link),
        ("b", Kind::Directory),
    ]);
    assert_eq!(names(directories(&link, true, linked)), ["a"]);
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// If mode 0600 on `docs/` causes the status read of `docs/agents/` to return `EACCES`, `guidance`
/// panics. If listing a mode-0000 subdirectory returns `EACCES`, `guidance` skips that subtree and
/// returns the sibling guide.
#[test]
fn the_guide_walk_refuses_a_start_it_cannot_read() {
    let scratch = Tree::new();
    let root = scratch.path();
    let (docs, closed) = (root.join("docs"), root.join("docs/agents/closed"));
    directory(&closed);
    write(&root.join("docs/agents/a.md"), "");
    write(&closed.join("b.md"), "");
    set_mode(&closed, 0o000);
    let listing = fs::read_dir(&closed)
        .map(|_| ())
        .map_err(|error| error.raw_os_error());
    let walked = std::panic::catch_unwind(|| guidance(root));
    set_mode(&closed, 0o700);
    set_mode(&docs, 0o600);
    let status = fs::metadata(root.join("docs/agents"));
    let status = status.map(|_| ()).map_err(|error| error.raw_os_error());
    let started = std::panic::catch_unwind(|| guidance(root));
    set_mode(&docs, 0o700);
    if listing == Err(Some(libc::EACCES)) {
        let expected = ["REVIEW.md", "AGENTS.md", "docs/agents/a.md"].map(|name| root.join(name));
        assert_eq!(walked.ok(), Some(expected.to_vec()));
    }
    if status == Err(Some(libc::EACCES)) {
        assert!(started.is_err(), "{started:?}");
    }
}

/// A directory of mode 0000 makes its manifest's status read fail with `EACCES` where this process may
/// not search it, and the scan goes on to the later entries.
#[test]
fn the_manifest_scan_takes_directories_and_links_to_them() {
    let scratch = Tree::new();
    let root = scratch.path();
    let crates = root.join("crates");
    for at in ["one", "empty", "closed"] {
        directory(&crates.join(at));
    }
    directory(&root.join("outer"));
    for file in [
        "crates/one/Cargo.toml",
        "crates/closed/Cargo.toml",
        "outer/Cargo.toml",
        "crates/file",
    ] {
        write(&root.join(file), "");
    }
    for (target, link) in [
        ("outer", "linked"),
        ("crates/file", "to-file"),
        ("gone", "dangling"),
    ] {
        std::os::unix::fs::symlink(root.join(target), crates.join(link)).expect("the link is made");
    }
    set_mode(&crates.join("closed"), 0o000);
    let status = fs::metadata(crates.join("closed/Cargo.toml"));
    let refused = status.is_err_and(|error| error.raw_os_error() == Some(libc::EACCES));
    let found = std::panic::catch_unwind(|| manifests(root));
    set_mode(&crates.join("closed"), 0o700);
    let mut expected: Vec<PathBuf> = ["linked", "one"]
        .into_iter()
        .chain((!refused).then_some("closed"))
        .map(|name| crates.join(name).join("Cargo.toml"))
        .collect();
    expected.sort();
    assert_eq!(found.ok(), Some(expected));
}
