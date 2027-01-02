//! Cases of the tool `abi-generation`: each makes its commits in a scratch repository of its own and
//! starts the built tool there.
//!
//! The expected lines are written out here by hand. Each case names the check that it rejects: one
//! that passes the tree the case builds, or fails it, where the rule says otherwise.

use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use crate::model_links::runs::{UNREAD_WITHIN, unread};
use crate::no_python::readers::{REPLACING_GIT, stood};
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

/// The change of this project's own history, as two small trees: two rows of the table gain their
/// Rust readings and leave `LITERAL`, and the header changes a comment and no definition. It is
/// red while the number stays and green once it moves, and the report names the two items.
/// A check that compares the header and the committed rows alone passes the first.
#[test]
fn two_rows_that_gain_their_readings_are_red_with_the_number_left_and_green_with_it_raised() {
    let (repo, base) = pinned("generation-readings");
    let read = swapped(
        TABLED,
        "KESTRIKE_OUTCOME_CONTAINED = 13;",
        "KESTRIKE_OUTCOME_CONTAINED = 13, boundary::outcome(Outcome::Contained);",
    );
    let read = swapped(
        &read,
        "KESTRIKE_CAUSE_CONTAINED = 4;",
        "KESTRIKE_CAUSE_CONTAINED = 4, boundary::cause(Refusal::Contained);",
    );
    let read = swapped(
        &read,
        "const LITERAL: [&str; 2] = [\"KESTRIKE_OUTCOME_CONTAINED\", \"KESTRIKE_CAUSE_CONTAINED\"];",
        "const LITERAL: [&str; 0] = [];",
    );
    let said = |number: u64| {
        swapped(
            &header(number, ""),
            "/* What a call returns. */",
            "/* What a call returns, a containment's outcome among them. */",
        )
    };
    let differ = |head: &str| {
        format!(
            "VALUES of {TABLE} differs between the base {base} and the head {head}\n\
             LITERAL of {TABLE} differs between the base {base} and the head {head}\n"
        )
    };
    let head = repo.commit(&[(TABLE, read), (HEADER, said(6))]);
    red(
        &check(&repo, &["--base", &base]),
        &format!("{}KESTRIKE_ABI_VERSION reads 6 at both\n", differ(&head)),
    );
    let raised = repo.commit(&[(HEADER, said(7))]);
    green(
        &check(&repo, &["--base", &base]),
        &format!(
            "{}KESTRIKE_ABI_VERSION moves from 6 to 7\n",
            differ(&raised)
        ),
    );
}

/// A name of the exported list, a number of the table, the order of `LITERAL` and a call's type
/// that change while the number stays are each red, and the report names the item. A check that
/// reads one of the four items and not the others passes three of these.
#[test]
fn a_changed_row_of_each_item_of_the_table_is_red_and_names_the_item() {
    let changes = [
        (
            "EXPORTS",
            "[\"kestrike_version\"]",
            "[\"kestrike_revision\"]",
        ),
        ("VALUES", "KESTRIKE_REFUSED = 1,", "KESTRIKE_REFUSED = 3,"),
        (
            "LITERAL",
            "\"KESTRIKE_OUTCOME_CONTAINED\", \"KESTRIKE_CAUSE_CONTAINED\"",
            "\"KESTRIKE_CAUSE_CONTAINED\", \"KESTRIKE_OUTCOME_CONTAINED\"",
        ),
        (
            "CALLS",
            "uint32_t kestrike_version(void)",
            "uint64_t kestrike_version(void)",
        ),
    ];
    for (item, from, to) in changes {
        let (repo, base) = pinned(&format!("generation-item-{}", item.to_lowercase()));
        let head = repo.commit(&[(TABLE, swapped(TABLED, from, to))]);
        red(
            &check(&repo, &["--base", &base]),
            &format!(
                "{item} of {TABLE} differs between the base {base} and the head {head}\n\
                 KESTRIKE_ABI_VERSION reads 6 at both\n"
            ),
        );
    }
}

