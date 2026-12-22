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

/// Starts `program` with the one word `build`, an empty environment and no standard input, and holds the run
/// to the word's contract: exit status 0, nothing on standard error, and on standard output a build line with
/// a digest of 64 lowercase hexadecimal digits ahead of the rows of the set this build declares, with nothing
/// behind them. Returns the digest's text, which a target that can hash the program's file compares with it.
pub fn printed_digest(program: &std::path::Path) -> String {
    let output = std::process::Command::new(program)
        .env_clear()
        .arg("build")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{program:?}: {stderr}");
    assert_eq!(stderr, "", "{program:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let (build, rows) = stdout.split_once('\n').unwrap();
    let digest = build
        .strip_prefix("build=")
        .unwrap_or_else(|| panic!("{program:?}: {build}"));
    let lowercase = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    assert!(
        digest.len() == 64 && digest.bytes().all(lowercase),
        "{program:?}: {build}"
    );
    assert_eq!(rows, declared_rows(), "{program:?}");
    digest.to_owned()
}
