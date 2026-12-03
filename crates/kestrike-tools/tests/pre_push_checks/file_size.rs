//! [`started`] sets `RLIMIT_CORE` to 0 to suppress core files when `SIGXFSZ` terminates the child.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use kestrike_tools::hook::Check;

use super::push::{BINARY, Fixture, Run, STUB, Tool, finished, spawn_with_input};

const LIMIT: u64 = 1024;
const TOO_LARGE: &str = "scan-weakened-tests: step summary: File too large (os error 27)\n";
const REPORT: &str =
    "reports assertions-removed:crates/plain.rs assert lines: 1 removed -> 0 added\n";

/// The child starts with `SIGXFSZ` unblocked, its disposition set to `disposition`, and its core
/// limit set to 0. `Some(soft)` sets the soft file size limit to `soft` bytes and preserves the
/// inherited hard limit, which must be at least `soft`.
pub(crate) fn started(command: &mut Command, disposition: libc::sighandler_t, soft: Option<u64>) {
    // SAFETY: the hook calls `signal`, `sigemptyset`, `sigaddset` and `sigprocmask`, which are
    // async-signal-safe, and `getrlimit` and `setrlimit`, each a single system call in the C library
    // that takes no lock and allocates nothing. It reads values it captured and writes its own locals.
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
                let mut limits: libc::rlimit = std::mem::zeroed();
                if libc::getrlimit(libc::RLIMIT_FSIZE, &mut limits) != 0 {
                    return Err(io::Error::last_os_error());
                }
                limits.rlim_cur = soft;
                if libc::setrlimit(libc::RLIMIT_FSIZE, &limits) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
}

