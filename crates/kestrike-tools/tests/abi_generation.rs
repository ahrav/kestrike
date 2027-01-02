//! Cases of the tool `abi-generation`: each makes its commits in a scratch repository of its own and
//! starts the built tool there.
//!
//! The expected lines are written out here by hand. Each case names the check that it rejects: one
//! that passes the tree the case builds, or fails it, where the rule says otherwise.

use std::fs;
use std::process::Command;

use crate::agent_hooks::stable_pins;
use crate::pre_push_checks::push::{BINARY, Run, finished, spawn_with_input, top};
use crate::scan_research_artifacts::Repo;

const TOOL: &str = "abi-generation";

/// The two files the check compares, from the top of a tree.
const ROWS: &str = "crates/kestrike-c/tests/abi/layout.aarch64";
const HEADER: &str = "crates/kestrike-c/include/kestrike.h";

/// The committed rows of these cases: one struct of two members.
const LAID: &str = "struct kestrike_pool size 8 alignment 4\n\
                    field kestrike_pool kind offset 0 width 4 type uint32_t\n\
                    field kestrike_pool count offset 4 width 4 type uint32_t\n";

/// A header of 21 lines in the forms the crate's `abi` target takes, at the generation `number`.
/// Its definitions end at line 12, and `more` is the text of line 13.
fn header(number: u32, more: &str) -> String {
    format!(
        "/* A header of these cases. */\n\
         #ifndef KESTRIKE_H\n\
         #define KESTRIKE_H\n\
         \n\
         #include <stdint.h>\n\
         \n\
         /* The generation. */\n\
         #define KESTRIKE_ABI_VERSION {number}\n\
         \n\
         /* What a call returns. */\n\
         #define KESTRIKE_OK 0\n\
         #define KESTRIKE_REFUSED 1\n\
         {more}\n\
         typedef struct kestrike_pool {{\n\
         \tuint32_t kind;\n\
         \tuint32_t count;\n\
         }} kestrike_pool;\n\
         \n\
         uint32_t kestrike_version(void);\n\
         \n\
         #endif\n"
    )
}

/// A repository whose head holds both files at generation 6, and that head's id.
fn pinned(label: &str) -> (Repo, String) {
    let repo = Repo::new(label);
    let base = repo.commit(&[(HEADER, header(6, "")), (ROWS, LAID.to_owned())]);
    (repo, base)
}

/// The built tool's run in the repository under `args`.
fn check(repo: &Repo, args: &[&str]) -> Run {
    let mut command: Command = repo.command(BINARY);
    command.arg(&repo.repo).arg(TOOL).args(args);
    finished(spawn_with_input(&mut command, ""))
}

/// Holds `run` to a pass that prints `lines` and nothing on standard error.
fn green(run: &Run, lines: &str) {
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (Some(0), lines, "")
    );
}

/// Holds `run` to status 1 with `lines` on standard output and one line on standard error, which
/// opens with the tool's name.
fn red(run: &Run, lines: &str) {
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(1), lines),
        "{}",
        run.stderr
    );
    assert!(run.stderr.starts_with("abi-generation: "), "{}", run.stderr);
    assert_eq!(run.stderr.lines().count(), 1, "{}", run.stderr);
}

/// A committed row that moves while the number stays is red, and the report names the rows' file
/// and the two numbers. A check that compares the header alone passes this change.
#[test]
fn a_moved_row_with_the_number_left_is_red_and_names_the_rows() {
    let (repo, base) = pinned("generation-row");
    let head = repo.commit(&[(ROWS, LAID.replace("count offset 4", "count offset 8"))]);
    red(
        &check(&repo, &["--base", &base]),
        &format!(
            "{ROWS} differs between the base {base} and the head {head}\n\
             KESTRIKE_ABI_VERSION reads 6 at both\n"
        ),
    );
}

