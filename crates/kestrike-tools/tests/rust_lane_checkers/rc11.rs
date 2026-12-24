//! The rc11 lane cases use a stand-in `herd7`. The checker lanes' lock case and its control run the
//! rc11 lane in a fixture tree. The checker lanes' stop case starts each lane in a directory that
//! contains only `Cargo.lock`.

use std::ffi::OsString;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use super::kani::left::stopped_in_the_lock_digest;
use super::{
    SCRIPT, checkout, cleared, commands, exists, lane_run, made, member, names, parsed, read_file,
    written,
};
use kestrike_tools::json::Value;

use crate::pre_push_checks::push::{Run, top};
use crate::restart::executable;
use crate::rust_lane::cancel::cancel;
use crate::rust_lane::lock::LOCK_REASON;
use crate::rust_lane::{Lane, led_by};

/// `BUILT_WITHIN` bounds the launcher's build of the binary under `target/tools`.
const BUILT_WITHIN: Duration = Duration::from_secs(1800);

/// `built` starts `bash scripts/tool.sh judge-rc11 options` once for the test process, under
/// [`BUILT_WITHIN`], and panics in each case unless that start exited 0. The rc11 lane starts the
/// same launcher for its judge, so the launcher's build of `target/tools` ends ahead of a lane and
/// the lane's own limit times the lane alone.
fn built(lane: &Lane) {
    static BUILT: OnceLock<Result<(), String>> = OnceLock::new();
    let built = BUILT.get_or_init(|| {
        let launcher = checkout("scripts/tool.sh");
        let step = lane.run_within(
            lane.lane(top(), &launcher, &["judge-rc11", "options"]),
            BUILT_WITHIN,
        );
        match step.code {
            Some(0) => Ok(()),
            code => Err(format!("the launcher ended with {code:?}: {}", step.stderr)),
        }
    });
    if let Err(sentence) = built {
        panic!("{sentence}");
    }
}

/// `herd_library` makes the library directory a stand-in `herd7 -libdir` names.
fn herd_library(lane: &Lane) -> PathBuf {
    let library = lane.path("herdlib");
    made(&library);
    for name in ["rc11.cat", "stdlib.cat"] {
        written(&library.join(name), "let x = 0\n");
    }
    library
}

fn stems(directory: &Path, suffix: &str) -> Vec<String> {
    let mut stems: Vec<String> = names(directory, "", suffix)
        .into_iter()
        .map(|name| name[..name.len() - suffix.len()].to_owned())
        .collect();
    stems.sort();
    stems
}

#[test]
fn cancelled_rc11_step_leaves_no_process() {
    let lane = Lane::new();
    built(&lane);
    let library = herd_library(&lane);
    executable(
        &lane.bin().join("herd7"),
        concat!(
            "#!/usr/bin/env bash\n",
            "case \"$1\" in -version) echo \"7.58, Rev: stub\"; exit 0 ;; -libdir) echo \"$HERD_LIBDIR\"; exit 0 ;; esac\n",
            "trap 'echo \"$$\" >> \"$STUB_PIDS.stopped\"; sleep 1; exit 143' TERM\n",
            "echo \"$$\" >> \"$STUB_PIDS\"\n",
            "while :; do sleep 0.1; done\n",
        ),
    );
    let left = cancel(
        &lane,
        "rc11",
        commands().get("rc11"),
        top(),
        &[("HERD_LIBDIR", library.as_os_str())],
    );
    assert_eq!(left, Vec::new());
    assert_eq!(lane.read("evidence/exit.txt"), "143\n");
    let pins = lane.read("evidence/pins.txt");
    assert!(pins.contains("- herd7 7.58, Rev: stub; sha256 "), "{pins}");
}

