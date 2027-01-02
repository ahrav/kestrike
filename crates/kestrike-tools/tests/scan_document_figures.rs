//! Use invented figures in these test cases.

use std::process::Command;

use crate::pre_push_checks::push::{BINARY, Run, finished, spawn_with_input};
use crate::scan_research_artifacts::Repo;

const TOOL: &str = "scan-document-figures";

const PAGE: &str = "docs/page.md";

fn tool(repo: &Repo, args: &[&str]) -> Command {
    let mut command = repo.command(BINARY);
    command.arg(&repo.repo).arg(TOOL).args(args);
    command
}

fn scan(repo: &Repo, base: &str) -> Run {
    finished(spawn_with_input(&mut tool(repo, &["--base", base]), ""))
}

fn passes(repo: &Repo, base: &str, lines: &str) {
    passed(&scan(repo, base), lines);
}

fn passed(run: &Run, lines: &str) {
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (Some(0), lines, "")
    );
}

fn refuses(repo: &Repo, base: &str, lines: &str) -> String {
    refused(scan(repo, base), lines)
}

fn refused(run: Run, lines: &str) -> String {
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(1), lines),
        "{}",
        run.stderr
    );
    run.stderr
}

#[test]
fn an_added_reading_is_refused_at_the_line_where_it_begins_with_both_cures() {
    let repo = Repo::new("figures-added");
    let base = repo.commit(&[(PAGE, "The owner is alone.\n")]);
    repo.commit(&[
        (
            PAGE,
            "The owner is alone. The owner wrote 1,111,\n2,222 and 3,333 MB/s.\n",
        ),
        ("notes.md", "The owner wrote 1,111 MB/s.\n"),
    ]);
    let cure = refuses(
        &repo,
        &base,
        "refused figure docs/page.md:1: The owner wrote 1,111, 2,222 and 3,333 MB/s.\n",
    );
    for word in [
        "say what holds without it",
        "<!-- figures: bound -->",
        "<!-- figures: input -->",
        "<!-- figures: tool-time -->",
        "<!-- figures: fault-outcome -->",
        "<!-- figures: simulated MODULE::CASE -->",
        "simulated names the committed case that gives the figure again, digit for digit, at each start",
    ] {
        assert!(cure.contains(word), "{word}: {cure}");
    }
}

#[test]
fn a_reading_of_the_base_passes_where_it_moves_or_is_wrapped_anew_and_fails_with_a_figure_changed()
{
    let repo = Repo::new("figures-moved");
    let table =
        "The lookups took these times:\n\n| Objects | Time |\n| --- | --- |\n| 11 | 2.2 us |\n";
    let base = repo.commit(&[
        (PAGE, "One.\n\nThe pass took\n11 ms on the drive. Two.\n"),
        ("docs/table.md", table),
        ("AGENTS.md", "- The drive stood still for 22 ms.\n"),
    ]);
    let moved =
        "Two.\n\n- The pass took 11 ms\n  on the drive.\n\nThe drive stood\nstill for 22 ms.\n\n";
    repo.git(&["rm", "-q", "--", "docs/table.md"]);
    repo.commit(&[("docs/other.md", format!("{moved}{table}"))]);
    passes(&repo, &base, "");
    repo.commit(&[("docs/other.md", moved.replace("11 ms", "12 ms"))]);
    refuses(
        &repo,
        &base,
        "refused figure docs/other.md:3: The pass took 12 ms on the drive.\n",
    );
}

#[test]
fn each_sentence_and_row_a_mark_frees_is_listed_with_its_kind() {
    let repo = Repo::new("figures-marked");
    repo.commit(&[(
        PAGE,
        "<!-- figures: simulated host::a_case -->\nOn a simulated drive the longest upload waited 2.2 s. No \
         drive ran.\n\n<!-- figures: tool-time -->\n| Suite | Time read |\n| --- | --- |\n| all | \
         11 min |\n",
    )]);
    passes(
        &repo,
        &repo.base,
        "marked simulated docs/page.md:2: On a simulated drive the longest upload waited 2.2 s.\n\
         marked tool-time docs/page.md:7: | all | 11 min |\n",
    );
}

