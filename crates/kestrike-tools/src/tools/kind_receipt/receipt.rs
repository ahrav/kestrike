//! The receipt of a device kind's seeding, and the check of the kind's two files against it.
//!
//! A kind's receipt stands beside the kind's directory, under that directory's name with `.seed`
//! appended. Its text is `seeded <commit>`, then one line each for `start-form.lock` and
//! `closure.txt`: the file's SHA-256, two spaces and the file's name. The section "The kind's receipt"
//! of `cell/start-commit-recipe.md` states who writes a receipt and when it is checked.
//!
//! - The check opens the parent directory once and each entry below it by name once, from a held
//!   descriptor and without following a symbolic link. It reads a file's bytes through
//!   `/proc/self/fd`, from the inode whose type it checked.
//! - The check takes the receipt's link count and mode from the opened file and reads at most 4,097
//!   bytes of its text.
//! - A seeding writes the receipt to a file without a name and then links it, so a process that ends
//!   ahead of the link leaves no entry at the receipt's name. The seeding needs `/proc` and a file
//!   system that supports `O_TMPFILE`.

use std::ffi::{CString, OsStr, OsString};
use std::fs::{File, Metadata, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::chaos_replay::opened_at;
use crate::gameday::{Standing, link_outcome};
use crate::git::is_object_id;
use crate::host_stop::{Disk, Files};
use crate::measure::sha256::is_hex;
use crate::python::hexdigest;
use crate::verify_receipts::{Unreopened, on_procfs, reopened_within};

pub(super) const LOCK: &str = "start-form.lock";
pub(super) const LISTING: &str = "closure.txt";
/// `bytes_of` accepts a file of at most `KEPT_LIMIT` bytes and reads one further byte to detect a longer one.
pub(super) const KEPT_LIMIT: usize = 1 << 22;

const SEEDED: &str = "seeded ";
const READ_LIMIT: usize = 4096;
const DESCRIPTORS: &str = "/proc/self/fd";

/// The receipt's text in the form `seed` writes and `check` compares.
pub(super) struct Receipt(String);

impl Receipt {
    /// `new` requires a `commit` of 40 or 64 lowercase hexadecimal digits and two digests of 64.
    pub(super) fn new(commit: &str, lock: &str, listing: &str) -> Option<Self> {
        let formed = is_object_id(commit) && is_hex(lock) && is_hex(listing);
        formed.then(|| {
            Self(format!(
                "{SEEDED}{commit}\n{lock}  {LOCK}\n{listing}  {LISTING}\n"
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
        // `file_name` returned a name, so the path has a parent; a bare name's parent is the empty path.
        let shown = kind
            .parent()
            .expect("a path with a file name has a parent")
            .to_owned();
        let beside = match shown.as_os_str().is_empty() {
            true => Path::new("."),
            false => shown.as_path(),
        };
        let parent = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
            .open(beside)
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

    fn directory(&self) -> Result<File, String> {
        let kind = self.kind();
        let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        open_at(&self.parent, &self.kind, flags).map_err(|error| match error.raw_os_error() {
            Some(libc::ENOENT | libc::ELOOP | libc::ENOTDIR) => {
                format!("{} is no directory", kind.display())
            }
            _ => unread(&kind, &error),
        })
    }
}

fn unread(path: &Path, error: &io::Error) -> String {
    format!("{}: {:?}", path.display(), error.kind())
}

fn open_at(dir: &File, name: &OsStr, flags: libc::c_int) -> io::Result<File> {
    let name = CString::new(name.as_bytes())?;
    opened_at(dir.as_fd(), &name, flags).map(File::from)
}

fn through(descriptors: &Path, file: &File) -> PathBuf {
    descriptors.join(file.as_raw_fd().to_string())
}

#[cfg(test)]
type Hook = Box<dyn FnMut(&OsStr)>;

#[cfg(test)]
thread_local! {
    /// `READ_OPENS` counts read-open attempts after `regular` verifies the entry's type, including attempts that fail.
    pub(super) static READ_OPENS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// `KEPT_READS` counts `bytes_of` attempts, including read errors and size-limit refusals.
    pub(super) static KEPT_READS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// When `OPENED` contains a hook, `regular` passes it `name` after reading the file's metadata and before reading any file bytes.
    pub(super) static OPENED: std::cell::RefCell<Option<Hook>> =
        const { std::cell::RefCell::new(None) };
    /// When `JUDGED` contains a hook, `read_through` passes it the name of each kept file after the receipt comparison succeeds and before it returns the bytes.
    pub(super) static JUDGED: std::cell::RefCell<Option<Hook>> =
        const { std::cell::RefCell::new(None) };
}

/// `regular` checks the entry's type on an `O_PATH | O_NOFOLLOW` descriptor and opens that inode for reading through `/proc/self/fd`, so a read open runs on a regular file alone.
/// [`reopened_within`] requires `descriptors` to resolve to a directory on procfs before opening the descriptor entry for reading.
fn regular(
    descriptors: &Path,
    dir: &File,
    name: &OsStr,
    shown: &Path,
) -> Result<(File, Metadata), String> {
    let no_file = || format!("{} is no regular file", shown.display());
    let flags = libc::O_PATH | libc::O_NOFOLLOW;
    let held = open_at(dir, name, flags).map_err(|error| match error.raw_os_error() {
        Some(libc::ENOENT) => no_file(),
        _ => unread(shown, &error),
    })?;
    let entry = held.metadata().map_err(|error| unread(shown, &error))?;
    if !entry.is_file() {
        return Err(no_file());
    }
    #[cfg(test)]
    READ_OPENS.set(READ_OPENS.get() + 1);
    let file = reopened_within(descriptors, on_procfs, &held, &entry).map_err(|unreopened| {
        match unreopened {
            Unreopened::System(error) => unread(shown, &error),
            Unreopened::Refused(words) => format!("{}: {words}", shown.display()),
        }
    })?;
    let meta = file.metadata().map_err(|error| unread(shown, &error))?;
    #[cfg(test)]
    if let Some(mut hook) = OPENED.take() {
        hook(name);
        OPENED.set(Some(hook));
    }
    Ok((file, meta))
}

pub(super) fn bytes_of(file: &File, shown: &Path) -> Result<Vec<u8>, String> {
    #[cfg(test)]
    KEPT_READS.set(KEPT_READS.get() + 1);
    let mut bytes = Vec::new();
    file.take(KEPT_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| unread(shown, &error))?;
    if bytes.len() > KEPT_LIMIT {
        return Err(format!(
            "{} holds more than {KEPT_LIMIT} bytes",
            shown.display()
        ));
    }
    Ok(bytes)
}

/// `check` returns `Ok(())` where `start-form.lock` and `closure.txt` of `kind` have the SHA-256 digests that the
/// receipt beside `kind` states.
///
/// # Errors
///
/// `check` returns a refusal that names the path where the receipt, `kind` or one of the two files is missing, is a
/// symbolic link or has another type, where the receipt has a second name or its group or others may write it, where
/// one of the two files holds more than [`KEPT_LIMIT`] bytes, where the receipt's text is not the one that the two
/// digests give, and where a read fails.
pub(super) fn check(kind: &Path) -> Result<(), String> {
    check_through(Path::new(DESCRIPTORS), kind)
}

/// `Kept` selects `start-form.lock` or `closure.txt`.
#[derive(Clone, Copy)]
pub(super) enum Kept {
    Lock,
    Listing,
}

/// `judged` returns the selected file's bytes only if the receipt's text matches the receipt that `read_through` forms from the receipt's commit and the SHA-256 digests of both returned buffers.
pub(super) fn judged(kind: &Path, kept: Kept) -> Result<Vec<u8>, String> {
    let [lock, listing] = read_through(Path::new(DESCRIPTORS), kind)?;
    Ok(match kept {
        Kept::Lock => lock,
        Kept::Listing => listing,
    })
}

pub(super) fn check_through(descriptors: &Path, kind: &Path) -> Result<(), String> {
    read_through(descriptors, kind).map(drop)
}

fn read_through(descriptors: &Path, kind: &Path) -> Result<[Vec<u8>; 2], String> {
    let place = Place::of(kind)?;
    let (kind, seed) = (place.kind(), place.receipt());
    let (receipt, meta) = regular(descriptors, &place.parent, &place.receipt, &seed)?;
    let dir = place.directory()?;
    let (lock_path, listing_path) = (kind.join(LOCK), kind.join(LISTING));
    let lock_file = regular(descriptors, &dir, OsStr::new(LOCK), &lock_path)?.0;
    let listing_file = regular(descriptors, &dir, OsStr::new(LISTING), &listing_path)?.0;
    if meta.nlink() != 1 || meta.mode() & 0o022 != 0 {
        return Err(format!(
            "{} has a second name, or its group or others may write it",
            seed.display()
        ));
    }
    let unreceipted = || {
        format!(
            "{} is not the receipt of {LOCK} and {LISTING} in {}",
            seed.display(),
            kind.display()
        )
    };
    let mut text = Vec::new();
    (&receipt)
        .take(READ_LIMIT as u64 + 1)
        .read_to_end(&mut text)
        .map_err(|error| unread(&seed, &error))?;
    let commit = text
        .strip_prefix(SEEDED.as_bytes())
        .and_then(|rest| Some(&rest[..rest.iter().position(|byte| *byte == b'\n')?]))
        .and_then(|commit| std::str::from_utf8(commit).ok())
        .filter(|commit| is_object_id(commit));
    let Some(commit) = commit else {
        return Err(unreceipted());
    };
    let lock = bytes_of(&lock_file, &lock_path)?;
    let listing = bytes_of(&listing_file, &listing_path)?;
    let receipted = Receipt::new(commit, &hexdigest(&lock), &hexdigest(&listing))
        .is_some_and(|wanted| wanted.0.as_bytes() == text);
    if !receipted {
        return Err(unreceipted());
    }
    #[cfg(test)]
    if let Some(mut hook) = JUDGED.take() {
        for name in [LOCK, LISTING] {
            hook(OsStr::new(name));
        }
        JUDGED.set(Some(hook));
    }
    Ok([lock, listing])
}

/// `seed` writes `receipt` beside `kind` with mode 0644 and replaces no entry that stands at the receipt's name. It
/// reads neither of the kind's two files: the receipt states the digests that the caller gave to [`Receipt::new`].
///
/// # Errors
///
/// `seed` returns a refusal where `kind` is no directory, where the parent directory takes no file without a name,
/// where `/proc/self/fd` does not resolve, where an entry stands at the receipt's name, and where a system call
/// fails. A refusal that says that the receipt may stand comes from a failed link whose outcome could not be read.
pub(super) fn seed(kind: &Path, receipt: &Receipt) -> Result<(), String> {
    seed_with(&Disk, kind, receipt)
}

pub(super) fn seed_with(files: &impl Files, kind: &Path, receipt: &Receipt) -> Result<(), String> {
    let place = Place::of(kind)?;
    let seed = place.receipt();
    place.directory()?;
    let mut staged = files
        .open_unnamed(&through(Path::new(DESCRIPTORS), &place.parent))
        .map_err(|error| match error.raw_os_error() {
            Some(libc::EOPNOTSUPP | libc::EISDIR) => format!(
                "{}: its directory takes no file without a name (O_TMPFILE), which a seeding needs",
                seed.display()
            ),
            Some(libc::ENOENT) if !files.exists(Path::new(DESCRIPTORS)) => format!(
                "{}: {DESCRIPTORS} does not resolve, which a seeding needs",
                seed.display()
            ),
            _ => unread(&seed, &error),
        })?;
    staged
        .set_permissions(Permissions::from_mode(0o644))
        .and_then(|()| staged.write_all(receipt.0.as_bytes()))
        .map_err(|error| unread(&seed, &error))?;
    let Err(error) = files.link(&staged, &place.parent, &place.receipt) else {
        return Ok(());
    };
    // A `linkat` that returns an error can still have created the entry.
    let created = files.file_id(&staged);
    match link_outcome(files, &place.parent, &staged, created, &place.receipt, None) {
        Ok(Standing::Linked) => Ok(()),
        Ok(Standing::Other) if error.kind() == io::ErrorKind::AlreadyExists => Err(format!(
            "{} stands, the receipt of an earlier seeding",
            seed.display()
        )),
        Ok(Standing::Absent | Standing::Other) => Err(unread(&seed, &error)),
        Err(look) => Err(format!(
            "{}: {:?}, and the receipt may stand: {look}",
            seed.display(),
            error.kind()
        )),
    }
}
