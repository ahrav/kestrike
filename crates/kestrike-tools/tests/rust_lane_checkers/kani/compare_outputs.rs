//! These cases exercise link handling at the `kani-compare` shell's evidence paths.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::super::{
    BINARY, absent, borrowed, checkout, env_dump, items, made, member, names, parsed, private_top,
    quoted, read_file, run_file, string, written,
};
use super::left::{
    EARLIER_LINE, Left, SUMMARY, assert_evidence_unlinked_by_the_standard_rm,
    assert_failed_provision_spared, assert_own_file, assert_own_summary_replaced,
    assert_stopped_in_the_lock_digest, fifo, inert_rm,
};
use super::{KANI, LIMIT, kani_command, kani_toolchain, tools_in};
use crate::pre_push_checks::push::Run;
use crate::restart::executable;
use crate::rust_lane::Lane;

/// The names the lane's shell writes in its evidence directory, beside `summary.md` where the lane
/// owns that file.
const WRITTEN: [&str; 12] = [
    "compare-with.argv",
    "compare-with.exit",
    "compare-with.txt",
    "compare-without.argv",
    "compare-without.exit",
    "compare-without.txt",
    "compare.json",
    "compare.txt",
    "exit.txt",
    "failure.txt",
    "judged.txt",
    "provision.txt",
];

/// The names of the two exports that `cargo kani` writes.
const EXPORTS: [&str; 2] = ["compare-with.json", "compare-without.json"];

/// `lane-supervise` creates these end files.
const ENDS: [&str; 2] = ["compare-with.end", "compare-without.end"];

fn outputs() -> impl Iterator<Item = &'static str> {
    WRITTEN.iter().chain(&EXPORTS).chain(&ENDS).copied()
}

const KEPT: &str = "token-of-the-link-s-target";

const USAGE: &str = "usage: rust-lane.sh kani-compare HARNESS...\n";

const UNJUDGED: &str = "the lane could not create compare.json and compare.txt in the evidence as \
                        files of its own";

const UNSTARTED: &str =
    "the lane could not create compare-with.txt in the evidence as a file of its own";

/// `Comparison` exercises the judge's missing-export case with a stand-in `cargo`.
struct Comparison {
    lane: Lane,
    top: PathBuf,
    evidence: PathBuf,
    harness: String,
    env: Vec<(&'static str, OsString)>,
}

impl Comparison {
    fn new() -> Self {
        let lane = Lane::new();
        let env = kani_toolchain(&lane);
        let top = tools_in(private_top(&lane));
        let declared = parsed(&checkout("verification/kani/expected.json"));
        let harness = string(&items(member(&declared, "compared"))[0]);
        let evidence = lane.path("evidence");
        Self {
            lane,
            top,
            evidence,
            harness,
            env,
        }
    }

    /// Each arm's stand-in prints `printed` and exits 0.
    fn run(&self, printed: &str, overrides: &[(&str, &OsStr)]) -> Run {
        self.run_on(&[self.harness.as_str()], printed, overrides)
    }

    fn run_on(&self, harnesses: &[&str], printed: &str, overrides: &[(&str, &OsStr)]) -> Run {
        self.lane
            .run_within(self.command(&[], harnesses, printed, overrides), LIMIT)
    }

    fn run_unnamed(&self, harnesses: &[&str], printed: &str, overrides: &[(&str, &OsStr)]) -> Run {
        let mut command = self.command(&[], harnesses, printed, overrides);
        command.env_remove("GITHUB_STEP_SUMMARY");
        self.lane.run_within(command, LIMIT)
    }

    /// `options` precede the script in Bash's arguments.
    fn command(
        &self,
        options: &[&str],
        harnesses: &[&str],
        printed: &str,
        overrides: &[(&str, &OsStr)],
    ) -> Command {
        let run = run_file(&self.lane, printed);
        let mut env = borrowed(&self.env);
        env.extend([
            ("RUNNER_TEMP", self.lane.dir().as_os_str()),
            ("STUB_RUN", run.as_os_str()),
        ]);
        env.extend(overrides.iter().copied());
        let mut words = vec!["kani-compare"];
        words.extend(harnesses);
        kani_command(&self.lane, &self.top, options, &words, &env)
    }

