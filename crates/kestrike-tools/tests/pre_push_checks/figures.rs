//! Use invented figures in these test cases.

use super::push::{Fixture, Run, ZERO};
use super::sent::tracks_an_unrelated_root;

const PAGE: &str = "docs/page.md";

const READING: &str = "The pass took 11 ms.\n";

fn announced(head: &str, base: &str) -> String {
    format!(
        "pre-push: {}: tool.sh scan-document-figures --base {}\n",
        &head[..12],
        &base[..12]
    )
}

fn starts(run: &Run) -> usize {
    run.stderr
        .matches(": tool.sh scan-document-figures")
        .count()
}

#[test]
fn an_added_reading_fails_the_push_and_names_the_command_that_repeats_the_scan() {
    let fx = Fixture::new();
    let head = fx.commit(&[(PAGE, READING)]);
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let lines = format!(
        "{}refused figure docs/page.md:1: The pass took 11 ms.\n",
        announced(&head, &fx.base)
    );
    assert!(run.stderr.contains(&lines), "{}", run.stderr);
    let failure = format!(
        "pre-push: failed: scripts/tool.sh scan-document-figures --base {} --head {head}\n",
        fx.base
    );
    assert!(run.stderr.ends_with(&failure), "{}", run.stderr);
    assert_eq!(run.stderr.matches("failed: ").count(), 1, "{}", run.stderr);
}