/// A comment that joins an item, a row that is cut into two lines, a doc comment ahead of an item
/// and an item outside the four that changes leave the four items' tokens as they were, and are
/// green with the number left. A check that compares the table's bytes fails this change.
#[test]
fn a_comment_a_blank_and_another_item_that_change_in_the_table_are_green() {
    let (repo, base) = pinned("generation-table-comments");
    let changed = swapped(
        TABLED,
        "    KESTRIKE_OK = 0, boundary::OK;\n",
        "    // The one zero.\n    KESTRIKE_OK = 0,\n        boundary::OK;\n",
    );
    let changed = swapped(&changed, "= \"kestrike_\";", "= \"kestrike\";");
    let changed = swapped(
        &changed,
        "/// The calls' types.",
        "/// The calls' types, each as the header spells it.",
    );
    let head = repo.commit(&[(TABLE, changed)]);
    green(
        &check(&repo, &["--base", &base]),
        &format!(
            "no pin differs between the base {base} and the head {head}\n\
             KESTRIKE_ABI_VERSION reads 6 at both\n"
        ),
    );
}

/// A definition whose number changes keeps the count of the header's lines and of its definitions.
/// It is red while the generation stays and green once it moves. A check that compares the counts
/// of the two headers' lines passes the first.
#[test]
fn a_changed_value_with_the_count_of_lines_kept_is_red_until_the_number_moves() {
    let (repo, base) = pinned("generation-count");
    let changed = |number: u64| {
        swapped(
            &header(number, ""),
            "#define KESTRIKE_REFUSED 1\n",
            "#define KESTRIKE_REFUSED 2\n",
        )
    };
    let head = repo.commit(&[(HEADER, changed(6))]);
    red(
        &check(&repo, &["--base", &base]),
        &format!(
            "{HEADER} differs between the base {base} and the head {head}; where its spacing \
             alone changed, put the spacing back\n\
             KESTRIKE_ABI_VERSION reads 6 at both\n"
        ),
    );
    let raised = repo.commit(&[(HEADER, changed(7))]);
    green(
        &check(&repo, &["--base", &base]),
        &format!(
            "{HEADER} differs between the base {base} and the head {raised}\n\
             KESTRIKE_ABI_VERSION moves from 6 to 7\n"
        ),
    );
}

/// The number's line moves from below a condition's `#endif` to above it, and nothing else moves:
/// a C++ compiler still reads 6, and a C compiler reads no definition. The head is refused by
/// name. A check that takes the number's line out of the comparison reads the two headers alike
/// and passes.
#[test]
fn the_number_s_line_moved_under_a_condition_is_refused_at_the_head() {
    let (repo, _) = pinned("generation-place");
    let line = "#define KESTRIKE_ABI_VERSION 6\n";
    let closed = swapped(
        &header(6, ""),
        "(void);\n\n#endif\n",
        "(void);\n\n#ifdef __cplusplus\n}\n#endif\n\n#endif\n",
    );
    let below = format!("#ifdef __cplusplus\nextern \"C\" {{\n#endif\n{line}");
    let above = format!("#ifdef __cplusplus\nextern \"C\" {{\n{line}#endif\n");
    let base = repo.commit(&[(HEADER, swapped(&closed, line, &below))]);
    let head = repo.commit(&[(HEADER, swapped(&closed, line, &above))]);
    red(
        &check(&repo, &["--base", &base]),
        &format!(
            "{HEADER}: the head {head} cannot be read: its line defines KESTRIKE_ABI_VERSION \
             under a condition that is not the header's guard\n"
        ),
    );
}

/// The lines that name each of `paths` as no regular file of the `side`'s `commit`.
fn lacking(side: &str, commit: &str, paths: &[&str]) -> String {
    let line = |path: &&str| format!("{path}: the {side} {commit} holds no regular file there\n");
    paths.iter().map(line).collect()
}

