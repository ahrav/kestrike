//! `State` holds the state directory open from its admission. `State::admitted` requires an
//! empty directory owned by the effective user with both group and other write bits clear.

use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub(super) const SAMPLES: &str = "cell-samples";
pub(super) const RECORD: &str = "cell-record";
pub(super) const JOB: &str = "cell-job";
pub(super) const RECEIPT: &str = "cell-receipt";

const SHARED_WRITE: u32 = 0o022;

pub(super) struct State {
    path: PathBuf,
    held: File,
}

fn linked(name: &Path, file: &File) -> io::Result<bool> {
    let (entry, made) = (fs::symlink_metadata(name)?, file.metadata()?);
    Ok((entry.dev(), entry.ino()) == (made.dev(), made.ino()))
}

fn renamed(from: &Path, to: &Path) -> io::Result<()> {
    let name = |path: &Path| CString::new(path.as_os_str().as_bytes());
    let (from, to) = (name(from)?, name(to)?);
    let (cwd, flags) = (libc::AT_FDCWD, libc::RENAME_NOREPLACE);
    // SAFETY: `from` and `to` are `CString`s owned by this function, so both pointers name
    // readable NUL-terminated strings until `renameat2` returns.
    match unsafe { libc::renameat2(cwd, from.as_ptr(), cwd, to.as_ptr(), flags) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

impl State {
    pub(super) fn admitted(path: &Path) -> Result<State, String> {
        let named = |error: io::Error| format!("the state directory {path:?}: {error}");
        let held = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NONBLOCK)
            .open(path)
            .map_err(named)?;
        let meta = held.metadata().map_err(named)?;
        // SAFETY: `geteuid` takes no argument and always succeeds.
        let user = unsafe { libc::geteuid() };
        if meta.uid() != user || meta.mode() & SHARED_WRITE != 0 {
            return Err(format!(
                "the state directory {path:?} is owned by user {} with mode {:o}: it must be a \
                 directory of user {user} that its group and others cannot write",
                meta.uid(),
                meta.mode() & 0o7777
            ));
        }
        let listing = format!("/proc/self/fd/{}", held.as_raw_fd());
        let mut entries = fs::read_dir(&listing).map_err(named)?;
        if let Some(entry) = entries.next() {
            let entry = entry.map_err(named)?;
            return Err(format!(
                "the state directory {path:?} holds {:?}: a raw measure starts in an empty \
                 state directory",
                entry.file_name()
            ));
        }
        let state = State {
            path: path.to_owned(),
            held,
        };
        state.stands()?;
        Ok(state)
    }

    pub(super) fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    pub(super) fn stands(&self) -> Result<(), String> {
        let path = &self.path;
        let named = |error: io::Error| format!("the state directory {path:?}: {error}");
        let (at, held) = (
            fs::metadata(path).map_err(named)?,
            self.held.metadata().map_err(named)?,
        );
        match (at.dev(), at.ino()) == (held.dev(), held.ino()) {
            true => Ok(()),
            false => Err(format!(
                "the state directory {path:?} names another directory than the one admitted"
            )),
        }
    }

    pub(super) fn publish(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.stands()?;
        let (staging, target) = (self.file(&format!("{name}.tmp")), self.file(name));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&staging)
            .map_err(|error| format!("{staging:?}: {error}"))?;
        let installed = file
            .write_all(bytes)
            .and_then(|()| file.sync_all())
            .and_then(|()| match linked(&staging, &file)? {
                true => renamed(&staging, &target),
                false => Err(io::Error::other("the staging name holds another file")),
            });
        if let Err(error) = installed {
            if linked(&staging, &file).is_ok_and(|own| own) {
                let _ = fs::remove_file(&staging);
            }
            return Err(format!("{target:?}: {error}"));
        }
        match linked(&target, &file) {
            Ok(true) => {}
            Ok(false) => {
                return Err(format!(
                    "{target:?} holds another file than the one written"
                ));
            }
            Err(error) => return Err(format!("{target:?}: {error}")),
        }
        self.held
            .sync_all()
            .map_err(|error| format!("the state directory {:?} is not synced: {error}", self.path))
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