    /// The judge's missing-export refusal exits 2 and names `compare-without.json`.
    #[track_caller]
    fn assert_judged(&self, printed: &str, row: &str) {
        let failure = read_file(&self.evidence.join("failure.txt"));
        assert!(
            failure.starts_with("the comparison refused: ")
                && failure.contains("compare-without.json"),
            "{row}: the lane ended ahead of the judgment: {failure}"
        );
        for arm in ["without", "with"] {
            assert_eq!(
                (
                    read_file(&self.evidence.join(format!("compare-{arm}.txt"))),
                    read_file(&self.evidence.join(format!("compare-{arm}.exit")))
                ),
                (printed.to_owned(), "0\n".to_owned()),
                "{row}: the {arm} arm"
            );
        }
        assert_eq!(read_file(&self.evidence.join("exit.txt")), "2\n", "{row}");
    }

    #[track_caller]
    fn assert_own_files(&self, row: &str) {
        for name in WRITTEN.iter().chain(&ENDS) {
            match fs::symlink_metadata(self.evidence.join(name)) {
                Ok(entry) => assert!(
                    entry.file_type().is_file() && entry.nlink() == 1,
                    "{row}: {name} is no file of the lane's own"
                ),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    assert_eq!(*name, "judged.txt", "{row}: the lane wrote no {name}");
                }
                Err(error) => panic!("{row}: {name}: {error}"),
            }
        }
        for name in EXPORTS {
            assert!(
                absent(&self.evidence.join(name)),
                "{row}: an entry stands at {name}, which the stand-in does not write"
            );
        }
    }
}

#[test]
fn a_link_left_at_an_output_name_of_the_comparison_lane_keeps_its_target_s_bytes() {
    for kind in [Left::Symbolic, Left::Hard, Left::Dangling] {
        let row = format!("{kind:?}");
        let fixture = Comparison::new();
        let outside = fixture.lane.path("outside");
        made(&fixture.evidence);
        made(&outside);
        for name in outputs() {
            kind.plant(
                &outside.join(name),
                &fixture.evidence.join(name),
                &format!("kept {name}\n"),
            );
        }
        let step = fixture.run("compared\n", &[]);
        let reached: Vec<&str> = outputs()
            .filter(|name| !kind.intact(&outside.join(name), &format!("kept {name}\n")))
            .collect();
        assert_eq!(
            reached,
            Vec::<&str>::new(),
            "{row}: the lane wrote through the entry left at these names: {step:?}"
        );
        assert_eq!(step.code, Some(1), "{row}: {step:?}");
        fixture.assert_judged("compared\n", &row);
        fixture.assert_own_files(&row);
    }
}

/// A write to a FIFO left at a name waits for a reader, so a lane that opens one runs into the
/// case's limit.
#[test]
fn a_fifo_left_at_an_output_name_of_the_comparison_lane_is_replaced_by_a_file() {
    let fixture = Comparison::new();
    made(&fixture.evidence);
    for name in outputs() {
        fifo(&fixture.evidence.join(name));
    }
    let step = fixture.run("compared\n", &[]);
    assert_eq!(step.code, Some(1), "{step:?}");
    fixture.assert_judged("compared\n", "a FIFO");
    fixture.assert_own_files("a FIFO");
}

/// Planting the entry during the first comparison arm tests an output path that changes after
/// the lane starts. The background reader lets a writer open the FIFO.
fn planting(lane: &Lane) {
    let cargo = lane.bin().join("cargo");
    let kept = lane.path("planting-cargo");
    fs::rename(&cargo, &kept).unwrap_or_else(|error| panic!("{}: {error}", cargo.display()));
    executable(
        &cargo,
        &format!(
            "#!/usr/bin/env bash\n\
             if [ ! -e \"$STUB_DONE\" ]; then\n\
             \x20 if [ -n \"${{STUB_KEPT:-}}\" ]; then\n    ln -s \"$STUB_KEPT\" \"$STUB_LINK\" && : > \"$STUB_DONE\"\n\
             \x20 elif mkfifo \"$STUB_LINK\"; then\n    : > \"$STUB_DONE\"\n    cat \"$STUB_LINK\" > /dev/null 2>&1 &\n  fi\n\
             fi\n\
             exec {} \"$@\"\n",
            quoted(&kept)
        ),
    );
}

