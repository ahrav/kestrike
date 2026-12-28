//! [`register_rows`] rejects symbolic links when opening the register and its `exclusions` directory,
//! reads each `*.json` regular file once with a [`REGISTER_BYTES`] limit relative to the descriptor
//! of the directory that listed it, and closes every descriptor it opened before it returns. Each
//! refusal names its entry relative to the register and reaches the caller's sink in read order.
//! A read whose buffer or whose parser finds no room refuses no entry, and a listing whose
//! list of names finds no room refuses no directory: each ends the scan as a fault.

use std::collections::HashMap;
use std::ffi::{CStr, CString, OsStr};
use std::fs::File;
#[cfg(target_os = "linux")]
use std::fs::Metadata;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
#[cfg(target_os = "linux")]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use super::fault::Fault;
use super::shared::{
    Crash, NUMBER_BYTES, READ_DEPTH, Unread, bounded_read, depth, longest_number, refused_room,
    spelled, system, unreserved,
};
use crate::json::{self, Object, StrictError, Text, Unfit, Unnumber, Value};
use crate::python;
use crate::text::text;

/// The most bytes a row or an exclusion file holds.
pub const REGISTER_BYTES: u64 = 1 << 20;

const LINK: &str = "is a link; the register holds regular files";
const STRANGER: &str = "is no row or exclusion of the register";
const UNLISTED: &str = "the register directory cannot be listed: ";

/// `try_strict_json` reads `text` as one JSON value whose objects hold each member name once and
/// whose numbers are finite, in one parse, and reports a reservation that the reader's allocator
/// refuses to its caller, apart from a text that is no strict JSON.
///
/// # Errors
///
/// The inner error is the first fault of the text: a number of more than [`NUMBER_BYTES`]
/// bytes; then, in the text's order, `holds <token>, which is no JSON value` for `NaN`,
/// `Infinity` and `-Infinity` and `holds <token>, which is no finite number` for a token whose
/// nearest double is infinite, each at its token, `repeats the member <repr>` where the
/// repeating object closes, and the reader's own sentence for any other fault; then a text that
/// reads and nests deeper than [`READ_DEPTH`] levels.
///
/// The outer error is the reader's refused reservation, which says nothing of what the text
/// holds: a caller passes it on as a fault of its run and reports no fault of the text for it.
pub(super) fn try_strict_json(text: &str) -> Result<Result<Value, String>, Unfit> {
    if longest_number(text) > NUMBER_BYTES {
        return Ok(Err(format!(
            "it holds a number of more than {NUMBER_BYTES} bytes"
        )));
    }
    let read = json::try_parse_finite(text)?;
    let value = read.map_err(|refused| match refused {
        StrictError::Repeated(name, _) => format!(
            "repeats the member {}",
            python::repr_3_9(&Value::String(name))
        ),
        StrictError::Number(Unnumber::Constant(token)) => {
            format!("holds {token}, which is no JSON value")
        }
        StrictError::Number(Unnumber::Range(token)) => {
            format!("holds {token}, which is no finite number")
        }
        other => other.to_string(),
    });
    Ok(value.and_then(|value| {
        if depth(text) > READ_DEPTH {
            return Err(format!("it nests deeper than {READ_DEPTH} levels"));
        }
        Ok(value)
    }))
}

/// `Files` stores one register directory's JSON objects by file stem. Iteration follows the order
/// in which `keep` first receives each stem, and a later object of a stem replaces the earlier one
/// in place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Files {
    members: Vec<(Text, Object)>,
    places: HashMap<Text, usize>,
}

impl Files {
    fn keep(&mut self, stem: Text, file: Object) {
        match self.places.get(&stem) {
            Some(&at) => self.members[at].1 = file,
            None => {
                self.places.insert(stem.clone(), self.members.len());
                self.members.push((stem, file));
            }
        }
    }

    #[must_use]
    pub fn get(&self, stem: &Text) -> Option<&Object> {
        self.places.get(stem).map(|&at| &self.members[at].1)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Text, &Object)> {
        self.members.iter().map(|(stem, file)| (stem, file))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.members.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }
}

