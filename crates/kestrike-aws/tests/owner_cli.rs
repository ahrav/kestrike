//! `kestrike-owner` in a default build refuses every invocation: it exits 2 with its one refusal line on standard
//! error, prints nothing on standard output and creates no entry in the directory it was started in and named.
//! The case starts the built binary through `CARGO_BIN_EXE_kestrike-owner`.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use std::fs;
use std::path::{Path, PathBuf};

#[path = "../../kestrike/src/scratch.rs"]
mod scratch;

#[path = "../../kestrike/src/bind/local_fs.rs"]
mod local_fs;

/// The refusing build's whole standard error.
const REFUSAL: &str = "kestrike-owner: refused: this build constructs no host gate, so it serves no volume and opens no device, table or store\n";

fn state_directory() -> PathBuf {
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    scratch::own_dir(&scratch::temp_base(owner), "owner-cli", 0o700)
}

fn entries(directory: &Path) -> Vec<PathBuf> {
    fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect()
}

/// The refusal's case stands in a module of its own, so the test inventory names it as a case the target must
/// hold.
mod refusal {
    use std::fs;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use super::{REFUSAL, entries, state_directory};

    /// The longest one refusing process may run. A refusal reads no file and waits on nothing.
    const DEADLINE: Duration = Duration::from_secs(30);

    /// A default build asked to serve, to initialize or for nothing exits 2 with the refusal alone on standard
    /// error and nothing on standard output, and the empty state directory it was started in, and named, stays
    /// empty. The nine command lines a lab build answers, `init --config FILE`, `reset --config FILE`,
    /// `run --config FILE --incarnation N --ended LABEL --takeover STATE`, `supervise --config FILE`,
    /// `status --config FILE`, `start --config FILE -- BIND-PROGRAM`, `kill --config FILE`,
    /// `supervised-restart --config FILE` and `stop --config FILE`,
    /// are among the invocations. The case observes the process's exit, its two streams and that directory; it
    /// reads no open the process makes. A process still running at [`DEADLINE`] is killed and fails the case.
    #[test]
    fn a_default_build_asked_to_serve_exits_2_with_the_refusal_and_leaves_an_empty_state_directory_empty()
     {
        let state = state_directory();
        let named = state.to_str().unwrap();
        let serving = [
            "run",
            "--config",
            named,
            "--incarnation",
            "1",
            "--ended",
            "none",
            "--takeover",
            "unsettled",
        ];
        let invocations: [&[&str]; 16] = [
            &["owner", "run", named],
            &["owner", "init", named],
            &["init", "--config", named],
            &["reset", "--config", named],
            &["supervise", "--config", named],
            &["status", "--config", named],
            &["start", "--config", named, "--", "/bin/true"],
            &["kill", "--config", named],
            &["supervised-restart", "--config", named],
            &["stop", "--config", named],
            &serving,
            &["run"],
            &["--version"],
            &["-V"],
            &["run", "--version"],
            &[],
        ];
        for arguments in invocations {
            let mut child = Command::new(env!("CARGO_BIN_EXE_kestrike-owner"))
                .env_clear()
                .current_dir(&state)
                .args(arguments)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let deadline = Instant::now() + DEADLINE;
            while child.try_wait().unwrap().is_none() {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("{arguments:?}: the process ran past {DEADLINE:?}");
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let output = child.wait_with_output().unwrap();
            assert_eq!(output.status.code(), Some(2), "{arguments:?}");
            assert_eq!(
                String::from_utf8_lossy(&output.stderr),
                REFUSAL,
                "{arguments:?}"
            );
            assert!(
                output.stdout.is_empty(),
                "{arguments:?}: {:?}",
                output.stdout
            );
            assert_eq!(entries(&state), Vec::<PathBuf>::new(), "{arguments:?}");
        }
        fs::remove_dir(&state).unwrap();
    }
}

/// Two state directories of one process are two directories, and making the second leaves the first and the
/// entry it holds in place: a state directory is the directory of one call, never one that a path formed from
/// the process's number names.
#[test]
fn a_second_state_directory_leaves_the_first_and_its_entry_in_place() {
    let first = state_directory();
    let kept = first.join("kept");
    fs::write(&kept, b"").unwrap();
    let second = state_directory();
    assert_ne!(first, second);
    assert_eq!(entries(&first), std::slice::from_ref(&kept));
    fs::remove_file(&kept).unwrap();
    fs::remove_dir(&first).unwrap();
    fs::remove_dir(&second).unwrap();
}