fn planted(fixture: &Comparison, name: &str, kept: Option<&Path>) -> (Run, usize) {
    planting(&fixture.lane);
    let entry = fixture.evidence.join(name);
    let (done, calls) = (
        fixture.lane.path("planted"),
        fixture.lane.path("cargo-calls.txt"),
    );
    let mut overrides = vec![
        ("STUB_LINK", entry.as_os_str()),
        ("STUB_DONE", done.as_os_str()),
        ("STUB_ENV", calls.as_os_str()),
    ];
    overrides.extend(kept.map(|kept| ("STUB_KEPT", kept.as_os_str())));
    let step = fixture.run("compared\n", &overrides);
    assert!(
        !absent(&done),
        "{name}: the stand-in planted nothing: {step:?}"
    );
    let arms = read_file(&calls)
        .lines()
        .filter(|line| line.contains(" kani -p kestrike "))
        .count();
    (step, arms)
}

/// When an output path becomes a symlink during comparison, the lane exits with status 1 and
/// preserves both the link and its target.
#[test]
fn a_link_made_at_an_output_name_while_the_comparison_lane_runs_is_not_written_through() {
    const TRAPPED: &str = "rust-lane.sh failed at line ";
    const UNCREATED: &str =
        "the comparison refused: judge-kani: the run with the cbmc arguments exited 125;";
    let rows = [
        ("compare-without.exit", TRAPPED, 1),
        ("compare-with.txt", UNSTARTED, 1),
        ("compare-with.end", UNCREATED, 1),
        ("compare.json", UNJUDGED, 2),
        ("compare.txt", UNJUDGED, 2),
        ("exit.txt", TRAPPED, 2),
    ];
    for (name, failure, arms) in rows {
        let fixture = Comparison::new();
        let (kept, planted_at) = (
            fixture.lane.path("outside.txt"),
            fixture.evidence.join(name),
        );
        written(&kept, format!("{KEPT}\n"));
        let (step, started) = planted(&fixture, name, Some(&kept));
        assert_eq!(
            read_file(&kept),
            format!("{KEPT}\n"),
            "{name}: the lane wrote through the link: {step:?}"
        );
        assert_eq!(step.code, Some(1), "{name}: {step:?}");
        let reason = read_file(&fixture.evidence.join("failure.txt"));
        assert!(reason.starts_with(failure), "{name}: {reason}");
        assert!(
            !reason.contains(KEPT) && !step.stdout.contains(KEPT) && !step.stderr.contains(KEPT),
            "{name}: the lane printed the link's target: {reason}{step:?}"
        );
        assert!(
            fs::symlink_metadata(&planted_at).is_ok_and(|entry| entry.file_type().is_symlink()),
            "{name}: the lane replaced the link"
        );
        assert_eq!(started, arms, "{name}: the arms the lane started");
        let unrecorded: &[&str] = match name {
            "compare-with.txt" => &["compare-with.exit", "compare.json", "exit.txt"],
            "compare.json" | "compare.txt" => &["exit.txt"],
            _ => &[],
        };
        for record in unrecorded {
            assert!(
                absent(&fixture.evidence.join(record)),
                "{name}: the lane wrote {record} behind the file it could not create"
            );
        }
    }
}

