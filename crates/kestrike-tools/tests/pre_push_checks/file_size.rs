//! [`started`] sets `RLIMIT_CORE` to 0 to suppress core files when `SIGXFSZ` terminates the child.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use kestrike_tools::hook::Check;

use super::push::{BINARY, Fixture, Run, Tool, finished, masked, spawn_with_input};
use super::sent::PROJECT;
use crate::restart::bounded;

const LIMIT: u64 = 1024;
const TOO_LARGE: &str = "scan-weakened-tests: step summary: File too large (os error 27)\n";
const REPORT: &str =
    "reports assertions-removed:crates/plain.rs assert lines: 1 removed -> 0 added\n";

/// The child starts with `SIGXFSZ` unblocked, its disposition set to `disposition`, and its core
/// limit set to 0, unless a later hook of `command` changes one of them. `Some(soft)` sets the soft
/// file size limit to `soft` bytes and preserves the inherited hard limit, which must be at least
/// `soft`.
///
/// # Panics
///
/// `started` panics where `disposition` is neither `SIG_DFL` nor `SIG_IGN`.
pub(crate) fn started(command: &mut Command, disposition: libc::sighandler_t, soft: Option<u64>) {
    assert!(
        disposition == libc::SIG_DFL || disposition == libc::SIG_IGN,
        "the child's SIGXFSZ disposition is SIG_DFL or SIG_IGN"
    );
    // SAFETY: `disposition` is `SIG_DFL` or `SIG_IGN` by the assertion above, so `signal` installs no
    // handler function in the child. The hook calls `signal`, `sigemptyset`, `sigaddset` and
    // `sigprocmask`, which are async-signal-safe, and `setrlimit`, `getrlimit64` and `setrlimit64`, each
    // a single system call in the C library that takes no lock and allocates nothing. It reads values it
    // captured and writes its own locals.
    unsafe {
        command.pre_exec(move || {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGXFSZ);
            let core = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            if libc::signal(libc::SIGXFSZ, disposition) == libc::SIG_ERR
                || libc::sigprocmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut()) != 0
                || libc::setrlimit(libc::RLIMIT_CORE, &core) != 0
            {
                return Err(io::Error::last_os_error());
            }
            if let Some(soft) = soft {
                let mut limits: libc::rlimit64 = std::mem::zeroed();
                if libc::getrlimit64(libc::RLIMIT_FSIZE, &mut limits) != 0 {
                    return Err(io::Error::last_os_error());
                }
                limits.rlim_cur = soft;
                if libc::setrlimit64(libc::RLIMIT_FSIZE, &limits) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
}

/// `case_alone` selects the one case whose test id is `case` in a child of the test executable that
/// starts as [`started`] states: `SIGXFSZ` at its default action and the soft file size limit at `soft`
/// bytes. It returns the child's status and its standard output followed by its standard error. The
/// caller passes a case's whole id and asserts on the status: an id that no case has, or that of a case
/// marked `#[ignore]`, gives a child that runs no case and ends at status 0, which is returned.
///
/// # Panics
///
/// `case_alone` panics where the test executable's path cannot be read, and as [`bounded`] does, with a
/// limit of 60 seconds.
pub(crate) fn case_alone(case: &str, soft: u64) -> (ExitStatus, String) {
    let mut child = Command::new(std::env::current_exe().expect("the test executable"));
    child
        .args(["--exact", case, "--nocapture", "--test-threads", "1"])
        // A coverage profile written at the child's exit could pass the limit.
        .env("LLVM_PROFILE_FILE", "/dev/null");
    started(&mut child, libc::SIG_DFL, Some(soft));
    let run = bounded(child, Duration::from_secs(60));
    let shown = [run.stdout, run.stderr].concat();
    (run.status, String::from_utf8_lossy_owned(shown))
}

fn full() -> Vec<u8> {
    vec![b'x'; usize::try_from(LIMIT).expect("the limit fits usize")]
}

/// `soft_file_size_at_least` panics unless the test process's soft file size limit is unlimited or at
/// least `bytes`, the length that the case's file reaches, and names both figures; where the limit
/// cannot be read, it panics with the system's error. A case calls it ahead of the operation that
/// grows the file to that length, and so fails by name ahead of `SIGXFSZ`, whose default action ends
/// the process that grows the file: where the case itself grows it, that is the test process with every
/// case in it.
pub(crate) fn soft_file_size_at_least(bytes: u64) {
    let mut bounds = libc::rlimit64 {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit64` writes the process's file size limits into the local `bounds`.
    let read = unsafe { libc::getrlimit64(libc::RLIMIT_FSIZE, &mut bounds) };
    assert_eq!(read, 0, "getrlimit: {}", io::Error::last_os_error());
    assert!(
        bounds.rlim_cur == libc::RLIM64_INFINITY || bounds.rlim_cur >= bytes,
        "the soft file size limit of {} bytes is below the {bytes} bytes the case's file reaches",
        bounds.rlim_cur
    );
}

fn at_limit(path: &Path) {
    fs::write(path, full()).expect("the file is written");
}

fn grown(path: &Path) -> String {
    let bytes = fs::read(path).expect("the file reads");
    let (kept, added) = bytes.split_at(full().len().min(bytes.len()));
    assert_eq!(kept, full(), "the file keeps its first bytes");
    String::from_utf8(added.to_vec()).expect("the added bytes are UTF-8")
}

fn unasserted(fx: &Fixture) -> (String, String) {
    let base = fx.commit(&[(
        "crates/plain.rs",
        "#[test]\nfn churn() {\n    assert!(true);\n}\n",
    )]);
    let head = fx.commit(&[("crates/plain.rs", "#[test]\nfn churn() {}\n")]);
    (base, head)
}

fn announced(base: &str, head: &str) -> String {
    format!(
        "pre-push: {}: tool.sh scan-weakened-tests --base {}\n",
        &head[..12],
        &base[..12]
    )
}

fn swept(head: &str) -> String {
    format!(
        "pre-push: {}: tool.sh scan-research-artifacts\n",
        &head[..12]
    )
}

fn block(base: &str, head: &str) -> String {
    format!(
        "Weakened-test scan of {}..{}:\n\n```text\n{REPORT}```\n",
        &base[..12],
        &head[..12]
    )
}

pub(crate) fn appending(mut command: Command, input: &str, errors: &Path) -> Run {
    let file = OpenOptions::new()
        .append(true)
        .open(errors)
        .expect("the file opens");
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(file)
        .spawn()
        .expect("the tool starts");
    let mut stdin = child.stdin.take().expect("standard input is piped");
    let tool = Tool::from(child);
    match stdin.write_all(input.as_bytes()) {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {}
        written => written.expect("the ref lines are written"),
    }
    drop(stdin);
    finished(tool)
}

#[test]
fn a_scan_whose_step_summary_stands_at_the_file_size_limit_exits_2_and_leaves_the_file() {
    let fx = Fixture::new();
    let (base, head) = unasserted(&fx);
    let summary = fx.temp.join("summary.md");
    for soft in [Some(LIMIT), None] {
        at_limit(&summary);
        let mut command = fx.command(BINARY);
        command
            .arg(&fx.top)
            .args(["scan-weakened-tests", "--base", &base, "--head", &head])
            .env("GITHUB_STEP_SUMMARY", &summary);
        started(&mut command, libc::SIG_DFL, soft);
        let run = finished(spawn_with_input(&mut command, ""));
        assert_eq!(run.stdout, REPORT, "{soft:?}: {}", run.stderr);
        let (code, stderr, added) = match soft {
            Some(_) => (2, TOO_LARGE, String::new()),
            None => (0, "", block(&base, &head)),
        };
        assert_eq!(
            (run.code, run.stderr.as_str()),
            (Some(code), stderr),
            "{soft:?}"
        );
        assert_eq!(grown(&summary), added, "{soft:?}");
    }
}

#[test]
fn a_push_whose_standard_error_stands_at_the_file_size_limit_exits_120() {
    let fx = Fixture::new();
    let (base, head) = unasserted(&fx);
    let errors = fx.temp.join("errors");
    for soft in [Some(LIMIT), None] {
        at_limit(&errors);
        let mut command = fx.tool();
        started(&mut command, libc::SIG_DFL, soft);
        let run = appending(command, &Fixture::input(&[(&head, &base)]), &errors);
        let (code, added) = match soft {
            Some(_) => (120, String::new()),
            None => (0, announced(&base, &head) + REPORT + &swept(&head)),
        };
        assert_eq!(run.code, Some(code), "{soft:?}");
        assert_eq!(grown(&errors), added, "{soft:?}");
        assert!(run.stdout.is_empty(), "{soft:?}: {}", run.stdout);
    }
}

#[test]
fn a_push_whose_step_summary_stands_at_the_file_size_limit_fails_with_the_scan() {
    let fx = Fixture::new();
    let (base, head) = unasserted(&fx);
    let summary = fx.temp.join("summary.md");
    for soft in [Some(LIMIT), None] {
        at_limit(&summary);
        let mut command = fx.tool();
        command.env("GITHUB_STEP_SUMMARY", &summary);
        started(&mut command, libc::SIG_DFL, soft);
        let run = finished(spawn_with_input(
            &mut command,
            Fixture::input(&[(&head, &base)]),
        ));
        let lines = announced(&base, &head) + REPORT;
        let swept = swept(&head);
        let (code, stderr, added) = match soft {
            Some(_) => (
                1,
                format!(
                    "{lines}{TOO_LARGE}{swept}pre-push: failed: scripts/tool.sh scan-weakened-tests --base \
                     {base} --head {head}\n"
                ),
                String::new(),
            ),
            None => (0, lines + &swept, block(&base, &head)),
        };
        assert_eq!((run.code, run.stderr), (Some(code), stderr), "{soft:?}");
        assert_eq!(grown(&summary), added, "{soft:?}");
        assert!(fx.ran().is_empty(), "{soft:?}: {:?}", fx.ran());
    }
}

#[test]
fn a_refused_scratch_directory_with_standard_error_at_the_file_size_limit_exits_120() {
    let fx = Fixture::new();
    let (base, head) = unasserted(&fx);
    let errors = fx.temp.join("errors");
    fs::set_permissions(&fx.tmp, fs::Permissions::from_mode(0o777)).expect("the mode is set");
    for soft in [Some(LIMIT), None] {
        at_limit(&errors);
        let mut command = fx.tool();
        started(&mut command, libc::SIG_DFL, soft);
        let run = appending(command, &Fixture::input(&[(&head, &base)]), &errors);
        let added = grown(&errors);
        match soft {
            Some(_) => assert_eq!((run.code, added.as_str()), (Some(120), "")),
            None => {
                assert_eq!(run.code, Some(2), "{added}");
                let refusal = format!(
                    "pre-push: the scratch directory {} is writable by its group or by other users",
                    fx.tmp.display()
                );
                assert!(
                    added.starts_with(&refusal) && added.ends_with('\n'),
                    "{added}"
                );
            }
        }
    }
    fs::set_permissions(&fx.tmp, fs::Permissions::from_mode(0o700)).expect("the mode is set");
}

/// `printing` starts `command` with a null standard input, its standard output appending to the file
/// at `output` and its standard error piped.
fn printing(mut command: Command, output: &Path) -> Run {
    let file = OpenOptions::new()
        .append(true)
        .open(output)
        .expect("the file opens");
    let child = command
        .stdin(Stdio::null())
        .stdout(file)
        .stderr(Stdio::piped())
        .spawn()
        .expect("the tool starts");
    finished(Tool::from(child))
}

const UNPRINTED: &str = "scan-weakened-tests: standard output: File too large (os error 27)\n";

fn prints(fx: &Fixture, arguments: &[&str], whole: &str) {
    let output = fx.temp.join("output");
    for soft in [Some(LIMIT), None] {
        at_limit(&output);
        let mut command = fx.command(BINARY);
        command
            .arg(&fx.top)
            .arg("scan-weakened-tests")
            .args(arguments);
        started(&mut command, libc::SIG_DFL, soft);
        let run = printing(command, &output);
        let (code, stderr, added) = match soft {
            Some(_) => (120, UNPRINTED, ""),
            None => (0, "", whole),
        };
        assert_eq!(
            (run.code, run.stderr.as_str()),
            (Some(code), stderr),
            "{arguments:?} {soft:?}"
        );
        assert_eq!(grown(&output), added, "{arguments:?} {soft:?}");
    }
}

#[test]
fn a_scan_whose_standard_output_stands_at_the_file_size_limit_exits_120() {
    let fx = Fixture::new();
    let (base, head) = unasserted(&fx);
    prints(&fx, &["--base", &base, "--head", &head], REPORT);
}

const HELP: &str = "usage: scan-weakened-tests [-h] --base BASE [--head HEAD]\n\nReport changes that \
                    weaken a Rust test, its budget or the statement of a proof.\nThe tool reads the repository Git finds from \
                    the working directory. From a\nworking directory at or below the checkout's top, \
                    Git's search ends at that\ntop, and the tool exits 2 where Git then finds no \
                    repository, as in a copy of\nthe tree that holds no .git entry inside another \
                    checkout.\n\noptional arguments:\n  -h, --help   show \
                    this help message and exit\n  --base BASE\n  --head HEAD\n";

#[test]
fn the_scan_prints_its_help_and_exits_0_or_120_at_the_file_size_limit() {
    let fx = Fixture::new();
    for flag in ["--help", "-h"] {
        prints(&fx, &[flag], HELP);
    }
}

#[test]
fn a_scan_whose_two_streams_stand_at_the_file_size_limit_exits_120() {
    let fx = Fixture::new();
    let (base, head) = unasserted(&fx);
    let both = fx.temp.join("both");
    for soft in [Some(LIMIT), None] {
        at_limit(&both);
        let file = OpenOptions::new()
            .append(true)
            .open(&both)
            .expect("the file opens");
        let mut command = fx.command(BINARY);
        command
            .arg(&fx.top)
            .args(["scan-weakened-tests", "--base", &base, "--head", &head])
            .stdin(Stdio::null())
            .stdout(file.try_clone().expect("the descriptor duplicates"))
            .stderr(file);
        started(&mut command, libc::SIG_DFL, soft);
        let run = finished(Tool::from(command.spawn().expect("the tool starts")));
        let (code, added) = match soft {
            Some(_) => (120, ""),
            None => (0, REPORT),
        };
        assert_eq!(run.code, Some(code), "{soft:?}");
        assert_eq!(grown(&both), added, "{soft:?}");
    }
}

/// In the `Some(ROOM)` cases, `git worktree add` and each check run with a 1 MiB soft file size limit.
pub(crate) const ROOM: u64 = 1 << 20;

/// `unplaced` drops each line of `text` that reports a Cargo configuration file above the tip's
/// worktree, a line that stands only where the case's scratch directory lies below a checkout.
pub(crate) fn unplaced(text: &str) -> String {
    text.split_inclusive('\n')
        .filter(|line| !line.contains("stands above the tip's worktree"))
        .collect()
}

/// `behind` returns the bytes of `path` that follow `kept` leading bytes `x`.
///
/// # Panics
///
/// The file's first `kept` bytes differ, or more than 4,096 bytes follow them; the message holds the
/// value of `kept` and either the file length (prefix check) or the suffix length (4,096-byte check).
pub(crate) fn behind(path: &Path, kept: usize) -> String {
    let bytes = fs::read(path).expect("the file reads");
    assert!(
        bytes.len() >= kept && bytes[..kept].iter().all(|byte| *byte == b'x'),
        "the file of {} bytes keeps its first {kept}",
        bytes.len()
    );
    let added = &bytes[kept..];
    assert!(
        added.len() <= 4096,
        "the file holds {} bytes behind its first {kept}",
        added.len()
    );
    String::from_utf8(added.to_vec()).expect("the added bytes are UTF-8")
}

/// With `Some(ROOM)`, the scan announcement consumes the remaining space in `errors`, so the weakened-test
/// scan's report write fails first. The recorded tip also changes a chaos record, which selects the
/// rows of `rows`.
/// When `emptied` is true, the `git` wrapper truncates `errors` before running `git diff-tree`, which
/// the guard invokes after the scans return, and the stand-in's log holds each check's start. The row
/// `(Some(ROOM), recorded, true)` pushes to `fork` with `origin/main` at the tip from a clone whose
/// `origin` has the project's URL, so it sends no commit to the research-artifact scan, and the row
/// `(None, recorded, true)` pushes to `origin` with `origin/main` at the fixture's base.
#[test]
fn a_scan_that_cannot_write_its_report_is_a_failed_check_of_the_push() {
    let mut fx = Fixture::new();
    fx.commit(&[("scripts/tool.sh", super::chaos_checks::TOOL)]);
    let (base, plain) = unasserted(&fx);
    let recorded = fx.commit(&[
        ("chaos/tests/runs/run/run.json", "{}"),
        ("scripts/tool.sh", super::chaos_checks::TOOL),
    ]);
    let errors = fx.temp.join("errors");
    fx.set("STUB_ERRORS", &errors);
    let limit = usize::try_from(ROOM).expect("the limit fits usize");
    let rows = [Check::Contract].map(|check| check.row().argv);
    let started_checks: Vec<String> = rows
        .iter()
        .map(|argv| {
            let script = Path::new(argv[2])
                .file_name()
                .and_then(|name| name.to_str())
                .expect("the script has a name");
            [&[script], &argv[3..]].concat().join(" ")
        })
        .flat_map(|line| [line.clone(), line])
        .collect();
    for (soft, head, emptied) in [
        (Some(ROOM), &plain, false),
        (None, &plain, false),
        (Some(ROOM), &recorded, false),
        (Some(ROOM), &recorded, true),
        (None, &recorded, true),
    ] {
        if emptied {
            fx.wrap_git_around(
                r#"for word; do if [ "$word" = diff-tree ]; then : > "$STUB_ERRORS"; fi; done"#,
            );
        }
        fx.clear();
        let announced = announced(&base, head);
        let kept = if emptied { 0 } else { limit - announced.len() };
        let announcements: String = rows
            .iter()
            .map(|argv| super::chaos_checks::paired_lines(head, &base, argv))
            .collect();
        let failed = format!(
            "pre-push: failed: scripts/tool.sh scan-weakened-tests --base {base} --head {head}\n"
        );
        fs::write(&errors, "x".repeat(limit - announced.len())).expect("the file is written");
        let unsent = soft.is_some() && emptied;
        let mut command = if emptied {
            let main = if unsent { head } else { &fx.base };
            fx.git(&["update-ref", "refs/remotes/origin/main", main]);
            fx.git(&["config", "remote.origin.url", PROJECT]);
            let mut command = fx.command(BINARY);
            let destination = if unsent { "fork" } else { "origin" };
            command
                .arg(&fx.top)
                .args(["pre-push-checks", destination, "url"]);
            command
        } else {
            fx.tool()
        };
        started(&mut command, libc::SIG_DFL, soft);
        let run = appending(command, &Fixture::input(&[(head, &base)]), &errors);
        let (code, written, ran) = match (soft, emptied) {
            (Some(_), false) => (120, announced, Vec::new()),
            (None, false) => (0, format!("{announced}{REPORT}{}", swept(head)), Vec::new()),
            (Some(_), true) => (
                1,
                format!("{announcements}{failed}"),
                started_checks.clone(),
            ),
            (None, true) => (0, announcements, started_checks.clone()),
        };
        let shown = format!("{soft:?} {} {emptied}", &head[..12]);
        assert_eq!(
            masked(&unplaced(&behind(&errors, kept))),
            written,
            "{shown}"
        );
        assert_eq!(run.code, Some(code), "{shown}");
        assert!(run.stdout.is_empty(), "{shown}: {}", run.stdout);
        assert_eq!(fx.ran(), ran, "{shown}");
        assert_eq!(fx.worktrees(), 1, "{shown}");
        assert_eq!(fx.left(), Vec::<std::path::PathBuf>::new(), "{shown}");
    }
}

#[cfg(target_os = "linux")]
const SIGNALS: &str = "#!/bin/sh\n{ printf 'check %s\\n' \"${1-}\"; grep -E '^Sig(Blk|Ign|Cgt):' \"/proc/$$/status\"; } >> \"$STUB_LOG.signals\"\n";

/// `file_size_signals` reads the stand-in's log: for each start, in order, its first argument and
/// whether its `SigBlk`, its `SigIgn` and its `SigCgt` mask hold SIGXFSZ.
#[cfg(target_os = "linux")]
fn file_size_signals(fx: &Fixture) -> Vec<(String, bool, bool, bool)> {
    let text = fs::read_to_string(fx.logged(".signals")).expect("the stand-in logs its signals");
    let held = |line: Option<&str>, name: &str| {
        let mask = line
            .and_then(|line| line.strip_prefix(name))
            .unwrap_or_else(|| panic!("{name} follows each start in {text:?}"));
        let mask = u64::from_str_radix(mask.trim(), 16).expect("the mask is hexadecimal");
        mask & (1 << (libc::SIGXFSZ - 1)) != 0
    };
    let mut starts = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let script = line
            .strip_prefix("check ")
            .unwrap_or_else(|| panic!("a start opens each record of {text:?}"));
        let blocked = held(lines.next(), "SigBlk:");
        let ignored = held(lines.next(), "SigIgn:");
        let caught = held(lines.next(), "SigCgt:");
        starts.push((script.to_owned(), blocked, ignored, caught));
    }
    starts
}

/// `alone` starts the stand-in itself with SIGXFSZ at `disposition`, blocked where `blocked` holds,
/// and returns all records from `.signals` after removing the log file.
#[cfg(target_os = "linux")]
fn alone(
    fx: &Fixture,
    disposition: libc::sighandler_t,
    blocked: bool,
) -> Vec<(String, bool, bool, bool)> {
    let mut direct = fx.command(fx.bin.join("check-runner"));
    started(&mut direct, disposition, None);
    if blocked {
        // SAFETY: the hook calls `sigemptyset`, `sigaddset` and `sigprocmask`, which are
        // async-signal-safe, on a set of its own, and reads `errno` alone on its error path.
        unsafe {
            direct.pre_exec(|| {
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut set);
                libc::sigaddset(&mut set, libc::SIGXFSZ);
                if libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    let status = direct
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("the stand-in starts");
    assert!(status.success(), "{status}");
    let records = file_size_signals(fx);
    fs::remove_file(fx.logged(".signals")).expect("the log is removed");
    records
}

#[cfg(target_os = "linux")]
#[test]
fn a_check_starts_with_the_file_size_signal_at_its_default_action() {
    let fx = Fixture::checking();
    super::push::executable(&fx.bin.join("check-runner"), SIGNALS);
    super::push::executable(
        &fx.bin.join("cargo"),
        &format!("{SIGNALS}{}\n", super::push::CASE_PASSED),
    );
    let head = fx.commit(&super::push::SELECTED);
    let checks = [
        super::push::VALIDATOR,
        super::push::VALIDATOR,
        "test",
        "test",
    ]
    .map(|first| (first.to_owned(), false, false, false));
    for disposition in [libc::SIG_DFL, libc::SIG_IGN] {
        let mut command = fx.tool();
        started(&mut command, disposition, None);
        let run = finished(spawn_with_input(
            &mut command,
            Fixture::input(&[(&head, &fx.base)]),
        ));
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        assert_eq!(file_size_signals(&fx), checks, "{disposition}");
        fs::remove_file(fx.logged(".signals")).expect("the log is removed");
    }
    let direct = |blocked, ignored| [(String::new(), blocked, ignored, false)];
    assert_eq!(alone(&fx, libc::SIG_IGN, false), direct(false, true));
    assert_eq!(alone(&fx, libc::SIG_DFL, true), direct(true, false));
}
