//! The cases of the lock check: each starts the `toolchains` lane in a new directory of mode 0700
//! inside the scratch directory, under the stand-ins of `lock-bin` ahead of the test process's own
//! `PATH`. The lane starts the stand-in Cargo once where the stand-in prints the pinned cargo-fuzz
//! version.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{FileTypeExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::pre_push_checks::push::{Run, signal, top};
use crate::restart::executable;

use super::{LIMIT, Lane, led_by, made};

const APPEND: &str = concat!(r##"printf "# resolved\n" >> Cargo.lock"##, "\n");
const SAME_LENGTH: &str = concat!(r##"printf "# changed\n" > Cargo.lock"##, "\n");
const VERSION: &str = "echo \"cargo-fuzz $CARGO_FUZZ\"\n";
pub(crate) const LOCK_REASON: &str =
    "Cargo.lock changed during the lane; a command resolved the workspace without --locked";

/// The longest wait for the stand-in's `mark`, on the monotonic clock from the lane's start.
const MARKED: Duration = Duration::from_secs(30);

/// The pause between two looks for `mark`.
const LOOK: Duration = Duration::from_millis(50);

/// A stand-in `sha256sum` that prints the digest line of `# tracked\n`, the starting lock's text.
const DIGEST: &str =
    "echo \"f6ce14bf8c72af68a4fa77418111a3c126671ecca06b91951a168d09c668721c  -\"\n";

/// `lock` is the starting directory `name`'s `Cargo.lock` at the lane's start: a regular file,
/// none, or a link to the regular file `target.lock` beside that directory. `stubs` are further
/// stand-ins of `lock-bin`, each a name and a body. With `stop`, the case sends `SIGTERM` to the
/// lane once the stand-in Cargo has made `mark`, and then makes `go`.
struct Start<'a> {
    lock: Lock,
    stop: bool,
    name: &'a str,
    stubs: &'a [(&'a str, &'a str)],
}

enum Lock {
    Regular,
    Absent,
    Linked,
}

const PLAIN: Start<'static> = Start {
    lock: Lock::Regular,
    stop: false,
    name: "root",
    stubs: &[],
};

