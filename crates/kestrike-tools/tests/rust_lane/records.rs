//! The cases start the lane in the checkout under the stand-ins of [`Lane`], and each asserts the
//! exit and the evidence of a lane that fails ahead of the lock check behind the dispatch. The case of
//! the mount check runs that function of the lane script alone.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::chaos_receipt_replay::defaulted;
use crate::pre_push_checks::push::{Run, top, which};
use crate::restart::{executable, shell_word};
use crate::rust_lane_deadline::{cut, lane_script};

use super::{Lane, MOUNT_LISTS, PRIVATE, namespaced, unrun};

const SCRIPT: &str = "scripts/rust-lane.sh";

/// The `rustup` stub forces `quarantine` down the lane's evidence-writing path.
#[test]
fn unguarded_command_failure_writes_evidence() {
    let lane = Lane::new();
    let rustup = format!(
        "#!/usr/bin/env bash\n[ -d {} ] || exec {} \"$@\"\nexit 1\n",
        shell_word(&lane.path("evidence")),
        shell_word(&which("rustup"))
    );
    executable(&lane.bin().join("rustup"), &rustup);
    let step = lane.run(lane.lane(top(), Path::new(SCRIPT), &["quarantine"]));
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let stood_in = step
        .stderr
        .lines()
        .any(|line| line == "tool.sh: rustup names no single host");
    assert!(stood_in, "the stand-in rustup ran: {}", step.stderr);
    assert!(
        lane.path("evidence/failure.txt").exists(),
        "{}",
        step.stderr
    );
    let failure = lane.read("evidence/failure.txt");
    assert!(failure.contains("failed at line"), "{failure}");
    let summary = lane.read("summary.md");
    assert!(summary.contains("- red: "), "{summary}");
}

/// `preflight` under a `bin/pkg-config` that prints a diagnostic, or an empty line, and exits 1:
/// each row checks for exit 1, `DPDK metadata unavailable in <pkgconfig path>` and the line of
/// the tool's word `answer` in `evidence/failure.txt`, which names the lane's first query and its
/// exit status and holds the diagnostic behind them, and a `- red: ` entry in `summary.md`.
#[test]
fn pin_discovery_failure_writes_evidence() {
    let lane = Lane::new();
    let pkgconfig = lane.path("pkgconfig");
    for diagnostic in ["Package libdpdk was not found", ""] {
        executable(
            &lane.bin().join("pkg-config"),
            &format!("#!/usr/bin/env bash\necho '{diagnostic}' >&2\nexit 1\n"),
        );
        let step = lane.run(lane.lane(top(), Path::new(SCRIPT), &["preflight"]));
        assert_eq!(step.code, Some(1), "{diagnostic:?}: {}", step.stderr);
        assert!(
            lane.path("evidence/failure.txt").exists(),
            "{diagnostic:?}: {}",
            step.stderr
        );
        let failure = lane.read("evidence/failure.txt");
        let reason = format!("DPDK metadata unavailable in {}", pkgconfig.display());
        assert!(failure.contains(&reason), "{diagnostic:?}: {failure}");
        assert!(failure.contains(diagnostic), "{diagnostic:?}: {failure}");
        // Both rows write to the same `failure.txt` and `summary.md`, and the empty diagnostic is
        // contained in any text, so the exact comparisons tie each row to its own records.
        let said = if diagnostic.is_empty() {
            String::new()
        } else {
            format!(": {diagnostic}")
        };
        let reason = format!(
            "{reason}: native-install: pkg-config --print-errors --exists libdpdk ended with \
             status 1 (row A1 of the table of an answer in crates/kestrike-tools/src/tools/native_install/reader.rs){said}"
        );
        assert_eq!(failure, format!("{reason}\n"));
        let summary = lane.read("summary.md");
        assert!(summary.contains("- red: "), "{diagnostic:?}: {summary}");
        let red = format!("- red: {reason}\n");
        let last = summary == red || summary.ends_with(&format!("\n{red}"));
        assert!(last, "{diagnostic:?}: {summary}");
    }
}

