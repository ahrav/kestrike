use std::ffi::{CString, OsStr, OsString};
use std::fs::{File, Metadata, Permissions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub(super) const LOCK: &str = "start-form.lock";
pub(super) const LISTING: &str = "closure.txt";

const READ_LIMIT: usize = 4096;

pub(super) struct Receipt(String);

fn hexadecimal(text: &str, lengths: &[usize]) -> bool {
    lengths.contains(&text.len()) && text.bytes().all(|byte| b"0123456789abcdef".contains(&byte))
}

impl Receipt {
    pub(super) fn new(commit: &str, lock: &str, listing: &str) -> Option<Self> {
        let formed = hexadecimal(commit, &[40, 64])
            && hexadecimal(lock, &[64])
            && hexadecimal(listing, &[64]);
        formed.then(|| {
            Self(format!(
                "seeded {commit}\n{lock}  {LOCK}\n{listing}  {LISTING}\n"
            ))
        })
    }
}

struct Place {
    parent: File,
    shown: PathBuf,
    kind: OsString,
    receipt: OsString,
}

impl Place {
    fn of(kind: &Path) -> Result<Self, String> {
        let Some(name) = kind.file_name() else {
            return Err(format!(
                "{} names no directory beside a receipt",
                kind.display()
            ));
        };
        let shown = kind.parent().unwrap_or(Path::new("")).to_owned();
        let beside = match shown.as_os_str().is_empty() {
            true => Path::new("."),
            false => shown.as_path(),
        };
        let flags = libc::O_PATH | libc::O_DIRECTORY;
        let parent = open_at(libc::AT_FDCWD, beside.as_os_str(), flags)
            .map_err(|error| unread(beside, &error))?;
        let mut receipt = name.to_owned();
        receipt.push(".seed");
        Ok(Self {
            parent,
            shown,
            kind: name.to_owned(),
            receipt,
        })
    }

    fn kind(&self) -> PathBuf {
        self.shown.join(&self.kind)
    }

    fn receipt(&self) -> PathBuf {
        self.shown.join(&self.receipt)
    }
}

fn unread(path: &Path, error: &io::Error) -> String {
    format!("{}: {:?}", path.display(), error.kind())
}

fn open_at(dir: RawFd, name: &OsStr, flags: libc::c_int) -> io::Result<File> {
    let name = CString::new(name.as_bytes())?;
    let flags = flags | libc::O_CLOEXEC;
    // SAFETY: `name` is a NUL-terminated string that outlives the call.
    let opened = unsafe { libc::openat(dir, name.as_ptr(), flags, 0o600) };
    if opened < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `opened` is a descriptor that this call opened and that no other value owns.
    Ok(unsafe { File::from_raw_fd(opened) })
}

fn regular(dir: &File, name: &OsStr, shown: &Path) -> Result<(File, Metadata), String> {
    let no_file = || format!("{} is no regular file", shown.display());
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let file =
        open_at(dir.as_raw_fd(), name, flags).map_err(|error| match error.raw_os_error() {
            Some(libc::ENOENT | libc::ELOOP) => no_file(),
            _ => unread(shown, &error),
        })?;
    let meta = file.metadata().map_err(|error| unread(shown, &error))?;
    match meta.is_file() {
        true => Ok((file, meta)),
        false => Err(no_file()),
    }
}

fn digest(mut file: &File, shown: &Path) -> Result<String, String> {
    let mut hasher = Sha256::new();
    let mut block = [0_u8; 65536];
    loop {
        match file.read(&mut block) {
            Ok(0) => break,
            Ok(read) => hasher.update(&block[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(unread(shown, &error)),
        }
    }
    Ok(crate::python::hex(hasher.finalize().as_slice()))
}

pub(super) fn check(kind: &Path) -> Result<(), String> {
    let place = Place::of(kind)?;
    let (kind, seed) = (place.kind(), place.receipt());
    let (receipt, meta) = regular(&place.parent, &place.receipt, &seed)?;
    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let dir = open_at(place.parent.as_raw_fd(), &place.kind, flags).map_err(|error| match error
        .raw_os_error()
    {
        Some(libc::ENOENT | libc::ELOOP | libc::ENOTDIR) => {
            format!("{} is no directory", kind.display())
        }
        _ => unread(&kind, &error),
    })?;
    let mut sums = String::new();
    for name in [LOCK, LISTING] {
        let shown = kind.join(name);
        let (file, _) = regular(&dir, OsStr::new(name), &shown)?;
        sums += &format!("{}  {name}\n", digest(&file, &shown)?);
    }
    if meta.nlink() != 1 || meta.mode() & 0o022 != 0 {
        return Err(format!(
            "{} has a second name, or its group or others may write it",
            seed.display()
        ));
    }
    let mut text = Vec::new();
    (&receipt)
        .take(READ_LIMIT as u64 + 1)
        .read_to_end(&mut text)
        .map_err(|error| unread(&seed, &error))?;
    let first = text.iter().position(|byte| *byte == b'\n');
    let (line, rest) = text.split_at(first.map_or(0, |at| at + 1));
    let commit = (line.strip_prefix(b"seeded ")).and_then(|line| line.strip_suffix(b"\n"));
    let seeded = commit
        .and_then(|commit| std::str::from_utf8(commit).ok())
        .is_some_and(|commit| hexadecimal(commit, &[40, 64]));
    if seeded && rest == sums.as_bytes() {
        return Ok(());
    }
    Err(format!(
        "{} is not the receipt of {LOCK} and {LISTING} in {}",
        seed.display(),
        kind.display()
    ))
}

pub(super) fn seed(kind: &Path, receipt: &Receipt) -> Result<(), String> {
    let place = Place::of(kind)?;
    let seed = place.receipt();
    let mut staged = open_at(
        place.parent.as_raw_fd(),
        OsStr::new("."),
        libc::O_WRONLY | libc::O_TMPFILE,
    )
    .map_err(|error| unread(&seed, &error))?;
    staged
        .set_permissions(Permissions::from_mode(0o644))
        .and_then(|()| staged.write_all(receipt.0.as_bytes()))
        .map_err(|error| unread(&seed, &error))?;
    let open = CString::new(format!("/proc/self/fd/{}", staged.as_raw_fd()))
        .map_err(|error| error.to_string())?;
    let name = CString::new(place.receipt.as_bytes()).map_err(|error| error.to_string())?;
    let (cwd, follow) = (libc::AT_FDCWD, libc::AT_SYMLINK_FOLLOW);
    let parent = place.parent.as_raw_fd();
    // SAFETY: `open` and `name` are NUL-terminated strings that outlive the call.
    let linked = unsafe { libc::linkat(cwd, open.as_ptr(), parent, name.as_ptr(), follow) };
    if linked == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    Err(match error.kind() {
        io::ErrorKind::AlreadyExists => format!(
            "{} stands, the receipt of an earlier seeding",
            seed.display()
        ),
        _ => unread(&seed, &error),
    })
}