#[test]
fn a_figure_added_to_a_paragraph_marked_at_the_base_passes_by_that_mark_and_is_listed() {
    let repo = Repo::new("figures-paragraph");
    let held = "<!-- figures: fault-outcome -->\nThe crash lost 11 ms of writes.\n";
    let base = repo.commit(&[(PAGE, held)]);
    repo.commit(&[(PAGE, format!("{held}The drive took 22 ms.\n"))]);
    passes(
        &repo,
        &base,
        "marked fault-outcome docs/page.md:3: The drive took 22 ms.\n",
    );
}

#[test]
fn a_mark_of_an_unknown_word_is_refused_and_so_is_the_figure_behind_it() {
    let repo = Repo::new("figures-word");
    repo.commit(&[(PAGE, "<!-- figures: measured -->\nThe pass took 11 ms.\n")]);
    let cure = refuses(
        &repo,
        &repo.base,
        "refused mark docs/page.md:1: <!-- figures: measured -->\n\
         refused figure docs/page.md:2: The pass took 11 ms.\n",
    );
    assert!(cure.contains("write a mark as one of"), "{cure}");
}

#[test]
fn a_mark_in_another_place_and_a_fenced_block_with_no_end_are_refused_each_with_its_cure() {
    let repo = Repo::new("figures-place");
    let base = repo.commit(&[("docs/held.md", "~~~sh\nset -e\n")]);
    repo.commit(&[
        (
            PAGE,
            "- One.\n- <!-- figures: bound -->\n\n~~~text\nIt took\n11 ms.\n",
        ),
        ("docs/held.md", "Two.\n\n~~~sh\nset -e\n"),
    ]);
    let cure = refuses(
        &repo,
        &base,
        "refused mark docs/page.md:2: - <!-- figures: bound -->\nrefused fence docs/page.md:4: ~~~text\n",
    );
    for words in [
        "it stands alone on its line, with a blank line or the page's start above it, at most three columns in",
        "open each fenced block on a line of its own, and close it",
    ] {
        assert!(cure.contains(words), "{words}: {cure}");
    }
}

#[test]
fn a_placeholder_in_the_place_of_a_number_is_refused_under_a_mark_and_free_as_plain_words() {
    let repo = Repo::new("figures-held");
    let free =
        "The pass is short (measured, record held by the campaign). No page writes `[held]`.\n";
    let base = repo.commit(&[(PAGE, free)]);
    repo.commit(&[("docs/free.md", free.replace("short", "brief"))]);
    passes(&repo, &base, "");
    repo.commit(&[(
        "docs/held.md",
        "<!-- figures: bound -->\nPlan at most [held] PUTs a second.\n\n| Owners | Time |\n\
         | --- | --- |\n| 4 | [measured, record held by the campaign] ms |\n",
    )]);
    let cure = refuses(
        &repo,
        &base,
        "refused placeholder docs/held.md:2: Plan at most [held] PUTs a second.\n\
         refused placeholder docs/held.md:6: | 4 | [measured, record held by the campaign] ms |\n",
    );
    assert!(cure.contains("no mark frees them"), "{cure}");
}

#[test]
fn the_fork_and_not_the_base_s_own_tip_gives_the_free_text() {
    let repo = Repo::new("figures-fork");
    let fork = repo.commit(&[(PAGE, "One.\n")]);
    let ahead = repo.commit(&[("docs/ahead.md", "The pass took 11 ms.\n")]);
    repo.git(&["checkout", "-q", "--detach", &fork]);
    repo.commit(&[(PAGE, "Two.\n")]);
    passes(&repo, &ahead, "");
    repo.commit(&[(PAGE, "The pass took 11 ms.\n")]);
    refuses(
        &repo,
        &ahead,
        "refused figure docs/page.md:1: The pass took 11 ms.\n",
    );
    repo.git(&["checkout", "-q", "--detach", &ahead]);
    refuses(
        &repo,
        &fork,
        "refused figure docs/ahead.md:1: The pass took 11 ms.\n",
    );
}

