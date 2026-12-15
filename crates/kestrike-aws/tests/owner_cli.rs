//! `kestrike-owner` in a default build refuses every invocation: it exits 2 with its one refusal line on standard
//! error, prints nothing on standard output and creates no entry in the directory it was started in and named.
//! The case starts the built binary through `CARGO_BIN_EXE_kestrike-owner`.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The refusing build's whole standard error.
const REFUSAL: &str = "kestrike-owner: refused: this build constructs no host gate, so it serves no volume and opens no device, table or store\n";

/// An empty directory of this process's own under the system temporary directory, mode 0700.
fn state_directory() -> PathBuf {
    let path = std::env::temp_dir().join(format!("owner-cli-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    DirBuilder::new().mode(0o700).create(&path).unwrap();
    path
}

fn entries(directory: &Path) -> Vec<PathBuf> {
    fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect()
}

/// A default build asked to serve, to initialize or for nothing exits 2 with the refusal alone on standard error
/// and nothing on standard output, and the empty state directory it was started in, and named, stays empty. The
/// case observes the process's exit, its two streams and that directory; it reads no open the process makes.
#[test]
fn a_default_build_asked_to_serve_exits_2_with_the_refusal_and_leaves_an_empty_state_directory_empty()
 {
    let state = state_directory();
    let named = state.to_str().unwrap();
    let invocations: [&[&str]; 4] = [
        &["owner", "run", named],
        &["owner", "init", named],
        &["run"],
        &[],
    ];
    for arguments in invocations {
        let output = Command::new(env!("CARGO_BIN_EXE_kestrike-owner"))
            .env_clear()
            .current_dir(&state)
            .args(arguments)
            .output()
            .unwrap();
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
