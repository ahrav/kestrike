//! Files of the state directory: published by an exclusive create and a rename, read through one descriptor.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::binding::Files;

pub(crate) const OWNER: &str = "cell-owner";
pub(crate) const OWNER_LIMIT: usize = 1 << 20;
pub(crate) const SCOPE: &str = "cell-owner-scope";
pub(crate) const SCOPE_LIMIT: usize = 4096;
pub(crate) const TEXT_LIMIT: usize = 1 << 20;
pub(crate) const AUTHORIZATION_LIMIT: usize = OWNER_LIMIT;

pub(crate) fn sync_directory(dir: &Path) -> io::Result<()> {
    Files::sync_directory_of(&dir.join(OWNER))
}

/// `publish` replaces a regular file in full and returns `AlreadyExists` for any other existing entry. A `NotFound` lookup result allows creation; `publish` propagates all other lookup errors before writing.
pub(crate) fn publish(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let target = dir.join(name);
    match fs::symlink_metadata(&target) {
        Ok(meta) if !meta.file_type().is_file() => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} is no regular file", target.display()),
            ));
        }
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    Files::write_bytes(&target, bytes).inspect_err(|_| {
        let mut staged = target.clone().into_os_string();
        staged.push(".tmp");
        let _ = fs::remove_file(staged);
    })
}

pub(crate) fn read_bounded(dir: &Path, name: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(name))
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let kind = file.metadata()?.file_type();
    if !kind.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{name} is no regular file"),
        ));
    }
    let mut bytes = Vec::new();
    file.take((limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

pub(crate) fn read(dir: &Path, name: &str) -> io::Result<Option<String>> {
    let Some(bytes) = read_bounded(dir, name, TEXT_LIMIT)? else {
        return Ok(None);
    };
    if bytes.len() > TEXT_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{name} is longer than {TEXT_LIMIT} bytes"),
        ));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

pub(crate) fn remove(dir: &Path, name: &str) -> io::Result<()> {
    match Files::discard(&dir.join(name)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => sync_directory(dir),
        done => done,
    }
}

pub(crate) fn retire(dir: &Path, name: &str) -> io::Result<()> {
    match fs::symlink_metadata(dir.join(name)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
        Ok(_) => publish(dir, name, b"")?,
    }
    remove(dir, name)
}

pub(crate) fn held_private(dir: &Path) -> io::Result<bool> {
    private_dir(dir, fs::metadata("/proc/self")?.uid())
}

/// `private_dir` returns `Ok(false)` where no entry stands at `dir` and `Ok(true)` for a directory of mode 0700 that `user` owns. It returns `InvalidData` for any other entry, a symbolic link at `dir` included.
pub(crate) fn private_dir(dir: &Path, user: u32) -> io::Result<bool> {
    let meta = match fs::symlink_metadata(dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if !meta.is_dir() || meta.uid() != user || meta.mode() & 0o7777 != 0o700 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is no private directory", dir.display()),
        ));
    }
    Ok(true)
}

/// `Install` renames a staged directory onto its live name and returns `AlreadyExists` where an entry stands at the live name.
pub(crate) type Install<'i> = &'i dyn Fn(&Path, &Path) -> io::Result<()>;

pub(crate) fn made_private(dir: &Path) -> io::Result<()> {
    made_private_by(dir, &aside)
}

/// `made_private_by` preserves an existing private directory at `dir`. If `dir` is missing, it first applies [`cleared`], then creates the staged directory at [`staging`] for this process; creation errors propagate immediately. After creation, `finished` sets mode 0700, verifies the directory with [`held_private`], and syncs it before `install` runs. If `finished` or `install` fails, `made_private_by` attempts to remove the staged directory and propagates the original error unless it is `AlreadyExists`. Before returning success, `made_private_by` syncs the parent and verifies that the process's user owns a mode-0700 directory at `dir`.
pub(crate) fn made_private_by(dir: &Path, install: Install<'_>) -> io::Result<()> {
    if !held_private(dir)? {
        cleared(dir)?;
        let staged = staging(dir, std::process::id())?;
        fs::DirBuilder::new().mode(0o700).create(&staged)?;
        let built = finished(&staged).and_then(|()| install(&staged, dir));
        if let Err(error) = built {
            let _ = fs::remove_dir(&staged);
            if error.kind() != io::ErrorKind::AlreadyExists {
                return Err(error);
            }
        }
    }
    let parent = dir.parent().filter(|parent| !parent.as_os_str().is_empty());
    fs::File::open(parent.unwrap_or(Path::new(".")))?.sync_all()?;
    match held_private(dir)? {
        true => Ok(()),
        false => Err(io::ErrorKind::NotFound.into()),
    }
}