/// Two commits that hold none of the three files are refused, and the report names each file at
/// each commit. A check that compares what two commits lack as equal passes them.
#[test]
fn pins_that_both_commits_lack_are_refused_at_each() {
    let repo = Repo::new("generation-absent");
    let base = repo.base.clone();
    let head = repo.commit(&[("crates/demo/src/lib.rs", "// One more line.\n")]);
    let all = [ROWS, HEADER, TABLE];
    red(
        &check(&repo, &["--base", &base]),
        &format!(
            "{}{}",
            lacking("base", &base, &all),
            lacking("head", &head, &all)
        ),
    );
}

/// Rows that are a directory at both commits, and rows that are a link at both commits while the
/// file the link names changes, are refused at each commit. A check that reads what Git answers
/// for the path as the rows' bytes reads nothing twice, or the link's own text twice, and passes.
#[test]
fn rows_that_are_a_directory_or_a_link_at_both_commits_are_refused() {
    let both = |base: &str, head: &str| {
        format!(
            "{}{}",
            lacking("base", base, &[ROWS]),
            lacking("head", head, &[ROWS])
        )
    };
    let (repo, _) = pinned("generation-directory");
    repo.git(&["rm", "-q", "--", ROWS]);
    let inside = format!("{ROWS}/rows");
    let base = repo.commit(&[(&inside, LAID.to_owned())]);
    let head = repo.commit(&[(&inside, untyped())]);
    red(&check(&repo, &["--base", &base]), &both(&base, &head));

    let (repo, _) = pinned("generation-link");
    repo.git(&["rm", "-q", "--", ROWS]);
    let link = repo.repo.join(ROWS);
    fs::create_dir_all(link.parent().expect("the rows stand in a directory"))
        .expect("the directory is made");
    symlink("layout.data", &link).expect("the link is made");
    repo.git(&["add", "--", ROWS]);
    let data = "crates/kestrike-c/tests/abi/layout.data";
    let base = repo.commit(&[(data, LAID.to_owned())]);
    let head = repo.commit(&[(data, untyped())]);
    red(&check(&repo, &["--base", &base]), &both(&base, &head));
}

/// Rows that the head lacks are refused though the number moves up, and so is a header that the
/// base lacks. A check that takes a file one commit lacks as a changed pin passes the first with
/// the number raised.
#[test]
fn a_pin_that_one_commit_lacks_is_refused_also_with_the_number_raised() {
    let (repo, base) = pinned("generation-lacks-head");
    repo.git(&["rm", "-q", "--", ROWS]);
    let head = repo.commit(&[(HEADER, header(7, ""))]);
    red(
        &check(&repo, &["--base", &base]),
        &lacking("head", &head, &[ROWS]),
    );

    let repo = Repo::new("generation-lacks-base");
    let base = repo.commit(&[(ROWS, LAID), (TABLE, TABLED)]);
    repo.commit(&[(HEADER, header(6, ""))]);
    red(
        &check(&repo, &["--base", &base]),
        &lacking("base", &base, &[HEADER]),
    );
}

/// Rows that open with a NUL byte at both commits are no text, and the report names them at
/// each. A check that takes a blob the reader of texts passes over as an empty file compares two
/// empty files and passes.
#[test]
fn rows_that_are_no_text_at_both_commits_are_refused_at_each() {
    let repo = Repo::new("generation-binary");
    let rows = format!("\0{LAID}");
    let base = repo.commit(&[
        (HEADER, header(6, "")),
        (ROWS, rows),
        (TABLE, TABLED.to_owned()),
    ]);
    let head = repo.commit(&[("crates/demo/src/lib.rs", "// One more line.\n")]);
    red(
        &check(&repo, &["--base", &base]),
        &format!(
            "{ROWS}: the base {base} holds no text there\n\
             {ROWS}: the head {head} holds no text there\n"
        ),
    );
}

