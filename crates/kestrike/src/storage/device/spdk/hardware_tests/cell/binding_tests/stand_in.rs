//! The stand-in writer of the cell's binding cases.
//!
//! The text names items of `std` alone, so it compiles in each tree that holds this directory. The
//! bind module's test support (`bind/fixture.rs`) holds a second copy of the function, for the case
//! that forks a copy of the process beside the writer. The cell's cases cannot call that copy:
//! the cell's directory also builds in the start commit's tree (`cell/start-commit-recipe.md`),
//! whose bind module holds no such writer, and no code of the directory compiled there names an
//! item of the bind module outside `cell/binding.rs`. A
//! case of the bind module's fixture tests holds the two texts of the function equal.

/// Writes `text` to a new file beside `path` through a child, gives that file mode 0755 and renames
/// it to `path`, where it replaces an existing file.
///
/// The child holds the only descriptor through which the call writes the file. A copy of this
/// process forked at any point of the call therefore holds no descriptor that can write the file,
/// and no such copy makes a start of the file fail with `ETXTBSY`, the kernel's refusal to start a
/// file that a process holds open for writing. The child is `/bin/sh` with an empty environment.
/// It takes `text` as an argument, since a copy of this process could hold a pipe to the child
/// open.
///
/// `run` starts the command it is given, waits for the child's end and returns the child's output.
/// Where `run` takes the spawn guard, the caller holds neither that guard nor a membership of the
/// count the guard waits on.
///
/// The caller owns the directory of `path`: nothing stands at `path` with `.staged` added, no
/// other call writes in that directory meanwhile, and `path` is one the child can resolve. The
/// call finds the new file by that name for the mode change and the rename, and the child's
/// redirection under `set -C` fails where a regular file or a directory stands there and opens a
/// FIFO or a device.
///
/// # Panics
///
/// - If `run` returns an error, as it does for a `text` that holds a NUL byte or that, with its
///   closing NUL, is longer than one argument of `execve` may be (32 pages on Linux).
/// - If the child exits with a status other than 0, as it does when a file or a directory stands at
///   the new file's name, `path` with `.staged` added.
/// - If the new file cannot be given its mode or renamed.
pub(super) fn written_by_a_child(
    path: &std::path::Path,
    text: &str,
    run: impl FnOnce(&mut std::process::Command) -> std::io::Result<std::process::Output>,
) {
    let staged = path.with_added_extension("staged");
    let mut writer = std::process::Command::new("/bin/sh");
    writer
        .args(["-c", r#"set -C; printf %s "$1" > "$2""#, "sh", text])
        .arg(&staged)
        .env_clear();
    let ended = run(&mut writer)
        .unwrap_or_else(|error| panic!("the writer of {}: {error}", path.display()));
    assert!(
        ended.status.success(),
        "the writer of {} ended with {}: {}",
        path.display(),
        ended.status,
        String::from_utf8_lossy(&ended.stderr)
    );
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&staged, mode).unwrap();
    std::fs::rename(&staged, path).unwrap();
}
