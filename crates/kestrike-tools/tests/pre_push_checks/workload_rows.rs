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

/// The step's line for a row of `path` that the tip's `workload` does not list.
fn gone(workload: &str, path: &str) -> String {
    format!("{workload}: {path}: the workload file lists this row no more")
}

/// The tool's refusal of `{}` as the workload file [`ONE`] of `commit`, behind its command.
fn refused(commit: &str) -> String {
    format!(
        "scripts/tool.sh workload-inputs --commit {commit} {ONE}: {ONE}: the workload file holds no array \
         inputs"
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

/// Rejects a step that judges the rows which survive at the tip. Each tip takes rows away while their files
/// stand as they did: out of the workload file, with the workload file, and with that file's name.
#[test]
fn a_row_that_the_range_takes_away_is_refused() {
    let fx = Fixture::checking();
    let rows = workload(&[("a.rs", "a0"), ("b.rs", "b0")]);
    let base = fx.commit(&[("a.rs", "a0"), ("b.rs", "b0"), (ONE, &rows)]);
    let tip = fx.commit(&[(ONE, &workload(&[("b.rs", "b0")]))]);
    let (a, b) = (failed(&gone(ONE, "a.rs")), failed(&gone(ONE, "b.rs")));
    let end = [a.clone(), RECORDING.to_owned()];
    says(&fx, &[(&tip, &base, &[])], 1, &end);
    let retired = "verification/measurement/targets/retired-one.json";
    for words in [&["rm", "-q", "--", ONE][..], &["mv", "--", ONE, retired]] {
        fx.git(&["checkout", "-q", "--detach", &base]);
        fx.git(words);
        fx.git(&["commit", "-q", "-m", "the workload file goes"]);
        let tip = fx.git(&["rev-parse", "HEAD"]);
        let end = [a.clone(), b.clone(), RECORDING.to_owned()];
        says(&fx, &[(&tip, &base, &[])], 1, &end);
    }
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

/// Rejects a step that refuses each row that is gone: the change of `main` that the branch merges took
/// the row out.
#[test]
fn a_row_that_a_merged_main_took_out_passes_with_no_line() {
    let fx = Fixture::checking();
    let rows = workload(&[("a.rs", "a0"), ("b.rs", "b0")]);
    let fork = fx.commit(&[("a.rs", "a0"), ("b.rs", "b0"), (ONE, &rows)]);
    let main = fx.commit(&[(ONE, &workload(&[("b.rs", "b0")]))]);
    fx.git(&["update-ref", MAIN, &main]);
    let (base, tip) = merged(&fx, &fork, &[("other.rs", "o\n")], &main, &[]);
    reads(&fx, &tip, &base, "b.rs");
}

/// Rejects a step that takes the line of `main`'s merge base for an excuse. The fork holds the stale row,
/// the branch repaired it ahead of the range, and the range takes the repair back. The second range also
/// merges a change of `main` that leaves the row as the fork has it, which rejects a step that takes the
/// excuse wherever a range brings in any change of `main`.
#[test]
fn a_repair_that_the_range_takes_back_is_refused_whatever_line_main_holds() {
    let fx = Fixture::checking();
    let stale = workload(&[("a.rs", "a0")]);
    let fork = fx.commit(&[("a.rs", "a1"), (ONE, &stale)]);
    let main = fx.commit(&[("other.rs", "o\n")]);
    let repair = workload(&[("a.rs", "a1")]);
    let (base, merge) = merged(&fx, &fork, &[(ONE, &repair)], &main, &[]);
    for (above, tracked) in [(&base, &fork), (&merge, &main)] {
        fx.git(&["update-ref", MAIN, tracked]);
        fx.git(&["checkout", "-q", "--detach", above]);
        let tip = fx.commit(&[(ONE, &stale)]);
        let line = failed(&row(ONE, "a.rs", "a1", "a0"));
        says(&fx, &[(&tip, &base, &[])], 1, &[line, RECORDING.to_owned()]);
    }
}

/// Rejects a step that excuses each line of the range's base: `main` repaired the row, and the merge keeps
/// the branch's stale one.
#[test]
fn a_repair_of_main_that_a_merge_drops_is_refused() {
    let fx = Fixture::checking();
    let fork = fx.commit(&[("a.rs", "a1"), (ONE, &workload(&[("a.rs", "a0")]))]);
    let main = fx.commit(&[(ONE, &workload(&[("a.rs", "a1")]))]);
    fx.git(&["update-ref", MAIN, &main]);
    let ours = ["-s", "ours"];
    let (base, tip) = merged(&fx, &fork, &[("other.rs", "o\n")], &main, &ours);
    let line = failed(&row(ONE, "a.rs", "a1", "a0"));
    says(&fx, &[(&tip, &base, &[])], 1, &[line, RECORDING.to_owned()]);
}

/// Rejects a step that reads one merge base of two. `main` landed the branch's first commit behind the
/// change that the range merges, so the tip and `main` have both commits for merge bases. The first that
/// Git lists is the landed one, which the range's base holds already.
#[test]
fn a_row_that_main_left_stale_at_the_second_of_two_merge_bases_is_listed_and_passes() {
    let mut fx = Fixture::checking();
    let fork = fx.commit(&[("a.rs", "a0"), (ONE, &workload(&[("a.rs", "a0")]))]);
    let main = fx.commit(&[("a.rs", "a1")]);
    fx.git(&["checkout", "-q", "--detach", &fork]);
    fx.set("GIT_COMMITTER_DATE", "2099-01-01T00:00:00Z");
    let landed = fx.commit(&[("other.rs", "o\n")]);
    let (base, tip) = merged(&fx, &landed, &[("more.rs", "m\n")], &main, &[]);
    fx.git(&["checkout", "-q", "--detach", &main]);
    fx.git(&["merge", "-q", "--no-edit", &landed]);
    fx.git(&["update-ref", MAIN, "HEAD"]);
    let bases = fx.git(&["merge-base", "--all", MAIN, &tip]);
    assert_eq!(bases, format!("{landed}\n{main}"), "premise");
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

/// Rejects a step that takes a workload file the tool refuses for one with no row, at the tip and at the
/// base. The second tip's one row holds its file, but what the base listed is unread, so nothing shows
/// that the range took no row away. `main` holds neither broken commit here.
#[test]
fn a_workload_file_that_the_tool_refuses_at_the_tip_or_at_the_base_fails_the_push() {
    let fx = Fixture::checking();
    let good = workload(&[("a.rs", "a1")]);
    let base = fx.commit(&[("a.rs", "a1"), (ONE, &good)]);
    let broken = fx.commit(&[(ONE, "{}")]);
    let tip = fx.commit(&[(ONE, &good)]);
    for (tip, base) in [(&broken, &base), (&tip, &broken)] {
        says(&fx, &[(tip, base, &[])], 1, &[failed(&refused(&broken))]);
    }
}

/// Rejects a step that refuses the change which repairs a workload file that `main` holds broken, where
/// every branch has that base: the base of the first range and the commit of `main` that the second one
/// merges are broken, and each push names the commit. Rejects one that takes the unread rows for an excuse:
/// a tip whose repaired file has a stale row, still broken or without the file is refused.
#[test]
fn a_workload_file_that_main_holds_broken_passes_with_a_line_where_the_tip_repairs_it() {
    let fx = Fixture::checking();
    let good = workload(&[("a.rs", "a1")]);
    let fork = fx.commit(&[("a.rs", "a1"), (ONE, &good)]);
    let broken = fx.commit(&[(ONE, "{}")]);
    fx.git(&["update-ref", MAIN, &broken]);
    let unknown = |tip: &str| {
        let refusal = refused(&broken);
        format!(
            "pre-push: {}: a commit of main lists unknown rows: {refusal}",
            &tip[..12]
        )
    };
    let tip = fx.commit(&[(ONE, &good)]);
    says(&fx, &[(&tip, &broken, &[unknown(&tip)])], 0, &[]);
    let tip = fx.commit(&[(ONE, &workload(&[("a.rs", "a0")]))]);
    let end = [failed(&row(ONE, "a.rs", "a1", "a0")), RECORDING.to_owned()];
    says(&fx, &[(&tip, &broken, &[unknown(&tip)])], 1, &end);
    fx.git(&["checkout", "-q", "--detach", &broken]);
    let tip = fx.commit(&[("other.rs", "o\n")]);
    says(&fx, &[(&tip, &broken, &[])], 1, &[failed(&refused(&tip))]);
    fx.git(&["rm", "-q", "--", ONE]);
    let tip = fx.commit(&[("more.rs", "m\n")]);
    says(
        &fx,
        &[(&tip, &broken, &[])],
        1,
        &[failed(&refused(&broken))],
    );
    let (base, tip) = merged(&fx, &fork, &[("other.rs", "o\n")], &broken, &["-s", "ours"]);
    says(&fx, &[(&tip, &base, &[unknown(&tip)])], 0, &[]);
}
