//! The step that refuses a push for a row of a workload file that the pushed range left off its file. Each
//! case reads every line that the step prints.

use super::push::{Fixture, ZERO};
use super::sent::tracks_an_unrelated_root;

const EBS: &str = "verification/measurement/targets/workload-ebs.json";
const IO2: &str = "verification/measurement/targets/workload-io2.json";
const TABLE: &str = "verification/measurement/targets/later-digests.tsv";

const A: &str = "src/a.rs";
const B: &str = "src/b.rs";

/// Three texts of a listed file, each with the SHA-256 that the program `sha256sum` prints for it.
const ONE: Body = Body(
    "1\n",
    "4355a46b19d348dc2f57c046f8ef63d4538ebb936000f3c9ee954a27460dd865",
);
const TWO: Body = Body(
    "2\n",
    "53c234e5e8472b6ac51c1ae1cab3fe06fad053beb8ebfd8977b010655bfdd3c3",
);
const THREE: Body = Body(
    "3\n",
    "1121cfccd5913f0a63fec40a6ffd44ea64f9dc135c66634ba001d10bcf4302a2",
);

#[derive(Clone, Copy)]
struct Body(&'static str, &'static str);

const REMEDY: &str = "pre-push: record the row in the same change where the kind's entry lets a row be recorded anew; where a seal holds the list, leave the list and state the file's new digest in `later-digests.tsv` in the same change";

const NO_RECORD: &str = "no record, and off in the same way at BASE";

