//! `kestrike-owner` in a default build refuses every invocation: it exits 2 with its one refusal line on standard
//! error, prints nothing on standard output and creates no entry in the directory it was started in and named.
//! The case starts the built binary through `CARGO_BIN_EXE_kestrike-owner`.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use std::fs;
use std::path::{Path, PathBuf};

#[path = "../../kestrike/src/scratch.rs"]
#[allow(
    dead_code,
    reason = "this target makes its state directories under the system temporary directory with `own_dir` alone"
)]
mod scratch;

#[path = "../../kestrike/src/bind/local_fs.rs"]
#[allow(
    dead_code,
    reason = "`scratch` reads the file system type only in the base walks, which this target leaves unused"
)]
mod local_fs;

#[path = "../../kestrike/tests/support/version.rs"]
#[allow(dead_code, reason = "this binary's answer holds no format line")]
mod version;

/// The refusing build's whole standard error.
const REFUSAL: &str = "kestrike-owner: refused: this build constructs no host gate, so it serves no volume and opens no device, table or store\n";

/// An empty directory of this call's own under the system temporary directory, mode 0700. The call creates it
/// under a name no other entry holds and removes nothing.
fn state_directory() -> PathBuf {
    scratch::own_dir(&std::env::temp_dir(), "owner-cli", 0o700)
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
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output, Stdio};
    use std::time::{Duration, Instant};

    use super::{REFUSAL, entries, state_directory, version};

    /// The longest one refusing process may run. A refusal reads no file and waits on nothing.
    const DEADLINE: Duration = Duration::from_secs(30);

    fn ended(arguments: &[&str], state: &Path) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_kestrike-owner"))
            .env_clear()
            .current_dir(state)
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
        child.wait_with_output().unwrap()
    }

    #[test]
    fn version_answers_with_the_build_s_revision_and_no_format_line_ahead_of_the_refusal() {
        let state = state_directory();
        let named = state.to_str().unwrap();
        let invocations: [&[&str]; 6] = [
            &["--version"],
            &["-V"],
            &["owner", "run", named, "--version"],
            &["init", "--config", "-V"],
            &["--version", "--bogus"],
            &["version", "-V"],
        ];
        for arguments in invocations {
            let output = ended(arguments, &state);
            version::assert_answer("kestrike-owner", &[], &output, &arguments);
            assert_eq!(entries(&state), Vec::<PathBuf>::new(), "{arguments:?}");
        }
        fs::remove_dir(&state).unwrap();
    }

    /// A default build asked to serve, to initialize or for nothing exits 2 with the refusal alone on standard
    /// error and nothing on standard output, and the empty state directory it was started in, and named, stays
    /// empty. The two command lines a lab build answers, `init --config FILE` and `reset --config FILE`, are
    /// among the invocations. The case observes the process's exit, its two streams and that directory; it
    /// reads no open the process makes. A process still running at [`DEADLINE`] is killed and fails the case.
    #[test]
    fn a_default_build_asked_to_serve_exits_2_with_the_refusal_and_leaves_an_empty_state_directory_empty()
     {
        let state = state_directory();
        let named = state.to_str().unwrap();
        let invocations: [&[&str]; 9] = [
            &["owner", "run", named],
            &["owner", "init", named],
            &["init", "--config", named],
            &["reset", "--config", named],
            &["run"],
            &[],
            &["version"],
            &["--Version"],
            &["-v"],
        ];
        for arguments in invocations {
            let output = ended(arguments, &state);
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
