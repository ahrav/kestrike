//! Scratch directories for tests that share a base directory with other test
//! processes.
//!
//! Test processes in separate PID namespaces can run with one temporary
//! directory, one home directory and one `/dev/shm`, and two of them can hold
//! the same PID number. A path formed from the PID is then one path for both.
//! [`own_dir`] gives each caller a directory that its call alone created.
//!
//! The file uses only `std`, so an integration test includes it by path.

use std::fs::{DirBuilder, File};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

/// Name draws [`own_dir`] makes before it gives up.
const OWN_DIR_DRAWS: u32 = 16;

fn named(prefix: &str, pid: u32, random: u64) -> String {
    format!("{prefix}-{pid:07}-{random:016x}")
}

/// Creates a directory of this caller's own under `base`, with `mode` before
/// the umask, and returns its path, `<prefix>-<pid>-<random>`.
///
/// The directory is made with one exclusive `mkdir`, so its path belongs to
/// this call alone, whichever PID namespace another process sharing `base`
/// runs in. A name some other entry already holds is passed over and that
/// entry is left in place. The 64-bit random part comes from `/dev/urandom`,
/// fresh for each draw.
///
/// # Panics
///
/// When `/dev/urandom` cannot be read, when `mkdir` fails for a reason other
/// than a taken name, or when [`OWN_DIR_DRAWS`] draws all find their names
/// taken.
pub(crate) fn own_dir(base: &Path, prefix: &str, mode: u32) -> PathBuf {
    let mut urandom = File::open("/dev/urandom").expect("/dev/urandom opens");
    for _ in 0..OWN_DIR_DRAWS {
        let mut random = [0; 8];
        urandom.read_exact(&mut random).expect("/dev/urandom reads");
        let random = u64::from_ne_bytes(random);
        let path = base.join(named(prefix, std::process::id(), random));
        match DirBuilder::new().mode(mode).create(&path) {
            Ok(()) => return path,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => panic!("create {}: {error}", path.display()),
        }
    }
    panic!(
        "{OWN_DIR_DRAWS} names under {} were all taken",
        base.display()
    );
}

#[cfg(test)]
mod tests {
    use super::{named, own_dir};

    #[test]
    fn a_scratch_directory_s_name_has_one_length_for_every_process_id() {
        assert_eq!(named("cell", 7, 0xabc), "cell-0000007-0000000000000abc");
        let lengths = [1, 99_999, 100_000, 4_194_304].map(|pid| named("cell", pid, u64::MAX).len());
        assert_eq!(lengths, [29; 4], "a process ID up to Linux's limit of 2^22");
        let made = own_dir(&std::env::temp_dir(), "cell", 0o700);
        let name = made.file_name().unwrap().to_str().unwrap().to_owned();
        std::fs::remove_dir(&made).unwrap();
        assert_eq!(name.len(), 29, "{name}");
        let pid = format!("cell-{:07}-", std::process::id());
        assert!(name.starts_with(&pid), "{name}");
    }
}