#[test]
fn each_recorded_rc11_command_is_the_command_herd7_received() {
    let lane = Lane::new();
    built(&lane);
    let library = herd_library(&lane);
    let received = lane.path("received");
    made(&received);
    executable(
        &lane.bin().join("herd7"),
        concat!(
            "#!/usr/bin/env bash\n",
            "case \"$1\" in -version) echo \"7.58, Rev: stub\"; exit 0 ;; -libdir) echo \"$HERD_LIBDIR\"; exit 0 ;; esac\n",
            "printf '%s\\n' \"$0\" \"$@\" > \"$STUB_RECEIVED/$(basename \"${@: -1}\" .litmus).argv\"\n",
        ),
    );
    let step = lane_run(
        &lane,
        top(),
        &["rc11"],
        &[
            ("HERD_LIBDIR", library.as_os_str()),
            ("STUB_RECEIVED", received.as_os_str()),
        ],
        Duration::from_secs(60),
    );
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let tests = stems(&checkout("verification/rc11/litmus"), ".litmus");
    let declared = parsed(&checkout("verification/rc11/expected.json"));
    let Value::Object(declared) = member(&declared, "tests") else {
        panic!("the declaration's tests are an object");
    };
    assert_eq!(tests.len(), declared.len());
    assert_eq!(stems(&received, ".argv"), tests);
    for name in &tests {
        let recorded = lane.read(&format!("evidence/herd-{name}.argv"));
        let recorded: Vec<&str> = recorded.lines().collect();
        let sent = read_file(&received.join(format!("{name}.argv")));
        assert_eq!(recorded, sent.lines().collect::<Vec<_>>(), "{name}");
        assert_eq!(
            recorded.get(1..5),
            Some(["-model", "rc11.cat", "-speedcheck", "false"].as_slice()),
            "{name}"
        );
    }
}

/// `checker_lane` runs the rc11 lane in a fixture tree with a stand-in `herd7` that runs `resolve`
/// for each litmus test. The lane's judge is the tool `judge-rc11`.
fn checker_lane(lane: &Lane, resolve: &str) -> (Run, PathBuf) {
    built(lane);
    let library = herd_library(lane);
    let stubs = lane.path("lock-bin");
    made(&stubs);
    executable(
        &stubs.join("herd7"),
        &format!(
            concat!(
                "#!/usr/bin/env bash\n",
                "case \"$1\" in -version) echo \"7.58, Rev: stub\"; exit 0 ;; -libdir) echo \"$HERD_LIBDIR\"; exit 0 ;; esac\n",
                "{}",
            ),
            resolve
        ),
    );
    let root = lane.path("root");
    made(&root);
    for name in ["scripts", "verification", "quint"] {
        symlink(checkout(name), root.join(name)).unwrap_or_else(|error| panic!("{name}: {error}"));
    }
    let lock = root.join("Cargo.lock");
    written(&lock, "# tracked\n");
    let mut path = OsString::from(&stubs);
    path.push(":");
    path.push(led_by(&lane.bin()));
    let mut command = lane.lane(&root, &checkout(SCRIPT), &["rc11"]);
    command
        .env("PATH", &path)
        .env("LOCK_FILE", &lock)
        .env("HERD_LIBDIR", &library);
    (lane.run_within(command, Duration::from_secs(120)), lock)
}

/// The stand-in herd7 appends to the starting directory's `Cargo.lock`. The judge writes
/// `receipt.json` in the evidence directory, so the file's absence shows the lane ended first.
#[test]
fn a_checker_lane_whose_lock_changed_ends_ahead_of_its_judgment() {
    let lane = Lane::new();
    let (step, lock) = checker_lane(&lane, "printf \"# resolved\\n\" >> \"$LOCK_FILE\"\n");
    assert!(
        read_file(&lock).contains("# resolved\n"),
        "the stand-in herd7 wrote the lock"
    );
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    assert_eq!(
        lane.read("evidence/failure.txt"),
        format!("{LOCK_REASON}\n")
    );
    assert!(!exists(&lane.path("evidence/receipt.json")));
}

/// The control isolates the lock change as the reason the checker lane stops before judgment. With
/// the lock as it stood, the judge runs, writes `receipt.json` and refuses the stand-in library's
/// closure with code 2. The lane records that code in `exit.txt` and the refusal message in
/// `failure.txt`.
#[test]
fn a_checker_lane_whose_lock_stays_reaches_its_judgment() {
    let lane = Lane::new();
    let (step, lock) = checker_lane(&lane, "");
    assert_eq!(read_file(&lock), "# tracked\n");
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    assert_eq!(
        lane.read("evidence/exit.txt"),
        "2\n",
        "{}{}",
        step.stdout,
        step.stderr
    );
    assert!(exists(&lane.path("evidence/receipt.json")));
    let failure = lane.read("evidence/failure.txt");
    assert!(
        failure.starts_with("the RC11 judgment refused: "),
        "{failure}"
    );
}

const JUDGED: [&str; 3] = ["report.json", "receipt.json", "credit.json"];

/// One report serves the three lanes: it holds the members that the credited summaries of the
/// RC11, GenMC and Verus lanes read.
const EARLIER: &str = "{\"credited\": true, \"tests\": {}, \"cases\": {}, \"results\": {\"verified\": 0, \"items\": []}}\n";