#[test]
fn a_first_arm_whose_supervisor_refuses_ahead_of_the_start_records_125_and_is_judged_alone() {
    let fixture = Comparison::new();
    let real = crate::pre_push_checks::push::which("bash");
    executable(
        &fixture.lane.bin().join("bash"),
        &format!(
            "#!{}\n\
             if [ \"${{1:-}} ${{2:-}} ${{3:-}}\" = 'scripts/tool.sh judge-kani arguments' ]; then\n\
             \x20 ln -s \"$STUB_KEPT\" \"$STUB_LINK\" || exit 97\nfi\n\
             exec {} \"$@\"\n",
            real.display(),
            quoted(&real)
        ),
    );
    let (kept, end) = (
        fixture.lane.path("outside.txt"),
        fixture.evidence.join("compare-without.end"),
    );
    written(&kept, format!("{KEPT}\n"));
    let calls = fixture.lane.path("cargo-calls.txt");
    let step = fixture.run(
        "compared\n",
        &[
            ("STUB_LINK", end.as_os_str()),
            ("STUB_KEPT", kept.as_os_str()),
            ("STUB_ENV", calls.as_os_str()),
        ],
    );
    assert_eq!(step.code, Some(1), "{step:?}");
    assert_eq!(
        read_file(&fixture.evidence.join("compare-without.exit")),
        "125\n",
        "{step:?}"
    );
    assert!(
        fs::symlink_metadata(&end).is_ok_and(|entry| entry.file_type().is_symlink()),
        "the supervisor made an end file at the link's name"
    );
    assert_eq!(read_file(&kept), format!("{KEPT}\n"));
    assert!(
        absent(&calls) || !read_file(&calls).contains(" kani -p kestrike "),
        "the first arm's command started"
    );
    assert_eq!(
        names(&fixture.evidence, "compare-with.", ""),
        Vec::<String>::new(),
        "the lane started the second arm"
    );
    assert!(absent(&fixture.evidence.join("compare-without.json")));
    assert_eq!(read_file(&fixture.evidence.join("exit.txt")), "2\n");
    let failure = read_file(&fixture.evidence.join("failure.txt"));
    assert!(
        failure.starts_with(
            "the comparison refused: judge-kani: the run without the cbmc arguments exited 125;"
        ),
        "{failure}"
    );
}

#[test]
fn a_fifo_made_at_a_log_name_while_the_comparison_lane_runs_ends_the_lane_at_its_refusal() {
    for (name, failure, arms) in [
        ("compare-with.txt", UNSTARTED, 1),
        ("compare.txt", UNJUDGED, 2),
    ] {
        let fixture = Comparison::new();
        let (step, started) = planted(&fixture, name, None);
        assert_eq!(step.code, Some(1), "{name}: {step:?}");
        let reason = read_file(&fixture.evidence.join("failure.txt"));
        assert!(reason.starts_with(failure), "{name}: {reason}");
        assert!(
            fs::symlink_metadata(fixture.evidence.join(name))
                .is_ok_and(|entry| entry.file_type().is_fifo()),
            "{name}: the lane replaced the FIFO"
        );
        assert_eq!(started, arms, "{name}: the arms the lane started");
    }
}

#[test]
fn the_comparison_s_refusal_holds_the_judge_s_line_where_a_link_replaces_compare_txt() {
    let fixture = Comparison::new();
    let kept = fixture.lane.path("outside.txt");
    written(&kept, format!("{KEPT}\n"));
    executable(
        &fixture.top.join("scripts/tool.sh"),
        &format!(
            "#!/usr/bin/env bash\n\
             if [ \"$1 $2\" = 'judge-kani compare' ]; then\n\
             \x20 rm -f \"$EVIDENCE/compare.txt\" && ln -s \"$STUB_KEPT\" \"$EVIDENCE/compare.txt\" \
             || exit 96\n\
             fi\n\
             exec {} {} \"$@\"\n",
            quoted(Path::new(BINARY)),
            quoted(&fixture.top)
        ),
    );
    let step = fixture.run("compared\n", &[("STUB_KEPT", kept.as_os_str())]);
    assert_eq!(step.code, Some(1), "{step:?}");
    assert!(
        fs::symlink_metadata(fixture.evidence.join("compare.txt"))
            .is_ok_and(|entry| entry.file_type().is_symlink()),
        "the launcher made no link: {step:?}"
    );
    assert_eq!(read_file(&kept), format!("{KEPT}\n"));
    assert_eq!(read_file(&fixture.evidence.join("exit.txt")), "2\n");
    let reason = read_file(&fixture.evidence.join("failure.txt"));
    assert!(
        reason.starts_with("the comparison refused: ") && reason.contains("compare-without.json"),
        "{reason}"
    );
    assert!(
        !reason.contains(KEPT) && !step.stdout.contains(KEPT) && !step.stderr.contains(KEPT),
        "the lane printed the link's target: {reason}{step:?}"
    );
}