/// A definition that joins the header while the number stays is red, and the report names the
/// header, with the cure of a change that moved its spacing alone. A check that compares the
/// committed rows alone passes this change.
#[test]
fn an_added_definition_with_the_number_left_is_red_and_names_the_header() {
    let (repo, base) = pinned("generation-definition");
    let head = repo.commit(&[(HEADER, header(6, "#define KESTRIKE_PANICKED 2"))]);
    red(
        &check(&repo, &["--base", &base]),
        &format!(
            "{HEADER} differs between the base {base} and the head {head}; where its spacing \
             alone changed, put the spacing back\n\
             KESTRIKE_ABI_VERSION reads 6 at both\n"
        ),
    );
}

/// A number below the base's is red though no pin moved. A check that asks for two unequal numbers
/// passes this change.
#[test]
fn a_lowered_number_is_red_with_no_pin_changed() {
    let (repo, base) = pinned("generation-lowered");
    let head = repo.commit(&[(HEADER, header(5, ""))]);
    red(
        &check(&repo, &["--base", &base]),
        &format!(
            "no pin differs between the base {base} and the head {head}\n\
             KESTRIKE_ABI_VERSION moves down from 6 to 5\n"
        ),
    );
}

/// A row and a definition that move with the number raised are green, and the report names both
/// files. A check that is red on every difference fails this change.
#[test]
fn pins_that_move_with_the_number_raised_are_green() {
    let (repo, base) = pinned("generation-moved");
    let head = repo.commit(&[
        (HEADER, header(7, "#define KESTRIKE_PANICKED 2")),
        (ROWS, LAID.replace("count offset 4", "count offset 8")),
    ]);
    green(
        &check(&repo, &["--base", &base]),
        &format!(
            "{ROWS} differs between the base {base} and the head {head}\n\
             {HEADER} differs between the base {base} and the head {head}\n\
             KESTRIKE_ABI_VERSION moves from 6 to 7\n"
        ),
    );
}

/// `text` with its one `from` replaced by `to`.
fn swapped(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from}");
    text.replace(from, to)
}

/// A comment that changes, a comment that joins a directive's line and a definition whose number
/// moves behind a spliced line leave every token as it was, and are green with the number left.
/// A check that compares the header's bytes fails this change.
#[test]
fn comments_and_a_spliced_definition_with_the_tokens_unchanged_are_green() {
    let (repo, base) = pinned("generation-comments");
    let changed = swapped(
        &header(6, ""),
        "/* What a call returns. */",
        "/*\n * What a call returns,\n * on three lines.\n */",
    );
    let changed = swapped(
        &changed,
        "#define KESTRIKE_REFUSED 1\n",
        "#define KESTRIKE_REFUSED \\\n\t1 /* the refusal */\n",
    );
    let head = repo.commit(&[(HEADER, changed)]);
    green(
        &check(&repo, &["--base", &base]),
        &format!(
            "no pin differs between the base {base} and the head {head}\n\
             KESTRIKE_ABI_VERSION reads 6 at both\n"
        ),
    );
}

/// A number that moves up with no pin changed is green, and the report's second line says that a
/// generation may do so. A check that is red without a changed pin fails this change.
#[test]
fn the_number_raised_alone_is_green_and_says_so() {
    let (repo, base) = pinned("generation-alone");
    let head = repo.commit(&[(HEADER, header(7, ""))]);
    green(
        &check(&repo, &["--base", &base]),
        &format!(
            "no pin differs between the base {base} and the head {head}\n\
             KESTRIKE_ABI_VERSION moves from 6 to 7: a generation may move for a change of \
             meaning that no pin shows\n"
        ),
    );
}

/// Two commits with no shared history get no verdict: status 3, which is neither the pass's nor
/// the red's, nothing on standard output and one sentence. A check that reads a missing base as a
/// pass ends this run with status 0.
#[test]
fn two_commits_with_no_shared_history_get_no_verdict_and_a_status_of_their_own() {
    let (repo, base) = pinned("generation-roots");
    repo.git(&["checkout", "-q", "--orphan", "apart"]);
    let head = repo.commit(&[(ROWS, LAID.replace("count offset 4", "count offset 8"))]);
    let run = check(&repo, &["--base", &base]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (
            Some(3),
            "",
            format!(
                "abi-generation: the base {base} and the head {head} share no history, so the \
                 check gives no verdict\n"
            )
            .as_str()
        )
    );
}