#[test]
fn a_picture_is_listed_as_unread_and_a_page_with_a_nul_byte_is_refused() {
    let repo = Repo::new("figures-nul");
    let picture = b"\x89PNG\0It took 11 ms.\n";
    let base = repo.commit(&[("docs/chart.png", picture)]);
    passes(
        &repo,
        &repo.base,
        "unread docs/chart.png: it holds a NUL byte\n",
    );
    let page: Vec<u8> = "It took 11 ms.\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    repo.commit(&[(PAGE, page)]);
    for (base, picture) in [
        (&base, ""),
        (&repo.base, "unread docs/chart.png: it holds a NUL byte\n"),
    ] {
        let lines = format!("{picture}refused page docs/page.md: it holds a NUL byte\n");
        let cure = refuses(&repo, base, &lines);
        assert!(cure.contains("UTF-8"), "{cure}");
    }
}

#[test]
fn a_commit_on_the_way_is_judged_for_the_text_that_neither_its_parents_nor_the_ends_hold() {
    let repo = Repo::new("figures-at");
    let base = repo.commit(&[(PAGE, "The base took 11 ms.\n")]);
    let branch = |page: &str, text: &str| {
        repo.git(&["checkout", "-q", "--detach", &base]);
        repo.git(&["rm", "-q", "--", PAGE]);
        repo.commit(&[(page, text)])
    };
    let side = branch("docs/side.md", "The side took 22 ms.\n");
    branch("docs/first.md", "The first took 55 ms.\n");
    repo.git(&["merge", "-q", "--no-commit", &side]);
    let at = repo.commit(&[(
        "docs/other.md",
        "The base took 11 ms.\n\nThe side took 22 ms.\n\nThe first took 55 ms.\n\n\
         The tip took 33 ms.\n\nIt took 44 ms.\n",
    )]);
    let parents = repo.git(&["rev-list", "--max-count=1", "--parents", &at]);
    assert_eq!(parents.split_whitespace().count(), 3, "{parents}");
    repo.git(&[
        "rm",
        "-q",
        "--",
        "docs/other.md",
        "docs/side.md",
        "docs/first.md",
    ]);
    repo.commit(&[("docs/kept.md", "The tip took 33 ms.\n")]);
    let args = ["--base", &base, "--at", &at];
    let run = finished(spawn_with_input(&mut tool(&repo, &args), ""));
    let cure = refused(run, "refused figure docs/other.md:9: It took 44 ms.\n");
    assert!(cure.contains("rewrite the commit"), "{cure}");
}

#[test]
fn a_copy_that_no_scan_judges_frees_no_figure_of_a_commit_on_the_way() {
    let table = |head: &str| format!("| Case | {head} |\n| --- | --- |\n| GET | 11 |\n");
    for (parent, page, tip, line) in [
        (
            ("README.md", "The drive took 11 ms.\n".to_owned()),
            "The drive took 11 ms.\n".to_owned(),
            "One.\n".to_owned(),
            "1: The drive took 11 ms.",
        ),
        (
            ("docs/first.md", table("Workers")),
            table("Median (ms)"),
            "One.\n".to_owned(),
            "3: | GET | 11 |",
        ),
        (
            ("docs/first.md", "One.\n".to_owned()),
            table("Median (ms)"),
            table("Workers"),
            "3: | GET | 11 |",
        ),
        (
            ("docs/first.md", "One.\n".to_owned()),
            table("Median (ms)"),
            format!(
                "The test was given these inputs:\n\n<!-- figures: input -->\n{}",
                table("Workers")
            ),
            "3: | GET | 11 |",
        ),
    ] {
        let repo = Repo::new("figures-copy");
        repo.commit(&[parent]);
        let at = repo.commit(&[(PAGE, page)]);
        repo.commit(&[(PAGE, tip)]);
        let args = ["--base", &repo.base, "--at", &at];
        let run = finished(spawn_with_input(&mut tool(&repo, &args), ""));
        refused(run, &format!("refused figure docs/page.md:{line}\n"));
    }
}