/// `loom credit_model` under `STUB_EXIT=124`, the code `deadline` returns when its timer wins: the
/// case asserts exit 1, `list failed` in `evidence/failure.txt` and `124` in `evidence/exit.txt`.
#[test]
fn a_step_whose_command_returns_124_records_the_exit() {
    let lane = Lane::new();
    let mut command = lane.lane(top(), Path::new(SCRIPT), &["loom", "credit_model"]);
    command.env("STUB_EXIT", "124");
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let failure = lane.read("evidence/failure.txt");
    assert!(failure.contains("list failed"), "{failure}");
    assert_eq!(lane.read("evidence/exit.txt"), "124\n");
}

const SHADOWS: &str = "unset() { echo unset >> \"$STARTUP_RECORD\"; return 0; }\n\
                       exit() { echo exit >> \"$STARTUP_RECORD\"; return 0; }\n\
                       trap 'echo \"target ${LANE_TARGET-unset}\" >> \"$STARTUP_RECORD\"' EXIT\n";

/// Bash prefixes `OFF` with the script name and line number when the lane's head finds posix mode
/// off.
const OFF: &str = ": SHELLOPTS[1]: POSIXLY_CORRECT does not turn posix mode on, so a function can \
                   stand in for a builtin the lane runs\n";

fn started(lane: &Lane, state: &str) -> Run {
    let text = format!("echo ran >> \"$STARTUP_RECORD\"\n{state}");
    lane.tree()
        .create(Path::new("startup"), text.as_bytes())
        .expect("the startup file is created");
    let mut command = lane.lane(top(), Path::new(SCRIPT), &[]);
    command
        .env("BASH_ENV", lane.path("startup"))
        .env("STARTUP_RECORD", lane.path("startup-record.txt"));
    lane.run(command)
}

