//! The cases of the lock check: each starts the `toolchains` lane in a new directory of mode 0700
//! inside the scratch directory, under the stand-ins of `lock-bin` ahead of the test process's own
//! `PATH`. The lane starts the stand-in Cargo once, for the cargo-fuzz version.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{FileTypeExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::pre_push_checks::push::{Run, signal, top};
use crate::restart::executable;

use super::{LIMIT, Lane, made, own_path};

const APPEND: &str = concat!(r##"printf "# resolved\n" >> Cargo.lock"##, "\n");
const SAME_LENGTH: &str = concat!(r##"printf "# changed\n" > Cargo.lock"##, "\n");
const VERSION: &str = "echo \"cargo-fuzz $CARGO_FUZZ\"\n";
const LOCK_REASON: &str =
    "Cargo.lock changed during the lane; a command resolved the workspace without --locked";

/// The longest wait for the stand-in's `mark`, on the monotonic clock from the lane's start.
const MARKED: Duration = Duration::from_secs(30);

/// The pause between two looks for `mark`.
const LOOK: Duration = Duration::from_millis(50);

/// `held` puts a regular `Cargo.lock` in the starting directory `name`; `link` puts there a link
/// to the regular file `target.lock` beside that directory in its place. `stubs` are further
/// stand-ins of `lock-bin`, each a name and a body. With `stop`, the case sends `SIGTERM` to the
/// lane once the stand-in Cargo has made `mark`, and then makes `go`.
struct Start<'a> {
    held: bool,
    stop: bool,
    name: &'a str,
    link: bool,
    stubs: &'a [(&'a str, &'a str)],
}

const PLAIN: Start<'static> = Start {
    held: true,
    stop: false,
    name: "root",
    link: false,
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
    if start.link {
        write_new(&lane.path("target.lock"), "# tracked\n");
        symlink(lane.path("target.lock"), root.join("Cargo.lock")).expect("the link is made");
    } else if start.held {
        write_new(&root.join("Cargo.lock"), "# tracked\n");
    }
    let mut path = stub.into_os_string();
    path.push(":");
    path.push(own_path());
    let script = top().join("scripts/rust-lane.sh");
    let mut command = lane.lane(&root, &script, &["toolchains"]);
    command
        .env("PATH", path)
        .env("LOCK_MARK", lane.path("mark"))
        .env("LOCK_GO", lane.path("go"));
    if !start.stop {
        return (lane.run(command), root);
    }
    let begun = Instant::now();
    let running = lane.start(command);
    while !lane.path("mark").exists() && begun.elapsed() < MARKED {
        std::thread::sleep(LOOK);
    }
    assert!(lane.path("mark").exists(), "the stand-in Cargo started");
    signal(running.pid(), libc::SIGTERM);
    File::create_new(lane.path("go")).expect("go is made");
    let (status, stdout, stderr) = running.wait(LIMIT);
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

#[test]
fn a_lane_fails_where_the_starting_directory_s_lock_changed_under_it() {
    let lane = Lane::new();
    let (step, root) = lock_lane(&lane, &format!("{APPEND}{VERSION}"), &PLAIN);
    let lock = fs::read_to_string(root.join("Cargo.lock")).expect("the lock reads");
    assert!(
        lock.contains("# resolved\n"),
        "the stand-in Cargo wrote the lock"
    );
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    let error = format!("::error::{LOCK_REASON}");
    assert_eq!(last_line(&step), Some(error.as_str()));
    assert_eq!(failure(&lane), format!("{LOCK_REASON}\n"));
}

#[test]
fn a_lane_that_starts_with_no_lock_passes_where_a_command_writes_one() {
    let lane = Lane::new();
    let start = Start {
        held: false,
        ..PLAIN
    };
    let (step, root) = lock_lane(&lane, &format!("{APPEND}{VERSION}"), &start);
    let lock = fs::read_to_string(root.join("Cargo.lock")).expect("the lock reads");
    assert!(
        lock.contains("# resolved\n"),
        "the stand-in Cargo wrote the lock"
    );
    assert_eq!(step.code, Some(0), "{}{}", step.stdout, step.stderr);
    assert!(unfailed(&lane));
}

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
    let lock = fs::read_to_string(root.join("Cargo.lock")).expect("the lock reads");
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

/// Its control is the first case of this file, where the lane runs to its lock check and records
/// [`LOCK_REASON`] in `failure.txt`.
#[test]
fn a_stopped_lane_exits_143_with_no_lock_check() {
    let lane = Lane::new();
    let wait = "touch \"$LOCK_MARK\"\nfor _ in $(seq 600); do [ -e \"$LOCK_GO\" ] && break; sleep 0.05; done\n";
    let start = Start {
        stop: true,
        ..PLAIN
    };
    let (step, root) = lock_lane(&lane, &format!("{APPEND}{wait}{VERSION}"), &start);
    let lock = fs::read_to_string(root.join("Cargo.lock")).expect("the lock reads");
    assert!(
        lock.contains("# resolved\n"),
        "the stand-in Cargo wrote the lock"
    );
    assert_eq!(step.code, Some(143), "{}{}", step.stdout, step.stderr);
    assert_eq!(lane.read("evidence/exit.txt"), "143\n");
    assert!(unfailed(&lane));
}

#[test]
fn a_lane_whose_lock_stays_as_it_was_passes() {
    let lane = Lane::new();
    let (step, root) = lock_lane(&lane, VERSION, &PLAIN);
    let lock = fs::read_to_string(root.join("Cargo.lock")).expect("the lock reads");
    assert_eq!(lock, "# tracked\n");
    assert_eq!(step.code, Some(0), "{}{}", step.stdout, step.stderr);
    assert!(unfailed(&lane));
}

#[test]
fn a_lock_rewritten_to_bytes_of_the_same_length_counts_as_changed() {
    let lane = Lane::new();
    let (step, root) = lock_lane(&lane, &format!("{SAME_LENGTH}{VERSION}"), &PLAIN);
    let lock = fs::read_to_string(root.join("Cargo.lock")).expect("the lock reads");
    assert_eq!(lock, "# changed\n", "the stand-in Cargo rewrote the lock");
    let size = fs::metadata(root.join("Cargo.lock")).expect("the lock is read");
    assert_eq!(size.len(), "# tracked\n".len() as u64);
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    let error = format!("::error::{LOCK_REASON}");
    assert_eq!(last_line(&step), Some(error.as_str()));
    assert_eq!(failure(&lane), format!("{LOCK_REASON}\n"));
}

#[test]
fn a_lane_that_starts_with_no_lock_passes_where_a_command_writes_one_of_the_same_length() {
    let lane = Lane::new();
    let start = Start {
        held: false,
        ..PLAIN
    };
    let (step, root) = lock_lane(&lane, &format!("{SAME_LENGTH}{VERSION}"), &start);
    let lock = fs::read_to_string(root.join("Cargo.lock")).expect("the lock reads");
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
    let lock = fs::read_to_string(root.join("Cargo.lock")).expect("the lock reads");
    assert_eq!(lock, "# tracked\n");
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    assert_eq!(failure(&lane), format!("{LOCK_REASON}\n"));
}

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
    let lock = fs::read_to_string(root.join("Cargo.lock")).expect("the lock reads");
    assert!(
        lock.contains("# resolved\n"),
        "the stand-in Cargo wrote the lock"
    );
    assert_eq!(lane.read("root/Cargo.lock"), "# sibling\n");
    assert_eq!(step.code, Some(1), "{}{}", step.stdout, step.stderr);
    assert_eq!(failure(&lane), format!("{LOCK_REASON}\n"));
}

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

