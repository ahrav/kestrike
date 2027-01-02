//! Cases of the tool `abi-generation`: each makes its commits in a scratch repository of its own and
//! starts the built tool there.
//!
//! The expected lines are written out here by hand. Each case names the check that it rejects: one
//! that passes the tree the case builds, or fails it, where the rule says otherwise.

use std::process::Command;

use crate::pre_push_checks::push::{BINARY, Run, finished, spawn_with_input};
use crate::scan_research_artifacts::Repo;

const TOOL: &str = "abi-generation";

/// The three files the check compares, from the top of a tree.
const ROWS: &str = "crates/kestrike-c/tests/abi/layout.aarch64";
const HEADER: &str = "crates/kestrike-c/include/kestrike.h";
const TABLE: &str = "crates/kestrike-c/tests/abi.rs";

/// The committed rows of these cases: one struct of two members.
const LAID: &str = "struct kestrike_pool size 8 alignment 4\n\
                    field kestrike_pool kind offset 0 width 4 type uint32_t\n\
                    field kestrike_pool count offset 4 width 4 type uint32_t\n";

/// The rows of the struct with a third member, which [`grown`] declares: a layout that a compiler
/// gives the declaration.
const GROWN: &str = "struct kestrike_pool size 12 alignment 4\n\
                     field kestrike_pool kind offset 0 width 4 type uint32_t\n\
                     field kestrike_pool count offset 4 width 4 type uint32_t\n\
                     field kestrike_pool buffer_len offset 8 width 4 type uint32_t\n";

/// [`LAID`] with its last row in the rows' older form, which names no type: the same layout in
/// other bytes, and rows that can stand beside the header of [`header`].
fn untyped() -> String {
    swapped(
        LAID,
        "count offset 4 width 4 type uint32_t",
        "count offset 4 width 4",
    )
}

/// The table's file of these cases, in the forms of the crate's `abi` target: the four items the
/// check compares, and one item it does not.
const TABLED: &str = r#"//! The table of these cases.

/// The prefix every exported name opens with.
const PREFIX: &str = "kestrike_";

/// The exported names.
const EXPORTS: [&str; 1] = ["kestrike_version"];

/// The table of values.
const VALUES: &[Value] = values! {
    KESTRIKE_OK = 0, boundary::OK;
    KESTRIKE_REFUSED = 1, boundary::REFUSED;
    KESTRIKE_OUTCOME_CONTAINED = 13;
    KESTRIKE_CAUSE_CONTAINED = 4;
};

/// The rows no Rust item reads.
const LITERAL: [&str; 2] = ["KESTRIKE_OUTCOME_CONTAINED", "KESTRIKE_CAUSE_CONTAINED"];

/// The calls' types.
const CALLS: [&str; 1] = ["uint32_t kestrike_version(void)"];
"#;

/// A header of 21 lines in the forms the crate's `abi` target takes, at the generation `number`.
/// Its definitions end at line 12, and `more` is the text of line 13.
fn header(number: u64, more: &str) -> String {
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

/// [`header`] with the struct's third member, whose rows are [`GROWN`].
fn grown(number: u64, more: &str) -> String {
    let member = "\tuint32_t count;\n";
    swapped(
        &header(number, more),
        member,
        &format!("{member}\tuint32_t buffer_len;\n"),
    )
}

/// A repository whose head holds the three files at generation 6, and that head's id.
fn pinned(label: &str) -> (Repo, String) {
    let repo = Repo::new(label);
    let base = repo.commit(&[
        (HEADER, header(6, "")),
        (ROWS, LAID.to_owned()),
        (TABLE, TABLED.to_owned()),
    ]);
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
    let head = repo.commit(&[(ROWS, untyped())]);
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

/// A member that joins the struct with its row, and a definition that joins the header, with the
/// number raised are green, and the report names both files. A check that is red on every
/// difference fails this change.
#[test]
fn pins_that_move_with_the_number_raised_are_green() {
    let (repo, base) = pinned("generation-moved");
    let head = repo.commit(&[
        (HEADER, grown(7, "#define KESTRIKE_PANICKED 2")),
        (ROWS, GROWN.to_owned()),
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
    let head = repo.commit(&[(ROWS, untyped())]);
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
/// the number with no conflict, and the merge commit against its first parent, the landing gate's
/// comparison of a merge, is red: the branch's pin differs and the number reads 7 at both.
/// A check that compares a merge's second parent with its merge base passes the pair, and one that
/// compares with the commit the operand names reports `main`'s later commit in the first run.
#[test]
fn two_changes_that_share_one_number_are_red_at_their_merge_against_its_first_parent() {
    let (repo, base) = pinned("generation-shared");
    repo.git(&["checkout", "-q", "-b", "change"]);
    let change = repo.commit(&[(ROWS, untyped()), (HEADER, header(7, ""))]);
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
