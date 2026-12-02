use std::fs::{self, File};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{BINARY, PASS, text};
use crate::links::support::{ALL, Tree, object, string};
use crate::pre_push_checks::push::subreaper;
use crate::process_support::{Pinned, Stat, records};

const LIMIT: Duration = Duration::from_secs(10);

fn waited(done: impl Fn() -> bool) -> bool {
    let begun = Instant::now();
    while !done() {
        if begun.elapsed() > LIMIT {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

fn fifo(tree: &Tree) -> Vec<String> {
    tree.write_answers();
    let path = tree.scratch.0.join("answers");
    let answers = fs::read_to_string(&path).expect("the answers read");
    fs::remove_file(&path).expect("the answers file is removed");
    let named = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("a path");
    // SAFETY: `mkfifo` reads the NUL-terminated `named`, which outlives the call.
    assert_eq!(unsafe { libc::mkfifo(named.as_ptr(), 0o600) }, 0);
    answers.split_inclusive('\n').map(str::to_owned).collect()
}

/// A write-only open of a FIFO without `O_NONBLOCK` blocks until a reader opens it, so `writer` opens
/// with `O_NONBLOCK`, retries on `ENXIO` until a reader opens the FIFO or [`LIMIT`] expires, and then
/// clears `O_NONBLOCK` so each write blocks until the pipe takes it.
fn writer(path: &Path) -> File {
    let begun = Instant::now();
    loop {
        match fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
        {
            Ok(file) => {
                let descriptor = std::os::fd::AsRawFd::as_raw_fd(&file);
                // SAFETY: both `fcntl` calls take the open descriptor of `file`, and `F_SETFL` takes
                // the integer flags as its third argument; neither touches memory of the caller.
                let set = unsafe {
                    let flags = libc::fcntl(descriptor, libc::F_GETFL);
                    flags >= 0
                        && libc::fcntl(descriptor, libc::F_SETFL, flags & !libc::O_NONBLOCK) == 0
                };
                assert!(
                    set,
                    "{}: {}",
                    path.display(),
                    std::io::Error::last_os_error()
                );
                return file;
            }
            Err(error) if error.raw_os_error() == Some(libc::ENXIO) => {
                assert!(begun.elapsed() < LIMIT, "the stand-in opens its answers");
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(error) => panic!("{}: {error}", path.display()),
        }
    }
}

/// Where an arm sends its signal: while the stand-in holds the answer to the first request, or the
/// answer to the last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    First,
    Last,
}

/// The tool is single-threaded while it waits for an answer, so a signal the case sends before it
/// writes that answer runs the tool's handler before the tool reads it. Held at the first answer, the
/// tool sends no second request, reaps the stand-in and exits 143 with both streams empty; the control
/// arm sends no signal and the check passes.
#[test]
fn a_sigterm_while_the_stand_in_holds_its_first_answer_exits_143_and_reaps_the_child() {
    arm(None, Held::First, false);
    arm(Some(libc::SIGTERM), Held::First, false);
}

/// Held at the last answer, `check` returns its pass or its refusals, and the tool prints neither: it
/// exits 128 plus the signal's number with both streams empty and the stand-in reaped. Each signalled
/// arm has a control that builds a fresh tree with the same `refusing` value and prints the expected
/// pass or refusal.
#[test]
fn a_signal_while_the_stand_in_holds_its_last_answer_prints_no_line_and_exits_128_plus_its_number()
{
    arm(None, Held::Last, false);
    arm(Some(libc::SIGINT), Held::Last, false);
    arm(None, Held::Last, true);
    arm(Some(libc::SIGHUP), Held::Last, true);
}

/// `arm` runs the tool on a tree whose stand-in reads its answers from a FIFO the case feeds, and sends
/// `signal` when present while the stand-in holds the answer selected by `at`. `refusing` adds a row of
/// a model that is not enrolled, which the check refuses. `env` starts the tool with the three signals
/// at their default actions, which a test run under a shell that ignores SIGINT or SIGHUP would
/// otherwise hand it ignored, and execs it in place, so the pinned child is the tool.
fn arm(signal: Option<i32>, at: Held, refusing: bool) {
    subreaper();
    {
        let mut tree = Tree::new("tool-sigterm");
        if refusing {
            tree.change_row("Done", |rows, at| {
                let mut row = rows[at].clone();
                object(&mut row).insert("model", string("tla/NotEnrolled.tla"));
                rows.push(row);
            });
        }
        tree.models("runner", &ALL);
        let answers = fifo(&tree);
        let asked = if at == Held::First {
            1
        } else {
            answers.len() - 1
        };
        let root = tree.root.clone().into_os_string();
        let child = Command::new("/usr/bin/env")
            .arg("--default-signal=INT,HUP,TERM")
            .arg(BINARY)
            .arg(&tree.scratch.0)
            .args(["model-links", "check", "--root"])
            .arg(&root)
            .env_clear()
            .envs(tree.env.iter().map(|(key, value)| (key, value)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("env starts");
        let tool = Pinned::child(&child);
        let mut held = writer(&tree.scratch.0.join("answers"));
        for line in &answers[..asked] {
            held.write_all(line.as_bytes())
                .expect("an answer is written");
        }
        assert!(
            waited(|| tree.requests().len() == asked),
            "{signal:?}: request {asked} is read"
        );
        let pid = fs::read_to_string(tree.scratch.0.join("pid")).expect("the stand-in's id reads");
        let pid: libc::pid_t = pid.trim().parse().expect("a process id");
        let stand_in = Pinned::carrying(pid, "LINKS_CASE", tree.scratch.0.as_os_str())
            .expect("the stand-in is pinned");
        let own = records(&tree.scratch.0.join("stat")).expect("the stand-in's record reads");
        let group = Stat::read(tool.pid)
            .expect("the tool's record reads")
            .expect("the tool stands")
            .group;
        assert_eq!(
            (own[0].parent, own[0].group),
            (tool.pid, group),
            "the stand-in is the tool's child in the tool's group"
        );
        let rest = match signal {
            Some(signal) => {
                assert_eq!(tool.signal(signal).ok(), Some(true));
                &answers[asked..=asked]
            }
            None => &answers[asked..],
        };
        for line in rest {
            held.write_all(line.as_bytes())
                .expect("an answer is written");
        }
        drop(held);
        let output = child.wait_with_output().expect("the tool is reaped");
        if let Some(signal) = signal {
            assert_eq!(
                output.status.code(),
                Some(128 + signal),
                "{signal}: {}",
                text(&output.stderr)
            );
            assert_eq!((text(&output.stdout), text(&output.stderr)), ("", ""));
            assert_eq!(
                tree.requests().len(),
                asked,
                "no request follows the signal"
            );
            assert!(
                tree.ended_at_input_end(),
                "the stand-in read the end of its input"
            );
            assert!(stand_in.reaped(), "the tool reaped the stand-in");
        } else if refusing {
            assert_eq!(output.status.code(), Some(2));
            assert_eq!(text(&output.stdout), "");
            assert_eq!(
                text(&output.stderr),
                "model-links: tla/NotEnrolled.tla action Done: the row's model is not enrolled\n"
            );
            tree.asked();
        } else {
            assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
            assert_eq!(text(&output.stdout), PASS);
            tree.asked();
        }
    }
}

#[test]
fn a_start_with_sigchld_ignored_is_refused_before_the_child_starts() {
    for (disposition, ignored) in [
        ("--default-signal=CHLD", false),
        ("--ignore-signal=CHLD", true),
    ] {
        let mut tree = Tree::new("tool-sigchld");
        tree.models("runner", &ALL);
        tree.write_answers();
        let output = Command::new("/usr/bin/env")
            .arg(disposition)
            .arg(BINARY)
            .arg(&tree.scratch.0)
            .args(["model-links", "check", "--root"])
            .arg(&tree.root)
            .env_clear()
            .envs(tree.env.iter().map(|(key, value)| (key, value)))
            .stdin(Stdio::null())
            .output()
            .expect("env starts");
        if ignored {
            assert_eq!(output.status.code(), Some(2));
            assert_eq!(text(&output.stdout), "");
            assert_eq!(
                text(&output.stderr),
                "model-links: SIGCHLD is ignored, so the child's exit cannot be read\n"
            );
            assert!(!tree.started(), "no child starts");
        } else {
            assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
            assert!(tree.started(), "the child starts");
        }
    }
}
