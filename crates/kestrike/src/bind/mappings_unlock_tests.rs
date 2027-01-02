//! What [`Mappings::write_kept_answered`] hands back where the unlock of the written file fails.

use std::fs;
use std::os::unix::fs::MetadataExt;

use super::UNLOCK_ERRNO;
use super::mappings::{Mappings, Unsynced};
use super::record_step::{RecordStep, Scripted, scripted_run};

/// An unlock of the written file that fails behind the rename hands the file back beside its error, by device and inode,
/// with the directory synced. Where that sync fails as well its kind stands, and the answer no longer carries the cause
/// of a failed sync alone, which a caller may pass over.
#[test]
fn the_answered_write_hands_its_file_back_beside_an_unlock_that_failed() {
    let unsynced = (RecordStep::DirectorySync, Scripted::Errno(libc::ENOSPC));
    for (outcomes, kind) in [
        (vec![], std::io::ErrorKind::ResourceBusy),
        (vec![unsynced], std::io::ErrorKind::StorageFull),
    ] {
        let dir = crate::scratch::own_dir(&super::fixture::temp_base(), "mappings-unlock", 0o700);
        let path = dir.join("record");
        UNLOCK_ERRNO.set(Some(libc::EBUSY));
        let write = || Mappings::write_kept_answered(&path, b"the written record", &mut |_| ());
        let (written, reached) = scripted_run(&outcomes, |_| (), write);
        let (file, answer) = written.expect("the rename installed the file");
        let answer = answer.map_err(|error| (error.kind(), Unsynced::of(&error)));
        assert_eq!(answer, Err((kind, false)));
        let last = reached.last().map(|(step, _)| *step);
        assert_eq!(last, Some(RecordStep::DirectorySync), "{kind:?}");
        let (held, named) = (file.metadata().unwrap(), fs::metadata(&path).unwrap());
        let identity = |meta: &fs::Metadata| (meta.dev(), meta.ino());
        assert_eq!(identity(&held), identity(&named), "{kind:?}");
        fs::remove_file(&path).unwrap();
        fs::remove_dir(&dir).unwrap();
    }
}