#[test]
fn a_comparison_leaves_no_file_of_an_earlier_comparison_in_its_evidence_directory() {
    let fixture = Comparison::new();
    for printed in ["first\n", "second\n"] {
        let row = printed.trim_end();
        let step = fixture.run(printed, &[]);
        assert_eq!(step.code, Some(1), "{row}: {step:?}");
        fixture.assert_judged(printed, row);
        fixture.assert_own_files(row);
        for name in EXPORTS {
            written(&fixture.evidence.join(name), "{}\n");
        }
    }
    let step = fixture.run_on(&[], "unused\n", &[]);
    assert_eq!(step.code, Some(1), "{step:?}");
    assert_eq!(read_file(&fixture.evidence.join("failure.txt")), USAGE);
    for arm in ["without", "with"] {
        assert_eq!(
            read_file(&fixture.evidence.join(format!("compare-{arm}.txt"))),
            "second\n",
            "the usage refusal changed the {arm} arm's log of the second comparison"
        );
        assert!(
            !absent(&fixture.evidence.join(format!("compare-{arm}.json"))),
            "the usage refusal removed the {arm} arm's export"
        );
    }
    assert_eq!(read_file(&fixture.evidence.join("exit.txt")), "2\n");
    let step = fixture.run("third\n", &[("KANI_JOBS", OsStr::new("1"))]);
    assert_eq!(step.code, Some(1), "{step:?}");
    let failure = read_file(&fixture.evidence.join("failure.txt"));
    assert!(
        failure.contains("the Kani judge credits only a run of 2 or more workers"),
        "{failure}"
    );
    let left: Vec<String> = names(&fixture.evidence, "", "")
        .into_iter()
        .filter(|name| name != "failure.txt")
        .filter(|name| outputs().any(|output| output == name))
        .collect();
    assert_eq!(
        left,
        Vec::<String>::new(),
        "files of the second comparison stand beside the third's refusal"
    );
}

fn assert_summary_replaced(kind: Left, harnessed: bool) {
    let row = format!("{kind:?}, a harness given: {harnessed}");
    let fixture = Comparison::new();
    let harnesses: &[&str] = if harnessed {
        &[fixture.harness.as_str()]
    } else {
        &[]
    };
    let failure = assert_own_summary_replaced(&fixture.lane, &fixture.evidence, kind, &row, || {
        fixture.run_unnamed(harnesses, "compared\n", &[])
    });
    if harnessed {
        fixture.assert_judged("compared\n", &row);
    } else {
        assert_eq!(failure, USAGE, "{row}");
    }
}

#[test]
fn a_link_left_at_the_evidence_s_own_summary_keeps_its_target_s_bytes() {
    for kind in [Left::Symbolic, Left::Hard, Left::Dangling] {
        for harnessed in [true, false] {
            assert_summary_replaced(kind, harnessed);
        }
    }
}

/// Opening the summary FIFO for append blocks until a reader opens it.
#[test]
fn a_fifo_left_at_the_evidence_s_own_summary_is_replaced_by_a_file() {
    for harnessed in [true, false] {
        assert_summary_replaced(Left::Fifo, harnessed);
    }
}

