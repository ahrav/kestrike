use std::ffi::{CString, OsStr};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub(crate) const EVIDENCE_LIMIT: u64 = 1024 * 1024;

pub(crate) struct Tree(File);

impl Tree {
    pub(crate) fn hold(path: &Path) -> io::Result<Self> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)
            .map(Self)
    }

    pub(crate) fn for_child(&self) -> PathBuf {
        PathBuf::from(format!(
            "/proc/{}/fd/{}",
            std::process::id(),
            self.0.as_raw_fd()
        ))
    }

    pub(crate) fn from_parent_fd(path: &Path) -> io::Result<Self> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY)
            .open(path)
            .map(Self)
    }

    fn path(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.0.as_raw_fd()))
    }

    fn open(&self, path: &Path, flags: u64) -> io::Result<File> {
        validate(path)?;
        let name = CString::new(path.as_os_str().as_encoded_bytes())?;
        let how = [
            flags | libc::O_CLOEXEC as u64,
            0,
            libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_XDEV,
        ];
        // SAFETY: The directory descriptor, C string and three u64 fields live through the call.
        let fd = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                self.0.as_raw_fd(),
                name.as_ptr(),
                how.as_ptr(),
                size_of_val(&how),
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: A successful open returns a new descriptor to own.
        Ok(unsafe { File::from_raw_fd(i32::try_from(fd).unwrap()) })
    }

    pub(crate) fn directory(&self, path: &Path) -> io::Result<Self> {
        self.open(path, libc::O_DIRECTORY as u64).map(Self)
    }

    pub(crate) fn make_directory(&self, name: &OsStr) -> io::Result<()> {
        single(name)?;
        DirBuilder::new().mode(0o700).create(self.path().join(name))
    }

    pub(crate) fn parent(&self, path: &Path, create: bool) -> io::Result<(Self, PathBuf)> {
        validate(path)?;
        let mut current = Self(self.0.try_clone()?);
        for part in path.parent().unwrap().iter() {
            current = match current.directory(part.as_ref()) {
                Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
                    current.make_directory(part)?;
                    current.directory(part.as_ref())?
                }
                other => other?,
            };
        }
        Ok((current, path.file_name().unwrap().into()))
    }

    pub(crate) fn create(&self, name: &Path, contents: &[u8]) -> io::Result<()> {
        self.create_held(name, contents).map(drop)
    }

    fn create_held(&self, name: &Path, contents: &[u8]) -> io::Result<File> {
        single(name.as_os_str())?;
        let mut file = File::create_new(self.path().join(name))?;
        file.write_all(contents)?;
        Ok(file)
    }

    pub(crate) fn replace(&self, name: &Path, contents: &[u8]) -> io::Result<()> {
        self.replace_held(name, contents).map(drop)
    }

    pub(crate) fn replace_identified(&self, name: &Path, contents: &[u8]) -> io::Result<String> {
        let file = self.replace_held(name, contents)?;
        let info = file.metadata()?;
        Ok(format!("{}:{}", info.dev(), info.ino()))
    }

    fn replace_held(&self, name: &Path, contents: &[u8]) -> io::Result<File> {
        single(name.as_os_str())?;
        let path = self.path().join(name);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() => fs::remove_file(&path)?,
            Ok(_) => return Err(io::Error::other("replacement is not a regular file")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
        self.create_held(name, contents)
    }

    pub(crate) fn append(&self, name: &Path, contents: &[u8]) -> io::Result<()> {
        single(name.as_os_str())?;
        let held = match self.open(name, libc::O_PATH as u64) {
            Ok(held) => held,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return self.create(name, contents);
            }
            Err(error) => return Err(error),
        };
        let info = held.metadata()?;
        if !info.is_file() || info.nlink() != 1 {
            return Err(io::Error::other("log is not a private regular file"));
        }
        OpenOptions::new()
            .append(true)
            .open(format!("/proc/self/fd/{}", held.as_raw_fd()))?
            .write_all(contents)
    }

    pub(crate) fn rewrite(&self, name: &Path, identity: &[u8], contents: &[u8]) -> io::Result<()> {
        let held = self.open(name, libc::O_PATH as u64)?;
        let info = held.metadata()?;
        if !info.is_file()
            || info.nlink() != 1
            || format!("{}:{}", info.dev(), info.ino()).as_bytes() != identity
        {
            return Err(io::Error::other("entry is not the private campaign file"));
        }
        OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(format!("/proc/self/fd/{}", held.as_raw_fd()))?
            .write_all(contents)
    }

    pub(crate) fn symlink(&self, source: &Path, dest: &Path) -> io::Result<()> {
        single(dest.as_os_str())?;
        std::os::unix::fs::symlink(source, self.path().join(dest))
    }

    pub(crate) fn optional(&self, path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
        let held = match self.open(path, libc::O_PATH as u64) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let info = held.metadata()?;
        if !info.is_file() || info.len() > limit {
            return Err(io::Error::other("expected a bounded regular file"));
        }
        let mut bytes = Vec::new();
        File::open(format!("/proc/self/fd/{}", held.as_raw_fd()))?
            .take(limit.saturating_add(1))
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit {
            return Err(io::Error::other("file exceeds the read limit"));
        }
        Ok(Some(bytes))
    }

    #[track_caller]
    pub(crate) fn bytes(&self, path: &Path, limit: u64) -> Vec<u8> {
        self.optional(path, limit)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
            .unwrap_or_else(|| panic!("{} is missing", path.display()))
    }

    pub(crate) fn remove(&self, name: &Path) -> io::Result<()> {
        single(name.as_os_str())?;
        match self.directory(name) {
            Ok(child) => child.clear_and_detach(self, name),
            Err(error) if matches!(error.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) => {
                fs::remove_file(self.path().join(name))
            }
            Err(error) => Err(error),
        }
    }

    pub(crate) fn clear_and_detach(&self, parent: &Self, name: &Path) -> io::Result<()> {
        single(name.as_os_str())?;
        let at = parent.path().join(name);
        let ours = self.0.metadata()?;
        let named = parent.directory(name)?.0.metadata()?;
        if (ours.dev(), ours.ino()) != (named.dev(), named.ino()) {
            return Err(io::Error::other("fixture directory moved"));
        }
        for entry in fs::read_dir(self.path())? {
            self.remove(Path::new(&entry?.file_name()))?;
        }
        fs::remove_dir(at)
    }
}

