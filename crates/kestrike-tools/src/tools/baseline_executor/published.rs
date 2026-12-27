//! The copy a measured run starts. [`published`] copies the built executable once, to a fresh staged
//! name in the receiving directory, sets the staged file's mode to 0755, lists its cases, runs the
//! probe on it, takes its digest, and publishes it as a hard link under the copy's name, which
//! replaces nothing. One file is listed, probed, hashed and published.
//!
//! The tool holds no descriptor of the staged file that is open for writing: it makes the file
//! through a descriptor opened for reading and `cp` writes it, so the start of the staged file meets
//! no `ETXTBSY` from a descriptor of this process. A staged file is removed when [`published`]
//! returns, by a pass and by a refusal alike.

use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use sha2::{Digest, Sha256};

use super::kind::Kind;
use crate::environ::Environ;
use crate::git::spawned;
use crate::python::hex;
use crate::temp_dir::{fresh, random_letters};

/// The name of the probe's log in the start tree's `target` directory.
pub(super) const PROBE_LOG: &str = "measure-probe.log";

/// The line of a test executable's output that states one case passed and none failed.
const ONE_PASSED: &str = "test result: ok. 1 passed; 0 failed";

/// A staged file, removed when the value drops.
struct Staged(PathBuf);

impl Drop for Staged {
    fn drop(&mut self) {
        // A file that cannot be removed stays under its staged name, which no run reads.
        let _ = fs::remove_file(&self.0);
    }
}

fn digest(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let (mut hash, mut read) = (Sha256::new(), vec![0; 1 << 16]);
    loop {
        match file.read(&mut read)? {
            0 => return Ok(hex(&hash.finalize())),
            count => hash.update(&read[..count]),
        }
    }
}

/// `staged` makes a fresh file in `into` whose name opens with the kind's staged opening, and has
/// `cp` write the bytes of `executable` into it.
fn staged(
    kind: &Kind<'_>,
    executable: &Path,
    into: &str,
    children: &Environ,
) -> Result<Staged, String> {
    let unstaged = || format!("no file can be staged in {into}");
    let made = fresh(
        kind.staged.as_bytes(),
        Path::new(into),
        random_letters,
        |path| {
            let mut fresh = OpenOptions::new();
            fresh.read(true).mode(0o600);
            fresh.custom_flags(libc::O_CREAT | libc::O_EXCL).open(path)
        },
    );
    let (path, _) = made.map_err(|_| unstaged())?;
    let staged = Staged(path);
    let copied = spawned(children, "cp", |cp| {
        cp.arg("--").arg(executable).arg(&staged.0);
        cp.stdin(Stdio::null()).stdout(Stdio::null());
        Ok(())
    });
    let copied = copied.and_then(|mut cp| cp.wait());
    let moded = || fs::set_permissions(&staged.0, Permissions::from_mode(0o755));
    match copied.is_ok_and(|ended| ended.success()) && moded().is_ok() {
        true => Ok(staged),
        false => Err(unstaged()),
    }
}

/// `probed` lists the cases of the staged file and runs the kind's probe on it by its exact name,
/// each start in `tree` and in `children`, the probe's output in the start tree's probe log.
fn probed(
    kind: &Kind<'_>,
    staged: &Path,
    tree: &Path,
    children: &Environ,
    said: &mut dyn Write,
) -> Result<(), String> {
    let listing = spawned(children, staged, |list| {
        list.args(["--list", "--ignored"]).current_dir(tree);
        list.stdin(Stdio::null()).stdout(Stdio::piped());
        Ok(())
    });
    let listed = listing
        .and_then(|list| list.wait_with_output())
        .ok()
        .filter(|ran| ran.status.success())
        .ok_or("the executable lists no cases")?;
    let case = format!("{}: test", kind.measure);
    let cases = String::from_utf8_lossy(&listed.stdout);
    if !cases.lines().any(|line| line == case) {
        return Err("the executable holds no measure case of the kind".to_owned());
    }
    let path = tree.join("target").join(PROBE_LOG);
    let failed = |error: &io::Error| format!("{}: {:?}", path.display(), error.kind());
    let log = File::create(&path).map_err(|error| failed(&error))?;
    let probing = spawned(children, staged, |probe| {
        probe.args(["--ignored", "--exact", kind.probe]);
        probe.current_dir(tree).stdin(Stdio::null());
        probe.stdout(log.try_clone()?).stderr(log.try_clone()?);
        Ok(())
    });
    drop(log);
    let passed = probing
        .and_then(|mut probe| probe.wait())
        .is_ok_and(|ended| ended.success());
    let bytes = fs::read(&path).map_err(|error| failed(&error))?;
    let text = String::from_utf8_lossy(&bytes);
    if !passed {
        // The refusal follows whether or not the caller's standard error took the probe's output.
        let _ = said.write_all(text.as_bytes());
        return Err("the probe failed".to_owned());
    }
    match text.lines().any(|line| line.starts_with(ONE_PASSED)) {
        true => Ok(()),
        false => Err("the probe ran no one case".to_owned()),
    }
}

/// `published` stages `executable` in `into`, probes the staged file, and links it under `copy`,
/// a name in `into`. It returns the SHA-256 of the staged file, which is the published copy.
///
/// The link replaces nothing: where an entry stands at `copy` by then, a link included, or `into`
/// takes no hard link, nothing is written at that name. Behind a link that was made, `published`
/// reads `copy` once and refuses a name that is a link or is not the staged file; that read sees
/// the name at one moment, and `published` holds `into` against no other writer.
///
/// # Errors
///
/// `no file can be staged in INTO`; `the executable lists no cases`; `the executable holds no
/// measure case of the kind`; `the probe failed`, behind the probe's output on `said`; `the probe
/// ran no one case`; `the copy holds other bytes than the executable`; `COPY cannot be published:
/// the name stands, or INTO takes no hard link`; `COPY is not the staged file`; and the path with
/// the error's kind for a log or a file that cannot be read. A refusal behind the link leaves the
/// entry under the copy's name as it stands.
pub(super) fn published(
    kind: &Kind<'_>,
    executable: &Path,
    [into, copy]: [&str; 2],
    tree: &Path,
    children: &Environ,
    said: &mut dyn Write,
) -> Result<String, String> {
    let staged = staged(kind, executable, into, children)?;
    probed(kind, &staged.0, tree, children, said)?;
    let read = |path: &Path| {
        digest(path).map_err(|error| format!("{}: {:?}", path.display(), error.kind()))
    };
    let sum = read(&staged.0)?;
    if sum != read(executable)? {
        return Err("the copy holds other bytes than the executable".to_owned());
    }
    if fs::hard_link(&staged.0, copy).is_err() {
        return Err(format!(
            "{copy} cannot be published: the name stands, or {into} takes no hard link"
        ));
    }
    let numbers = |entry: fs::Metadata| (entry.dev(), entry.ino());
    let linked = fs::symlink_metadata(copy)
        .ok()
        .filter(|entry| !entry.file_type().is_symlink())
        .map(numbers);
    match linked.is_some() && linked == fs::metadata(&staged.0).ok().map(numbers) {
        true => Ok(sum),
        false => Err(format!("{copy} is not the staged file")),
    }
}