#[test]
fn a_lane_that_starts_with_a_linked_lock_runs_no_check() {
    let lane = Lane::new();
    let start = Start {
        link: true,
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

/// The third row, under the host's `sha256sum`, is the control of the two rows before it: there
/// the stand-in Cargo makes `mark` and the step writes `toolchains.txt`.
#[test]
fn a_lane_whose_starting_digest_fails_or_prints_nothing_ends_ahead_of_the_dispatch() {
    let lane = Lane::new();
    let rows = [
        ("fails", Some("exit 1\n")),
        ("prints nothing", Some("exit 0\n")),
        ("the host's sha256sum", None),
    ];
    for (case, body) in rows {
        for entry in ["evidence", "lock-bin", "root"] {
            removed(&lane.path(entry));
        }
        let stubs: Vec<(&str, &str)> = body.map(|body| ("sha256sum", body)).into_iter().collect();
        let start = Start {
            stubs: &stubs,
            ..PLAIN
        };
        let (step, _) = lock_lane(&lane, &format!("touch \"$LOCK_MARK\"\n{VERSION}"), &start);
        let toolchains = lane.path("evidence/toolchains.txt").exists();
        if body.is_none() {
            assert_eq!(step.code, Some(0), "{case}: {}{}", step.stdout, step.stderr);
            assert!(
                lane.path("mark").exists(),
                "{case}: the stand-in Cargo started"
            );
            assert!(toolchains, "{case}: the toolchains step ran");
            continue;
        }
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
        assert!(!toolchains, "{case}");
    }
}