fn list(rows: &[(&str, Body)]) -> String {
    let rows: Vec<String> = rows
        .iter()
        .map(|(path, body)| format!(r#"{{"path": "{path}", "sha256": "{}"}}"#, body.1))
        .collect();
    format!(r#"{{"kind": "x", "inputs": [{}]}}"#, rows.join(", "))
}

fn line(path: &str, body: Body) -> String {
    format!("{path}\t{}\n", body.1)
}

fn off(list: &str, path: &str, held: Body, stated: Body) -> String {
    let (held, stated) = (held.1, stated.1);
    format!("{list}: {path}: the file holds {held}, and the row states {stated}")
}

fn told(said: &str, end: &str) -> String {
    format!("pre-push: TIP: {said}: {end}")
}

fn changed(path: &str, end: &str) -> String {
    format!("pre-push: TIP: {path} changed in the range: {end}")
}

fn failed(said: &str) -> String {
    format!("pre-push: failed: {said}")
}

/// `pushed` pushes `tip` over `base` and returns the exit code and each line that names a list, a listed file
/// or the remedy, with `TIP` and `BASE` in the place of the two ids.
fn pushed(fx: &Fixture, tip: &str, base: &str) -> (Option<i32>, Vec<String>) {
    let run = fx.push(&[(tip, base)]);
    let ours = |line: &&str| {
        ["verification/measurement/", "src/", "later-digests"]
            .iter()
            .any(|word| line.contains(word))
    };
    let named = |line: &str| line.replace(&tip[..12], "TIP").replace(&base[..12], "BASE");
    let lines = run.stderr.lines().filter(ours).map(named).collect();
    (run.code, lines)
}

fn without(fx: &Fixture, path: &str, files: &[(&str, &str)]) -> String {
    fx.git(&["rm", "-q", "--", path]);
    fx.commit(files)
}

/// A base whose list states both files as they are.
fn sound(fx: &Fixture) -> String {
    let rows = list(&[(A, ONE), (B, ONE)]);
    fx.commit(&[(A, ONE.0), (B, ONE.0), (EBS, &rows)])
}

/// A base that holds `A` off its row, and a tip that changes `B` and its row.
fn drifted(fx: &Fixture) -> (String, String) {
    let rows = list(&[(A, ONE), (B, ONE)]);
    let base = fx.commit(&[(A, TWO.0), (B, ONE.0), (EBS, &rows)]);
    let rows = list(&[(A, ONE), (B, TWO)]);
    (base, fx.commit(&[(B, TWO.0), (EBS, &rows)]))
}

#[test]
fn a_row_off_in_the_same_way_at_the_base_passes_and_is_listed_with_no_record() {
    let fx = Fixture::new();
    let (base, tip) = drifted(&fx);
    let lines = vec![
        told(&off(EBS, A, TWO, ONE), NO_RECORD),
        changed(B, "stated in its rows"),
    ];
    assert_eq!(pushed(&fx, &tip, &base), (Some(0), lines));
}

#[test]
fn a_changed_file_whose_row_stays_is_refused_and_one_recorded_anew_passes() {
    let fx = Fixture::new();
    let base = sound(&fx);
    let left = fx.commit(&[(A, TWO.0)]);
    let lines = vec![
        told(&off(EBS, A, TWO, ONE), "refused"),
        changed(A, "off its row, and no line states it"),
        failed(&off(EBS, A, TWO, ONE)),
        REMEDY.to_owned(),
        line(A, TWO).trim_end().to_owned(),
    ];
    assert_eq!(pushed(&fx, &left, &base), (Some(1), lines));
    let recorded = fx.commit(&[(EBS, &list(&[(A, TWO), (B, ONE)]))]);
    let lines = vec![changed(A, "stated in its rows")];
    assert_eq!(pushed(&fx, &recorded, &base), (Some(0), lines));
}

#[test]
fn a_row_off_at_the_base_in_another_way_is_refused() {
    let fx = Fixture::new();
    let (base, _) = drifted(&fx);
    fx.git(&["checkout", "-q", "--detach", &base]);
    let tip = fx.commit(&[(A, THREE.0)]);
    let (code, lines) = pushed(&fx, &tip, &base);
    assert_eq!(code, Some(1), "{lines:?}");
    assert!(
        lines.contains(&failed(&off(EBS, A, THREE, ONE))),
        "{lines:?}"
    );
}

#[test]
fn a_range_that_changes_nothing_listed_prints_nothing_over_a_row_that_is_off() {
    let fx = Fixture::new();
    let (base, _) = drifted(&fx);
    fx.git(&["checkout", "-q", "--detach", &base]);
    let tip = fx.commit(&[("crates/plain.rs", "edited\n")]);
    assert_eq!(pushed(&fx, &tip, &base), (Some(0), Vec::new()));
}

/// The landing on `main` left the row off, and the branch merges it. A clone with no `origin/main` reads the
/// range's base alone, where the row held.
#[test]
fn a_row_that_a_merged_main_left_off_passes_by_the_merge_base_alone() {
    let fx = Fixture::new();
    let common = sound(&fx);
    let main = fx.commit(&[(A, TWO.0)]);
    fx.git(&["checkout", "-q", "--detach", &common]);
    let base = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["merge", "-q", "--no-edit", &main]);
    let tip = fx.git(&["rev-parse", "HEAD"]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &main]);
    let by = format!("no record, and off in the same way at {}", &main[..12]);
    let end = changed(A, "off its row, and no line states it");
    let lines = vec![told(&off(EBS, A, TWO, ONE), &by), end];
    assert_eq!(pushed(&fx, &tip, &base), (Some(0), lines));
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    let (code, lines) = pushed(&fx, &tip, &base);
    assert_eq!(code, Some(1), "{lines:?}");
    assert!(lines.contains(&failed(&off(EBS, A, TWO, ONE))), "{lines:?}");
}

/// A new ref is read from its merge base with `origin/main`. With no such base each row that is off needs a
/// line, and no file counts as changed.
#[test]
fn a_new_ref_is_read_from_main_and_one_with_no_base_needs_a_line_for_each_row() {
    let fx = Fixture::new();
    let (main, tip) = drifted(&fx);
    fx.git(&["update-ref", "refs/remotes/origin/main", &main]);
    assert_eq!(pushed(&fx, &tip, ZERO).0, Some(0));
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| fx.git(args));
    let said = off(EBS, A, TWO, ONE);
    let (code, lines) = pushed(&fx, &tip, ZERO);
    assert_eq!(code, Some(1), "{lines:?}");
    assert_eq!(lines[..2], [told(&said, "refused"), failed(&said)]);
    let stated = fx.commit(&[(TABLE, &line(A, TWO))]);
    let lines = vec![told(&said, "later-digests.tsv states it")];
    assert_eq!(pushed(&fx, &stated, ZERO), (Some(0), lines));
}

#[test]
fn an_absent_listed_file_is_refused_with_no_line_to_lay_and_passes_where_the_base_lacks_it() {
    let fx = Fixture::new();
    let base = sound(&fx);
    let gone = without(&fx, A, &[("crates/plain.rs", "edited\n")]);
    let said = format!("{EBS}: {A}: no file stands at the path");
    let lines = vec![
        told(&said, "refused"),
        changed(A, "off its row, and no line states it"),
        failed(&said),
        REMEDY.to_owned(),
        format!("pre-push: no line can state {A}, which is absent"),
    ];
    assert_eq!(pushed(&fx, &gone, &base), (Some(1), lines));
    let tip = fx.commit(&[(B, TWO.0), (EBS, &list(&[(A, ONE), (B, TWO)]))]);
    let lines = vec![told(&said, NO_RECORD), changed(B, "stated in its rows")];
    assert_eq!(pushed(&fx, &tip, &gone), (Some(0), lines));
}

