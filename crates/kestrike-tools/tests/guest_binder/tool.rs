//! Each case runs the `guest-binder` subcommand of the tools binary with null standard input and
//! captures its standard output and standard error in pipes or files.

use std::fs::{self, File};
use std::io;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::guest_binder::TEST;
use kestrike_tools::json::{self, Value};

use crate::fis_support::tree;
use crate::genmc_declaration::{Stage, array, member, string};
use crate::pre_push_checks::file_size::started;
use crate::restart::{bounded, waitable};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const QEMU: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/guest_binder/qemu");
const LIMIT: Duration = Duration::from_secs(120);
/// `REAPED` bounds the wait for a child killed past `LIMIT`.
const REAPED: Duration = Duration::from_secs(10);
/// The limited arm's output file holds `FILLED` bytes, and the arm's soft file size limit is
/// `FILLED` bytes.
const FILLED: u64 = 1 << 20;

fn binder(args: &[&std::ffi::OsStr]) -> Command {
    let mut command = Command::new(BINARY);
    command.arg(tree()).arg("guest-binder").args(args);
    command
}

fn sized(path: &Path) -> File {
    let file = File::options()
        .append(true)
        .create_new(true)
        .open(path)
        .expect("the output file is made");
    file.set_len(FILLED)
        .expect("the output file takes its length");
    file
}