fn write_new(path: &Path, text: &str) {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `lock_lane` runs the `toolchains` lane under a stand-in Cargo whose body is `cargo` and returns
/// the lane's exit and streams with its starting directory.
fn lock_lane(lane: &Lane, cargo: &str, start: &Start<'_>) -> (Run, PathBuf) {
    let stub = lane.path("lock-bin");
    made(&stub);
    let stubs = [("rustup", "exit 0\n"), ("cargo", cargo)];
    for (program, body) in stubs.iter().chain(start.stubs) {
        executable(&stub.join(program), &format!("#!/usr/bin/env bash\n{body}"));
    }
    let root = lane.dir().join(start.name);
    made(&root);
    match start.lock {
        Lock::Regular => write_new(&root.join("Cargo.lock"), "# tracked\n"),
        Lock::Absent => {}
        Lock::Linked => {
            write_new(&lane.path("target.lock"), "# tracked\n");
            symlink(lane.path("target.lock"), root.join("Cargo.lock")).expect("the link is made");
        }
    }
    let script = top().join("scripts/rust-lane.sh");
    let mut command = lane.lane(&root, &script, &["toolchains"]);
    command
        .env("PATH", led_by(&stub))
        .env("LOCK_MARK", lane.path("mark"))
        .env("LOCK_GO", lane.path("go"));
    if !start.stop {
        return (lane.run(command), root);
    }
    let begun = Instant::now();
    let running = lane.start(command);
    let marked = loop {
        let seen = lane.path("mark").exists();
        let looked = begun.elapsed();
        if seen || looked >= MARKED {
            break seen && looked < MARKED;
        }
        std::thread::sleep(LOOK);
    };
    assert!(marked, "the stand-in Cargo started within {MARKED:?}");
    signal(running.pid(), libc::SIGTERM);
    File::create_new(lane.path("go")).expect("go is made");
    let (status, stdout, stderr) = running.wait(LIMIT.saturating_sub(begun.elapsed()));
    let spent = begun.elapsed();
    assert!(spent < LIMIT, "the lane ended {spent:?} after its start");
    let run = Run {
        code: status.code(),
        stdout,
        stderr,
    };
    (run, root)
}

fn failure(lane: &Lane) -> String {
    lane.read("evidence/failure.txt")
}

fn unfailed(lane: &Lane) -> bool {
    !lane.path("evidence/failure.txt").exists()
}

fn last_line(step: &Run) -> Option<&str> {
    step.stdout.lines().last()
}

fn lock_text(root: &Path) -> String {
    fs::read_to_string(root.join("Cargo.lock")).expect("the lock reads")
}

#[test]
fn a_lane_fails_where_the_starting_directory_s_lock_changed_under_it() {
    let lane = Lane::new();
    let (step, root) = lock_lane(&lane, &format!("{APPEND}{VERSION}"), &PLAIN);
    let lock = lock_text(&root);
    assert!(
        lock.contains("# resolved\n"),
        "the stand-in Cargo wrote the lock"
    );
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    let error = format!("::error::{LOCK_REASON}");
    assert_eq!(last_line(&step), Some(error.as_str()));
    assert_eq!(failure(&lane), format!("{LOCK_REASON}\n"));
}

/// Its control is the first case of this file: the same stand-in under a lock held at the start.
#[test]
fn a_lane_that_starts_with_no_lock_passes_where_a_command_writes_one() {
    let lane = Lane::new();
    let start = Start {
        lock: Lock::Absent,
        ..PLAIN
    };
    let (step, root) = lock_lane(&lane, &format!("{APPEND}{VERSION}"), &start);
    let lock = lock_text(&root);
    assert!(
        lock.contains("# resolved\n"),
        "the stand-in Cargo wrote the lock"
    );
    assert_eq!(step.code, Some(0), "{}{}", step.stdout, step.stderr);
    assert!(unfailed(&lane));
}

/// A stand-in Cargo removes `Cargo.lock`: `failure.txt` holds [`LOCK_REASON`], and the assertion
/// on standard error refuses a diagnostic that names `Cargo.lock`.
#[test]
fn a_lock_removed_during_the_lane_counts_as_changed() {
    let lane = Lane::new();
    let (step, root) = lock_lane(&lane, &format!("rm Cargo.lock\n{VERSION}"), &PLAIN);
    assert!(!root.join("Cargo.lock").exists());
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    assert_eq!(failure(&lane), format!("{LOCK_REASON}\n"));
    assert!(!step.stderr.contains("Cargo.lock"), "{}", step.stderr);
}

/// A stand-in Cargo that appends to the lock and exits 3: the case asserts exit 1 and the failed
/// step's reason in `failure.txt`. Its control is the first case of this file, whose stand-in
/// exits 0 and whose `failure.txt` holds [`LOCK_REASON`].
#[test]
fn a_lane_that_fails_keeps_its_own_reason_over_a_changed_lock() {
    let lane = Lane::new();
    let (step, root) = lock_lane(&lane, &format!("{APPEND}exit 3\n"), &PLAIN);
    let lock = lock_text(&root);
    assert!(
        lock.contains("# resolved\n"),
        "the stand-in Cargo wrote the lock"
    );
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    assert_eq!(
        failure(&lane),
        "toolchains failed; see toolchains.txt in the evidence\n"
    );
}

/// Its control arm runs the same stand-in in a second [`Lane`], with `go` made ahead of the start,
/// lets the lane finish, then checks `failure.txt` for [`LOCK_REASON`].
#[test]
fn a_stopped_lane_exits_143_with_no_lock_check() {
    let lane = Lane::new();
    let wait = "touch \"$LOCK_MARK\"\nfor _ in $(seq 600); do [ -e \"$LOCK_GO\" ] && break; sleep 0.05; done\n";
    let cargo = format!("{APPEND}{wait}{VERSION}");
    let start = Start {
        stop: true,
        ..PLAIN
    };
    let (step, root) = lock_lane(&lane, &cargo, &start);
    let lock = lock_text(&root);
    assert!(
        lock.contains("# resolved\n"),
        "the stand-in Cargo wrote the lock"
    );
    assert_eq!(step.code, Some(143), "{}{}", step.stdout, step.stderr);
    assert_eq!(lane.read("evidence/exit.txt"), "143\n");
    assert!(unfailed(&lane));

    let control = Lane::new();
    File::create_new(control.path("go")).expect("go is made");
    let (step, _) = lock_lane(&control, &cargo, &PLAIN);
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    assert_eq!(failure(&control), format!("{LOCK_REASON}\n"));
}

/// The first case serves as the control: its stand-in appends to that lane's `Cargo.lock`.
#[test]
fn a_lane_whose_lock_stays_as_it_was_passes() {
    let lane = Lane::new();
    let (step, root) = lock_lane(&lane, VERSION, &PLAIN);
    let lock = lock_text(&root);
    assert_eq!(lock, "# tracked\n");
    assert_eq!(step.code, Some(0), "{}{}", step.stdout, step.stderr);
    assert!(unfailed(&lane));
}

#[test]
fn a_lock_rewritten_to_bytes_of_the_same_length_counts_as_changed() {
    let lane = Lane::new();
    let (step, root) = lock_lane(&lane, &format!("{SAME_LENGTH}{VERSION}"), &PLAIN);
    let lock = lock_text(&root);
    assert_eq!(lock, "# changed\n", "the stand-in Cargo rewrote the lock");
    let size = fs::metadata(root.join("Cargo.lock")).expect("the lock is read");
    assert_eq!(size.len(), "# tracked\n".len() as u64);
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    let error = format!("::error::{LOCK_REASON}");
    assert_eq!(last_line(&step), Some(error.as_str()));
    assert_eq!(failure(&lane), format!("{LOCK_REASON}\n"));
}

/// Its control is the same-length case, whose lock is held at the start.
#[test]
fn a_lane_that_starts_with_no_lock_passes_where_a_command_writes_one_of_the_same_length() {
    let lane = Lane::new();
    let start = Start {
        lock: Lock::Absent,
        ..PLAIN
    };
    let (step, root) = lock_lane(&lane, &format!("{SAME_LENGTH}{VERSION}"), &start);
    let lock = lock_text(&root);
    assert_eq!(lock, "# changed\n", "the stand-in Cargo wrote the lock");
    assert_eq!(step.code, Some(0), "{}{}", step.stdout, step.stderr);
    assert!(unfailed(&lane));
}

#[test]
fn a_lock_replaced_by_a_fifo_fails_the_lane_in_place_of_blocking_it() {
    let lane = Lane::new();
    let cargo = format!("rm Cargo.lock && mkfifo Cargo.lock\n{VERSION}");
    let (step, root) = lock_lane(&lane, &cargo, &PLAIN);
    let kind = fs::symlink_metadata(root.join("Cargo.lock")).expect("the entry is read");
    assert!(kind.file_type().is_fifo(), "the stand-in Cargo left a FIFO");
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    assert_eq!(failure(&lane), format!("{LOCK_REASON}\n"));
}

#[test]
fn a_lock_replaced_by_a_link_to_equal_bytes_counts_as_changed() {
    let lane = Lane::new();
    let cargo = format!(
        "cp Cargo.lock ../equal.lock && rm Cargo.lock && ln -s ../equal.lock Cargo.lock\n{VERSION}"
    );
    let (step, root) = lock_lane(&lane, &cargo, &PLAIN);
    let kind = fs::symlink_metadata(root.join("Cargo.lock")).expect("the entry is read");
    assert!(
        kind.file_type().is_symlink(),
        "the stand-in Cargo left a link"
    );
    let lock = lock_text(&root);
    assert_eq!(lock, "# tracked\n");
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    assert_eq!(failure(&lane), format!("{LOCK_REASON}\n"));
}

/// The sibling `root` holds a lock no command changes. A lock check that strips the trailing
/// newline of the starting directory's name reads that sibling and passes, where this case
/// expects the lock's reason.
#[test]
fn a_lane_started_in_a_directory_whose_name_ends_in_a_newline_checks_that_directory_s_lock() {
    let lane = Lane::new();
    made(&lane.path("root"));
    write_new(&lane.path("root/Cargo.lock"), "# sibling\n");
    let start = Start {
        name: "root\n",
        ..PLAIN
    };
    let (step, root) = lock_lane(&lane, &format!("{APPEND}{VERSION}"), &start);
    let lock = lock_text(&root);
    assert!(
        lock.contains("# resolved\n"),
        "the stand-in Cargo wrote the lock"
    );
    assert_eq!(lane.read("root/Cargo.lock"), "# sibling\n");
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    assert_eq!(failure(&lane), format!("{LOCK_REASON}\n"));
}

/// Its control is the case of a directory whose name ends in a newline and whose stand-in appends
/// to its lock.
#[test]
fn an_unchanged_lock_in_a_directory_whose_name_ends_in_a_newline_passes() {
    let lane = Lane::new();
    let start = Start {
        name: "root\n",
        ..PLAIN
    };
    let (step, _) = lock_lane(&lane, VERSION, &start);
    assert!(!lane.path("root").exists());
    assert_eq!(step.code, Some(0), "{}{}", step.stdout, step.stderr);
    assert!(unfailed(&lane));
}

/// The lane records a starting digest only for a regular `Cargo.lock`. The append through the
/// link changes `target.lock`, and the lane passes. Its control is the first case of this file,
/// which starts with a regular file in place of the link.
#[test]
fn a_lane_that_starts_with_a_linked_lock_runs_no_check() {
    let lane = Lane::new();
    let start = Start {
        lock: Lock::Linked,
        ..PLAIN
    };
    let (step, _) = lock_lane(&lane, &format!("{APPEND}{VERSION}"), &start);
    assert_eq!(lane.read("target.lock"), "# tracked\n# resolved\n");
    assert_eq!(step.code, Some(0), "{}{}", step.stdout, step.stderr);
    assert!(unfailed(&lane));
}

fn removed(path: &Path) {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            panic!("{}: {error}", path.display())
        }
        _ => {}
    }
}

