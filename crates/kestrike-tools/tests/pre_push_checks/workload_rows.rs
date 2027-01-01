//! The step that holds the rows of the workload files to their files, started through the tool over made
//! repositories. Each case states the ranges it pushes, every line of both output streams, and the wrong
//! step that it rejects. An expected digest is that of the text the case wrote.

use std::collections::HashSet;

use kestrike_tools::python::hexdigest;

use super::push::Fixture;

const ONE: &str = "verification/measurement/targets/workload-one.json";
const TWO: &str = "verification/measurement/targets/workload-two.json";
const MAIN: &str = "refs/remotes/origin/main";
const RECORDING: &str = "pre-push: record the row in the same change where the kind's entry lets a row \
                         be recorded anew; a kind whose inputs a seal holds takes a change of a listed \
                         file only between two seals";

/// A workload file whose rows state, for each path, the digest of the text beside it.
fn workload(rows: &[(&str, &str)]) -> String {
    let rows: Vec<String> = (rows.iter())
        .map(|(path, text)| {
            let digest = hexdigest(text.as_bytes());
            format!(r#"{{"path": "{path}", "sha256": "{digest}"}}"#)
        })
        .collect();
    format!(r#"{{"kind": "made", "inputs": [{}]}}"#, rows.join(", "))
}

/// The tool's line for the row of `path` in `workload` that states `stated` over a file of `found`.
fn row(workload: &str, path: &str, found: &str, stated: &str) -> String {
    format!(
        "{workload}: {path}: the file holds {}, and the row states {}",
        hexdigest(found.as_bytes()),
        hexdigest(stated.as_bytes())
    )
}

fn held(tip: &str, row: &str) -> String {
    format!("pre-push: {}: stale at a base too: {row}", &tip[..12])
}

fn failed(failure: &str) -> String {
    format!("pre-push: failed: {failure}")
}

/// `says` pushes `ranges`, each a tip, its base and the step's lines on that range, and holds the run to
/// its exit code and to both output streams, whole. Standard output is empty. Standard error holds for
/// each range the line of the weakened-test scan and then the step's lines, behind the ranges one line for
/// each commit that the push sends, as Git lists them, and then `end`.
#[track_caller]
fn says(fx: &Fixture, ranges: &[(&str, &str, &[String])], code: i32, end: &[String]) {
    let (mut expected, mut sent) = (Vec::new(), Vec::new());
    for (tip, base, lines) in ranges {
        expected.push(format!(
            "pre-push: {}: tool.sh scan-weakened-tests --base {}",
            &tip[..12],
            &base[..12]
        ));
        expected.extend_from_slice(lines);
        let listed = fx.git(&["rev-list", tip, "--not", base, MAIN]);
        sent.extend(listed.lines().map(str::to_owned));
    }
    let mut seen = HashSet::new();
    sent.retain(|commit| seen.insert(commit.clone()));
    expected.extend(sent.iter().map(|commit| {
        let commit = &commit[..12];
        format!("pre-push: {commit}: tool.sh scan-research-artifacts")
    }));
    expected.extend_from_slice(end);
    let pairs: Vec<_> = ranges.iter().map(|(tip, base, _)| (*tip, *base)).collect();
    let run = fx.push(&pairs);
    let said: Vec<&str> = run.stderr.lines().collect();
    assert_eq!(said, expected);
    assert_eq!((run.stdout.as_str(), run.code), ("", Some(code)));
}

/// `reads` is [`says`] for a push of one range on which the step prints no line, behind a Git that logs
/// its commands. The log shows that the step ran: it holds the read of the bytes of `path` at the tip.
#[track_caller]
fn reads(fx: &Fixture, tip: &str, base: &str, path: &str) {
    let blob = fx.git(&["rev-parse", &format!("{tip}:{path}")]);
    fx.wrap_git_around(r#"printf '%s\n' "$*" >> "$STUB_LOG.git""#);
    says(fx, &[(tip, base, &[])], 0, &[]);
    let read = format!("-c core.useReplaceRefs=false cat-file blob {blob}");
    assert!(fx.lines(".git").contains(&read), "{:?}", fx.lines(".git"));
}

/// `merged` commits `files` above `fork` and takes `main` in by a merge with `words`. It returns that
/// commit, the branch's tip ahead of the merge, and the merge.
fn merged(
    fx: &Fixture,
    fork: &str,
    files: &[(&str, &str)],
    main: &str,
    words: &[&str],
) -> (String, String) {
    fx.git(&["checkout", "-q", "--detach", fork]);
    let base = fx.commit(files);
    fx.git(&[&["merge", "-q", "--no-edit"][..], words, &[main]].concat());
    (base, fx.git(&["rev-parse", "HEAD"]))
}

/// Rejects a step that refuses each stale row of the tip.
#[test]
fn a_row_that_was_stale_at_the_base_is_listed_and_passes() {
    let fx = Fixture::checking();
    let stale = workload(&[("a.rs", "a0"), ("b.rs", "b0")]);
    let base = fx.commit(&[("a.rs", "a1"), ("b.rs", "b1"), (ONE, &stale)]);
    let tip = fx.commit(&[(ONE, &workload(&[("a.rs", "a0"), ("b.rs", "b1")]))]);
    let line = held(&tip, &row(ONE, "a.rs", "a1", "a0"));
    says(&fx, &[(&tip, &base, &[line])], 0, &[]);
}

/// Rejects a step that runs for a change of a workload file alone.
#[test]
fn a_changed_file_whose_row_the_range_leaves_is_refused() {
    let fx = Fixture::checking();
    let base = fx.commit(&[("a.rs", "a0"), (ONE, &workload(&[("a.rs", "a0")]))]);
    let tip = fx.commit(&[("a.rs", "a1")]);
    let line = failed(&row(ONE, "a.rs", "a1", "a0"));
    says(&fx, &[(&tip, &base, &[])], 1, &[line, RECORDING.to_owned()]);
}

/// Rejects a step that refuses each change of a listed file, and a tool that leaves the step out.
#[test]
fn a_changed_file_with_its_row_passes_with_no_line() {
    let fx = Fixture::checking();
    let base = fx.commit(&[("a.rs", "a0"), (ONE, &workload(&[("a.rs", "a0")]))]);
    let tip = fx.commit(&[("a.rs", "a1"), (ONE, &workload(&[("a.rs", "a1")]))]);
    reads(&fx, &tip, &base, "a.rs");
}

/// Rejects a step that compares with the range's base alone: the branch's earlier tip holds the row, and
/// the change of `main` that the branch merges left it stale. Rejects one that reads `main` as it stands
/// at the push: a later change there gives the row another line.
#[test]
fn a_row_that_a_merged_main_left_stale_is_listed_and_passes() {
    let fx = Fixture::checking();
    let fork = fx.commit(&[("a.rs", "a0"), (ONE, &workload(&[("a.rs", "a0")]))]);
    let main = fx.commit(&[("a.rs", "a1")]);
    let later = fx.commit(&[("a.rs", "a2")]);
    fx.git(&["update-ref", MAIN, &later]);
    let (base, tip) = merged(&fx, &fork, &[("other.rs", "o\n")], &main, &[]);
    let line = held(&tip, &row(ONE, "a.rs", "a1", "a0"));
    says(&fx, &[(&tip, &base, &[line])], 0, &[]);
}

/// Rejects a step that lists the stale rows of each tip, and a tool that leaves the step out.
#[test]
fn a_range_that_moves_no_listed_file_prints_no_line() {
    let fx = Fixture::checking();
    let base = fx.commit(&[("a.rs", "a1"), (ONE, &workload(&[("a.rs", "a0")]))]);
    let tip = fx.commit(&[("other.rs", "o\n")]);
    reads(&fx, &tip, &base, "a.rs");
}

/// Rejects a step that prints its refusals with no failure prefix or its sentence once a range, one that
/// gives two ranges the finding of one, and one that takes a pushed tag's own id for a commit's.
#[test]
fn two_refused_ranges_stand_behind_the_failure_prefix_with_one_sentence() {
    let fx = Fixture::checking();
    let rows = workload(&[("a.rs", "a0"), ("b.rs", "b0")]);
    let first = fx.commit(&[("a.rs", "a0"), ("b.rs", "b0"), (ONE, &rows)]);
    let second = fx.commit(&[("a.rs", "a1")]);
    let tip = fx.commit(&[("b.rs", "b1")]);
    fx.git(&["tag", "-a", "-m", "a tag", "made", &tip]);
    let tag = fx.git(&["rev-parse", "made"]);
    let (a, b) = (row(ONE, "a.rs", "a1", "a0"), row(ONE, "b.rs", "b1", "b0"));
    let listed = [held(&tag, &a)];
    let end = [failed(&a), failed(&b), RECORDING.to_owned()];
    let ranges: [(&str, &str, &[String]); 2] = [(&second, &first, &[]), (&tag, &second, &listed)];
    says(&fx, &ranges, 1, &end);
}

/// Rejects a step that pools the lines of two workload files: the row that the range leaves stale in the
/// first file has the line that the second file's row holds at the base.
#[test]
fn a_line_that_another_workload_file_holds_at_the_base_excuses_no_row() {
    let fx = Fixture::checking();
    let (current, stale) = (workload(&[("a.rs", "a1")]), workload(&[("a.rs", "a0")]));
    let base = fx.commit(&[("a.rs", "a1"), (ONE, &current), (TWO, &stale)]);
    let tip = fx.commit(&[(ONE, &stale)]);
    let line = held(&tip, &row(TWO, "a.rs", "a1", "a0"));
    let end = [failed(&row(ONE, "a.rs", "a1", "a0")), RECORDING.to_owned()];
    says(&fx, &[(&tip, &base, &[line])], 1, &end);
}

/// Rejects a step that reads the first workload file alone, and one that reads a workload file by the
/// measuring tools' reader, which refuses a further member.
#[test]
fn a_stale_row_of_the_second_file_beside_a_further_member_is_refused() {
    let fx = Fixture::checking();
    let further = workload(&[("a.rs", "a0")]).replacen('{', r#"{"further": 1, "#, 1);
    let first = workload(&[("b.rs", "b0")]);
    let base = fx.commit(&[
        ("a.rs", "a0"),
        ("b.rs", "b0"),
        (ONE, &first),
        (TWO, &further),
    ]);
    let tip = fx.commit(&[("a.rs", "a1")]);
    let line = failed(&row(TWO, "a.rs", "a1", "a0"));
    says(&fx, &[(&tip, &base, &[])], 1, &[line, RECORDING.to_owned()]);
}

/// Rejects a step that takes the names of the workload files from the base's tree.
#[test]
fn a_workload_file_that_the_range_adds_with_a_stale_row_is_refused() {
    let fx = Fixture::checking();
    let base = fx.commit(&[("a.rs", "a1")]);
    let tip = fx.commit(&[(ONE, &workload(&[("a.rs", "a0")]))]);
    let line = failed(&row(ONE, "a.rs", "a1", "a0"));
    says(&fx, &[(&tip, &base, &[])], 1, &[line, RECORDING.to_owned()]);
}

/// Rejects a step that reads an object through a replace ref: the ref gives the changed file the bytes
/// that its row states.
#[test]
fn a_replace_ref_over_a_listed_file_s_blob_excuses_no_row() {
    let fx = Fixture::checking();
    let base = fx.commit(&[("a.rs", "a0"), (ONE, &workload(&[("a.rs", "a0")]))]);
    let tip = fx.commit(&[("a.rs", "a1")]);
    let blob = |commit: &str| fx.git(&["rev-parse", &format!("{commit}:a.rs")]);
    fx.git(&["config", "core.useReplaceRefs", "true"]);
    fx.git(&["replace", &blob(&tip), &blob(&base)]);
    assert_eq!(fx.git(&["cat-file", "blob", &blob(&tip)]), "a0", "premise");
    let line = failed(&row(ONE, "a.rs", "a1", "a0"));
    says(&fx, &[(&tip, &base, &[])], 1, &[line, RECORDING.to_owned()]);
}

/// Rejects a step that takes a workload file the tool refuses for one with no stale row, at the tip and at
/// the base: the refused base excuses the tip's row nothing.
#[test]
fn a_workload_file_that_the_tool_refuses_fails_a_tip_and_excuses_nothing_at_a_base() {
    let fx = Fixture::checking();
    let good = fx.commit(&[("a.rs", "a1"), (ONE, &workload(&[("a.rs", "a1")]))]);
    let broken = fx.commit(&[(ONE, "{}")]);
    let refusal = failed(&format!(
        "scripts/tool.sh workload-inputs --commit {broken} {ONE}: {ONE}: the workload file holds no array \
         inputs"
    ));
    says(&fx, &[(&broken, &good, &[])], 1, &[refusal]);
    let tip = fx.commit(&[(ONE, &workload(&[("a.rs", "a0")]))]);
    let line = failed(&row(ONE, "a.rs", "a1", "a0"));
    says(
        &fx,
        &[(&tip, &broken, &[])],
        1,
        &[line, RECORDING.to_owned()],
    );
}