/// A head whose header ends in a comment that nothing closes is refused, and the report names the
/// header, the side and the line that opens the comment: line 22 of a header of 21 lines. A check
/// that strips what it can and compares the rest reads the two headers alike and passes.
#[test]
fn a_header_with_an_unclosed_comment_at_the_head_is_refused_with_the_file_and_the_side() {
    let (repo, base) = pinned("generation-unclosed");
    let unclosed = format!("{}/* A comment that nothing closes.\n", header(6, ""));
    let head = repo.commit(&[(HEADER, unclosed)]);
    let run = check(&repo, &["--base", &base]);
    red(
        &run,
        &format!(
            "{HEADER}: the head {head} cannot be read: the comment that line 22 opens is not \
             closed\n"
        ),
    );
}

/// Two changes that each move a pin and the number from 6 to 7. The branch's head against its
/// merge base with `origin/main`, the comparison of a run with no operand, is green, and the report
/// names the commit the branch left `main` at and no later one. Git joins the two equal lines of
/// the number with no conflict, and the merge commit against its first parent, the hosted job's
/// comparison on a pull request, is red: the branch's pin differs and the number reads 7 at both.
/// A check that compares a merge's second parent with its merge base passes the pair, and one that
/// compares with the commit the operand names reports `main`'s later commit in the first run.
#[test]
fn two_changes_that_share_one_number_are_red_at_their_merge_against_its_first_parent() {
    let (repo, base) = pinned("generation-shared");
    let moved = LAID.replace("count offset 4", "count offset 8");
    repo.git(&["checkout", "-q", "-b", "change"]);
    let change = repo.commit(&[(ROWS, moved), (HEADER, header(7, ""))]);
    repo.git(&["checkout", "-q", "main"]);
    let ahead = repo.commit(&[(HEADER, header(7, "#define KESTRIKE_PANICKED 2"))]);
    repo.git(&["update-ref", "refs/remotes/origin/main", &ahead]);
    repo.git(&["checkout", "-q", "change"]);
    green(
        &check(&repo, &[]),
        &format!(
            "{ROWS} differs between the base {base} and the head {change}\n\
             KESTRIKE_ABI_VERSION moves from 6 to 7\n"
        ),
    );
    repo.git(&["checkout", "-q", "main"]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "join", "change"]);
    let merged = repo.git(&["rev-parse", "HEAD"]);
    red(
        &check(&repo, &["--base", "HEAD^1"]),
        &format!(
            "{ROWS} differs between the base {ahead} and the head {merged}\n\
             KESTRIKE_ABI_VERSION reads 7 at both\n"
        ),
    );
}

/// The steps of the workflow's one job, each from behind its `- ` to the next step, with the
/// workflow's comment lines left out, and the text ahead of `jobs:`.
fn workflow() -> (String, Vec<String>) {
    let path = top().join(".github/workflows/abi-generation.yml");
    let text = fs::read_to_string(path).expect("the workflow reads");
    assert_eq!(
        stable_pins(&text),
        stable_pins(
            &fs::read_to_string(top().join(".github/workflows/agent-checks.yml"))
                .expect("the pinning workflow reads")
        ),
        "the workflow pins the stable toolchain of agent-checks.yml"
    );
    let live: Vec<&str> = text.lines().collect();
    let live = live
        .iter()
        .filter(|line| !line.trim_start().starts_with('#'));
    let live = live.copied().collect::<Vec<_>>().join("\n");
    let (events, jobs) = live.split_once("\njobs:\n").expect("jobs");
    let steps = jobs.split("\n      - ").skip(1).map(str::to_owned);
    (events.to_owned(), steps.collect())
}

/// The name of the step that holds a pull request's checkout to a merge of two commits.
const GUARD: &str = "name: A pull request's checkout is a merge of two commits\n";