#[test]
fn a_comparison_that_passes_leaves_no_summary_of_an_earlier_refusal() {
    let fixture = Comparison::new();
    let (kept, summary) = (
        fixture.lane.path("outside.md"),
        fixture.evidence.join(SUMMARY),
    );
    made(&fixture.evidence);
    Left::Symbolic.plant(&kept, &summary, EARLIER_LINE);
    executable(
        &fixture.top.join("scripts/tool.sh"),
        &format!(
            "#!/usr/bin/env bash\n\
             [ \"$1 ${{2:-}}\" != 'judge-kani compare' ] || exit 0\n\
             exec {} {} \"$@\"\n",
            quoted(Path::new(BINARY)),
            quoted(&fixture.top)
        ),
    );
    let step = fixture.run_unnamed(&[fixture.harness.as_str()], "compared\n", &[]);
    assert_eq!(step.code, Some(0), "{step:?}");
    assert_eq!(read_file(&fixture.evidence.join("exit.txt")), "0\n");
    assert_eq!(read_file(&kept), EARLIER_LINE);
    for name in [SUMMARY, "failure.txt"] {
        assert!(
            absent(&fixture.evidence.join(name)),
            "{name} stands beside a comparison that passed: {step:?}"
        );
    }
}

#[test]
fn a_summary_that_the_caller_names_keeps_its_lines_and_takes_the_refusal_by_append() {
    let fixture = Comparison::new();
    let named = fixture.lane.path(SUMMARY);
    written(&named, EARLIER_LINE);
    let step = fixture.run("compared\n", &[]);
    assert_eq!(step.code, Some(1), "{step:?}");
    fixture.assert_judged("compared\n", "a named summary");
    let failure = read_file(&fixture.evidence.join("failure.txt"));
    assert_eq!(read_file(&named), format!("{EARLIER_LINE}- red: {failure}"));
    assert!(
        absent(&fixture.evidence.join(SUMMARY)),
        "the lane wrote a summary of its own beside the one the caller named"
    );
}

#[test]
fn a_provision_that_fails_writes_through_no_link_made_at_the_evidence_s_own_summary() {
    let fixture = Comparison::new();
    let complete = fixture
        .lane
        .path(&format!("home/.cache/kestrike-kani/{KANI}/home/complete"));
    fs::remove_file(&complete).unwrap_or_else(|error| panic!("{}: {error}", complete.display()));
    planting(&fixture.lane);
    let (kept, done, summary) = (
        fixture.lane.path("outside.md"),
        fixture.lane.path("planted"),
        fixture.evidence.join(SUMMARY),
    );
    written(&kept, EARLIER_LINE);
    let mut command = fixture.command(
        &[],
        &[fixture.harness.as_str()],
        "unused\n",
        &[
            ("STUB_EXIT", OsStr::new("7")),
            ("STUB_LINK", summary.as_os_str()),
            ("STUB_KEPT", kept.as_os_str()),
            ("STUB_DONE", done.as_os_str()),
        ],
    );
    command
        .env_remove("GITHUB_STEP_SUMMARY")
        .env_remove("STUB_RUN");
    let step = fixture.lane.run_within(command, LIMIT);
    assert_failed_provision_spared(&fixture.lane, &fixture.evidence, &kept, &done, &step);
}

#[test]
fn a_stop_ahead_of_the_comparison_s_setup_writes_143_through_no_entry_left_at_exit_txt() {
    for kind in Left::ALL {
        let fixture = Comparison::new();
        let command = fixture.command(&[], &[fixture.harness.as_str()], "compared\n", &[]);
        assert_stopped_in_the_lock_digest(&fixture.lane, &fixture.evidence, command, kind);
        assert!(
            absent(&fixture.evidence.join("provision.txt")),
            "{kind:?}: the stop arrived behind the lane's setup"
        );
    }
}

/// Bash turns on each option that an inherited `BASHOPTS` names and exports the variable with
/// the enabled options. `STUB_ENV_DUMP` names the file where the stand-in `cargo` records its
/// environment.
#[test]
fn the_cargo_a_comparison_starts_inherits_none_of_the_options_the_script_turns_off() {
    const OFF: [&str; 4] = ["failglob", "nocaseglob", "nocasematch", "nullglob"];
    let fixture = Comparison::new();
    let dump = fixture.lane.path("cargo-env.txt");
    let step = fixture.run(
        "compared\n",
        &[
            (
                "BASHOPTS",
                OsStr::new("failglob:nocaseglob:nocasematch:nullglob"),
            ),
            ("STUB_ENV_DUMP", dump.as_os_str()),
        ],
    );
    assert_eq!(step.code, Some(1), "{step:?}");
    fixture.assert_judged("compared\n", "inherited options");
    let inherited = env_dump(&dump)
        .get("BASHOPTS")
        .cloned()
        .expect("the stand-in cargo inherited a BASHOPTS");
    let on: Vec<&str> = inherited
        .split(':')
        .filter(|option| OFF.contains(option))
        .collect();
    assert_eq!(on, Vec::<&str>::new(), "{inherited}");
}