/// Its control arm, in a second [`Lane`] under the host's `sha256sum`, finds the `mark` the
/// stand-in Cargo makes and the `toolchains.txt` the step writes. The third row prints a digest
/// and exits 1, so the start's refusal there rests on the exit of `sha256sum`.
#[test]
fn a_lane_whose_starting_digest_fails_or_prints_nothing_ends_ahead_of_the_dispatch() {
    let lane = Lane::new();
    let cargo = format!("touch \"$LOCK_MARK\"\n{VERSION}");
    let digested = format!("{DIGEST}exit 1\n");
    let rows = [
        ("fails", "exit 1\n"),
        ("prints nothing", "exit 0\n"),
        ("prints a digest and fails", digested.as_str()),
    ];
    for (case, body) in rows {
        for entry in ["evidence", "lock-bin", "root"] {
            removed(&lane.path(entry));
        }
        let start = Start {
            stubs: &[("sha256sum", body)],
            ..PLAIN
        };
        let (step, _) = lock_lane(&lane, &cargo, &start);
        assert_eq!(step.code, Some(1), "{case}: {}{}", step.stdout, step.stderr);
        assert_eq!(
            failure(&lane),
            "sha256sum cannot read Cargo.lock at the lane's start\n",
            "{case}"
        );
        assert!(
            !lane.path("mark").exists(),
            "{case}: the stand-in Cargo started"
        );
        assert!(!lane.path("evidence/toolchains.txt").exists(), "{case}");
    }

    let control = Lane::new();
    let (step, _) = lock_lane(&control, &cargo, &PLAIN);
    assert_eq!(step.code, Some(0), "{}{}", step.stdout, step.stderr);
    assert!(control.path("mark").exists(), "the stand-in Cargo started");
    assert!(control.path("evidence/toolchains.txt").exists());
}

/// The stand-in `sha256sum` prints the starting lock's digest line in both calls; only the closing
/// call exits 1, so its exit status accounts for [`LOCK_REASON`].
/// The control uses a stand-in that exits 0 in both calls, and the lane passes.
#[test]
fn a_lock_check_whose_closing_digest_fails_counts_as_changed() {
    let lane = Lane::new();
    let cargo = format!("touch \"$LOCK_MARK\"\n{VERSION}");
    let closing = format!("{DIGEST}[ ! -e \"$LOCK_MARK\" ]\n");
    let start = Start {
        stubs: &[("sha256sum", closing.as_str())],
        ..PLAIN
    };
    let (step, root) = lock_lane(&lane, &cargo, &start);
    assert_eq!(lock_text(&root), "# tracked\n");
    assert!(lane.path("mark").exists(), "the stand-in Cargo started");
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    assert_eq!(failure(&lane), format!("{LOCK_REASON}\n"));

    let control = Lane::new();
    let start = Start {
        stubs: &[("sha256sum", DIGEST)],
        ..PLAIN
    };
    let (step, _) = lock_lane(&control, &cargo, &start);
    assert_eq!(step.code, Some(0), "{}{}", step.stdout, step.stderr);
    assert!(unfailed(&control));
}
