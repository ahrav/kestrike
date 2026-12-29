#![cfg(target_os = "linux")]
//! Cases of the workspace lane's held test processes: each runs the lane's suite lines in the
//! stand-in checkout of [`Suite`] and judges the run of the cases that mount outside the hold, the
//! hold itself and the peak bound from the lane's output, evidence and summary.

use std::fs;

use crate::fis_support::absent;
use crate::pre_push_checks::push::top;
use crate::rust_lane::suite::{
    Act, Arranged, EARLIER, LISTINGS, PLANTED_ROW, Suite,
    assert_the_case_that_mounts_ran_ahead_of_the_suite, assert_the_lane_judged_the_runner_s_rows,
    behind_the_suite, behind_the_unheld_step, body, ends, first, held_domain, held_line,
    landlock_refusal, mount_cases, rows, text_of, unheld_text, verdict_of,
};
use crate::rust_lane_deadline::lane_script;

/// The hold forbids a mount, so the lane runs the cases that mount outside the hold, ahead of the
/// suite. That run writes a row of 1 MiB over the peak record and its own text over `run.txt` and
/// `exit.txt`; the suite replaces all three, and `peak_bound` fails the lane with the library's
/// own figure.
#[test]
fn the_lane_runs_the_cases_that_mount_outside_the_hold_ahead_of_the_suite_and_its_evidence() {
    let Some(suite) = Suite::new() else {
        return;
    };
    assert_the_lane_judged_the_runner_s_rows(&suite, &[], "");
}

#[test]
fn the_workspace_suite_runs_unheld_where_the_kernel_refuses_a_landlock_domain() {
    let Some(suite) = Suite::new() else {
        return;
    };
    let offered = landlock_refusal().is_none();
    let attempts = [
        (
            "the inherited evidence directory",
            Act::WriteUnder("EVIDENCE".into(), "peak-rss.txt".into()),
        ),
        (
            "the runner's variable",
            Act::WriteUnder("PEAK_RSS_HOLD".into(), "peak-rss.txt".into()),
        ),
    ];
    let arranged = Arranged::new(&attempts);
    let ended = suite.run(&if offered { arranged.filled() } else { arranged });
    assert_eq!(
        (ended.code, behind_the_suite(&ended).2),
        (Some(0), ""),
        "{}",
        ended.stderr
    );
    let evidence = suite.evidence();
    let refused = format!(
        r"\Apeak-rss: no Landlock domain holds {}: [^\n]+\n\z",
        regex::escape(&evidence.display().to_string())
    );
    first(&refused, &ended.stderr);
    if offered {
        assert!(
            ended
                .stderr
                .contains(": landlock_restrict_self: Argument list too long\n"),
            "{}",
            ended.stderr
        );
    }
    let record = suite.evidence_text("peak-rss.txt");
    first(
        &format!(
            r"\A{}sim_worker-4567\texit 0\t[0-9]+\n\z",
            regex::escape(PLANTED_ROW)
        ),
        &record,
    );
    assert_the_case_that_mounts_ran_ahead_of_the_suite(
        &suite,
        "the inherited evidence directory: wrote\nthe runner's variable: no 'PEAK_RSS_HOLD' in the environment\n",
        &format!("- {}", verdict_of(1, "within", 32, 1)),
    );
    assert!(
        absent(&suite.base().join(".tmp")),
        "an unheld lane makes no .tmp in the home directory"
    );
    assert!(
        absent(&suite.checkout().join("target")),
        "an unheld lane makes no target in the checkout"
    );
}

/// A held lane whose library stays inside its bound ends 0 with nothing on its streams behind
/// the unheld step. The peak's line holds the runner's figure for the library, 64 MiB or more
/// inside a bound of 128, and the record the runner's two rows.
#[test]
fn a_held_lane_whose_library_stays_inside_its_bound_ends_green_on_the_runner_s_figure() {
    if !held_domain() {
        return;
    }
    let Some(suite) = Suite::new() else {
        return;
    };
    let ended = suite.run(&Arranged::new(&[]).bound(128));
    assert_eq!(
        (
            ended.code,
            behind_the_suite(&ended).2,
            ended.stderr.as_str()
        ),
        (Some(0), "", "")
    );
    let rows = rows(&suite);
    assert_eq!(
        ends(&rows),
        [
            ["kestrike-0123abcd", "exit 0"],
            ["sim_worker-4567", "exit 0"]
        ]
    );
    let [tree, peak] = [2, 3].map(|at| {
        rows[0][at]
            .parse::<u64>()
            .expect("the peak is a count")
            .div_ceil(1024)
    });
    assert!(
        peak >= 64 && peak <= tree,
        "the library's row holds the 64 MiB the binary wrote: {peak} within {tree}"
    );
    let behind = format!(
        "{}- {}",
        held_line(&suite.evidence()),
        verdict_of(peak, "within", 128, tree)
    );
    assert_the_case_that_mounts_ran_ahead_of_the_suite(&suite, "", &behind);
}