/// The second tip changes nothing listed over a base with the same fault. The repair's base lets no row pass.
#[test]
fn a_workload_file_that_does_not_read_ends_the_push_with_a_status_of_its_own() {
    let fx = Fixture::new();
    let base = sound(&fx);
    let broken = fx.commit(&[(EBS, "[]"), (A, TWO.0)]);
    let next = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let why = format!("{EBS}: the workload file holds no JSON object");
    for (tip, base, aside) in [
        (&broken, &base, ""),
        (
            &next,
            &broken,
            "; the range did not turn this file, which BASE holds with the same fault",
        ),
    ] {
        let lines = vec![format!("pre-push: TIP: {why}{aside}")];
        assert_eq!(pushed(&fx, tip, base), (Some(3), lines));
    }
    let repaired = fx.commit(&[(EBS, &list(&[(A, ONE), (B, ONE)]))]);
    let (code, lines) = pushed(&fx, &repaired, &next);
    assert_eq!(code, Some(1), "{lines:?}");
    let note = format!("pre-push: TIP: no row passes by BASE: {why}");
    assert_eq!(lines[..2], [note, told(&off(EBS, A, TWO, ONE), "refused")]);
}

#[test]
fn a_link_at_a_listed_path_ends_the_push_with_the_same_status() {
    let fx = Fixture::new();
    let base = sound(&fx);
    let tip = fx.link(A, "b.rs");
    let (code, lines) = pushed(&fx, &tip, &base);
    let why = format!("pre-push: TIP: {A}: the commit holds no regular file at the path");
    assert_eq!((code, lines.last()), (Some(3), Some(&why)));
}

/// Two lists name one file: the first records it anew and the second stands. One line states it for both.
#[test]
fn a_file_that_moved_behind_a_list_passes_by_its_line_in_the_table_alone() {
    let fx = Fixture::new();
    let rows = list(&[(A, ONE)]);
    let base = fx.commit(&[(A, ONE.0), (EBS, &rows), (IO2, &rows)]);
    let both = fx.commit(&[(A, TWO.0)]);
    let (code, lines) = pushed(&fx, &both, &base);
    assert_eq!(code, Some(1), "{lines:?}");
    let wanted = [
        failed(&off(EBS, A, TWO, ONE)),
        failed(&off(IO2, A, TWO, ONE)),
        REMEDY.to_owned(),
        line(A, TWO).trim_end().to_owned(),
    ];
    assert_eq!(lines[3..], wanted);
    let said = off(IO2, A, TWO, ONE);
    let wrong = fx.commit(&[(EBS, &list(&[(A, TWO)])), (TABLE, &line(A, THREE))]);
    let (code, lines) = pushed(&fx, &wrong, &base);
    assert_eq!(code, Some(1), "{lines:?}");
    let wanted = [
        failed(&off(TABLE, A, TWO, THREE)),
        failed(&said),
        REMEDY.to_owned(),
        line(A, TWO).trim_end().to_owned(),
    ];
    assert_eq!(lines[3..], wanted);
    let tip = fx.commit(&[(TABLE, &line(A, TWO))]);
    let lines = vec![
        told(&said, "later-digests.tsv states it"),
        changed(A, "stated in later-digests.tsv"),
    ];
    assert_eq!(pushed(&fx, &tip, &base), (Some(0), lines));
}

#[test]
fn a_file_back_at_its_row_is_refused_with_its_line_left_and_passes_with_it_gone() {
    let fx = Fixture::new();
    let (rows, lines) = (list(&[(A, ONE), (B, ONE)]), line(A, TWO) + &line(B, TWO));
    let base = fx.commit(&[(A, TWO.0), (B, TWO.0), (EBS, &rows), (TABLE, &lines)]);
    let left = fx.commit(&[(A, ONE.0)]);
    let (code, lines) = pushed(&fx, &left, &base);
    assert_eq!(code, Some(1), "{lines:?}");
    let wanted = [
        changed(A, "back at its rows, with its line left"),
        failed(&off(TABLE, A, ONE, TWO)),
        REMEDY.to_owned(),
        format!("pre-push: each row of {A} states its digest, so take its line out"),
    ];
    assert_eq!(lines[2..], wanted);
    let gone = fx.commit(&[(TABLE, &line(B, TWO))]);
    let lines = vec![
        told(&off(EBS, B, TWO, ONE), "later-digests.tsv states it"),
        changed(A, "back at its rows, with its line gone"),
    ];
    assert_eq!(pushed(&fx, &gone, &base), (Some(0), lines));
}