/// `staging` names the directory that process `pid` builds for `dir`: `.<name>.staging.<pid>` beside it.
pub(crate) fn staging(dir: &Path, pid: u32) -> io::Result<PathBuf> {
    let mut staged = staging_prefix(dir)?;
    staged.push(pid.to_string());
    Ok(dir.with_file_name(staged))
}

fn staging_prefix(dir: &Path) -> io::Result<OsString> {
    let name = dir.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let mut prefix = OsString::from(".");
    prefix.push(name);
    prefix.push(".staging.");
    Ok(prefix)
}

/// `cleared` considers a [`staging`] entry for cleanup only if its PID is the process's own or the `/proc/<pid>` lookup returns `NotFound`. It returns `InvalidData` if the entry has the wrong type or owner: cleanup requires a directory owned by the process's user. `cleared` removes empty directories and accepts `NotFound` during entry inspection or removal as successful cleanup. It propagates other errors, including removal failures for non-empty directories.
fn cleared(dir: &Path) -> io::Result<()> {
    let prefix = staging_prefix(dir)?;
    let parent = dir.parent().filter(|parent| !parent.as_os_str().is_empty());
    let (user, own) = (fs::metadata("/proc/self")?.uid(), std::process::id());
    let gone = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
    for entry in fs::read_dir(parent.unwrap_or(Path::new(".")))? {
        let entry = entry?;
        let name = entry.file_name();
        let digits = name.as_bytes().strip_prefix(prefix.as_bytes());
        let digits = digits.and_then(|digits| std::str::from_utf8(digits).ok());
        let Some(pid) = digits.and_then(|digits| digits.parse::<u32>().ok()) else {
            continue;
        };
        let process = fs::symlink_metadata(Path::new("/proc").join(pid.to_string()));
        let ended = process.as_ref().is_err_and(gone);
        if digits != Some(pid.to_string().as_str()) || (pid != own && !ended) {
            continue;
        }
        let meta = match fs::symlink_metadata(entry.path()) {
            Err(error) if gone(&error) => continue,
            meta => meta?,
        };
        if !meta.is_dir() || meta.uid() != user {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} is no staged directory", entry.path().display()),
            ));
        }
        match fs::remove_dir(entry.path()) {
            Err(error) if gone(&error) => {}
            removed => removed?,
        }
    }
    Ok(())
}

fn finished(staged: &Path) -> io::Result<()> {
    fs::set_permissions(staged, fs::Permissions::from_mode(0o700))?;
    if !held_private(staged)? {
        return Err(io::ErrorKind::NotFound.into());
    }
    fs::File::open(staged)?.sync_all()
}

/// `aside` uses `renameat2` with `RENAME_NOREPLACE` to rename `from` to `to`. Where `to` exists, it keeps both entries and returns `AlreadyExists`.
pub(crate) fn aside(from: &Path, to: &Path) -> io::Result<()> {
    let name = |path: &Path| std::ffi::CString::new(path.as_os_str().as_bytes());
    let (from, to) = (name(from)?, name(to)?);
    let (cwd, flags) = (libc::AT_FDCWD, libc::RENAME_NOREPLACE);
    // SAFETY: `from` and `to` are `CString`s owned by this function, so both pointers name readable NUL-terminated strings until `renameat2` returns.
    match unsafe { libc::renameat2(cwd, from.as_ptr(), cwd, to.as_ptr(), flags) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}