#[test]
fn the_lane_fails_where_the_run_outside_the_hold_did_not_leave_a_file_that_stood_in_the_evidence() {
    let cases = mount_cases();
    let stood: Vec<&str> = LISTINGS.iter().chain(EARLIER.iter()).copied().collect();
    let every = [stood.join(" "), "peak-rss.txt run.txt exit.txt".to_owned()].join(" ");
    let planted = Some("planted\n");
    let rows: [(&str, &str, Option<&str>); 8] = [
        ("REPLACES", "ignored.txt", planted),
        ("REPLACES", "pins.txt", planted),
        ("REPLACES", "build.txt", planted),
        ("REPLACES", "below/step.txt", planted),
        ("REPLACES", "pins.txt ignored.txt", planted),
        ("REMOVES", "pins.txt", None),
        ("REMOVES", &every, None),
        ("LINKS", "pins.txt", Some("pins.txt as its step left it\n")),
    ];
    for (act, names, left) in rows {
        let Some(suite) = Suite::new() else {
            return;
        };
        let evidence = suite.evidence();
        let text = |name: &str| text_of(evidence.join(name));
        let mut named: Vec<&str> = names
            .split(' ')
            .filter(|name| stood.contains(name))
            .collect();
        named.sort_unstable();
        named.dedup();
        let reason = format!(
            "the run of the cases that mount outside the hold changed, removed or replaced {} in the \
             evidence",
            named.join(", ")
        );
        let ended = suite.run(&Arranged::new(&[]).env(&format!("STAND_IN_{act}"), names));
        let shown = (
            ended.code,
            behind_the_unheld_step(&ended),
            ended.stderr.as_str(),
        );
        assert_eq!(
            shown,
            (Some(1), format!("::error::{reason}\n").as_str(), ""),
            "{act} {names}"
        );
        assert_eq!(text("unheld.txt"), Some(unheld_text(&cases)));
        for name in names.split(' ') {
            assert_eq!(text(name).as_deref(), left, "{act} {name}");
            let linked =
                fs::symlink_metadata(evidence.join(name)).is_ok_and(|kind| kind.is_symlink());
            assert_eq!(linked, act == "LINKS", "{act} {name}");
        }
        assert_eq!(text("failure.txt"), Some(format!("{reason}\n")));
        assert_eq!(suite.read("summary.md"), format!("- red: {reason}\n"));
        let unstarted = if names.split(' ').any(|name| name == "run.txt") {
            None
        } else {
            planted
        };
        assert_eq!(
            text("run.txt").as_deref(),
            unstarted,
            "the suite did not start: {act} {names}"
        );
    }
    let script = lane_script();
    let again = body(&script, "unheld_case");
    assert_eq!(again.matches("standing").count(), 2, "{again}");
    let step = again
        .find("\n  deadline 60s env ")
        .expect("the cases' run has a deadline");
    assert!(
        again
            .find("$(standing)")
            .expect("the lane lists the files ahead")
            < step
    );
    assert!(
        step < again
            .rfind("standing")
            .expect("the lane lists the files behind")
    );
}

/// The lane holds the run outside the hold to the files that stand ahead of it, so with one of the
/// three listings lacking the lane fails ahead of that run, which leaves `unheld.txt` unwritten.
#[test]
fn the_lane_fails_where_a_listing_does_not_stand_ahead_of_the_run_outside_the_hold() {
    let reason = "the listings are not in the evidence ahead of the run of the cases that mount outside the hold";
    for listing in LISTINGS {
        let Some(suite) = Suite::new() else {
            return;
        };
        let ended = suite.run(&Arranged::new(&[]).lacking(listing));
        let shown = (ended.code, ended.stdout.as_str(), ended.stderr.as_str());
        assert_eq!(
            shown,
            (Some(1), format!("::error::{reason}\n").as_str(), ""),
            "{listing}"
        );
        assert_eq!(suite.evidence_text("failure.txt"), format!("{reason}\n"));
        assert_eq!(suite.read("summary.md"), format!("- red: {reason}\n"));
        let unheld = suite.evidence().join("unheld.txt");
        assert!(
            absent(&unheld),
            "the run outside the hold started: {listing}"
        );
    }
}

