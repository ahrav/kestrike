//! A mark records the boot ID when fio's stop remains unconfirmed for the bound drive. `unmarked`
//! refuses a start while a mark of the running boot stands.

use std::fs::{self, File};
use std::io::ErrorKind::{NotADirectory, NotFound};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::super::state::pinned;
use super::drive::Host;
use crate::hardware_host;
use crate::tools::measure_judge;

pub(super) const MARK: &str = "cell-unstopped";
pub(super) const STATES: &str = "kestrike-measure-raw-";
/// A kexec resets no device, and it clears the mark: it empties `/run` and starts a kernel under a new
/// boot ID.
macro_rules! reboot {
    () => {
        "reboot the host ahead of the next bind, by a platform reset and no kexec"
    };
}
pub(super) const REBOOT: &str = reboot!();

pub(super) fn lay(state: &Path, boot: &str) -> Result<(), String> {
    let mark = state.join(MARK);
    let laid = measure_judge::fresh(&mark, false);
    let laid = laid.and_then(|mut file| file.write_all(boot.as_bytes()));
    laid.map_err(|error| {
        format!("{mark:?}, by which a later command refuses this host, is not written: {error}")
    })
}

fn boot_of(mark: &File) -> Option<String> {
    let regular = mark.metadata().ok()?.is_file();
    let id = Path::new("/proc/self/fd").join(mark.as_raw_fd().to_string());
    let id = regular.then(|| hardware_host::boot_id(&id))??;
    id.to_str().map(str::to_owned)
}

pub(super) fn unmarked(host: &Host, boot: &str) -> Result<(), String> {
    let run = host.root.join("run");
    let unread = |error: io::Error| format!("{run:?} does not read: {error}");
    for entry in fs::read_dir(&run).map_err(unread)? {
        let entry = entry.map_err(unread)?;
        if !entry.file_name().as_bytes().starts_with(STATES.as_bytes()) {
            continue;
        }
        let mark = entry.path().join(MARK);
        let standing = match pinned(&mark) {
            Err(error) if matches!(error.kind(), NotFound | NotADirectory) => continue,
            Err(error) => format!("does not read: {error}"),
            Ok(held) => match boot_of(&held) {
                Some(marked) if marked != boot => continue,
                Some(_) => "holds this boot's ID".to_owned(),
                None => "holds no boot's ID".to_owned(),
            },
        };
        return Err(format!(
            "{mark:?} {standing}: fio of an earlier run was not seen to stop, so a drive can still \
             write to this host's memory: {REBOOT}"
        ));
    }
    Ok(())
}
