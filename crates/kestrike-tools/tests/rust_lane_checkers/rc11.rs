//! The rc11 lane cases use a stand-in `herd7`. The checker lanes' lock case and its control run the
//! rc11 lane in a fixture tree.

use std::ffi::{OsStr, OsString};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{
    SCRIPT, checkout, commands, exists, lane_run, made, member, names, parsed, quoted, read_file,
    written,
};
use kestrike_tools::json::Value;

use crate::pre_push_checks::push::{Run, top, which};
use crate::restart::executable;
use crate::rust_lane::cancel::cancel;
use crate::rust_lane::lock::LOCK_REASON;
use crate::rust_lane::{Lane, led_by};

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

fn checker_lane(lane: &Lane, resolve: &str) -> (Run, PathBuf) {
    let stubs = lane.path("lock-bin");
    made(&stubs);
    executable(
        &stubs.join("python3"),
        &format!(
            concat!(
                "#!/usr/bin/env bash\ncase \"$1 $2\" in\n",
                "  *\"judge-rc11.py identity\" | *\"judge-rc11.py options\") exit 0 ;;\n",
                "  *\"judge-rc11.py judge\") printf \"{{}}\\n\" > \"$STUB_EVIDENCE/receipt.json\"\n",
                "    printf '{{\"reason\": \"stub\"}}\\n' > \"$STUB_EVIDENCE/report.json\"; exit 0 ;;\n",
                "esac\nexec {} \"$@\"\n",
            ),
            quoted(&which("python3"))
        ),
    );
    executable(
        &stubs.join("herd7"),
        &format!(
            concat!(
                "#!/usr/bin/env bash\n",
                "case \"$1\" in -version) echo \"7.58, Rev: stub\"; exit 0 ;; -libdir) echo /nonexistent; exit 0 ;; esac\n",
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
    let evidence = lane.path("evidence");
    let mut command = lane.lane(&root, &checkout(SCRIPT), &["rc11"]);
    command
        .env("PATH", &path)
        .env("LOCK_FILE", &lock)
        .env("STUB_EVIDENCE", OsStr::new(&evidence));
    (lane.run_within(command, Duration::from_secs(120)), lock)
}

/// The stand-in herd7 appends to the starting directory's `Cargo.lock`, and the stand-in judge
/// writes `receipt.json` in the evidence directory to signal that judgment ran.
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

/// The control isolates the lock change as the reason the checker lane stops before judgment.
#[test]
fn a_checker_lane_whose_lock_stays_reaches_its_judgment() {
    let lane = Lane::new();
    let (step, lock) = checker_lane(&lane, "");
    assert_eq!(read_file(&lock), "# tracked\n");
    assert_eq!(step.code, Some(0), "{}{}", step.stdout, step.stderr);
    assert!(exists(&lane.path("evidence/receipt.json")));
    assert!(!exists(&lane.path("evidence/failure.txt")));
}