fn full() -> Vec<u8> {
    vec![b'x'; usize::try_from(LIMIT).expect("the limit fits usize")]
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

fn block(base: &str, head: &str) -> String {
    format!(
        "Weakened-test scan of {}..{}:\n\n```text\n{REPORT}```\n",
        &base[..12],
        &head[..12]
    )
}

fn appending(mut command: Command, input: &str, errors: &Path) -> Run {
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
            None => (0, announced(&base, &head) + REPORT),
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
        let (code, stderr, added) = match soft {
            Some(_) => (
                1,
                format!(
                    "{lines}{TOO_LARGE}pre-push: failed: scripts/tool.sh scan-weakened-tests --base \
                     {base} --head {head}\n"
                ),
                String::new(),
            ),
            None => (0, lines, block(&base, &head)),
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

#[test]
fn a_scan_whose_standard_output_stands_at_the_file_size_limit_exits_120() {
    let fx = Fixture::new();
    let (base, head) = unasserted(&fx);
    let output = fx.temp.join("output");
    for soft in [Some(LIMIT), None] {
        at_limit(&output);
        let mut command = fx.command(BINARY);
        command
            .arg(&fx.top)
            .args(["scan-weakened-tests", "--base", &base, "--head", &head]);
        started(&mut command, libc::SIG_DFL, soft);
        let run = printing(command, &output);
        let (code, stderr, added) = match soft {
            Some(_) => (120, UNPRINTED, ""),
            None => (0, "", REPORT),
        };
        assert_eq!(
            (run.code, run.stderr.as_str()),
            (Some(code), stderr),
            "{soft:?}"
        );
        assert_eq!(grown(&output), added, "{soft:?}");
    }
}

const HELP: &str = "usage: scan-weakened-tests [-h] --base BASE [--head HEAD]\n\nReport changes that \
                    weaken a Rust test or its budget.\n\noptional arguments:\n  -h, --help   show this \
                    help message and exit\n  --base BASE\n  --head HEAD\n";

#[test]
fn the_scan_prints_its_help_and_exits_0_or_120_at_the_file_size_limit() {
    let fx = Fixture::new();
    let output = fx.temp.join("output");
    for (flag, soft) in [
        ("--help", None),
        ("-h", None),
        ("--help", Some(LIMIT)),
        ("-h", Some(LIMIT)),
    ] {
        at_limit(&output);
        let mut command = fx.command(BINARY);
        command.arg(&fx.top).args(["scan-weakened-tests", flag]);
        started(&mut command, libc::SIG_DFL, soft);
        let run = printing(command, &output);
        let (code, stderr, added) = match soft {
            Some(_) => (120, UNPRINTED, ""),
            None => (0, "", HELP),
        };
        assert_eq!(
            (run.code, run.stderr.as_str()),
            (Some(code), stderr),
            "{flag} {soft:?}"
        );
        assert_eq!(grown(&output), added, "{flag} {soft:?}");
    }
}

/// In the `Some(ROOM)` cases, `git worktree add` and each check run with a 1 MiB soft file size limit.
const ROOM: u64 = 1 << 20;

/// With `Some(ROOM)`, the scan announcement consumes the remaining space in `errors`, so the scan's
/// report write fails first. When `emptied` is true, the tip also changes a chaos record, and the
/// `git` wrapper truncates `errors` before running `git diff-tree`, which the guard invokes after
/// the scans return.
#[test]
fn a_scan_that_cannot_write_its_report_is_a_failed_check_of_the_push() {
    let mut fx = Fixture::new();
    let (base, plain) = unasserted(&fx);
    let recorded = fx.commit(&[
        ("chaos/receipts/run/row.json", "{}"),
        ("chaos/tools/validate_contract.py", STUB),
        ("chaos/tests/test_judges.py", STUB),
    ]);
    let errors = fx.temp.join("errors");
    fx.set("STUB_ERRORS", &errors);
    let limit = usize::try_from(ROOM).expect("the limit fits usize");
    for (soft, emptied) in [
        (Some(ROOM), false),
        (None, false),
        (Some(ROOM), true),
        (None, true),
    ] {
        let head = if emptied {
            fx.wrap_git_around(
                r#"for word; do if [ "$word" = diff-tree ]; then : > "$STUB_ERRORS"; fi; done"#,
            );
            &recorded
        } else {
            &plain
        };
        let announced = announced(&base, head);
        let held = "x".repeat(limit - announced.len());
        let checks: String = [Check::Contract, Check::Judges]
            .iter()
            .map(|check| {
                format!(
                    "pre-push: {}: {}\n",
                    &head[..12],
                    check.row().argv.join(" ")
                )
            })
            .collect();
        let failed = format!(
            "pre-push: failed: scripts/tool.sh scan-weakened-tests --base {base} --head {head}\n"
        );
        fs::write(&errors, &held).expect("the file is written");
        let mut command = fx.tool();
        started(&mut command, libc::SIG_DFL, soft);
        let run = appending(command, &Fixture::input(&[(&head, &base)]), &errors);
        let (code, written) = match (soft, emptied) {
            (Some(_), false) => (120, format!("{held}{announced}")),
            (None, false) => (0, format!("{held}{announced}{REPORT}")),
            (Some(_), true) => (1, format!("{checks}{failed}")),
            (None, true) => (0, checks),
        };
        assert_eq!(
            fs::read_to_string(&errors).expect("the file reads"),
            written,
            "{soft:?} {emptied}"
        );
        assert_eq!(run.code, Some(code), "{soft:?} {emptied}");
        assert!(run.stdout.is_empty(), "{soft:?} {emptied}: {}", run.stdout);
    }
}

#[cfg(target_os = "linux")]
const SIGNALS: &str = "#!/bin/sh\n{ printf 'check %s\\n' \"${1-}\"; grep -E '^Sig(Ign|Cgt):' \"/proc/$$/status\"; } >> \"$STUB_LOG.signals\"\n";

/// `file_size_signals` reads the stand-in's log: for each start, in order, its first argument and
/// whether its `SigIgn` and its `SigCgt` mask hold SIGXFSZ.
#[cfg(target_os = "linux")]
fn file_size_signals(fx: &Fixture) -> Vec<(String, bool, bool)> {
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
        let ignored = held(lines.next(), "SigIgn:");
        let caught = held(lines.next(), "SigCgt:");
        starts.push((script.to_owned(), ignored, caught));
    }
    starts
}

#[cfg(target_os = "linux")]
#[test]
fn a_check_starts_with_the_file_size_signal_at_its_default_action() {
    let fx = Fixture::new();
    super::push::executable(&fx.bin.join("python3"), SIGNALS);
    let head = fx.commit(&[("scripts/test-inventory.json", r#"{"rows": []}"#)]);
    let checks = ["scripts/test-select-tests.py", "scripts/verify-receipts.py"]
        .map(|script| (script.to_owned(), false, false));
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
    let mut direct = fx.command(fx.bin.join("python3"));
    started(&mut direct, libc::SIG_IGN, None);
    let status = direct
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("the stand-in starts");
    assert!(status.success(), "{status}");
    assert_eq!(file_size_signals(&fx), [(String::new(), true, false)]);
}