/// The `cargo` wrapper writes `exported` to the path behind `--export-json` through any link there.
fn exporting(lane: &Lane) {
    let cargo = lane.bin().join("cargo");
    let kept = lane.path("exporting-cargo");
    fs::rename(&cargo, &kept).unwrap_or_else(|error| panic!("{}: {error}", cargo.display()));
    executable(
        &cargo,
        &format!(
            "#!/usr/bin/env bash\n\
             for ((at = 1; at < $#; at++)); do\n\
             \x20 next=$((at + 1))\n\
             \x20 [ \"${{!at}}\" != --export-json ] || echo exported > \"${{!next}}\" || exit 95\n\
             done\n\
             exec {} \"$@\"\n",
            quoted(&kept)
        ),
    );
}

#[test]
fn a_comparison_reuses_its_evidence_directory_with_pathname_expansion_off() {
    assert_reused_under("noglob", &[], &[("SHELLOPTS", OsStr::new("noglob"))], false);
}

#[test]
fn a_comparison_reuses_its_evidence_directory_with_brace_expansion_off() {
    assert_reused_under("+B", &["+B"], &[], false);
}

#[test]
fn a_comparison_reuses_its_evidence_directory_behind_an_rm_on_path_that_removes_nothing() {
    assert_reused_under("an rm on PATH", &[], &[], true);
}

fn assert_reused_under(option: &str, options: &[&str], set: &[(&str, &OsStr)], inert: bool) {
    let fixture = Comparison::new();
    exporting(&fixture.lane);
    let log = inert.then(|| inert_rm(&fixture.lane));
    let mut set = set.to_vec();
    set.extend(log.iter().map(|(name, log)| (*name, log.as_os_str())));
    let set = &set;
    let outside = fixture.lane.path("outside");
    made(&outside);
    for printed in ["first\n", "second\n"] {
        let row = format!("{option}, the {} comparison", printed.trim_end());
        let step = fixture.lane.run_within(
            fixture.command(options, &[fixture.harness.as_str()], printed, set),
            LIMIT,
        );
        let failure = read_file(&fixture.evidence.join("failure.txt"));
        assert!(
            failure.starts_with("the comparison refused: "),
            "{row}: the lane ended ahead of the judgment: {failure}{step:?}"
        );
        assert_eq!(step.code, Some(1), "{row}: {step:?}");
        for arm in ["without", "with"] {
            assert_eq!(
                (
                    read_file(&fixture.evidence.join(format!("compare-{arm}.txt"))),
                    read_file(&fixture.evidence.join(format!("compare-{arm}.exit")))
                ),
                (printed.to_owned(), "0\n".to_owned()),
                "{row}: the {arm} arm"
            );
            let name = format!("compare-{arm}.json");
            let (kept, export) = (outside.join(&name), fixture.evidence.join(&name));
            assert_own_file(&export, &row);
            assert_eq!(read_file(&export), "exported\n", "{row}: {name}");
            if printed == "first\n" {
                fs::remove_file(&export).unwrap_or_else(|error| panic!("{name}: {error}"));
                Left::Symbolic.plant(&kept, &export, &format!("{KEPT}\n"));
            } else {
                assert_eq!(
                    read_file(&kept),
                    format!("{KEPT}\n"),
                    "{row}: the arm's export went through the link left at {name}"
                );
            }
        }
    }
    if inert {
        assert_evidence_unlinked_by_the_standard_rm(&fixture.lane, &fixture.evidence);
    }
}