fn numbered(stderr: &str, words: &str) -> bool {
    stderr
        .strip_prefix("scripts/rust-lane.sh: line ")
        .and_then(|rest| rest.strip_suffix(words))
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

#[test]
fn a_lane_that_cannot_enter_posix_mode_ends_at_its_head_ahead_of_a_function_named_for_a_builtin() {
    let control = Lane::new();
    let got = started(&control, SHADOWS);
    assert_eq!(got.code, Some(2), "{got:?}");
    assert!(got.stderr.starts_with("usage: rust-lane.sh "), "{got:?}");
    assert_eq!(
        control.read("startup-record.txt"),
        "ran\ntarget unset\n",
        "the head clears both functions"
    );
    assert!(control.path("evidence").is_dir(), "{got:?}");

    for state in [
        "declare -r POSIXLY_CORRECT\n",
        "declare -n POSIXLY_CORRECT=LANE_TARGET\n",
    ] {
        let lane = Lane::new();
        let got = started(&lane, &format!("{SHADOWS}{state}"));
        assert_eq!(got.code, Some(1), "{state}: {got:?}");
        assert!(numbered(&got.stderr, OFF), "{state}: {got:?}");
        assert_eq!(got.stdout, "", "{state}: {got:?}");
        assert_eq!(
            lane.read("startup-record.txt"),
            "ran\ntarget unset\n",
            "{state}: neither function runs and the reference's target stays unset"
        );
        assert!(
            !lane.path("evidence").exists(),
            "{state}: the lane made its evidence"
        );
    }
}

/// The readonly function `printf` exits with status 0 when called. The head's `unset -f` fails on
/// the function, Bash reports the function on standard error, and the lane ends with status 2
/// before any call of `printf`.
#[test]
fn a_readonly_function_named_printf_leaves_the_head_s_refusal_at_status_2() {
    let lane = Lane::new();
    let got = started(&lane, "printf() { builtin exit 0; }\nreadonly -f printf\n");
    assert_eq!(got.code, Some(2), "{got:?}");
    let words = ": unset: printf: cannot unset: readonly function\n";
    assert!(numbered(&got.stderr, words), "{got:?}");
    assert_eq!(got.stdout, "", "{got:?}");
    assert_eq!(lane.read("startup-record.txt"), "ran\n");
    assert!(
        !lane.path("evidence").exists(),
        "the lane made its evidence"
    );
}

/// The exit traps of the lab step, the guest lane and the Quint lane each remove the directory that one name
/// holds. A startup file that makes one of the three names readonly keeps the head from clearing it. The
/// head's `unset` fails on the name, Bash reports the name on standard error, and the workspace lane ends
/// with status 2 and the head's line behind Bash's: ahead of its evidence directory and of each step.
#[test]
fn a_readonly_name_that_an_exit_trap_reads_ends_the_lane_at_its_head_with_status_2() {
    let line = "rust-lane.sh: LAB_DIR, QEMU_REFERENCE or QUINT_TOOLS does not unset, so the exit trap \
                that reads it could remove a directory this run did not make\n";
    for name in ["LAB_DIR", "QEMU_REFERENCE", "QUINT_TOOLS"] {
        let lane = Lane::new();
        lane.tree()
            .create(
                Path::new("startup"),
                format!("readonly {name}\n").as_bytes(),
            )
            .expect("the startup file is created");
        let mut command = lane.lane(top(), Path::new(SCRIPT), &["workspace"]);
        command
            .env("BASH_ENV", lane.path("startup"))
            .env("STUB_ENV", lane.path("cargo-env.txt"));
        let got = lane.run(command);
        assert_eq!(got.code, Some(2), "{name}: {got:?}");
        let (bash, head) = got
            .stderr
            .split_once('\n')
            .unwrap_or_else(|| panic!("{name}: two lines: {got:?}"));
        let words = format!(": unset: {name}: cannot unset: readonly variable\n");
        assert!(numbered(&format!("{bash}\n"), &words), "{name}: {got:?}");
        assert_eq!(head, line, "{name}: {got:?}");
        assert_eq!(got.stdout, "", "{name}: {got:?}");
        assert!(
            !lane.path("cargo-env.txt").exists(),
            "{name}: the stand-in Cargo ran"
        );
        assert!(
            !lane.path("evidence").exists(),
            "{name}: the lane made its evidence"
        );
    }
}

const QEMU_RECORDS: [&str; 24] = [
    "exit.txt",
    "failure.txt",
    "pins.txt",
    "list.txt",
    "ignored.txt",
    "selection.json",
    "qualified.json",
    "replay.txt",
    "run.txt",
    "report.json",
    "guest.json",
    "native-archive-rows.txt",
    "envelope.txt",
    "receipt.json",
    "credit.json",
    "build.txt",
    "guest-initrd.img",
    "guest.txt",
    "pkg-config.txt",
    "measure.txt",
    "native.txt",
    "native-archives.txt",
    "native-configure.txt",
    "native-lineage.txt",
];

const EARLIER: &str = "an earlier attempt\n";

fn seeded(lane: &Lane, relative: &str) {
    let (parent, name) = lane
        .tree()
        .parent(Path::new(relative), true)
        .expect("the seed's directory is made");
    parent
        .create(&name, EARLIER.as_bytes())
        .expect("the seed is created");
}

fn qemu(lane: &Lane, program: &str, words: &[&str]) -> Command {
    let mut command = lane.command(program);
    command
        .args(words)
        .current_dir(top())
        .env_remove("KESTRIKE_GUEST_INPUTS");
    command
}

fn provisioned(lane: &Lane, command: &mut Command) -> PathBuf {
    let named = |name: &str| lane.path(&format!("provisioned/{name}"));
    let reference = named("artifact.json");
    let inputs = format!(
        "KESTRIKE_GUEST_QEMU={}\nKESTRIKE_GUEST_KERNEL={}\nKESTRIKE_GUEST_INITRD={}\nKESTRIKE_GUEST_ARTIFACT={}\n",
        named("qemu").display(),
        named("bzImage").display(),
        named("initrd.img").display(),
        reference.display()
    );
    lane.tree()
        .create(Path::new("guest-inputs.env"), inputs.as_bytes())
        .expect("the inputs file is created");
    command.env("KESTRIKE_GUEST_INPUTS", lane.path("guest-inputs.env"));
    reference
}

#[test]
fn a_qemu_start_holds_no_record_of_an_earlier_attempt_and_removes_guest_where_it_is_accepted() {
    let shadows = "echo ran >> \"$STARTUP_RECORD\"\n\
                   rm() { echo rm >> \"$STARTUP_RECORD\"; return 0; }\n";
    for (startup, accepted) in [
        (None, false),
        (Some(shadows), false),
        (None, true),
        (Some(shadows), true),
    ] {
        let lane = Lane::new();
        for name in QEMU_RECORDS {
            seeded(&lane, &format!("evidence/{name}"));
        }
        seeded(&lane, "evidence/guest/run/guest.json");
        seeded(&lane, "evidence/toolchains.txt");
        let mut command = qemu(&lane, "bash", &[SCRIPT, "qemu"]);
        let failure = if accepted {
            let reference = provisioned(&lane, &mut command);
            format!(
                "the artifact reference {} is missing; the hardware build publishes it\n",
                reference.display()
            )
        } else {
            "KESTRIKE_GUEST_INPUTS is unset; the platform owner provisions the guest inputs file\n"
                .to_owned()
        };
        if let Some(text) = startup {
            lane.tree()
                .create(Path::new("startup"), text.as_bytes())
                .expect("the startup file is created");
            command
                .env("BASH_ENV", lane.path("startup"))
                .env("STARTUP_RECORD", lane.path("startup-record.txt"));
        }
        let step = lane.run(command);
        assert_eq!(step.code, Some(1), "{startup:?} {accepted}: {step:?}");
        assert_eq!(
            lane.read("evidence/failure.txt"),
            failure,
            "{startup:?} {accepted}: {step:?}"
        );
        for name in QEMU_RECORDS.iter().filter(|name| **name != "failure.txt") {
            let path = lane.path(&format!("evidence/{name}"));
            let stands = path.try_exists().expect("the entry's name is looked up");
            assert!(
                !stands,
                "{startup:?} {accepted}: {name} of the earlier attempt stands"
            );
        }
        let guest = lane.path("evidence/guest");
        let stands = guest
            .try_exists()
            .expect("the directory's name is looked up");
        assert_eq!(stands, !accepted, "{startup:?}: the earlier guest output");
        if stands {
            assert_eq!(lane.read("evidence/guest/run/guest.json"), EARLIER);
        }
        assert_eq!(lane.read("evidence/toolchains.txt"), EARLIER);
        if startup.is_some() {
            assert_eq!(
                lane.read("startup-record.txt"),
                "ran\nrm\n",
                "{accepted}: the function ran for another removal than the exit trap's"
            );
        }
    }
}

/// `unmounted` of the lane script guards the removal of the trees it is given. It ends the lane for a
/// mount below a tree, also where an older mount goes while it reads the list, and for a list it
/// cannot read.
#[test]
fn the_lane_s_mount_check_misses_no_mount_that_stands_and_refuses_a_list_it_cannot_read() {
    let lane = Lane::new();
    let root = std::fs::canonicalize(lane.dir()).expect("the scratch directory resolves");
    let tree = root.join("tree");
    let held = tree.join("held");
    if !namespaced(&lane.unshared(&PRIVATE)) {
        return;
    }
    let check = cut(&lane_script(), &["unmounted"]);
    for (list, lines, printed, reads) in MOUNT_LISTS {
        let program = format!(
            "set -Eeuo pipefail\nfail() {{ echo \"$1\" >&2; exit 1; }}\n{check}{lines}\
             unmounted \"$1\"\necho removed\n"
        );
        let words: [&OsStr; 4] = [
            "-c".as_ref(),
            program.as_ref(),
            "bash".as_ref(),
            tree.as_ref(),
        ];
        let run = lane.run(lane.under_mounts(&held, &words));
        if run.code == Some(77) {
            unrun(&format!("no tmpfs mounts in the namespace here: {run:?}"));
            return;
        }
        let refused = if reads {
            format!("{} is a mount point", held.display())
        } else {
            "/proc/self/mountinfo did not read".to_owned()
        };
        let refused = format!("{refused}, and the lane removes {}", tree.display());
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr.lines().last()),
            (Some(1), printed, Some(refused.as_str())),
            "{list}: {run:?}"
        );
    }
}