#[test]
fn a_marked_figure_passes_the_push_and_its_line_is_printed() {
    let fx = Fixture::new();
    let head = fx.commit(&[(
        PAGE,
        "<!-- figures: tool-time -->\nThe suite took 11 min.\n",
    )]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(
        run.stderr
            .contains("marked tool-time docs/page.md:2: The suite took 11 min.\n"),
        "{}",
        run.stderr
    );
}

#[test]
fn a_push_that_changes_no_page_starts_no_scan() {
    let fx = Fixture::new();
    let held = fx.commit(&[(PAGE, READING)]);
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!((run.code, starts(&run)), (Some(0), 0), "{}", run.stderr);
}

#[test]
fn a_page_that_a_merge_of_main_brings_is_not_judged_and_an_earlier_push_s_page_is() {
    let fx = Fixture::new();
    let main = fx.commit(&[("docs/main.md", READING)]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let held = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["merge", "-q", "--no-edit", &main]);
    let merged = fx.git(&["rev-parse", "HEAD"]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &main]);
    let run = fx.push(&[(&merged, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(
        run.stderr.contains(&announced(&merged, &main)),
        "{}",
        run.stderr
    );
    let earlier = fx.commit(&[(PAGE, "The drive took 22 ms.\n")]);
    let head = fx.commit(&[("docs/next.md", "One.\n")]);
    let run = fx.push(&[(&head, &earlier)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr.contains("refused figure docs/page.md:1: "),
        "{}",
        run.stderr
    );
}

#[test]
fn a_reading_that_a_later_commit_of_the_push_takes_out_fails_it_at_its_commit_alone() {
    let fx = Fixture::new();
    let first = fx.commit(&[("docs/first.md", "One.\n")]);
    let added = fx.commit(&[(PAGE, READING)]);
    let code = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["rm", "-q", "--", PAGE]);
    let gone = fx.commit(&[("docs/first.md", "Two.\n")]);
    fx.git(&["rm", "-q", "--", "docs/first.md"]);
    let head = fx.commit(&[("crates/plain.rs", "edited again\n")]);
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let line = "refused figure docs/page.md:1: The pass took 11 ms.\n";
    assert_eq!(run.stderr.matches(line).count(), 1, "{}", run.stderr);
    let failure = format!(
        "pre-push: failed: scripts/tool.sh scan-document-figures --base {} --head {head} --at {added}\n",
        fx.base
    );
    assert!(run.stderr.ends_with(&failure), "{}", run.stderr);
    assert_eq!(starts(&run), 3, "{}", run.stderr);
    for (commit, scanned) in [(&first, true), (&gone, true), (&code, false)] {
        let start = format!("pre-push: {}: tool.sh scan-document-figures", &commit[..12]);
        assert_eq!(run.stderr.contains(&start), scanned, "{}", run.stderr);
    }
    let run = fx.push(&[(&head, &code)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
}

#[test]
fn a_listing_that_git_ends_with_an_error_line_and_exit_0_fails_the_push() {
    let fx = Fixture::new();
    fx.commit(&[(PAGE, READING)]);
    fx.git(&["rm", "-q", "--", PAGE]);
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    for command in ["diff", "rev-list"] {
        fx.wrap_git_around(&format!(
            "case \" $* \" in *\" {command} \"*\" -- :(top)docs \"*) echo 'error: unable to read' >&2; exit 0;; esac"
        ));
        let run = fx.push(&[(&head, ZERO)]);
        assert_eq!(run.code, Some(2), "{command}: {}", run.stderr);
        assert!(
            run.stderr.contains("error: unable to read"),
            "{command}: {}",
            run.stderr
        );
    }
}

#[test]
fn two_lines_of_one_tip_with_one_fork_scan_its_pages_once() {
    let fx = Fixture::new();
    let held = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let head = fx.commit(&[(PAGE, "One.\n")]);
    let run = fx.push(&[(&head, &held), (&head, &fx.base)]);
    assert_eq!((run.code, starts(&run)), (Some(0), 1), "{}", run.stderr);
}

/// Both tips send the commit that adds the sentence, and both take its page out again. The first tip merged the
/// commit of main that holds the same sentence, so it is free there; the second did not.
#[test]
fn a_commit_that_two_lines_send_is_judged_against_the_fork_of_each() {
    let fx = Fixture::new();
    let main = fx.commit(&[("docs/main.md", READING)]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let added = fx.commit(&[(PAGE, READING)]);
    fx.git(&["merge", "-q", "--no-edit", &main]);
    fx.git(&["rm", "-q", "--", PAGE]);
    let first = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["checkout", "-q", "--detach", &added]);
    fx.git(&["rm", "-q", "--", PAGE]);
    let second = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &main]);
    let run = fx.push(&[(&first, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    for lines in [
        [(first.as_str(), ZERO), (&second, ZERO)],
        [(&second, ZERO), (&first, ZERO)],
    ] {
        let run = fx.push(&lines);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        let failure = format!("--base {} --head {second} --at {added}\n", fx.base);
        assert!(run.stderr.ends_with(&failure), "{}", run.stderr);
        assert_eq!(run.stderr.matches("failed: ").count(), 1, "{}", run.stderr);
    }
}

#[test]
fn a_clone_without_the_main_ref_compares_with_the_remote_commit_or_with_no_text() {
    let fx = Fixture::new();
    let held = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let head = fx.commit(&[(PAGE, READING)]);
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr.contains(&announced(&head, &held)),
        "{}",
        run.stderr
    );
    fx.git(&["branch", "refs/remotes/origin/main", &head]);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr.contains(&announced(&head, &held)),
        "{}",
        run.stderr
    );
    fx.git(&["branch", "-D", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| fx.git(args));
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let lines = format!(
        "pre-push: {}: tool.sh scan-document-figures\nrefused figure docs/page.md:1: The pass took 11 ms.\n",
        &head[..12]
    );
    assert!(run.stderr.contains(&lines), "{}", run.stderr);
    let failure = format!("failed: scripts/tool.sh scan-document-figures --head {head}\n");
    assert!(run.stderr.contains(&failure), "{}", run.stderr);
}

#[test]
fn a_pushed_root_is_judged_whole() {
    let fx = Fixture::new();
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    fx.git(&["checkout", "-q", "--orphan", "other"]);
    let root = fx.commit(&[(PAGE, READING)]);
    let run = fx.push(&[(&root, ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(starts(&run), 1, "{}", run.stderr);
    assert!(
        run.stderr.contains("refused figure docs/page.md:1: "),
        "{}",
        run.stderr
    );
}