/// A base whose header ends in a comment that nothing closes is refused, and the report names the
/// base. A check that reads the head's header alone for its form passes this pair.
#[test]
fn a_header_that_does_not_read_at_the_base_is_refused_with_the_side() {
    let (repo, _) = pinned("generation-unclosed-base");
    let unclosed = format!("{}/* A comment that nothing closes.\n", header(6, ""));
    let base = repo.commit(&[(HEADER, unclosed)]);
    repo.commit(&[(HEADER, header(6, ""))]);
    red(
        &check(&repo, &["--base", &base]),
        &format!(
            "{HEADER}: the base {base} cannot be read: the comment that line 22 opens is not \
             closed\n"
        ),
    );
}

/// A header and a table whose lines end in a carriage return and a line feed are refused by name,
/// with the first such line. A check that reads a carriage return as a blank reads each file as
/// it read it with line feeds alone, and passes.
#[test]
fn a_line_end_that_is_no_line_feed_is_refused_by_name_in_the_header_and_in_the_table() {
    for (label, path, text) in [
        ("generation-ends-header", HEADER, header(6, "")),
        ("generation-ends-table", TABLE, TABLED.to_owned()),
    ] {
        let (repo, base) = pinned(label);
        let head = repo.commit(&[(path, text.replace('\n', "\r\n"))]);
        red(
            &check(&repo, &["--base", &base]),
            &format!(
                "{path}: the head {head} cannot be read: line 1 holds a carriage return, and \
                 its line ends are line feeds alone\n"
            ),
        );
    }
}

/// The number is a whole number from 1 to 4294967295, the greatest the record's second word
/// holds. Zero at both commits is refused at each; 4294967302, which that word holds as 6, is
/// refused though a pin moved with it; and 4294967295 is read. A check that reads any run of
/// digits passes the first two.
#[test]
fn a_number_outside_one_to_the_greatest_of_32_bits_is_refused() {
    let outside = |number: u64| {
        format!(
            "cannot be read: its line defines KESTRIKE_ABI_VERSION as {number}, which is no \
             number from 1 to 4294967295\n"
        )
    };
    let repo = Repo::new("generation-zero");
    let files = |header: String| {
        [
            (HEADER, header),
            (ROWS, LAID.into()),
            (TABLE, TABLED.into()),
        ]
    };
    let base = repo.commit(&files(header(0, "")));
    let head = repo.commit(&[("crates/demo/src/lib.rs", "// One more line.\n")]);
    red(
        &check(&repo, &["--base", &base]),
        &format!(
            "{HEADER}: the base {base} {}{HEADER}: the head {head} {}",
            outside(0),
            outside(0)
        ),
    );

    let (repo, base) = pinned("generation-wide");
    let wide = 4_294_967_302;
    let head = repo.commit(&[(HEADER, header(wide, "#define KESTRIKE_PANICKED 2"))]);
    red(
        &check(&repo, &["--base", &base]),
        &format!("{HEADER}: the head {head} {}", outside(wide)),
    );
    let head = repo.commit(&[(HEADER, header(4_294_967_295, "#define KESTRIKE_PANICKED 2"))]);
    green(
        &check(&repo, &["--base", &base]),
        &format!(
            "{HEADER} differs between the base {base} and the head {head}\n\
             KESTRIKE_ABI_VERSION moves from 6 to 4294967295\n"
        ),
    );
}

/// A definition that joins the header in a commit, and that the work tree's file then leaves
/// again with no commit, is red: the verdict is on the two commits. A check that reads the head's
/// files from the work tree reads the base's header there and passes.
#[test]
fn a_changed_pin_put_back_in_the_work_tree_alone_is_still_red() {
    let (repo, base) = pinned("generation-work-tree");
    let head = repo.commit(&[(HEADER, header(6, "#define KESTRIKE_PANICKED 2"))]);
    repo.write(HEADER.as_bytes(), header(6, "").as_bytes());
    red(
        &check(&repo, &["--base", &base]),
        &format!(
            "{HEADER} differs between the base {base} and the head {head}; where its spacing \
             alone changed, put the spacing back\n\
             KESTRIKE_ABI_VERSION reads 6 at both\n"
        ),
    );
}