impl FromIterator<(Text, Object)> for Files {
    fn from_iter<I: IntoIterator<Item = (Text, Object)>>(files: I) -> Self {
        let mut kept = Self::default();
        for (stem, file) in files {
            kept.keep(stem, file);
        }
        kept
    }
}

/// `Sink` receives the refused entry's register-relative name followed by the refusal reason.
pub type Sink<'a> = dyn FnMut(Text, Text) + 'a;

/// `errno` returns the address of the calling thread's `errno`.
fn errno() -> *mut libc::c_int {
    // SAFETY: `__errno_location` returns a pointer to the calling thread's `errno` that remains
    // valid for the thread's lifetime.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    unsafe {
        libc::__errno_location()
    }
    // SAFETY: `__error` returns a pointer to the calling thread's `errno` that remains valid for
    // the thread's lifetime.
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    unsafe {
        libc::__error()
    }
}

pub(super) fn c_name(name: &OsStr) -> io::Result<CString> {
    CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "the name holds a NUL byte"))
}

fn anchor(parent: Option<&File>) -> libc::c_int {
    parent.map_or(libc::AT_FDCWD, AsRawFd::as_raw_fd)
}

/// `kind_at` returns the file type bits for `name` itself, including a symbolic link's own type.
/// It resolves relative names from `parent` when supplied and from the working directory
/// otherwise.
pub(super) fn kind_at(parent: Option<&File>, name: &CStr) -> io::Result<libc::mode_t> {
    let mut status = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `name` is a NUL-terminated string and `status` a writable `stat`, both live for the
    // call, and the borrow of `parent` keeps its descriptor open across it; `fstatat` writes the
    // whole `stat` when it returns 0.
    let read = unsafe {
        libc::fstatat(
            anchor(parent),
            name.as_ptr(),
            status.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if read != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fstatat` returned 0, so it initialized `status`.
    Ok(unsafe { status.assume_init() }.st_mode & libc::S_IFMT)
}

/// The flags [`open_at`] and [`open_followed`] take from their callers. `openat` reads a mode
/// argument for none of them.
#[cfg(any(target_os = "linux", target_os = "android"))]
const ADMITTED: libc::c_int = libc::O_DIRECTORY | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_PATH;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
const ADMITTED: libc::c_int = libc::O_DIRECTORY | libc::O_NONBLOCK | libc::O_NOCTTY;

fn admitted(flags: libc::c_int) -> io::Result<()> {
    if flags & !ADMITTED != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the open takes a flag outside its admitted set",
        ));
    }
    Ok(())
}

/// `openat` opens `name` with `O_RDONLY`, `O_CLOEXEC` and `flags` in one direct `openat` call, which
/// passes `flags` to the kernel whole. Its callers pass flags of [`ADMITTED`] and `O_NOFOLLOW`.
fn openat(parent: Option<&File>, name: &CStr, flags: libc::c_int) -> io::Result<File> {
    let flags = libc::O_RDONLY | libc::O_CLOEXEC | flags;
    // SAFETY: `name` is a NUL-terminated string live for the call, and the borrow of `parent` keeps
    // its descriptor open across it. Every flag of `ADMITTED`, `O_NOFOLLOW` and this function's own
    // opens an existing entry, so `openat` reads no mode argument.
    let descriptor = unsafe { libc::openat(anchor(parent), name.as_ptr(), flags) };
    if descriptor < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `descriptor` is a new open descriptor that this call alone owns.
    Ok(unsafe { File::from_raw_fd(descriptor) })
}

/// `open_at` opens `name` with `O_RDONLY`, `O_NOFOLLOW`, `O_CLOEXEC` and `flags`. It resolves
/// relative names from `parent` when supplied and from the working directory otherwise. The open
/// is a direct `openat` call, as [`open_followed`]'s is, so `O_PATH` reaches the kernel under
/// every C library.
///
/// # Errors
///
/// `open_at` returns an `InvalidInput` error, ahead of the system call, for `flags` that hold a
/// bit outside [`ADMITTED`], and the system's error for a failed open.
pub(crate) fn open_at(parent: Option<&File>, name: &CStr, flags: libc::c_int) -> io::Result<File> {
    admitted(flags)?;
    openat(parent, name, libc::O_NOFOLLOW | flags)
}

/// `open_followed` opens `name` with `O_RDONLY`, `O_CLOEXEC` and `flags`, follows a symbolic link
/// at the last component, and repeats an open that a signal interrupts. It resolves relative names
/// from `parent` when supplied and from the working directory otherwise. The open is a direct
/// `openat` call, so `O_PATH` reaches the kernel under every C library: the standard library's
/// open clears the bits of `O_ACCMODE` from its custom flags, and musl's `O_ACCMODE` holds the bit
/// of `O_PATH`.
///
/// # Errors
///
/// `open_followed` returns an `InvalidInput` error, ahead of the system call, for `flags` that
/// hold a bit outside [`ADMITTED`], and the system's error for a failed open.
pub(crate) fn open_followed(
    parent: Option<&File>,
    name: &CStr,
    flags: libc::c_int,
) -> io::Result<File> {
    admitted(flags)?;
    loop {
        match openat(parent, name, flags) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            opened => return opened,
        }
    }
}

/// The directory whose entries name the calling thread's descriptors.
#[cfg(target_os = "linux")]
pub(crate) const DESCRIPTORS: &str = "/proc/thread-self/fd";

/// `on_procfs` reads the filesystem type of the open `directory` with `fstatfs` and compares it
/// with `PROC_SUPER_MAGIC`.
///
/// # Errors
///
/// The error of a failed `fstatfs`.
#[cfg(target_os = "linux")]
pub(crate) fn on_procfs(directory: &File) -> io::Result<bool> {
    let mut found = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `found` is writable for one `statfs`, and the descriptor is open for the borrow of
    // `directory`.
    let read = unsafe { libc::fstatfs(directory.as_raw_fd(), found.as_mut_ptr()) };
    if read != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the zeroed bytes are a valid `statfs`, which the `fstatfs` that returned 0 filled.
    let found = unsafe { found.assume_init() };
    Ok(i128::from(found.f_type) == i128::from(libc::PROC_SUPER_MAGIC))
}

/// The reason [`reopened_within`] returns no file.
#[cfg(target_os = "linux")]
#[derive(Debug)]
pub(crate) enum Unreopened {
    /// An open of the descriptor's entry, or a status read on the opened entry, failed.
    System(io::Error),
    /// The words name a descriptor directory that fails its open or its procfs check, or an entry
    /// of another device or inode number.
    Refused(String),
}

#[cfg(target_os = "linux")]
impl From<Unreopened> for io::Error {
    /// A refusal becomes an error of kind `Other` that carries the refusal's words.
    fn from(unreopened: Unreopened) -> Self {
        match unreopened {
            Unreopened::System(error) => error,
            Unreopened::Refused(words) => io::Error::other(words),
        }
    }
}

/// `reopened` is [`reopened_within`] for [`DESCRIPTORS`] under [`on_procfs`].
#[cfg(target_os = "linux")]
pub(crate) fn reopened(held: &File, entry: &Metadata) -> Result<File, Unreopened> {
    reopened_within(Path::new(DESCRIPTORS), on_procfs, held, entry)
}

/// `reopened_within` opens for reading, with `O_NONBLOCK` and `O_NOCTTY`, the entry that names the
/// descriptor `held` in the directory `descriptors`, so the open reaches the inode `held` names
/// whatever entry its path then holds. `entry` is the status of `held`. The procfs check and both
/// opens of the entry use one open directory. The entry's device and inode numbers must be those
/// of `entry` through an `O_PATH` open ahead of the data open, and again on the opened file.
///
/// # Errors
///
/// `reopened_within` returns [`Unreopened::Refused`] for a `descriptors` that does not open as a
/// directory, for a `procfs` that answers false or fails, and for an entry of another device or
/// inode number. It returns [`Unreopened::System`] for a failed open of the entry and for a failed
/// status read on it.
#[cfg(target_os = "linux")]
pub(crate) fn reopened_within(
    descriptors: &Path,
    procfs: impl Fn(&File) -> io::Result<bool>,
    held: &File,
    entry: &Metadata,
) -> Result<File, Unreopened> {
    let needed = |words: String| {
        Unreopened::Refused(format!(
            "{} {words}, which the read needs",
            descriptors.display()
        ))
    };
    let directory = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(descriptors)
        .map_err(|error| match error.raw_os_error() {
            Some(libc::ENOENT) => needed("does not resolve".to_owned()),
            _ => needed(format!("does not open as a directory ({error})")),
        })?;
    match procfs(&directory) {
        Ok(true) => {}
        Ok(false) => return Err(needed("is no directory of a procfs".to_owned())),
        Err(error) => {
            return Err(needed(format!(
                "did not give its filesystem's type ({error})"
            )));
        }
    }
    let number = CString::new(held.as_raw_fd().to_string()).expect("a decimal number holds no NUL");
    let same = |found: &File| {
        let found = found.metadata().map_err(Unreopened::System)?;
        if (found.dev(), found.ino()) == (entry.dev(), entry.ino()) {
            return Ok(());
        }
        Err(Unreopened::Refused(format!(
            "the entry of its descriptor in {} names another file",
            descriptors.display()
        )))
    };
    let named =
        open_followed(Some(&directory), &number, libc::O_PATH).map_err(Unreopened::System)?;
    same(&named)?;
    let flags = libc::O_NONBLOCK | libc::O_NOCTTY;
    let file = open_followed(Some(&directory), &number, flags).map_err(Unreopened::System)?;
    same(&file)?;
    Ok(file)
}

/// `kept` appends a copy of `name` to `names`, and reserves the room for the copy's bytes and
/// for its place in the list fallibly.
///
/// # Errors
///
/// The error of [`refused_room`] for the reservation the allocator refuses: the name's bytes
/// with their terminator, or one more place of the list.
fn kept(names: &mut Vec<CString>, name: &CStr) -> io::Result<()> {
    let bytes = name.to_bytes_with_nul();
    let mut copy = Vec::new();
    copy.try_reserve_exact(bytes.len())
        .map_err(|_| refused_room(bytes.len()))?;
    copy.extend_from_slice(bytes);
    names
        .try_reserve(1)
        .map_err(|_| refused_room(size_of::<CString>()))?;
    // The bytes are a C string's: they hold one NUL, their last byte.
    names.push(CString::from_vec_with_nul(copy).expect("a C string ends in its one NUL"));
    Ok(())
}

/// `names` lists the entries of the open `directory` other than `.` and `..`. It reads them through
/// a duplicate descriptor, which shares the read position of `directory`, and closes the duplicate
/// before it returns.
///
/// # Errors
///
/// The error of a system call that fails, and the error of [`refused_room`] where the
/// allocator refuses the list a reservation of [`kept`].
fn names(directory: &File) -> io::Result<Vec<CString>> {
    // SAFETY: `directory` keeps the descriptor open, and `F_DUPFD_CLOEXEC` takes an integer minimum
    // descriptor as its third argument.
    let copy = unsafe { libc::fcntl(directory.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
    if copy < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `copy` is an open descriptor that `fdopendir` takes over on success.
    let stream = unsafe { libc::fdopendir(copy) };
    if stream.is_null() {
        let error = io::Error::last_os_error();
        // SAFETY: `fdopendir` failed, so `copy` is still this call's to close, once.
        unsafe { libc::close(copy) };
        return Err(error);
    }
    let mut names = Vec::new();
    let read = loop {
        // SAFETY: `errno` returns a pointer to the calling thread's `errno`. A null from `readdir`
        // with `errno` still 0 is the end of the directory, and any other value is the read's error.
        unsafe { *errno() = 0 };
        // SAFETY: `stream` is an open directory stream that this loop alone reads.
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            let error = io::Error::last_os_error();
            break match error.raw_os_error() {
                Some(0) => Ok(()),
                _ => Err(error),
            };
        }
        // SAFETY: `readdir` returned a live entry whose `d_name` is NUL-terminated. The raw place
        // projection addresses the first byte of `d_name` even when the record holds fewer bytes
        // than the field's declared length.
        let name = unsafe { CStr::from_ptr((&raw const (*entry).d_name).cast::<libc::c_char>()) };
        if name != c"."
            && name != c".."
            && let Err(error) = kept(&mut names, name)
        {
            break Err(error);
        }
    };
    // SAFETY: `stream` is open and closed here once, which closes `copy`.
    let closed = unsafe { libc::closedir(stream) };
    read?;
    if closed != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(names)
}

/// `open_directory` opens the directory `name`. It resolves relative names from `parent` when
/// supplied and from the working directory otherwise. It reports a link to `refuse` under `record`
/// with `LINK`. If the status read or the open fails, it reports the failure under `record` with
/// `UNLISTED`, the system's error and the name.
fn open_directory(
    name: &OsStr,
    parent: Option<&File>,
    record: &str,
    refuse: &mut Sink<'_>,
) -> Option<File> {
    let opened = c_name(name).and_then(|name| {
        if kind_at(parent, &name)? == libc::S_IFLNK {
            return Ok(None);
        }
        open_at(parent, &name, libc::O_DIRECTORY).map(Some)
    });
    match opened {
        Ok(Some(directory)) => return Some(directory),
        Ok(None) => refuse(record.into(), LINK.into()),
        Err(error) => refuse(
            record.into(),
            text!(UNLISTED, Fault::system(Path::new(name), &error).reason()),
        ),
    }
    None
}

/// `object_of` opens the entry `name` of `directory` with `O_NONBLOCK`, reads it through
/// [`bounded_read`] with the [`REGISTER_BYTES`] limit, decodes the bytes as UTF-8 and reads the
/// text with [`try_strict_json`]. The inner result is `Ok(None)` for a parsed JSON value of any
/// type other than object, and the reason for an entry that does not open, that the bounded
/// read refuses or fails on, that is no UTF-8 or that is no strict JSON.
///
/// # Errors
///
/// The outer error is a refused reservation, as `<n> more bytes do not fit in memory`: the
/// read buffer's ([`Unread::NoRoom`]) or the parser's. Either says nothing of what the entry
/// holds.
fn object_of(directory: &File, name: &CStr) -> Result<Result<Option<Object>, String>, String> {
    let named = Path::new(OsStr::from_bytes(name.to_bytes()));
    let file = match open_at(Some(directory), name, libc::O_NONBLOCK) {
        Ok(file) => file,
        Err(error) => return Ok(Err(Fault::system(named, &error).reason().to_string())),
    };
    let bytes = match bounded_read(file, REGISTER_BYTES) {
        Ok(bytes) => bytes,
        Err(Unread::NoRoom(room)) => return Err(room),
        Err(unread) => return Ok(Err(unread.to_string())),
    };
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => return Ok(Err(error.utf8_error().to_string())),
    };
    let read = try_strict_json(&text).map_err(|unfit| unfit.to_string())?;
    Ok(read.map(|value| match value {
        Value::Object(members) => Some(members),
        _ => None,
    }))
}

/// `read_register` returns the objects of the `*.json` regular files of the open `directory` by
/// stem, and the names of the directories it holds. It takes the names in [`Text`] order and reads
/// each entry's kind relative to `directory`. It opens qualifying regular files relative to the
/// same directory. It reports to `refuse`, under `prefix` and the entry's name: a failed kind read,
/// a link, and an entry that is neither a directory nor a regular file named `<stem>.json` with a
/// stem of one byte or more. Under `prefix` and the stem it reports a file that [`object_of`]
/// cannot read or that holds another value than an object. A listing that a system call fails
/// causes `read_register` to call `refuse` with `prefix` stripped of trailing `/` characters,
/// using `.` if the result is empty. It then returns two empty collections.
///
/// # Errors
///
/// `read_register` returns the crash `unreadable register entry <prefix><name>: <n> more bytes
/// do not fit in memory` for a file whose read buffer or whose parse the allocator refuses a
/// reservation, and reports no refusal for that file. It returns the crash `unreadable
/// register directory <the stripped prefix>: <n> more bytes do not fit in memory` for a
/// listing whose list of names the allocator refuses a reservation ([`unreserved`]), and
/// reports no refusal for that directory: such a listing says nothing of what the directory
/// holds.
fn read_register(
    directory: &File,
    prefix: &str,
    refuse: &mut Sink<'_>,
) -> Result<(Files, Vec<CString>), Fault> {
    let (mut found, mut nested) = (Files::default(), Vec::new());
    let mut listed = match names(directory) {
        Ok(listed) => listed,
        Err(error) => {
            let whole = prefix.trim_end_matches('/');
            let record = if whole.is_empty() { "." } else { whole };
            if unreserved(&error) {
                let listed = text!("unreadable register directory ", record);
                return Err(Crash::no_room(text!(listed, ": ", error.to_string())).into());
            }
            refuse(record.into(), text!(UNLISTED, system(&error, None)));
            return Ok((found, nested));
        }
    };
    listed.sort_by_cached_key(|name| Text::from_os(OsStr::from_bytes(name.to_bytes())));
    for name in listed {
        let entry = Text::from_os(OsStr::from_bytes(name.to_bytes()));
        let record = text!(prefix, entry);
        let kind = match kind_at(Some(directory), &name) {
            Ok(kind) => kind,
            Err(error) => {
                let named = Path::new(OsStr::from_bytes(name.to_bytes()));
                let reason = text!("cannot be read: ", Fault::system(named, &error).reason());
                refuse(record, reason);
                continue;
            }
        };
        let stem = name.to_bytes().strip_suffix(b".json");
        match (kind, stem) {
            (libc::S_IFLNK, _) => refuse(record, LINK.into()),
            (libc::S_IFDIR, _) => nested.push(name),
            (libc::S_IFREG, Some(stem)) if !stem.is_empty() => {
                let stem = Text::from_os(OsStr::from_bytes(stem));
                let record = text!(prefix, stem);
                let read = object_of(directory, &name).map_err(|room| {
                    let entry = text!("unreadable register entry ", prefix, entry);
                    Crash::no_room(text!(entry, ": ", room))
                })?;
                match read {
                    Ok(Some(file)) => found.keep(stem, file),
                    Ok(None) => refuse(record, text!(entry, " is no JSON object")),
                    Err(error) => refuse(record, text!(entry, " is no JSON object: ", error)),
                }
            }
            _ => refuse(record, STRANGER.into()),
        }
    }
    Ok((found, nested))
}

/// `read_exclusions` returns the objects of the directory `exclusions` of the open register `root`
/// where `nested` names it. It reports every other name of `nested`, and every directory inside
/// `exclusions`, to `refuse` with `STRANGER`.
///
/// # Errors
///
/// `read_exclusions` returns the fault of [`read_register`].
fn read_exclusions(root: &File, nested: &[CString], refuse: &mut Sink<'_>) -> Result<Files, Fault> {
    let mut exclusions = Files::default();
    for name in nested {
        let name = OsStr::from_bytes(name.to_bytes());
        if name != "exclusions" {
            refuse(Text::from_os(name), STRANGER.into());
            continue;
        }
        let Some(directory) = open_directory(name, Some(root), "exclusions", refuse) else {
            continue;
        };
        let (found, deeper) = read_register(&directory, "exclusions/", refuse)?;
        exclusions = found;
        for other in deeper {
            let other = Text::from_os(OsStr::from_bytes(other.to_bytes()));
            refuse(text!("exclusions/", other), STRANGER.into());
        }
    }
    Ok(exclusions)
}

/// `register_rows` returns the rows of the register `directory` and the files of its `exclusions`
/// directory, each by stem. It opens `directory` in the form of [`spelled`] and reports a register
/// that is a link or cannot be opened under `.`; such a register gives no row and no exclusion.
/// `register_rows` reports refusals from the root scan first. It then visits root directories by
/// name, scanning `exclusions` at its turn and reporting each other directory with `STRANGER`.
///
/// # Errors
///
/// `register_rows` returns the fault of [`read_register`]: a file whose read or whose parse
/// finds no room, and a directory whose listing finds no room for its names, ends the scan,
/// since such a read says nothing of what the file or the directory holds.
pub fn register_rows(directory: &Path, refuse: &mut Sink<'_>) -> Result<(Files, Files), Fault> {
    let Some(root) = open_directory(spelled(directory).as_os_str(), None, ".", refuse) else {
        return Ok((Files::default(), Files::default()));
    };
    let (rows, nested) = read_register(&root, "", refuse)?;
    let exclusions = read_exclusions(&root, &nested, refuse)?;
    Ok((rows, exclusions))
}