#[test]
fn a_qemu_attempt_ends_at_an_old_guest_output_that_mountpoint_answers_for() {
    let lane = Lane::new();
    seeded(&lane, "evidence/guest/earlier");
    executable(
        &lane.bin().join("mountpoint"),
        "#!/usr/bin/env bash\nexit 0\n",
    );
    let mut command = qemu(&lane, "bash", &[SCRIPT, "qemu"]);
    provisioned(&lane, &mut command);
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{step:?}");
    let guest = lane.path("evidence/guest");
    assert_eq!(
        lane.read("evidence/failure.txt"),
        format!(
            "the old guest output is a mount point: {}\n",
            guest.display()
        ),
        "{step:?}"
    );
    assert_eq!(lane.read("evidence/guest/earlier"), EARLIER, "{step:?}");
}

#[test]
fn a_stop_at_the_old_guest_output_ends_the_qemu_lane_with_143_ahead_of_the_removal() {
    let lane = Lane::new();
    seeded(&lane, "evidence/report.json");
    seeded(&lane, "evidence/guest/earlier");
    executable(
        &lane.bin().join("mountpoint"),
        "#!/usr/bin/env bash\nkill -TERM \"$PPID\"\nexit 1\n",
    );
    let mut command = qemu(&lane, "bash", &[SCRIPT, "qemu"]);
    provisioned(&lane, &mut command);
    defaulted(&mut command, &[libc::SIGTERM]);
    let step = lane.run(command);
    assert_eq!(step.code, Some(143), "{step:?}");
    assert_eq!(lane.read("evidence/exit.txt"), "143\n", "{step:?}");
    let report = lane.path("evidence/report.json");
    assert!(!report.try_exists().expect("the report's name is looked up"));
    assert_eq!(lane.read("evidence/guest/earlier"), EARLIER, "{step:?}");
}