/// A base that names no commit gets status 2, no report and one line that names Git's command.
/// A check that takes a base it cannot resolve as no base ends this run with status 0 or 3.
#[test]
fn a_base_that_names_no_commit_gets_status_2_and_no_report() {
    let (repo, _) = pinned("generation-unresolved");
    let run = check(&repo, &["--base", "no-such-branch"]);
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(2), ""),
        "{}",
        run.stderr
    );
    let opens = "abi-generation: git rev-parse --verify --end-of-options no-such-branch";
    assert!(run.stderr.starts_with(opens), "{}", run.stderr);
    assert_eq!(run.stderr.lines().count(), 1, "{}", run.stderr);
}

/// The built tool's run under `args`, with `script` as the `git` it finds first.
fn check_under(repo: &Repo, script: &str, args: &[&str]) -> Run {
    let mut command: Command = repo.command(BINARY);
    command.arg(&repo.repo).arg(TOOL).args(args);
    stood(&mut command, repo, script);
    finished(spawn_with_input(&mut command, ""))
}

/// A definition joins the header with the number left, and a replace ref then names the base's
/// header for the head's. Under the repository's `core.useReplaceRefs=true`, a Git that is started
/// without the variable that turns replace refs off gives the replacement, and the check still
/// reads the header the head stores and is red. A check that sets the variable and not Git's own
/// setting for a read compares the base's header with itself and passes.
#[test]
fn a_git_that_follows_a_replace_ref_under_the_repository_s_setting_gives_the_stored_header() {
    let (repo, base) = pinned("generation-replaced");
    let head = repo.commit(&[(HEADER, header(6, "#define KESTRIKE_PANICKED 2"))]);
    let stored = repo.git(&["rev-parse", &format!("{head}:{HEADER}")]);
    let older = repo.git(&["rev-parse", &format!("{base}:{HEADER}")]);
    repo.git(&["update-ref", &format!("refs/replace/{stored}"), &older]);
    repo.git(&["config", "core.useReplaceRefs", "true"]);
    assert_eq!(
        repo.git(&["cat-file", "blob", &stored]),
        header(6, "").trim_end()
    );
    red(
        &check_under(&repo, REPLACING_GIT, &["--base", &base]),
        &format!(
            "{HEADER} differs between the base {base} and the head {head}; where its spacing \
             alone changed, put the spacing back\n\
             KESTRIKE_ABI_VERSION reads 6 at both\n"
        ),
    );
}

