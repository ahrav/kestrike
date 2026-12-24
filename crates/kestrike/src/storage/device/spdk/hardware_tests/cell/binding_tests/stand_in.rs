// The stand-in writer of the cell's binding cases. The bind module's test support takes this text in
// through `include!` as well, for the case that forks a copy of the process beside the writer. The
// text names items of `std` alone, so it compiles in each tree that holds this directory.

/// Writes `text` to a new file beside `path` through a child, gives that file mode 0755 and renames
/// it to `path`, where it replaces an existing file.
///
/// The child holds the only descriptor that writes the file. A copy of this process forked at any
/// point of the call therefore holds no descriptor of the file, and the file starts as soon as the
/// call returns: the kernel refuses the start of a file only while a process holds it open for
/// writing. The child is `/bin/sh` with an empty environment, and it takes `text` as an argument.
///
/// `run` starts the command it is given under the caller's spawn guard, waits for the child's end
/// and returns the child's output.
///
/// # Panics
///
/// - If `run` returns an error.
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