#[test]
fn a_marked_figure_of_a_parent_frees_no_figure_that_has_lost_its_mark() {
    let table =
        "Times by operation:\n\nMARK| Operation | Median (ms) |\n| --- | --- |\n| GET | 11 |\n";
    for (text, line) in [
        (table, "7: | GET | 11 |"),
        ("MARKThe pass took 11 ms.\n", "3: The pass took 11 ms."),
    ] {
        let repo = Repo::new("figures-lost-mark");
        let inputs = text.replace("MARK", "<!-- figures: input -->\n");
        let parent = repo.commit(&[(PAGE, format!("## Inputs\n\n{inputs}"))]);
        let results = text.replace("MARK", "");
        let at = repo.commit(&[(PAGE, format!("## Drive results\n\n{results}"))]);
        repo.commit(&[(PAGE, "One.\n")]);
        let judged = |at: &str| {
            let args = ["--base", &repo.base, "--at", at];
            finished(spawn_with_input(&mut tool(&repo, &args), ""))
        };
        let run = judged(&parent);
        assert_eq!(run.code, Some(0), "premise: marked: {}", run.stdout);
        refused(judged(&at), &format!("refused figure {PAGE}:{line}\n"));
    }
}

#[test]
fn a_simulated_figure_of_a_parent_frees_the_same_figure_under_the_same_named_case_alone() {
    let text = |case: &str, head: &str| {
        format!("# {head}\n\n<!-- figures: simulated host::{case} -->\nThe pass took 11 ms.\n")
    };
    for (case, lines) in [
        ("first_case", ""),
        (
            "second_case",
            "marked simulated docs/page.md:4: The pass took 11 ms.\n",
        ),
    ] {
        let repo = Repo::new("figures-case");
        repo.commit(&[(PAGE, text("first_case", "One"))]);
        let at = repo.commit(&[(PAGE, text(case, "Two"))]);
        repo.commit(&[(PAGE, "One.\n")]);
        let args = ["--base", &repo.base, "--at", &at];
        passed(
            &finished(spawn_with_input(&mut tool(&repo, &args), "")),
            lines,
        );
    }
}

#[test]
fn a_mark_that_a_later_commit_adds_to_the_same_table_or_sentence_frees_the_figure() {
    let table =
        "The lookups took these times:\n\nMARK| Case | Time |\n| --- | --- |\n| GET | 11 ms |\n";
    for text in [table, "MARKThe pass took 11 ms.\n"] {
        let repo = Repo::new("figures-later-mark");
        let at = repo.commit(&[(PAGE, text.replace("MARK", ""))]);
        repo.commit(&[(PAGE, text.replace("MARK", "<!-- figures: input -->\n"))]);
        let args = ["--base", &repo.base, "--at", &at];
        passed(&finished(spawn_with_input(&mut tool(&repo, &args), "")), "");
    }
}

#[test]
fn with_no_base_no_text_is_free() {
    let repo = Repo::new("figures-baseless");
    repo.commit(&[(PAGE, "The pass took 11 ms.\n")]);
    repo.commit(&[("docs/next.md", "One.\n")]);
    let run = finished(spawn_with_input(&mut tool(&repo, &[]), ""));
    refused(run, "refused figure docs/page.md:1: The pass took 11 ms.\n");
    repo.git(&["rm", "-q", "--", PAGE]);
    repo.commit(&[("docs/next.md", "Two.\n")]);
    passed(&finished(spawn_with_input(&mut tool(&repo, &[]), "")), "");
}

#[test]
fn a_range_with_no_verdict_exits_2_with_one_line() {
    let repo = Repo::new("figures-none");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let run = scan(&repo, "absent");
    assert_eq!((run.code, run.stdout.as_str()), (Some(2), ""));
    assert!(
        run.stderr.starts_with("scan-document-figures: git ") && run.stderr.lines().count() == 1,
        "{}",
        run.stderr
    );
    repo.git(&["checkout", "-q", "--orphan", "other"]);
    repo.commit(&[(PAGE, "The pass took 11 ms.\n")]);
    let run = scan(&repo, &head);
    assert_eq!((run.code, run.stdout.as_str()), (Some(2), ""));
    assert!(
        run.stderr.ends_with(" share no history\n"),
        "{}",
        run.stderr
    );
    let run = finished(spawn_with_input(&mut tool(&repo, &["--base"]), ""));
    assert_eq!((run.code, run.stdout.as_str()), (Some(2), ""));
    assert!(run.stderr.starts_with("usage: "), "{}", run.stderr);
}