/// The workflow `abi-generation` starts on a push to `main` and on a pull request for a change of
/// the four paths, fetches the whole history, installs the stable toolchain that `agent-checks.yml`
/// pins, holds a pull request's checkout to a merge and then starts the tool with the event's
/// base: the first parent of a pull request's merge, and the commit `main` held ahead of a push.
/// A workflow with a shallow checkout reaches no base, and one that leaves a path out starts for
/// no change of it.
#[test]
fn the_workflow_fetches_the_history_installs_the_pinned_stable_and_names_each_event_s_base() {
    let (events, steps) = workflow();
    let paths = format!(
        "    paths:\n      - {HEADER}\n      - {ROWS}\n      - \
         crates/kestrike-tools/src/tools/abi_generation/**\n      - \
         .github/workflows/abi-generation.yml\n"
    );
    assert!(events.contains(&format!("  push:\n    branches: [main]\n{paths}")));
    assert!(events.contains(&format!(
        "  pull_request:\n    types: [opened, synchronize, reopened, closed]\n{paths}"
    )));
    let at = |held: &dyn Fn(&str) -> bool, step: &str| {
        let found = steps.iter().position(|step| held(step));
        found.unwrap_or_else(|| panic!("no step {step}: {steps:?}"))
    };
    let fetch = at(
        &|step| step.starts_with("uses: actions/checkout@") && step.ends_with("fetch-depth: 0"),
        "checks the whole history out at the event's own ref",
    );
    assert!(!steps[fetch].contains("ref:"), "{}", steps[fetch]);
    let install = at(
        &|step| step.ends_with("rustup toolchain install \"$STABLE\" --profile minimal"),
        "installs the pin",
    );
    let guard = at(
        &|step| {
            step.starts_with(&format!(
                "{GUARD}        if: github.event_name == 'pull_request'\n"
            ))
        },
        "holds a pull request's checkout",
    );
    let compare = at(
        &|step| {
            step.contains("RUSTUP_TOOLCHAIN: ${{ env.STABLE }}\n")
                && step.contains(
                    "BASE: ${{ github.event_name == 'pull_request' && 'HEAD^1' || \
                     github.event.before }}\n",
                )
                && step.ends_with("run: bash scripts/tool.sh abi-generation --base \"$BASE\"")
        },
        "starts the tool with the event's base under the pin",
    );
    assert!(
        fetch < install && install < compare && guard < compare,
        "{steps:?}"
    );
}

/// The script of the workflow's guard step, run as the hosted runner runs a step, passes at a
/// merge of two commits and ends red with its line at a commit of one parent: there `HEAD^1` is
/// the commit's own parent, and the tool would compare one commit where a pull request holds many.
#[test]
fn the_job_s_guard_passes_a_merge_of_two_commits_and_ends_red_with_a_line_at_any_other() {
    let (_, steps) = workflow();
    let step = steps.iter().find(|step| step.starts_with(GUARD));
    let (_, script) = step
        .and_then(|step| step.split_once("        run: |\n"))
        .expect("the guard's script");
    let script: String = script
        .lines()
        .map(|line| {
            format!(
                "{}\n",
                line.strip_prefix("          ").expect("a script line")
            )
        })
        .collect();
    let (repo, _) = pinned("generation-guard");
    let file = repo.temp.join("guard.sh");
    fs::write(&file, script).expect("the script is written");
    let guard = || {
        let mut bash = repo.command("bash");
        bash.args(["--noprofile", "--norc", "-eo", "pipefail"])
            .arg(&file);
        finished(spawn_with_input(&mut bash, ""))
    };
    let run = guard();
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (
            Some(1),
            "",
            "abi-generation: the checkout of a pull request is no merge of two commits\n"
        )
    );
    repo.git(&["checkout", "-q", "-b", "change"]);
    repo.commit(&[(ROWS, LAID.replace("count offset 4", "count offset 8"))]);
    repo.git(&["checkout", "-q", "main"]);
    repo.git(&["merge", "-q", "--no-ff", "-m", "join", "change"]);
    let run = guard();
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (Some(0), "", "")
    );
}