/// The summary step appends to the lane's summary file, so `summarized` empties that file first
/// and returns the text of this one step.
fn summarized(lane: &Lane, words: &[&str]) -> String {
    let summary = lane.path("summary.md");
    cleared(&summary);
    let step = lane_run(lane, top(), words, &[], Duration::from_secs(120));
    assert_eq!(step.code, Some(0), "{words:?}: {step:?}");
    lane.read("summary.md")
}

/// The planted evidence represents a credited run that precedes the invocation under test.
fn planted(lane: &Lane) -> PathBuf {
    let root = lane.path("root");
    made(&root);
    written(&root.join("Cargo.lock"), "# tracked\n");
    made(&lane.path("evidence"));
    for name in JUDGED {
        written(&lane.path("evidence").join(name), EARLIER);
    }
    root
}

#[test]
fn a_checker_run_stopped_in_its_first_lock_digest_is_summarized_red_behind_a_credited_run() {
    let rows: [(&[&str], &[&str], &str); 4] = [
        (&["rc11"], &["summary", "rc11"], "RC11 litmus oracle"),
        (&["verus"], &["summary", "verus"], "Verus proofs"),
        (
            &["genmc", "pr"],
            &["summary", "genmc", "pr"],
            "GenMC pr profile",
        ),
        (
            &["genmc", "pr", "credit_model"],
            &["summary", "genmc", "pr"],
            "GenMC pr profile",
        ),
    ];
    for (words, summary, title) in rows {
        let lane = Lane::new();
        let root = planted(&lane);
        let credited = format!("### {title}: credited");
        let earlier = summarized(&lane, summary);
        assert!(
            earlier.contains(&credited),
            "{words:?}: the earlier run: {earlier}"
        );
        written(&lane.path("evidence/failure.txt"), "an earlier refusal\n");
        let command = lane.lane(&root, &checkout(SCRIPT), words);
        let (status, stdout, stderr) =
            stopped_in_the_lock_digest(&lane, command, &format!("{words:?}"));
        assert_eq!(status.code(), Some(143), "{words:?}: {stdout}{stderr}");
        assert_eq!(lane.read("evidence/exit.txt"), "143\n", "{words:?}");
        let stopped = summarized(&lane, summary);
        assert!(
            stopped.contains(&format!("### {title}: red")) && !stopped.contains(&credited),
            "{words:?}: the stopped run: {stopped}"
        );
        assert!(
            stopped.contains("reason: the judgment did not run"),
            "{words:?}: the stopped run states an earlier run's refusal: {stopped}"
        );
        for name in JUDGED.into_iter().chain(["failure.txt"]) {
            assert!(
                !exists(&lane.path("evidence").join(name)),
                "{words:?}: {name} of an earlier run stands beside the stop's 143"
            );
        }
    }
}

#[test]
fn an_rc11_or_a_verus_run_ends_at_a_linked_or_stepped_evidence_path_with_its_records_kept() {
    for name in ["rc11", "verus"] {
        let lane = Lane::new();
        let (root, archive) = (lane.path("root"), lane.path("archive"));
        made(&root);
        written(&root.join("Cargo.lock"), "# tracked\n");
        made(&archive);
        for record in JUDGED {
            written(&archive.join(record), EARLIER);
        }
        let link = lane.path("linked");
        symlink(&archive, &link).expect("the link is made");
        for path in [link, lane.path("evidence/../archive")] {
            let mut command = lane.lane(&root, &checkout(SCRIPT), &[name]);
            command.env("EVIDENCE", &path);
            let step = lane.run_within(command, Duration::from_secs(120));
            for record in JUDGED {
                assert_eq!(
                    read_file(&archive.join(record)),
                    EARLIER,
                    "{name}: {record} behind {}: {step:?}",
                    path.display()
                );
            }
            assert_eq!((step.code, step.stdout.as_str()), (Some(2), ""), "{step:?}");
            assert_eq!(
                step.stderr,
                format!(
                    "{name}: the evidence path is a symbolic link or holds a `..` step: {}\n",
                    lane.quoted(&path)
                )
            );
        }
    }
}

#[test]
fn a_genmc_call_with_no_profile_keeps_the_records_of_an_earlier_run() {
    let lane = Lane::new();
    let root = planted(&lane);
    let step = lane.run_within(
        lane.lane(&root, &checkout(SCRIPT), &["genmc", ""]),
        Duration::from_secs(120),
    );
    assert_eq!(step.code, Some(1), "{step:?}");
    assert!(
        step.stderr
            .contains("usage: rust-lane.sh genmc pr|scheduled [CASE...]"),
        "{step:?}"
    );
    for name in JUDGED {
        assert_eq!(
            lane.read(&format!("evidence/{name}")),
            EARLIER,
            "{name}: {step:?}"
        );
    }
}