fn help_into(out: File, err: &Path, limit: Option<u64>) -> (ExitStatus, Vec<u8>) {
    let mut command = binder(&["-h".as_ref()]);
    command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(File::create_new(err).expect("the error file is made"));
    started(&mut command, libc::SIG_DFL, limit);
    waitable().unwrap_or_else(|reason| panic!("the binary is not started: {reason}"));
    let mut child = command.spawn().expect("the binary starts");
    let deadline = Instant::now() + LIMIT;
    let status = loop {
        if let Some(status) = child.try_wait().expect("the binary is waited on") {
            break status;
        }
        if Instant::now() >= deadline {
            let group = libc::pid_t::try_from(child.id()).expect("a child id fits a pid_t");
            // SAFETY: `waitable` passed, so SIGCHLD leaves an exited child unreaped, and this thread
            // is the child's one waiter: `child` stands unreaped and `group` names the group it leads.
            unsafe { libc::killpg(group, libc::SIGKILL) };
            let reaped = Instant::now() + REAPED;
            while matches!(child.try_wait(), Ok(None)) && Instant::now() < reaped {
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("the binary ends within {LIMIT:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(status.signal(), None, "{status}");
    (status, fs::read(err).expect("the error file reads"))
}

/// The two arms differ in the child's soft file size limit alone. At the output file's own length
/// the help's write fails with `EFBIG`, the binary exits 120 and the file keeps its length; under
/// the test process's limit the binary exits 0 and appends the help.
#[test]
fn help_past_the_file_size_limit_exits_120_and_without_a_limit_exits_0() {
    let mut bounds = libc::rlimit64 {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit64` writes the process's file size limits into the local `bounds`.
    let read = unsafe { libc::getrlimit64(libc::RLIMIT_FSIZE, &mut bounds) };
    assert_eq!(read, 0, "{}", io::Error::last_os_error());
    assert!(bounds.rlim_cur == libc::RLIM64_INFINITY || bounds.rlim_cur >= FILLED + (1 << 16));
    let scratch = Stage::new("binder-help");
    let limited = scratch.path().join("limited");
    let (status, err) = help_into(
        sized(&limited),
        &scratch.path().join("limited.err"),
        Some(FILLED),
    );
    assert_eq!(
        (status.code(), String::from_utf8_lossy(&err).into_owned()),
        (
            Some(120),
            "guest-binder: standard output: File too large (os error 27)\n".to_owned()
        )
    );
    assert_eq!(fs::metadata(&limited).unwrap().len(), FILLED);
    let control = scratch.path().join("control");
    let (status, err) = help_into(sized(&control), &scratch.path().join("control.err"), None);
    assert_eq!((status.code(), err), (Some(0), Vec::new()));
    let written = fs::read(&control).unwrap();
    let (zeros, help) = written.split_at(usize::try_from(FILLED).unwrap());
    assert!(zeros.iter().all(|&byte| byte == 0));
    assert!(
        help.starts_with(b"usage: guest-binder [-h] --qemu QEMU --kernel KERNEL --initrd INITRD\n"),
        "{}",
        String::from_utf8_lossy(help)
    );
}

fn run(scratch: &Stage, qemu: &str, kernel: &Path) -> (std::process::Output, PathBuf) {
    let (state, artifacts) = (
        scratch.path().join("state"),
        scratch.path().join("artifacts"),
    );
    fs::create_dir(&state).unwrap();
    let mut command = binder(&[
        "--qemu".as_ref(),
        qemu.as_ref(),
        "--kernel".as_ref(),
        kernel.as_os_str(),
        "--initrd".as_ref(),
        scratch.path().join("initrd.img").as_os_str(),
        "--artifacts".as_ref(),
        artifacts.as_os_str(),
        "--accel".as_ref(),
        "tcg".as_ref(),
        "--handshake-seconds".as_ref(),
        "5".as_ref(),
        "--deadline-seconds".as_ref(),
        "10".as_ref(),
    ]);
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("TMPDIR", scratch.path())
        .env("GITHUB_RUN_ID", "41")
        .env("GITHUB_RUN_ATTEMPT", "2")
        .env("FAKE_STATE", &state)
        .env("FAKE_GUEST", "pass")
        .env("FAKE_NAMESPACE_CASE", super::LATER_CASE)
        .env("FAKE_TEST", TEST)
        .stdin(Stdio::null());
    (bounded(command, LIMIT), artifacts)
}

fn inputs(scratch: &Stage) {
    scratch.write("bzImage", b"bzImage");
    scratch.write("initrd.img", b"initrd.img");
}

/// The pass arm runs the stand-in to a qualified pass, writes `guest.json` and `console.log` and
/// removes the backing. QEMU's words name the qemu, kernel and initrd paths whose digests the
/// record holds: the launch resolves QEMU by that path, and QEMU opens the kernel and the initrd by
/// theirs. Each refused arm changes one input of the pass arm, a missing kernel or a
/// `--qemu` value without a slash; for either, the binary prints the reason and exits 2 before it
/// starts the stand-in or creates the artifacts directory.
#[test]
fn the_binder_runs_the_stand_in_to_a_pass_and_refuses_an_input_before_the_guest() {
    let scratch = Stage::new("binder-pass");
    inputs(&scratch);
    let (output, artifacts) = run(&scratch, QEMU, &scratch.path().join("bzImage"));
    let dir = artifacts.join("41-2-guest");
    assert_eq!(
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned()
        ),
        (
            Some(0),
            "qualified pass\n".to_owned(),
            format!("record: {}\n", dir.join("guest.json").display())
        )
    );
    let record = json::parse(&fs::read_to_string(dir.join("guest.json")).unwrap()).unwrap();
    assert_eq!(string(member(&record, "outcome")), "qualified pass");
    assert_eq!(member(&record, "qemu_exit"), &Value::Integer(0u64.into()));
    let cleanup = member(&record, "cleanup");
    assert_eq!(member(cleanup, "backing_removed"), &Value::Bool(true));
    assert_eq!(member(cleanup, "qemu_reaped"), &Value::Bool(true));
    let hashed = |name: &str| string(member(member(member(&record, "inputs"), name), "path"));
    let argv: Vec<&str> = array(member(&record, "argv")).iter().map(string).collect();
    let after = |flag: &str| argv[argv.iter().position(|word| *word == flag).unwrap() + 1];
    assert_eq!(
        (argv[0], after("-kernel"), after("-initrd")),
        (hashed("qemu"), hashed("kernel"), hashed("initrd"))
    );
    let backing = fs::read_to_string(scratch.path().join("state/backing.txt")).unwrap();
    assert!(!Path::new(&backing).parent().unwrap().exists());
    let console = fs::read_to_string(dir.join("console.log")).unwrap();
    assert!(console.starts_with("Linux version 6.1.0 (fake)\n"));
    assert!(console.ends_with("guest-binder: exit 0\n"));

    for (qemu, kernel, reason) in [
        (
            QEMU,
            "missing",
            format!("--kernel {} is not a readable file", "missing"),
        ),
        (
            "qemu",
            "bzImage",
            "--qemu qemu holds no slash; name the program by its path".to_owned(),
        ),
    ] {
        let scratch = Stage::new("binder-refused");
        inputs(&scratch);
        let kernel = scratch.path().join(kernel);
        let (output, artifacts) = run(&scratch, qemu, &kernel);
        let reason = reason.replace("missing", &kernel.display().to_string());
        assert_eq!(
            (
                output.status.code(),
                String::from_utf8_lossy(&output.stdout).into_owned(),
                output.stderr
            ),
            (Some(2), format!("rejected input: {reason}\n"), Vec::new())
        );
        assert!(!artifacts.exists(), "no record directory");
        assert!(
            !scratch.path().join("state/argv.txt").exists(),
            "no guest started"
        );
    }
}