/// The merged `main` holds the row off in the same way with no line, and the line is still the range's to
/// keep.
#[test]
fn a_line_taken_out_while_its_file_is_off_its_row_is_refused_and_is_its_own_cure() {
    let fx = Fixture::new();
    let common = sound(&fx);
    let main = fx.commit(&[(A, TWO.0)]);
    fx.git(&["checkout", "-q", "--detach", &common]);
    let base = fx.commit(&[(A, TWO.0), (TABLE, &line(A, TWO))]);
    let gone = fx.commit(&[(TABLE, "")]);
    let said = off(EBS, A, TWO, ONE);
    let lines = vec![
        told(&said, "refused, since its line at BASE is gone"),
        failed(&said),
        REMEDY.to_owned(),
        line(A, TWO).trim_end().to_owned(),
    ];
    assert_eq!(pushed(&fx, &gone, &base), (Some(1), lines.clone()));
    fx.git(&["merge", "-q", "--no-edit", &main]);
    let merged = fx.git(&["rev-parse", "HEAD"]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &main]);
    assert_eq!(pushed(&fx, &merged, &base), (Some(1), lines));
}

#[test]
fn a_file_off_its_row_with_no_line_passes_back_at_its_row_and_is_printed() {
    let fx = Fixture::new();
    let (base, _) = drifted(&fx);
    fx.git(&["checkout", "-q", "--detach", &base]);
    let tip = fx.commit(&[(A, ONE.0)]);
    let lines = vec![changed(A, "back at its rows")];
    assert_eq!(pushed(&fx, &tip, &base), (Some(0), lines));
}

#[test]
fn a_changed_file_whose_row_leaves_its_list_is_printed() {
    let fx = Fixture::new();
    let base = sound(&fx);
    let tip = fx.commit(&[(A, TWO.0), (EBS, &list(&[(B, ONE)]))]);
    let lines = vec![changed(A, "named by no workload file any more")];
    assert_eq!(pushed(&fx, &tip, &base), (Some(0), lines));
}

#[test]
fn a_line_off_its_file_passes_where_the_base_holds_it_off_in_the_same_way() {
    let fx = Fixture::new();
    let (_, held) = drifted(&fx);
    let base = fx.commit(&[(TABLE, &line(A, THREE))]);
    assert_eq!(pushed(&fx, &base, &held).0, Some(1));
    let tip = fx.commit(&[(B, ONE.0), (EBS, &list(&[(A, ONE), (B, ONE)]))]);
    let lines = vec![
        told(&off(TABLE, A, TWO, THREE), NO_RECORD),
        told(&off(EBS, A, TWO, ONE), NO_RECORD),
        changed(B, "stated in its rows"),
    ];
    assert_eq!(pushed(&fx, &tip, &base), (Some(0), lines));
}

#[test]
fn a_table_that_does_not_read_ends_the_push_with_a_status_of_its_own() {
    let fx = Fixture::new();
    let (_, base) = drifted(&fx);
    let (a, b) = (line(A, TWO), line(B, TWO));
    let upper = a.to_uppercase();
    for (table, why) in [
        (format!("{a}{a}"), "line 2: a second line for \"src/a.rs\""),
        (
            format!("{b}{a}"),
            "line 2: \"src/a.rs\" is out of the order of the paths",
        ),
        (line("src/c.rs", TWO), "no workload file names src/c.rs"),
        (
            a.replace('\t', " "),
            "line 1: no tab stands between a path and a SHA-256",
        ),
        (upper, "line 1: sha256 "),
    ] {
        let tip = fx.commit(&[(TABLE, &table)]);
        let (code, lines) = pushed(&fx, &tip, &base);
        assert_eq!((code, lines.len()), (Some(3), 1), "{lines:?}");
        let opening = format!("pre-push: TIP: {TABLE}: {why}");
        assert!(lines[0].starts_with(&opening), "{lines:?}");
    }
}
