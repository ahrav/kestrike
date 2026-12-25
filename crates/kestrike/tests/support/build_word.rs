//! What a program's word `build` owes, for the case of each program that has the word. A test target includes
//! this file by path and gives [`printed_digest`] the program it built.

/// The family rows of a print of the set this build declares, written here from the set's own ranges: one row
/// for each family in the set's order, the family by its variant's name, the read range ahead of the write
/// range.
pub fn declared_rows() -> String {
    let set = kestrike::failover::rollout::FormatSet::current();
    let row = |family: &kestrike::failover::rollout::Family| {
        let versions = set.versions(*family);
        let ((read_low, read_high), (write_low, write_high)) = (versions.reads, versions.writes);
        format!("family={family:?} reads={read_low}-{read_high} writes={write_low}-{write_high}\n")
    };
    kestrike::failover::rollout::Family::ALL
        .iter()
        .map(row)
        .collect()
}

/// The SHA-256 of the file at `path` as the host's `sha256sum` gives it for its standard input: 64 lowercase
/// hexadecimal digits. The program is no code of this workspace, so the digest a build prints is held to
/// another implementation than the one that made it.
fn hashed(path: &std::path::Path) -> String {
    let output = std::process::Command::new("sha256sum")
        .stdin(std::fs::File::open(path).unwrap())
        .output()
        .unwrap_or_else(|error| panic!("premise: sha256sum starts: {error}"));
    assert!(output.status.success(), "premise: {output:?}");
    let line = String::from_utf8(output.stdout).unwrap();
    line.split(' ').next().unwrap().to_owned()
}

/// A new, empty directory of the helper's own, closed to other users, under the directory for temporary files,
/// by a name `mkdtemp` chooses, so no reading of a clock and no count names it.
fn working_directory() -> std::path::PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let template = std::env::temp_dir().join("build-word-XXXXXX");
    let mut template = template.into_os_string().into_vec();
    template.push(0);
    // SAFETY: `template` is this function's own buffer and ends with a NUL byte; `mkdtemp` writes the chosen
    // name over its last six letters and keeps its length.
    let made = unsafe { libc::mkdtemp(template.as_mut_ptr().cast()) };
    assert!(
        !made.is_null(),
        "premise: a new directory under the directory for temporary files: {}",
        std::io::Error::last_os_error()
    );
    template.pop();
    std::ffi::OsString::from_vec(template).into()
}

/// Starts `program` with the one word `build`, an empty environment and no standard input, and holds the run
/// to the word's contract: exit status 0, nothing on standard error, and on standard output a build line with
/// the SHA-256 of `program`'s own file, as [`hashed`] gives it, ahead of the rows of the set this build
/// declares, with nothing behind them. A program that printed another file's digest, in the same 64 digits,
/// fails the comparison. A second run, on a standard output opened for reading alone, is held to exit status
/// 1: a program that printed through the process's own handle, which reports such a write as done, would end
/// 0 there. Both runs start in [`working_directory`], which holds no entry behind them: a word that made a
/// file beside its print fails there. Returns the digest's text.
pub fn printed_digest(program: &std::path::Path) -> String {
    let dir = working_directory();
    let unwritable = std::fs::File::open(program).unwrap();
    let unwritten = std::process::Command::new(program)
        .env_clear()
        .current_dir(&dir)
        .arg("build")
        .stdin(std::process::Stdio::null())
        .stdout(unwritable)
        .output()
        .unwrap();
    let output = std::process::Command::new(program)
        .env_clear()
        .current_dir(&dir)
        .arg("build")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let left: Vec<_> = (std::fs::read_dir(&dir).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(
        left.is_empty(),
        "{program:?} left {left:?} in its working directory {dir:?}"
    );
    std::fs::remove_dir(&dir).unwrap();
    assert_eq!(unwritten.status.code(), Some(1), "{program:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{program:?}: {stderr}");
    assert_eq!(stderr, "", "{program:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let (build, rows) = stdout.split_once('\n').unwrap();
    let digest = build
        .strip_prefix("build=")
        .unwrap_or_else(|| panic!("{program:?}: {build}"));
    assert_eq!(digest, hashed(program), "{program:?}: {build}");
    assert_eq!(rows, declared_rows(), "{program:?}");
    digest.to_owned()
}