#[test]
fn a_qemu_attempt_keeps_the_entries_of_a_mount_at_or_under_its_old_guest_output() {
    if !namespaced(&Lane::new().unshared(&PRIVATE)) {
        return;
    }
    let script = "mount -t tmpfs tmpfs \"$HELD\" || { echo 'no mount'; exit 0; }\n\
                  : > \"$HELD/kept\" || exit 97\n\
                  code=0\n\
                  bash scripts/rust-lane.sh qemu > /dev/null || code=$?\n\
                  [ -e \"$HELD/kept\" ] && echo \"kept $code\" || echo \"lost $code\"\n";
    for (held, answer, refusal) in [
        (
            "evidence/guest",
            None,
            "the old guest output is a mount point: ",
        ),
        (
            "evidence/guest",
            Some("#!/usr/bin/env bash\nexit 1\n"),
            "the old guest output holds an entry the lane could not remove: ",
        ),
        (
            "evidence/guest/held",
            None,
            "the old guest output holds an entry the lane could not remove: ",
        ),
    ] {
        let lane = Lane::new();
        seeded(&lane, &format!("{held}/earlier"));
        if let Some(stand_in) = answer {
            executable(&lane.bin().join("mountpoint"), stand_in);
        }
        let mut command = qemu(
            &lane,
            "unshare",
            &[&PRIVATE[..], &["bash", "-c", script]].concat(),
        );
        command.env("HELD", lane.path(held));
        provisioned(&lane, &mut command);
        let step = lane.run(command);
        if step.stdout == "no mount\n" {
            unrun(&format!("no tmpfs mounts in the namespace here: {step:?}"));
            return;
        }
        assert_eq!(step.stdout, "kept 1\n", "{held} {answer:?}: {step:?}");
        let guest = lane.path("evidence/guest");
        assert_eq!(
            lane.read("evidence/failure.txt"),
            format!("{refusal}{}\n", guest.display()),
            "{held} {answer:?}: {step:?}"
        );
    }
}
