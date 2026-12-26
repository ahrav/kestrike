//! [`turkish`] compiles `tr_TR.UTF-8` under `directory/locale`. In that locale Bash uppercases
//! `i` to `İ`.

#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs::DirBuilder;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::process::Command;

const NAME: &str = "tr_TR.UTF-8";

/// `turkish` returns `LOCPATH` and `LC_ALL` for the compiled locale. If `localedef` fails to
/// start or exits nonzero, `turkish` prints a `not run:` line on standard output and returns
/// `None`.
///
/// # Panics
///
/// `turkish` panics if it cannot create `directory/locale` or collect Bash's output, or if Bash
/// under `LOCPATH` and `LC_ALL` produces anything other than `İ` when uppercasing `i`.
pub(crate) fn turkish(directory: &Path) -> Option<[(&'static str, OsString); 2]> {
    let path = directory.join("locale");
    DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let compiled = Command::new("localedef")
        .args(["-i", "tr_TR", "-f", "UTF-8"])
        .arg(path.join(NAME))
        .output();
    match compiled {
        Ok(output) if output.status.success() => {}
        Ok(output) => {
            let said = String::from_utf8_lossy(&output.stderr);
            println!(
                "not run: localedef compiled no {NAME} on this host: {}",
                said.trim()
            );
            return None;
        }
        Err(error) => {
            println!("not run: localedef did not start on this host: {error}");
            return None;
        }
    }
    let set = [
        ("LOCPATH", path.into_os_string()),
        ("LC_ALL", OsString::from(NAME)),
    ];
    let upper = Command::new("bash")
        .args(["-c", "letter=i; printf %s \"${letter^^}\""])
        .envs(set.iter().map(|(name, value)| (name, value)))
        .output()
        .expect("bash starts");
    assert_eq!(
        String::from_utf8_lossy(&upper.stdout),
        "İ",
        "the compiled locale changes no case: {upper:?}"
    );
    Some(set)
}