fn single(name: &OsStr) -> io::Result<()> {
    if name.as_encoded_bytes().contains(&b'/') {
        return Err(io::Error::other("expected one path component"));
    }
    validate(Path::new(name))
}

fn validate(path: &Path) -> io::Result<()> {
    if path
        .as_os_str()
        .as_encoded_bytes()
        .split(|&b| b == b'/')
        .any(|p| p.is_empty() || p == b"." || p == b".." || p.contains(&0))
    {
        return Err(io::Error::other(
            "expected a relative path of normal components",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rust_lane::Lane;
    use std::time::Duration;

    #[test]
    fn replacement_and_removal_reject_a_linked_parent_and_keep_a_held_parent() {
        let lane = Lane::new();
        let tree = lane.tree();
        for name in ["parent", "neighbor"] {
            tree.make_directory(OsStr::new(name)).unwrap();
        }
        let leaf = Path::new("-name with punctuation!.txt");
        let neighbor = tree.directory(Path::new("neighbor")).unwrap();
        neighbor.create(leaf, b"untouched").unwrap();
        let path = Path::new("parent").join(leaf);
        let (parent, name) = tree.parent(&path, false).unwrap();
        fs::rename(lane.path("parent"), lane.path("held")).unwrap();
        tree.symlink(&lane.path("neighbor"), Path::new("parent"))
            .unwrap();
        for create in [false, true] {
            assert_eq!(
                tree.parent(&path, create).err().unwrap().raw_os_error(),
                Some(libc::ELOOP)
            );
        }
        parent.replace(&name, b"owned").unwrap();
        assert_eq!(lane.read_path(&lane.path("held").join(leaf)), "owned");
        parent.remove(&name).unwrap();
        tree.remove(Path::new("parent")).unwrap();
        assert_eq!(neighbor.bytes(leaf, 9), b"untouched");
        assert!(!lane.path("held").join(leaf).exists());
        for wrong in ["../held", "/held", "held/./leaf"] {
            assert!(tree.parent(Path::new(wrong), true).is_err());
        }
    }

    #[test]
    fn directory_resolution_refuses_an_existing_mount_boundary() {
        let root = Tree::hold(Path::new("/")).unwrap();
        assert_eq!(
            root.directory(Path::new("proc"))
                .err()
                .unwrap()
                .raw_os_error(),
            Some(libc::EXDEV)
        );
    }

    #[test]
    fn evidence_reads_refuse_links_fifos_and_values_over_the_cap() {
        if let Some(root) = std::env::var_os("STUB_READ_TREE") {
            let tree = Tree::from_parent_fd(Path::new(&root)).unwrap();
            assert_eq!(tree.optional(Path::new("missing"), 4).unwrap(), None);
            assert_eq!(tree.bytes(Path::new("valid"), 4), b"1234");
            for bad in ["linked", "fifo", "oversized"] {
                assert!(tree.optional(Path::new(bad), 4).is_err(), "accepted {bad}");
            }
            return;
        }
        let lane = Lane::new();
        let tree = lane.tree();
        tree.create(Path::new("valid"), b"1234").unwrap();
        tree.create(Path::new("oversized"), b"12345").unwrap();
        tree.symlink(&lane.path("valid"), Path::new("linked"))
            .unwrap();
        let mut fifo = lane.command("mkfifo");
        fifo.arg(lane.path("fifo"));
        assert_eq!(lane.run(fifo).code, Some(0));
        let mut child = lane.command(std::env::current_exe().unwrap());
        child
            .args([
                "--exact",
                "rust_lane::tree::tests::evidence_reads_refuse_links_fifos_and_values_over_the_cap",
            ])
            .env("STUB_READ_TREE", tree.for_child());
        let run = lane.run_within(child, Duration::from_secs(5));
        assert_eq!(run.code, Some(0), "{run:?}");
        assert!(run.stdout.contains("1 passed"), "{run:?}");
    }
}
