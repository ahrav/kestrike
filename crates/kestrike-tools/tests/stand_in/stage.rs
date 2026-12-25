//! The writer and publisher use the same staging directory even if its name moves.

use std::ffi::OsStr;
use std::fs::{File, Permissions};
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rustix::fs::{self, AtFlags, Mode, OFlags};

const DIR: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::CLOEXEC);
const READ: OFlags = OFlags::RDONLY
    .union(OFlags::CLOEXEC)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::NONBLOCK);
const CREATE: OFlags = OFlags::WRONLY
    .union(OFlags::CREATE)
    .union(OFlags::EXCL)
    .union(OFlags::CLOEXEC);
const DIRECTORY_MODE: Mode = Mode::RWXU;
const FILE_MODE: Mode = Mode::RUSR.union(Mode::WUSR);
/// The least number of a staging directory's descriptor: above the standard streams.
const FLOOR: RawFd = 3;

pub(super) struct Stage {
    parent: File,
    directory: File,
    name: String,
}

impl Stage {
    pub(super) fn beside(parent: &Path) -> io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let parent = File::from(fs::open(parent, DIR, Mode::empty())?);
        for _ in 0..128 {
            let index = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!(".stand-in-{}-{index}", std::process::id());
            match fs::mkdirat(&parent, name.as_str(), DIRECTORY_MODE) {
                Ok(()) => {}
                Err(rustix::io::Errno::EXIST) => continue,
                Err(error) => return Err(error.into()),
            }
            let directory = match fs::openat(
                &parent,
                name.as_str(),
                DIR | OFlags::NOFOLLOW,
                Mode::empty(),
            ) {
                Ok(directory) => File::from(directory),
                Err(error) => {
                    let _ = fs::unlinkat(&parent, name.as_str(), AtFlags::REMOVEDIR);
                    return Err(error.into());
                }
            };
            let mut stage = Self {
                parent,
                directory,
                name,
            };
            // A writer's start puts the writer's standard streams at the descriptors 0, 1 and 2
            // ahead of its change of directory, and `anchor` names the directory by the number
            // of its descriptor.
            if stage.directory.as_raw_fd() < FLOOR {
                stage.directory = rustix::io::fcntl_dupfd_cloexec(&stage.directory, FLOOR)?.into();
            }
            fs::fchmod(&stage.directory, DIRECTORY_MODE)?;
            return Ok(stage);
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "staging names are occupied",
        ))
    }

    /// `anchor` returns `/proc/self/fd/<descriptor>` for the descriptor of the staging directory,
    /// which [`Stage::beside`] holds at `FLOOR` or above. A process whose descriptor table holds
    /// a copy of that descriptor under the same number reaches the open directory itself through
    /// that path: the kernel follows the entry to the directory the descriptor holds and looks
    /// up no name of it. A child's table holds such a copy from its start to its `exec` for a
    /// number above 2 alone, since the start puts the child's standard streams at 0, 1 and 2.
    /// The path names the descriptor by its number, so it stands for the directory only while
    /// this stage lives.
    #[cfg(target_os = "linux")]
    pub(super) fn anchor(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.directory.as_raw_fd()))
    }

    /// `directory` returns the open staging directory. On a target other than Linux the writer's
    /// start enters the directory through a copy of this descriptor.
    #[cfg(not(target_os = "linux"))]
    pub(super) fn directory(&self) -> &File {
        &self.directory
    }

    pub(super) fn create(&self, name: &str) -> io::Result<File> {
        let file = fs::openat(&self.directory, name, CREATE, FILE_MODE)?;
        fs::fchmod(&file, FILE_MODE)?;
        Ok(file.into())
    }

    pub(super) fn read(&self, name: &str) -> io::Result<File> {
        let file = File::from(fs::openat(&self.directory, name, READ, Mode::empty())?);
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.nlink() != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "staged entry must be a regular file with one link",
            ));
        }
        Ok(file)
    }

    pub(super) fn publish(&self, leaf: &OsStr, mode: u32) -> io::Result<()> {
        let executable = self.read("executable")?;
        executable.set_permissions(Permissions::from_mode(mode))?;
        fs::renameat(&self.directory, "executable", &self.parent, leaf)?;
        Ok(())
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        for leaf in ["input", "diagnostic", "executable"] {
            let _ = fs::unlinkat(&self.directory, leaf, AtFlags::empty());
        }
        if let (Ok(owned), Ok(named)) = (
            fs::fstat(&self.directory),
            fs::statat(&self.parent, self.name.as_str(), AtFlags::SYMLINK_NOFOLLOW),
        ) && (owned.st_dev, owned.st_ino) == (named.st_dev, named.st_ino)
        {
            let _ = fs::unlinkat(&self.parent, self.name.as_str(), AtFlags::REMOVEDIR);
        }
    }
}