/// `unheld.txt` is the output of the run outside the hold, so where an earlier run of the lane left
/// one in the same evidence, the lane goes on to the suite and the file holds this run's output.
#[test]
fn the_lane_takes_no_digest_of_the_unheld_run_s_own_output() {
    let Some(suite) = Suite::new() else {
        return;
    };
    let ended = suite.run(
        &Arranged::new(&[])
            .bound(128)
            .stale("an earlier run's output\n"),
    );
    assert_eq!(
        (ended.code, behind_the_suite(&ended).2),
        (Some(0), ""),
        "{}",
        ended.stderr
    );
    assert_eq!(
        suite.evidence_text("unheld.txt"),
        unheld_text(&mount_cases())
    );
    assert_eq!(suite.evidence_text("exit.txt"), "0\n");
}

/// A run of the library tests that selects no case exits 0, so the lane requires the passing line
/// and the `body ran` line of each case that mounts and fails with the case's name ahead of the
/// suite where they are absent. Each case is one of the library's tests, in a file that mounts.
#[test]
fn the_lane_fails_where_a_case_that_mounts_does_not_run_and_pass_outside_the_hold() {
    let cases = mount_cases();
    for case in &cases {
        let (module, name) = case.rsplit_once("::").expect("the case lies in a module");
        let path = top().join(crate::mount_cases::lane::source_path(module));
        let source =
            fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        first(&format!(r"(?m)^#\[test\]\nfn {name}\(\)\s+\{{$"), &source);
        assert!(
            source.contains("libc::mount(")
                || source.contains("mounted(")
                || source.contains("mount_code(")
                || source.contains("mount_fuse(")
                || source.contains("covered(")
                || source.contains("over_mount(")
                || source.contains("Command::new(\"mount\")"),
            "{}",
            path.display()
        );
        let Some(suite) = Suite::new() else {
            return;
        };
        let ended = suite.run(&Arranged::new(&[]).env("STAND_IN_LACKS", case));
        let reason = format!(
            "the case {case} did not run its body and pass once outside the hold, in a run that \
             exited 0; see unheld.txt in the evidence"
        );
        let others: Vec<String> = cases
            .iter()
            .filter(|other| *other != case)
            .cloned()
            .collect();
        let written = unheld_text(&others);
        let lines: Vec<&str> = written.split_inclusive('\n').collect();
        let tail = lines[lines.len().saturating_sub(40)..].concat();
        let shown = (
            ended.code,
            behind_the_unheld_step(&ended),
            ended.stderr.as_str(),
        );
        assert_eq!(
            shown,
            (Some(1), format!("{tail}::error::{reason}\n").as_str(), ""),
            "{case}"
        );
        assert_eq!(suite.evidence_text("unheld.txt"), written);
        assert_eq!(suite.evidence_text("failure.txt"), format!("{reason}\n"));
        assert_eq!(suite.read("summary.md"), format!("- red: {reason}\n"));
        assert_eq!(
            suite.evidence_text("run.txt"),
            "planted\n",
            "the suite did not start: {case}"
        );
    }
}

/// The hold refuses a held process an entry made directly in a directory above the evidence, the
/// home directory among them, so the lane makes `~/.tmp` before the suite and a held test
/// process makes its state directory below it.
#[test]
fn a_held_test_process_keeps_its_state_below_the_tmp_directory_the_lane_made_in_the_home_directory()
{
    let Some(suite) = Suite::new() else {
        return;
    };
    let state = |top: &str| {
        Act::MakeDirs(
            "HOME".into(),
            format!("{top}/kestrike-soak-cli-tests"),
            0o700,
        )
    };
    let attempts = [
        (
            "a state directory below .tmp in the home directory",
            state(".tmp"),
        ),
        (
            "a state directory below an entry of its own there",
            state(".state"),
        ),
    ];
    let accounts = "a state directory below .tmp in the home directory: wrote\n\
                    a state directory below an entry of its own there: EACCES\n";
    if assert_the_lane_judged_the_runner_s_rows(&suite, &attempts, accounts) {
        assert!(suite.base().join(".tmp/kestrike-soak-cli-tests").is_dir());
    }
}
