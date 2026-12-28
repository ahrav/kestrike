//! The rc11 lane cases use a stand-in `herd7`. The checker lanes' lock case and its control run the
//! rc11 lane in a fixture tree. The checker lanes' stop case starts each lane in a directory that
//! contains only `Cargo.lock`.

use std::ffi::OsString;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use super::kani::left::{
    Left, Unwritable, assert_own_summary_replaced, assert_stopped_in_the_lock_digest,
    bound_by_the_mode, stopped_in_the_lock_digest,
};
use super::kani::tools_in;
use super::{
    SCRIPT, checkout, cleared, commands, exists, lane_run, made, member, names, parsed, read_file,
    string, written,
};
use kestrike_tools::json::{Object, Value};

use crate::chaos_receipt_replay::defaulted;
use crate::pre_push_checks::push::{Run, signal, top};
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
    for name in ["rc11.cat", "aarch64.cat", "stdlib.cat"] {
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
    // The lane starts the launcher once for each litmus test and for each step of its judge, and
    // each start waits for Cargo's lock on `target/tools` beside the lanes of the other cases of
    // this executable. The limit bounds the lane's own work on the clock of `run_at_work`, which
    // stands still through a wait of up to five seconds with no new processor time.
    let mut command = lane.lane(top(), Path::new(SCRIPT), &["rc11"]);
    command
        .env("HERD_LIBDIR", &library)
        .env("STUB_RECEIVED", &received);
    let step = lane.run_at_work(command, Duration::from_secs(120));
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let mut ran = Vec::new();
    for (set, held, model) in [
        ("rc11", "evidence", "rc11.cat"),
        ("aarch64", "evidence/aarch64", "aarch64.cat"),
    ] {
        let tests = stems(&checkout(&format!("verification/{set}/litmus")), ".litmus");
        let declared = parsed(&checkout(&format!("verification/{set}/expected.json")));
        let Value::Object(declared) = member(&declared, "tests") else {
            panic!("the declaration's tests are an object");
        };
        assert_eq!(tests.len(), declared.len(), "{set}");
        for name in &tests {
            let recorded = lane.read(&format!("{held}/herd-{name}.argv"));
            let recorded: Vec<&str> = recorded.lines().collect();
            let sent = read_file(&received.join(format!("{name}.argv")));
            assert_eq!(recorded, sent.lines().collect::<Vec<_>>(), "{name}");
            assert_eq!(
                recorded.get(1..5),
                Some(["-model", model, "-speedcheck", "false"].as_slice()),
                "{name}"
            );
        }
        ran.extend(tests);
    }
    ran.sort();
    assert_eq!(stems(&received, ".argv"), ran);
    let identified = parsed(&lane.path("evidence/aarch64/identity.json"));
    let Value::Object(closure) = member(&identified, "closure") else {
        panic!("the identity's closure is an object");
    };
    let models: Vec<String> = closure.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(models, ["aarch64.cat", "stdlib.cat"]);
    let k0 = checkout("verification/aarch64/litmus/K0-clock-writer-fenced.litmus");
    assert_eq!(
        member(member(&identified, "tests"), "K0-clock-writer-fenced"),
        &Value::String(super::digest(&k0).into())
    );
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

/// The stand-in herd7 appends to the starting directory's `Cargo.lock`. Each judge writes
/// `receipt.json` in its set's evidence directory. The lock change stops the lane before either
/// judge runs.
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
    for receipt in ["evidence/receipt.json", "evidence/aarch64/receipt.json"] {
        assert!(!exists(&lane.path(receipt)), "{receipt}");
    }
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
    assert!(exists(&lane.path("evidence/aarch64/receipt.json")));
    assert!(!exists(&lane.path("evidence/receipt.json")));
    let failure = lane.read("evidence/failure.txt");
    assert!(
        failure.starts_with("the aarch64 judgment refused: "),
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
    crate::rust_lane::tool::evidenced(&root);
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
fn an_rc11_run_ends_at_a_linked_set_directory_with_the_records_behind_the_link_kept() {
    let lane = Lane::new();
    let (root, archive) = (planted(&lane), lane.path("archive"));
    made(&archive);
    let records = ["report.json", "receipt.json"];
    for record in records {
        written(&archive.join(record), EARLIER);
    }
    let linked = lane.path("evidence/aarch64");
    symlink(&archive, &linked).expect("the link is made");
    let summary = ["summary", "rc11"];
    let earlier = summarized(&lane, &summary);
    assert!(
        earlier.contains("### RC11 litmus oracle: credited"),
        "the earlier run: {earlier}"
    );
    written(&lane.path("evidence/failure.txt"), "an earlier refusal\n");
    let step = lane.run_within(
        lane.lane(&root, &checkout(SCRIPT), &["rc11"]),
        Duration::from_secs(120),
    );
    for record in records {
        assert_eq!(
            read_file(&archive.join(record)),
            EARLIER,
            "{record}: {step:?}"
        );
    }
    assert_eq!((step.code, step.stdout.as_str()), (Some(2), ""), "{step:?}");
    assert_eq!(
        step.stderr,
        format!(
            "rc11: the evidence directory of the set aarch64 is a symbolic link: {}\n",
            lane.quoted(&linked)
        )
    );
    for name in JUDGED.into_iter().chain(["failure.txt"]) {
        assert!(
            !exists(&lane.path("evidence").join(name)),
            "{name} of the earlier run stands behind the refusal"
        );
    }
    let refused = summarized(&lane, &summary);
    assert!(
        refused.contains("### RC11 litmus oracle: red") && !refused.contains(": credited"),
        "the refused run: {refused}"
    );
}

#[test]
fn an_rc11_run_unlinks_its_record_names_ahead_of_its_runs_and_writes_through_no_link_left_there() {
    let lane = Lane::new();
    built(&lane);
    let library = herd_library(&lane);
    executable(
        &lane.bin().join("herd7"),
        concat!(
            "#!/usr/bin/env bash\n",
            "case \"$1\" in -version) echo \"7.58, Rev: stub\"; exit 0 ;; -libdir) echo \"$HERD_LIBDIR\"; exit 0 ;; esac\n",
            "graphs=\n",
            "while [ $# -gt 1 ]; do [ \"$1\" != -o ] || graphs=$2; shift; done\n",
            "[ -z \"$graphs\" ] || echo graph > \"$graphs/$(basename \"$1\" .litmus).dot\"\n",
            "echo stub\n",
        ),
    );
    let (evidence, kept) = (lane.path("evidence"), lane.path("kept"));
    let set = evidence.join("aarch64");
    made(&set);
    made(&kept.join("graphs"));
    made(&evidence.join("graphs"));
    let linked = [
        (
            evidence.join("herd-L1-both-fences.txt"),
            "root-linked",
            false,
        ),
        (evidence.join("herd-L1-both-fences.argv"), "root-hard", true),
        (evidence.join("identity-aarch64.txt"), "log-linked", false),
        (
            set.join("herd-K0-clock-writer-fenced.txt"),
            "set-linked",
            false,
        ),
        (
            set.join("herd-K0-clock-writer-fenced.exit"),
            "set-hard",
            true,
        ),
        (set.join("exit.txt"), "set-exit", true),
        (
            evidence.join("graphs/L1-both-fences.dot"),
            "graph-linked",
            false,
        ),
        (evidence.join("graphs/L0-no-fences.dot"), "graph-hard", true),
    ];
    for (name, target, hard) in &linked {
        let target = kept.join(target);
        written(&target, "kept\n");
        if *hard {
            std::fs::hard_link(&target, name).expect("the hard link is made");
        } else {
            symlink(&target, name).expect("the link is made");
        }
    }
    symlink(kept.join("graphs"), set.join("graphs")).expect("the link is made");
    let fifo = set.join("herd-K1-clock-writer-fence-dropped.txt");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("mkfifo starts");
    assert!(status.success(), "mkfifo: {status}");
    let graph = evidence.join("graphs/L2a-park-fence-dropped.dot");
    super::kani::left::fifo(&graph);
    let retired = [
        evidence.join("herd-Z9-retired.txt"),
        set.join("herd-K9-retired.txt"),
        set.join("herd-K9-retired.exit"),
    ];
    let judged = [set.join("report.json"), set.join("receipt.json")];
    for stale in retired.iter().chain(&judged) {
        written(stale, "an earlier run\n");
    }
    let step = lane_run(
        &lane,
        top(),
        &["rc11"],
        &[("HERD_LIBDIR", library.as_os_str())],
        Duration::from_secs(120),
    );
    assert_eq!(step.code, Some(1), "{step:?}");
    for (name, target, _) in &linked {
        assert_eq!(
            read_file(&kept.join(target)),
            "kept\n",
            "the run wrote through {}",
            name.display()
        );
    }
    let graphs = std::fs::symlink_metadata(set.join("graphs")).expect("the graph directory stands");
    assert!(graphs.is_dir(), "the link at the graph directory stayed");
    assert_eq!(
        std::fs::read_dir(kept.join("graphs"))
            .expect("lists")
            .count(),
        0
    );
    let replaced = std::fs::symlink_metadata(&fifo).expect("the transcript stands");
    assert!(
        replaced.is_file(),
        "the FIFO stayed at the transcript's name"
    );
    assert_eq!(read_file(&fifo), "stub\n");
    assert_eq!(
        lane.read("evidence/aarch64/herd-K0-clock-writer-fenced.txt"),
        "stub\n"
    );
    for name in ["L0-no-fences", "L1-both-fences", "L2a-park-fence-dropped"] {
        let graph = evidence.join(format!("graphs/{name}.dot"));
        let entry = std::fs::symlink_metadata(&graph).expect("the graph stands");
        assert!(
            entry.is_file(),
            "the entry of an earlier run stayed at the graph of {name}"
        );
        assert_eq!(read_file(&graph), "graph\n", "{name}");
    }
    assert_eq!(
        lane.read("evidence/aarch64/exit.txt"),
        "2\n",
        "the lane judges the set aarch64 first, and its judge refuses the stand-in's closure"
    );
    let (report, receipt) = (parsed(&judged[0]), parsed(&judged[1]));
    assert_eq!(
        (
            member(&report, "credited"),
            member(member(&receipt, "selection"), "credited")
        ),
        (&Value::Bool(false), &Value::Bool(false)),
        "the report and the receipt of the set aarch64 are this run's own"
    );
    for stale in &retired {
        assert!(
            !exists(stale),
            "{} of an earlier run stayed",
            stale.display()
        );
    }
}

#[test]
fn a_stop_ahead_of_the_rc11_lane_s_function_writes_143_through_no_entry_left_at_exit_txt() {
    for kind in Left::ALL {
        let lane = Lane::new();
        let root = planted(&lane);
        let command = lane.lane(&root, &checkout(SCRIPT), &["rc11"]);
        assert_stopped_in_the_lock_digest(&lane, &lane.path("evidence"), command, kind);
    }
}

#[test]
fn a_stop_in_a_lane_that_started_without_noclobber_writes_143_through_no_entry_left_at_exit_txt() {
    for kind in Left::ALL {
        let lane = Lane::new();
        let root = planted(&lane);
        let command = lane.lane(&root, &checkout(SCRIPT), &["verus"]);
        assert_stopped_in_the_lock_digest(&lane, &lane.path("evidence"), command, kind);
    }
}

#[test]
fn an_rc11_run_ends_with_one_sentence_at_a_set_directory_it_cannot_list() {
    let lane = Lane::new();
    built(&lane);
    let library = herd_library(&lane);
    stub_herd(&lane);
    let set = lane.path("evidence/aarch64");
    made(&set);
    let stale = set.join("herd-K9-retired.txt");
    written(&stale, "an earlier run\n");
    let mode = |mode| {
        std::fs::set_permissions(&set, std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    };
    mode(0o300);
    let listed = std::fs::read_dir(&set).is_ok();
    let step = lane_run(
        &lane,
        top(),
        &["rc11"],
        &[("HERD_LIBDIR", library.as_os_str())],
        Duration::from_secs(120),
    );
    mode(0o700);
    assert_eq!(step.code, Some(1), "{step:?}");
    if listed {
        assert!(!exists(&stale), "{step:?}");
        return;
    }
    let sentence = "the lane cannot list the evidence directory of the set aarch64 to unlink an \
                    earlier run's records there, and starts no run of the set\n";
    assert_eq!(lane.read("evidence/failure.txt"), sentence, "{step:?}");
    assert!(
        step.stdout.contains(&format!("::error::{sentence}")),
        "{step:?}"
    );
    assert_eq!(read_file(&stale), "an earlier run\n");
    assert!(
        !exists(&set.join("identity.json")),
        "a run of the set started behind the directory the lane could not list"
    );
}

fn stub_herd(lane: &Lane) {
    executable(
        &lane.bin().join("herd7"),
        concat!(
            "#!/usr/bin/env bash\n",
            "case \"$1\" in -version) echo \"7.58, Rev: stub\"; exit 0 ;; -libdir) echo \"$HERD_LIBDIR\"; exit 0 ;; esac\n",
            "echo stub\n",
        ),
    );
}

#[test]
fn an_rc11_run_that_cannot_unlink_a_set_s_records_starts_no_run_and_replaces_its_own_summary() {
    for kind in Left::ALL {
        let lane = Lane::new();
        built(&lane);
        let library = herd_library(&lane);
        stub_herd(&lane);
        let evidence = lane.path("evidence");
        made(&evidence.join("herd-retired.argv"));
        let row = format!("{kind:?}");
        let failure = assert_own_summary_replaced(&lane, &evidence, kind, &row, || {
            let mut command = lane.lane(top(), Path::new(SCRIPT), &["rc11"]);
            command
                .env("HERD_LIBDIR", &library)
                .env_remove("GITHUB_STEP_SUMMARY");
            lane.run_within(command, Duration::from_secs(120))
        });
        assert!(
            failure.starts_with(
                "the lane could not unlink an earlier run's records of the set rc11: "
            ) && failure.contains("herd-retired.argv"),
            "{row}: {failure}"
        );
        assert!(
            !exists(&evidence.join("identity.json")),
            "{row}: a run of the set started behind the refused unlink"
        );
    }
}

const SUMMARY_KEPT: &str =
    "rust-lane.sh: the lane could not unlink summary.md in the evidence and wrote no line there: ";

#[test]
fn an_rc11_run_that_cannot_unlink_the_entry_at_its_own_summary_writes_no_line_through_it() {
    for kind in Left::ALL {
        let lane = Lane::new();
        let root = planted(&lane);
        let (evidence, kept) = (lane.path("evidence"), lane.path("outside.md"));
        let row = format!("{kind:?}");
        kind.plant(&kept, &evidence.join("summary.md"), "- an earlier line\n");
        let mut command = lane.lane(&root, &checkout(SCRIPT), &["rc11"]);
        command.env_remove("GITHUB_STEP_SUMMARY");
        bound_by_the_mode(&mut command);
        let step = {
            let _held = Unwritable::new(&evidence);
            lane.run_within(command, Duration::from_secs(120))
        };
        assert_eq!(step.code, Some(1), "{row}: {step:?}");
        assert!(step.stderr.contains(SUMMARY_KEPT), "{row}: {step:?}");
        assert!(
            kind.intact(&kept, "- an earlier line\n"),
            "{row}: the refusal wrote through the entry it could not unlink: {step:?}"
        );
    }
}

#[test]
fn an_rc11_run_that_cannot_unlink_the_link_at_a_graph_directory_starts_no_run_of_the_set() {
    let lane = Lane::new();
    built(&lane);
    let library = herd_library(&lane);
    stub_herd(&lane);
    let (set, kept) = (lane.path("evidence/aarch64"), lane.path("kept"));
    made(&set);
    made(&kept);
    symlink(&kept, set.join("graphs")).expect("the link is made");
    let mut command = lane.lane(top(), Path::new(SCRIPT), &["rc11"]);
    command.env("HERD_LIBDIR", &library);
    bound_by_the_mode(&mut command);
    let step = {
        let _held = Unwritable::new(&set);
        lane.run_within(command, Duration::from_secs(120))
    };
    assert_eq!(step.code, Some(1), "{step:?}");
    let failure = lane.read("evidence/failure.txt");
    assert!(
        failure.starts_with(
            "the lane could not unlink the link at the graph directory of the set aarch64: "
        ),
        "{failure}: {step:?}"
    );
    let graphs = std::fs::symlink_metadata(set.join("graphs")).expect("the entry stands");
    assert!(graphs.file_type().is_symlink(), "{step:?}");
    assert_eq!(std::fs::read_dir(&kept).expect("lists").count(), 0);
    assert!(
        !exists(&set.join("identity.json")),
        "a run of the set started behind the refused unlink"
    );
}

fn transcript(name: &str, declared: &Value) -> String {
    let sometimes = string(member(declared, "outcome")) == "Sometimes";
    let (verdict, observed, positive) = if sometimes {
        ("Ok", "Sometimes", 1)
    } else {
        ("No", "Never", 0)
    };
    format!(
        "Test {name} {}\nStates 4\n0:r0=0; 1:r0=0;\n{verdict}\nWitnesses\n\
         Positive: {positive} Negative: 3\nCondition {}\n\
         Observation {name} {observed} {positive} 3\nTime {name} 0.00\nHash=0123abcd\n",
        string(member(declared, "header")),
        string(member(declared, "condition")),
    )
}

fn credited_top(lane: &Lane) -> (PathBuf, Vec<(&'static str, OsString)>) {
    let library = herd_library(lane);
    let (top, transcripts) = (tools_in(lane.path("top")), lane.path("transcripts"));
    made(&transcripts);
    written(&top.join("Cargo.lock"), "# tracked\n");
    let copied = |file: &str| {
        made(top.join(file).parent().expect("a file has a directory"));
        std::fs::copy(checkout(file), top.join(file))
            .unwrap_or_else(|error| panic!("{file}: {error}"));
    };
    for catalog in [
        "scripts/test-inventory.json",
        "scripts/test-registry.json",
        "verification/obligations.json",
    ] {
        copied(catalog);
    }
    let pinned = Value::String(super::digest(&library.join("stdlib.cat")).into());
    for set in ["rc11", "aarch64"] {
        let expected = format!("verification/{set}/expected.json");
        let mut declared = parsed(&checkout(&expected));
        let mut closure = Object::new();
        closure.insert(format!("{set}.cat").as_str(), pinned.clone());
        closure.insert("stdlib.cat", pinned.clone());
        let Value::Object(members) = &mut declared else {
            panic!("the declaration is an object");
        };
        members.insert("closure", Value::Object(closure));
        let Value::Object(tests) = member(&declared, "tests") else {
            panic!("the declaration's tests are an object");
        };
        for (name, test) in tests.iter() {
            let name = name.to_string();
            copied(&format!("verification/{set}/litmus/{name}.litmus"));
            written(
                &transcripts.join(format!("{name}.txt")),
                transcript(&name, test),
            );
        }
        written(&top.join(&expected), kestrike_tools::json::text(&declared));
    }
    executable(
        &lane.bin().join("herd7"),
        concat!(
            "#!/usr/bin/env bash\n",
            "case \"$1\" in -version) echo \"7.58, Rev: stub\"; exit 0 ;; -libdir) echo \"$HERD_LIBDIR\"; exit 0 ;; esac\n",
            "cat \"$STUB_TRANSCRIPTS/$(basename \"${@: -1}\" .litmus).txt\"\n",
        ),
    );
    let env = vec![
        ("HERD_LIBDIR", library.into_os_string()),
        ("STUB_TRANSCRIPTS", transcripts.into_os_string()),
    ];
    (top, env)
}

const HELD_GIT: &str = r#"#!/usr/bin/env bash
if [[ "$*" == *'HEAD^{commit}' ]] && [ ! -e "$STUB_REACHED" ]; then
  : > "$STUB_REACHED"
  for ((look = 0; look < 6000; look++)); do
    [ ! -e "$STUB_SENT" ] || break
    sleep 0.01
  done
  [ -e "$STUB_SENT" ] || exit 96
fi
PATH=${PATH#*:} exec git "$@"
"#;

#[test]
fn an_rc11_run_stopped_ahead_of_its_first_set_s_judgment_leaves_no_report_and_a_red_summary() {
    let lane = Lane::new();
    let (top, env) = credited_top(&lane);
    let started = || {
        let mut command = lane.lane(&top, &checkout(SCRIPT), &["rc11"]);
        command.envs(env.iter().map(|(name, value)| (name, value)));
        command
    };
    let summary = ["summary", "rc11"];
    let earlier = lane.path("evidence/summary.md");
    made(&lane.path("evidence"));
    written(&earlier, "- an earlier line\n");
    let mut unnamed = started();
    unnamed.env_remove("GITHUB_STEP_SUMMARY");
    let whole = lane.run_within(unnamed, Duration::from_secs(120));
    assert_eq!(whole.code, Some(0), "{whole:?}");
    assert!(!exists(&lane.path("evidence/failure.txt")), "{whole:?}");
    assert!(
        !exists(&earlier),
        "the summary of an earlier run stands in the evidence: {whole:?}"
    );
    for exit in ["evidence/exit.txt", "evidence/aarch64/exit.txt"] {
        assert_eq!(lane.read(exit), "0\n", "{exit}");
    }
    let credited = summarized(&lane, &summary);
    assert!(
        credited.contains("### RC11 litmus oracle: credited"),
        "the whole run: {credited}"
    );
    let stand_in = lane.bin().join("git");
    executable(&stand_in, HELD_GIT);
    let (reached, sent) = (lane.path("judgment-reached"), lane.path("stop-sent"));
    let mut command = started();
    command
        .env("STUB_REACHED", &reached)
        .env("STUB_SENT", &sent);
    defaulted(&mut command, &[libc::SIGTERM]);
    let child = lane.start(command);
    let begun = Instant::now();
    while !exists(&reached) {
        assert!(!child.ended(), "the lane ended ahead of its judgments");
        assert!(
            begun.elapsed() < Duration::from_secs(120),
            "the lane never reached a judgment"
        );
        thread::sleep(Duration::from_millis(10));
    }
    signal(child.pid(), libc::SIGTERM);
    written(&sent, "");
    let (status, stdout, stderr) = child.wait(Duration::from_secs(120));
    std::fs::remove_file(&stand_in).expect("the stand-in is removed");
    assert_eq!(status.code(), Some(143), "{stdout}{stderr}");
    assert_eq!(lane.read("evidence/exit.txt"), "143\n");
    for record in [
        "evidence/report.json",
        "evidence/receipt.json",
        "evidence/failure.txt",
    ] {
        assert!(
            !exists(&lane.path(record)),
            "{record} stands behind the stop: {stdout}{stderr}"
        );
    }
    assert_eq!(
        member(
            &parsed(&lane.path("evidence/aarch64/report.json")),
            "credited"
        ),
        &Value::Bool(true),
        "the stop arrived ahead of the credited report of the set aarch64"
    );
    let stopped = summarized(&lane, &summary);
    assert!(
        stopped.contains("### RC11 litmus oracle: red") && !stopped.contains(": credited"),
        "the stopped run: {stopped}"
    );
    assert!(
        stopped.contains("reason: the judgment did not run"),
        "the stopped run: {stopped}"
    );
}

const LOCK_GIT: &str = r#"#!/usr/bin/env bash
if [[ "$*" == *'HEAD^{commit}' ]] && echo judging >> "$STUB_REACHED" \
  && [ "$(wc -l < "$STUB_REACHED")" -eq "$STUB_AT" ]; then
  printf '# resolved\n' >> "$LOCK_FILE"
fi
PATH=${PATH#*:} exec git "$@"
"#;

#[test]
fn an_rc11_run_whose_lock_changes_in_a_judgment_ends_at_its_next_check_with_no_0() {
    for (at, judged) in [("1", false), ("2", true)] {
        let lane = Lane::new();
        let (top, env) = credited_top(&lane);
        let lock = top.join("Cargo.lock");
        executable(&lane.bin().join("git"), LOCK_GIT);
        let mut command = lane.lane(&top, &checkout(SCRIPT), &["rc11"]);
        command
            .envs(env.iter().map(|(name, value)| (name, value)))
            .env("STUB_REACHED", lane.path("judgment-reached"))
            .env("STUB_AT", at)
            .env("LOCK_FILE", &lock);
        let step = lane.run_within(command, Duration::from_secs(120));
        assert_eq!(step.code, Some(1), "{step:?}");
        assert_eq!(read_file(&lock), "# tracked\n# resolved\n", "{step:?}");
        assert_eq!(
            member(
                &parsed(&lane.path("evidence/aarch64/report.json")),
                "credited"
            ),
            &Value::Bool(true),
            "the lock changed ahead of the judgment of the set aarch64: {step:?}"
        );
        assert_eq!(
            lane.read("evidence/failure.txt"),
            format!("{LOCK_REASON}\n")
        );
        for record in ["evidence/report.json", "evidence/receipt.json"] {
            assert_eq!(
                exists(&lane.path(record)),
                judged,
                "{at}: {record}: {step:?}"
            );
        }
        assert!(!exists(&lane.path("evidence/exit.txt")), "{at}: {step:?}");
    }
}

#[test]
fn a_checker_lane_ends_at_a_linked_or_stepped_evidence_path_with_its_records_kept() {
    for words in [
        &["rc11"][..],
        &["verus"],
        &["kani-compare", "a_harness"],
        &["tag-compare-x86-64"],
        &["tag-compare-aarch64"],
        &["barriers"],
    ] {
        let name = words[0];
        let lane = Lane::new();
        let (root, archive) = (lane.path("root"), lane.path("archive"));
        made(&root);
        crate::rust_lane::tool::evidenced(&root);
        written(&root.join("Cargo.lock"), "# tracked\n");
        made(&archive);
        for record in JUDGED {
            written(&archive.join(record), EARLIER);
        }
        let link = lane.path("linked");
        symlink(&archive, &link).expect("the link is made");
        for path in [link, lane.path("evidence/../archive")] {
            let mut command = lane.lane(&root, &checkout(SCRIPT), words);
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

const SELECTED: &str = "{\"verdict\": \"credited\", \"baseline\": \"0123456789abcdef0123456789abcdef01234567\", \"targets\": {}, \"reason\": \"\"}\n";

fn fuzzed() -> String {
    let counts = "\"seeds\": 1, \"runs\": 5, \"seconds\": 1";
    let target = format!("{{{counts}, \"nonseed_pass\": 1}}");
    format!(
        "{{{counts}, \"campaign\": {target}, \"parsers\": {{\"record\": {target}, \"wire\": {target}}}}}\n"
    )
}

#[test]
fn a_run_stopped_in_its_first_lock_digest_is_summarized_red_behind_a_run_its_summary_credited() {
    let fuzzed = fuzzed();
    let selected = "selection credited";
    let rows: [(&[&str], &str, &str, &str, &str); 6] = [
        (
            &["workspace"],
            "report.json",
            SELECTED,
            "Workspace suite",
            selected,
        ),
        (
            &["campaigns"],
            "report.json",
            SELECTED,
            "Worker campaigns",
            selected,
        ),
        (
            &["miri"],
            "report.json",
            SELECTED,
            "Miri ownership corpus",
            selected,
        ),
        (
            &["fuzz-smoke"],
            "fuzz.json",
            &fuzzed,
            "Frame, campaign and parser fuzz smoke",
            "passed",
        ),
        (
            &["quint"],
            "report.json",
            EARLIER,
            "Quint models",
            "credited",
        ),
        (
            &["quint", "join"],
            "report.json",
            EARLIER,
            "Quint models",
            "credited",
        ),
    ];
    let (mut ended, mut expected) = (Vec::new(), Vec::new());
    for (words, record, text, title, verdict) in rows {
        let summary: &[&str] = &["summary", words[0]];
        for refused in [false, true] {
            let row = format!("{words:?}, an earlier refusal {refused}");
            let lane = Lane::new();
            let root = lane.path("root");
            made(&root);
            crate::rust_lane::tool::evidenced(&root);
            written(&root.join("Cargo.lock"), "# tracked\n");
            let evidence = lane.path("evidence");
            made(&evidence);
            written(&evidence.join(record), text);
            if words.contains(&"join") {
                made(&evidence.join("shards/one"));
            }
            let credited = format!("### {title}: {verdict}\n");
            let earlier = summarized(&lane, summary);
            assert!(
                earlier.starts_with(&credited),
                "{row}: the earlier run: {earlier}"
            );
            if refused {
                written(&evidence.join("failure.txt"), "an earlier refusal\n");
            }
            let command = lane.lane(&root, &checkout(SCRIPT), words);
            let (status, ..) = stopped_in_the_lock_digest(&lane, command, &row);
            let stopped = summarized(&lane, summary);
            let heading = stopped.lines().next().unwrap_or_default().to_owned();
            let left: Vec<&str> = [record, "failure.txt"]
                .into_iter()
                .filter(|name| exists(&evidence.join(name)))
                .collect();
            ended.push((
                row.clone(),
                status.code(),
                std::fs::read_to_string(evidence.join("exit.txt")).ok(),
                heading,
                stopped.contains(verdict) || stopped.contains("an earlier refusal"),
                left,
            ));
            expected.push((
                row,
                Some(143),
                Some("143\n".to_owned()),
                format!("### {title}: red"),
                false,
                Vec::new(),
            ));
        }
    }
    assert_eq!(ended, expected);
}

/// A directory at a record's name fails `rm -f` under every user ID.
#[test]
fn a_run_that_cannot_unlink_an_earlier_record_ends_with_one_sentence_ahead_of_its_lock_digest() {
    let rows: [(&[&str], &str); 6] = [
        (&["workspace"], "report.json"),
        (&["loom", "a_module"], "report.json"),
        (&["fuzz"], "fuzz.json"),
        (&["rc11"], "credit.json"),
        (&["genmc", "pr"], "report.json"),
        (&["verus"], "failure.txt"),
    ];
    for (words, record) in rows {
        let lane = Lane::new();
        let root = planted(&lane);
        let kept = lane.path("evidence").join(record).join("kept");
        if record != "failure.txt" {
            cleared(&lane.path("evidence").join(record));
        }
        made(&kept);
        executable(
            &lane.bin().join("sha256sum"),
            "#!/bin/sh\n: > \"$STUB_REACHED\"\nexit 1\n",
        );
        let mut command = lane.lane(&root, &checkout(SCRIPT), words);
        command.env("STUB_REACHED", lane.path("digest-reached"));
        let step = lane.run_within(command, Duration::from_secs(120));
        assert_eq!(step.code, Some(1), "{words:?}: {step:?}");
        let sentence = "the lane could not unlink an earlier run's records in the evidence, \
                        which its summary reads, and starts no run: ";
        let said = step
            .stdout
            .strip_prefix("::error::")
            .and_then(|said| said.strip_prefix(sentence))
            .unwrap_or_else(|| panic!("{words:?}: {step:?}"));
        assert!(
            said.lines().count() == 1 && said.contains(record),
            "{words:?}: {step:?}"
        );
        assert!(kept.is_dir(), "{words:?}: {step:?}");
        assert!(
            !exists(&lane.path("digest-reached")) && !exists(&lane.path("evidence/exit.txt")),
            "{words:?}: the run went on behind the failed unlink: {step:?}"
        );
        if record != "failure.txt" {
            assert_eq!(
                lane.read("evidence/failure.txt"),
                &step.stdout["::error::".len()..],
                "{words:?}"
            );
            assert_eq!(step.stderr, "", "{words:?}");
        }
    }
}

#[test]
fn a_selection_or_a_fuzz_run_ends_at_a_linked_or_stepped_evidence_path_with_its_record_kept() {
    let rows: [&[&str]; 10] = [
        &["workspace"],
        &["long-run"],
        &["campaigns"],
        &["search"],
        &["search-nightly"],
        &["isa-x86-64"],
        &["isa-aarch64"],
        &["loom", "a_module"],
        &["fuzz"],
        &["fuzz-smoke"],
    ];
    for words in rows {
        let lane = Lane::new();
        let (root, archive) = (lane.path("root"), lane.path("archive"));
        made(&root);
        written(&root.join("Cargo.lock"), "# tracked\n");
        made(&archive);
        let records = ["report.json", "fuzz.json", "failure.txt"];
        for record in records {
            written(&archive.join(record), EARLIER);
        }
        let link = lane.path("linked");
        symlink(&archive, &link).expect("the link is made");
        for path in [link, lane.path("evidence/../archive")] {
            let mut command = lane.lane(&root, &checkout(SCRIPT), words);
            command.env("EVIDENCE", &path);
            let step = lane.run_within(command, Duration::from_secs(120));
            for record in records {
                assert_eq!(
                    read_file(&archive.join(record)),
                    EARLIER,
                    "{words:?}: {record} behind {}: {step:?}",
                    path.display()
                );
            }
            assert_eq!((step.code, step.stdout.as_str()), (Some(2), ""), "{step:?}");
            assert_eq!(
                step.stderr,
                format!(
                    "{}: the evidence path is a symbolic link or holds a `..` step: {}\n",
                    words[0],
                    lane.quoted(&path)
                )
            );
        }
    }
}

#[test]
fn a_loom_call_with_no_module_keeps_the_record_of_an_earlier_run() {
    let lane = Lane::new();
    let root = planted(&lane);
    let step = lane.run_within(
        lane.lane(&root, &checkout(SCRIPT), &["loom"]),
        Duration::from_secs(120),
    );
    assert_eq!(step.code, Some(1), "{step:?}");
    assert!(
        step.stderr.contains("usage: rust-lane.sh loom MODULE"),
        "{step:?}"
    );
    assert_eq!(lane.read("evidence/report.json"), EARLIER, "{step:?}");
}

fn summary_records() -> Vec<(String, String)> {
    let script = read_file(&checkout(SCRIPT));
    let (_, behind) = script
        .split_once("\nSUMMARY_RECORD=(\n")
        .expect("the lane script opens the list SUMMARY_RECORD");
    let (rows, _) = behind
        .split_once("\n)\n")
        .expect("the lane script closes the list SUMMARY_RECORD");
    rows.lines()
        .map(|row| {
            let (lane, file) = row
                .strip_prefix("  ")
                .and_then(|row| row.split_once(':'))
                .unwrap_or_else(|| panic!("the row {row:?} is no lane, colon and file"));
            (lane.to_owned(), file.to_owned())
        })
        .collect()
}

#[test]
fn the_summary_prints_each_lane_of_the_record_list_and_no_other_lane() {
    let lane = Lane::new();
    let step = lane_run(
        &lane,
        top(),
        &["summary", "tsan"],
        &[],
        Duration::from_secs(120),
    );
    assert_eq!(step.code, Some(2), "{step:?}");
    let usage = step
        .stderr
        .strip_prefix("usage: rust-lane.sh summary ")
        .and_then(|usage| usage.strip_suffix('\n'))
        .unwrap_or_else(|| panic!("{step:?}"));
    let mut named: Vec<&str> = usage
        .split('|')
        .map(|form| form.split(' ').next().unwrap_or_default())
        .collect();
    named.sort_unstable();
    let rows = summary_records();
    let mut listed: Vec<&str> = rows.iter().map(|(lane, _)| lane.as_str()).collect();
    listed.sort_unstable();
    assert_eq!(named, listed);
    for (name, _) in &rows {
        let lane = Lane::new();
        made(&lane.path("evidence"));
        let step = lane_run(
            &lane,
            top(),
            &["summary", name, "pr"],
            &[],
            Duration::from_secs(120),
        );
        let printed = lane.read("summary.md");
        assert!(
            printed.starts_with("### ")
                && printed
                    .lines()
                    .next()
                    .is_some_and(|line| line.ends_with(": red")),
            "{name}: {step:?}: {printed}"
        );
    }
}
