//! A [`Tree`] is a directory held open. It accepts a relative path of normal components and opens
//! it beneath the held directory; resolution fails at a symbolic link and at a mount boundary. A
//! `Tree` makes, replaces and removes an entry by one name in its held directory. A read returns
//! the bytes of a regular file up to the caller's limit and rejects a longer file;
//! [`EVIDENCE_LIMIT`] is the limit of [`Lane`](super::Lane)'s reads. An executable read also
//! rejects a file whose owner may not execute it.

use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// The byte limit of a [`Lane`](super::Lane) read, 1 MiB.
pub(crate) const EVIDENCE_LIMIT: u64 = 1024 * 1024;

/// A [`Tree`] holds a directory open.
pub(crate) struct Tree(File);

pub(crate) fn child_access(file: &File) -> PathBuf {
    PathBuf::from(format!(
        "/proc/{}/fd/{}",
        std::process::id(),
        file.as_raw_fd()
    ))
}

impl Tree {
    pub(crate) fn hold(path: &Path) -> io::Result<Self> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)
            .map(Self)
    }

    pub(crate) fn for_child(&self) -> PathBuf {
        child_access(&self.0)
    }

    pub(crate) fn identity(&self) -> io::Result<OsString> {
        let info = self.0.metadata()?;
        Ok(format!("{}:{}", info.dev(), info.ino()).into())
    }

    pub(crate) fn from_parent_fd(path: &Path, identity: &OsStr) -> io::Result<Self> {
        let tree = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY)
            .open(path)
            .map(Self)?;
        if tree.identity()? != identity {
            return Err(io::Error::other("directory is not the held tree"));
        }
        Ok(tree)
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
        let name = CString::new(name.as_encoded_bytes())?;
        // SAFETY: The directory descriptor and the C string live through the call.
        if unsafe { libc::mkdirat(self.0.as_raw_fd(), name.as_ptr(), 0o700) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// `fresh` appends eight random hexadecimal digits to `prefix`, creates a directory of that
    /// name under the held directory, and returns the name with the new directory held. The name
    /// must be one normal component.
    pub(crate) fn fresh(&self, prefix: &str) -> io::Result<(OsString, Self)> {
        for _ in 0..16 {
            let token = super::marker();
            let name = OsString::from(format!("{prefix}{}", &token[token.len() - 8..]));
            match self.make_directory(&name) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                outcome => outcome?,
            }
            let made = self.directory(Path::new(&name))?;
            return Ok((name, made));
        }
        Err(io::Error::other("sixteen drawn names were taken"))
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

    pub(crate) fn create_held(&self, name: &Path, contents: &[u8]) -> io::Result<File> {
        single(name.as_os_str())?;
        let mut file = File::create_new(self.path().join(name))?;
        file.write_all(contents)?;
        Ok(file)
    }

    pub(crate) fn replace(&self, name: &Path, contents: &[u8]) -> io::Result<()> {
        single(name.as_os_str())?;
        let path = self.path().join(name);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() => fs::remove_file(&path)?,
            Ok(_) => return Err(io::Error::other("replacement is not a regular file")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
        self.create(name, contents)
    }

    /// `name` must identify a regular file with a link count of one and the device and inode of
    /// the file `owned` leads to.
    fn owned_entry(&self, name: &Path, owned: &Path) -> io::Result<File> {
        let held = self.open(name, libc::O_PATH as u64)?;
        let info = held.metadata()?;
        let identity = fs::metadata(owned)?;
        if !info.is_file()
            || info.nlink() != 1
            || (info.dev(), info.ino()) != (identity.dev(), identity.ino())
        {
            return Err(io::Error::other("entry is not the held private file"));
        }
        Ok(held)
    }

    pub(crate) fn append(&self, name: &Path, owned: &Path, contents: &[u8]) -> io::Result<()> {
        let held = self.owned_entry(name, owned)?;
        OpenOptions::new()
            .append(true)
            .open(format!("/proc/self/fd/{}", held.as_raw_fd()))?
            .write_all(contents)
    }

    pub(crate) fn rewrite(&self, name: &Path, owned: &Path, contents: &[u8]) -> io::Result<()> {
        let held = self.owned_entry(name, owned)?;
        OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(format!("/proc/self/fd/{}", held.as_raw_fd()))?
            .write_all(contents)
    }

    pub(crate) fn owned_bytes(&self, name: &Path, owned: &Path, limit: u64) -> io::Result<Vec<u8>> {
        bounded(&self.owned_entry(name, owned)?, limit)
    }

    pub(crate) fn symlink(&self, source: &Path, dest: &Path) -> io::Result<()> {
        single(dest.as_os_str())?;
        std::os::unix::fs::symlink(source, self.path().join(dest))
    }

    fn held(&self, path: &Path) -> io::Result<Option<File>> {
        match self.open(path, libc::O_PATH as u64) {
            Ok(file) => Ok(Some(file)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn optional(&self, path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
        self.held(path)?
            .map(|held| bounded(&held, limit))
            .transpose()
    }

    /// `optional_executable` reads `path` as [`Tree::optional`] does, with its refusals first, and
    /// then refuses, through the descriptor of that read, a file whose mode gives its owner no
    /// execute permission.
    pub(crate) fn optional_executable(
        &self,
        path: &Path,
        limit: u64,
    ) -> io::Result<Option<Vec<u8>>> {
        let Some(held) = self.held(path)? else {
            return Ok(None);
        };
        let bytes = bounded(&held, limit)?;
        if held.metadata()?.mode() & 0o100 == 0 {
            return Err(io::Error::other(
                "the file gives its owner no execute permission",
            ));
        }
        Ok(Some(bytes))
    }

    /// # Panics
    ///
    /// `bytes` panics where `path` is absolute or holds an empty component, a `.`, a `..` or a NUL
    /// byte, where resolution meets a symbolic link or a mount boundary, where the file is
    /// missing, where the entry is other than a regular file or is longer than `limit` bytes, and
    /// where the open or the read fails.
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

fn bounded(held: &File, limit: u64) -> io::Result<Vec<u8>> {
    let info = held.metadata()?;
    if !info.is_file() || info.len() > limit {
        return Err(io::Error::other("expected a bounded regular file"));
    }
    let file = File::open(format!("/proc/self/fd/{}", held.as_raw_fd()))?;
    measured(file, info.len())
}

/// `reader` must yield exactly `length` bytes, the length its file had when it was measured.
fn measured(reader: impl Read, length: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(length.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).ok() != Some(length) {
        return Err(io::Error::other(
            "file changed between its measure and its read",
        ));
    }
    Ok(bytes)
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
    use crate::restart::{Start, started_again};
    use crate::rust_lane::Lane;

    #[test]
    fn a_lock_file_is_planted_only_where_no_name_stands() {
        let lane = Lane::new();
        let tree = lane.tree();
        let name = Path::new("Cargo.lock");
        let path = lane.path("Cargo.lock");
        let contents = b"planted\n";
        let planted = tree.create_held(name, contents).unwrap();
        assert_eq!(tree.bytes(name, 64), contents);
        let held = planted.metadata().unwrap();
        let named = fs::symlink_metadata(&path).unwrap();
        assert!(named.is_file());
        assert_eq!(
            (held.ino(), held.mtime(), held.mtime_nsec(), held.len()),
            (named.ino(), named.mtime(), named.mtime_nsec(), named.len())
        );

        let existing = b"another writer's\n";
        tree.replace(name, existing).unwrap();
        assert_eq!(
            tree.create_held(name, contents).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(tree.bytes(name, 64), existing);

        tree.remove(name).unwrap();
        let target = Path::new("missing");
        tree.symlink(target, name).unwrap();
        assert_eq!(
            tree.create_held(name, contents).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_link(&path).unwrap(), target);
        assert_eq!(
            fs::symlink_metadata(lane.dir().join(target))
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
    }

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
    fn a_directory_of_another_identity_is_refused_as_the_held_tree() {
        let (lane, other) = (Lane::new(), Lane::new());
        let (tree, identity) = (lane.tree(), lane.tree().identity().unwrap());
        assert_ne!(identity, other.tree().identity().unwrap());
        Tree::from_parent_fd(&tree.for_child(), &identity).unwrap();
        for path in [other.tree().for_child(), other.dir().to_owned()] {
            let refused = Tree::from_parent_fd(&path, &identity).err();
            let text = refused.map(|error| error.to_string());
            assert_eq!(text.as_deref(), Some("directory is not the held tree"));
        }
        assert!(Tree::from_parent_fd(&tree.for_child(), OsStr::new("")).is_err());
    }

    #[test]
    fn a_lane_prefix_with_a_separator_is_refused_and_makes_no_directory() {
        let outer = Lane::new();
        let name = outer.dir().file_name().unwrap().to_str().unwrap();
        let listed = || {
            let mut names: Vec<_> = fs::read_dir(outer.dir())
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            names.sort();
            names
        };
        let before = listed();
        for prefix in [format!("{name}/inner-"), format!("{name}/")] {
            let refused = Lane::try_named(&prefix).err();
            assert!(refused.is_some(), "accepted the prefix {prefix:?}");
        }
        assert_eq!(listed(), before);
        let inner = outer.tree().fresh("inner-").unwrap().0;
        assert!(outer.dir().join(inner).is_dir());
    }

    #[test]
    fn a_file_truncated_or_grown_between_its_measure_and_its_read_is_refused() {
        let lane = Lane::new();
        let tree = lane.tree();
        let file = tree.create_held(Path::new("measured"), b"1234").unwrap();
        let length = file.metadata().unwrap().len();
        let read = || measured(File::open(lane.path("measured")).unwrap(), length);
        assert_eq!(read().unwrap(), b"1234");
        file.set_len(2).unwrap();
        assert!(read().is_err(), "accepted a truncated file");
        file.set_len(5).unwrap();
        assert!(read().is_err(), "accepted a grown file");
        file.set_len(4).unwrap();
        assert_eq!(read().unwrap(), b"12\0\0");
    }

    #[test]
    fn an_executable_read_refuses_a_file_its_owner_may_not_execute_behind_the_read_s_refusals() {
        use std::os::unix::fs::PermissionsExt;
        let lane = Lane::new();
        let tree = lane.tree();
        let read = |name: &str| {
            tree.optional_executable(Path::new(name), 4)
                .map_err(|error| error.to_string())
        };
        assert_eq!(read("missing"), Ok(None));
        let unexecutable = "the file gives its owner no execute permission";
        let made = |name: &str, bytes: &[u8], mode: u32| {
            let file = tree.create_held(Path::new(name), bytes).unwrap();
            file.set_permissions(fs::Permissions::from_mode(mode))
                .unwrap();
        };
        for (mode, expected) in [
            (0o644, Err(unexecutable.to_owned())),
            (0o655, Err(unexecutable.to_owned())),
            (0o500, Ok(Some(b"1234".to_vec()))),
            (0o700, Ok(Some(b"1234".to_vec()))),
            (0o755, Ok(Some(b"1234".to_vec()))),
        ] {
            let name = format!("mode-{mode:o}");
            made(&name, b"1234", mode);
            assert_eq!(read(&name), expected, "{mode:o}");
        }
        made("long", b"12345", 0o644);
        assert_eq!(
            read("long"),
            Err("expected a bounded regular file".to_owned())
        );
        tree.symlink(&lane.path("mode-644"), Path::new("linked"))
            .unwrap();
        let linked = read("linked").expect_err("a link is refused");
        assert!(linked.contains("(os error 40)"), "{linked}");
    }

    /// `REREAD` names the environment variable for the start's directory of the process that reads
    /// the tree in [`evidence_reads_refuse_links_fifos_and_values_over_the_cap`].
    const REREAD: &str = "KESTRIKE_TOOLS_RUST_LANE_EVIDENCE_READS";

    /// The reads run in a restart of this case, which is the process that claims the start
    /// [`REREAD`] names: a run that inherits a word of the tree and no such start runs the case's
    /// own rows.
    #[test]
    fn evidence_reads_refuse_links_fifos_and_values_over_the_cap() {
        if started_again(REREAD).is_some() {
            let root = std::env::var_os("STUB_READ_TREE").expect("the tree's place");
            let identity = std::env::var_os("STUB_READ_TREE_ID").expect("the tree's identity");
            let tree = Tree::from_parent_fd(Path::new(&root), &identity).unwrap();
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
            .env("STUB_READ_TREE", tree.for_child())
            .env("STUB_READ_TREE_ID", tree.identity().unwrap());
        let start = Start::of(&mut child, REREAD);
        // `lane.run` bounds the restart by `LIMIT`, 60 seconds on the monotonic clock from a reading
        // taken ahead of the start. The wait ends once the restart has exited and both of its streams
        // have ended; at the bound the run sends the restart's process group SIGKILL and panics.
        let run = lane.run(child);
        assert_eq!(run.code, Some(0), "{run:?}");
        assert!(run.stdout.contains("1 passed"), "{run:?}");
        assert!(start.taken(), "the restart claimed no start: {run:?}");
    }
}