/// Two commits with no shared history, and a graft file that gives the head the base as its
/// parent: Git's own `merge-base` then names the base. The check reads the parents a commit
/// stores, finds no shared history and gives no verdict. A check that starts `merge-base` without
/// the setting that names no graft file judges the head against the base.
#[test]
fn a_graft_that_gives_the_head_another_parent_is_not_followed() {
    let (repo, base) = pinned("generation-graft");
    repo.git(&["checkout", "-q", "--orphan", "apart"]);
    let head = repo.commit(&[(ROWS, untyped())]);
    let grafts = repo.repo.join(".git/info/grafts");
    fs::create_dir_all(grafts.parent().expect("the file stands in a directory"))
        .expect("the directory is made");
    fs::write(&grafts, format!("{head} {base}\n")).expect("the graft is written");
    assert_eq!(repo.git(&["merge-base", &base, &head]), base);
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

/// A start with SIGCHLD ignored is refused in one line ahead of the first Git: the kernel would
/// reap each Git as it ends, and the tool could read no exit. The stand-in writes a line for each
/// start, and a run with the signal at its default writes some. A check that starts Git and then
/// fails its wait leaves a line there.
#[test]
fn a_start_with_sigchld_ignored_is_refused_ahead_of_the_first_git() {
    let (repo, base) = pinned("generation-sigchld");
    let starts = repo.temp.join("starts");
    let counting = format!(
        "#!/bin/sh\necho start >> '{}'\nPATH=$STAND_PATH\nexport PATH\nexec git \"$@\"\n",
        starts.display()
    );
    let mut command = repo.command("sh");
    command
        .args(["-c", "trap '' CHLD; exec \"$@\"", "sh", BINARY])
        .arg(&repo.repo)
        .args([TOOL, "--base", &base]);
    stood(&mut command, &repo, &counting);
    let run = finished(spawn_with_input(&mut command, ""));
    let sentence = "abi-generation: SIGCHLD is ignored, so the child's exit cannot be read\n";
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (Some(2), "", sentence)
    );
    assert!(!starts.exists(), "Git started under an ignored SIGCHLD");
    let run = check_under(&repo, &counting, &["--base", &base]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(starts.exists(), "the stand-in wrote no line for a start");
}

/// A pass whose report standard output does not take is no pass: status 120 and one line that
/// names the stream, over a full device, over a pipe whose reader has gone and with descriptor 1
/// closed at the start, which the Rust runtime opens on the null device ahead of the tool. A
/// report that a caller sends to the null device is delivered. A check that writes through a
/// stream that counts a closed descriptor's text as written ends the third run at status 0.
#[test]
fn a_report_that_standard_output_does_not_take_is_no_pass() {
    let (repo, base) = pinned("generation-streams");
    repo.commit(&[(HEADER, header(7, ""))]);
    let run = |stdout: Option<Stdio>| {
        let mut command = repo.command(BINARY);
        command
            .arg(&repo.repo)
            .args([TOOL, "--base", &base])
            .stdin(Stdio::null())
            .stderr(Stdio::piped());
        match stdout {
            Some(stdout) => {
                command.stdout(stdout);
            }
            // SAFETY: the hook runs in the child between `fork` and `exec` and calls `close`
            // alone, which is async-signal-safe.
            None => unsafe {
                command.pre_exec(|| match libc::close(1) {
                    0 => Ok(()),
                    _ => Err(io::Error::last_os_error()),
                });
            },
        }
        let output = command.output().expect("the tool starts");
        let said = String::from_utf8(output.stderr).expect("the line is UTF-8");
        (output.status.code(), said)
    };
    let device = |path: &str| {
        let opened = fs::OpenOptions::new().write(true).open(path);
        Stdio::from(opened.expect("the device opens"))
    };
    let pipe = io::pipe().expect("the pipe is made");
    let gone = unread(pipe, "generation-streams", UNREAD_WITHIN);
    let refused = [
        (
            Some(device("/dev/full")),
            "No space left on device (os error 28)",
        ),
        (Some(Stdio::from(gone)), "Broken pipe (os error 32)"),
        (None, "the stream stood closed at the start"),
    ];
    for (stdout, reason) in refused {
        let line = format!("abi-generation: standard output: {reason}\n");
        assert_eq!(run(stdout), (Some(120), line));
    }
    assert_eq!(run(Some(device("/dev/null"))), (Some(0), String::new()));
}

/// A `--base` with no value is refused with two lines on standard error, the usage line and the
/// refusal, and the help states both.
#[test]
fn a_base_with_no_value_is_refused_with_the_usage_line_and_the_refusal() {
    let (repo, _) = pinned("generation-bare");
    let usage = "usage: abi-generation [-h] [--base BASE]\n";
    let refusal = "abi-generation: error: argument --base: expected one argument\n";
    let run = check(&repo, &["--base"]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (Some(2), "", format!("{usage}{refusal}").as_str())
    );
    let help = check(&repo, &["-h"]);
    assert_eq!((help.code, help.stderr.as_str()), (Some(0), ""));
    assert!(help.stdout.starts_with(usage), "{}", help.stdout);
    let stated = "A command line that is refused gets two lines on standard error, the usage \
                  line and\nthe refusal, as a --base with no value does.";
    assert!(help.stdout.contains(stated), "{}", help.stdout);
}
