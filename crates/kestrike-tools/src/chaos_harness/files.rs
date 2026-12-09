//! The harness opens each record it reads once, without following a link at the last name and
//! without blocking, and checks the opened file's kind. It creates each file it writes exclusively.

use std::ffi::CString;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd as _, BorrowedFd};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};

use sha2::{Digest as _, Sha256};

use crate::chaos_contract::locale;
use crate::chaos_judges::core::{LEVELS, ParseError, WALL_CLOCK_KEYS, parse, parse_within};
use crate::chaos_replay::opened_at;
use crate::fixtures::close;
use crate::json::{Text, Value};
use crate::python::{self, hex};
use crate::python_errors::{os_error_class, os_error_text};
use crate::text::text;

use super::sweep::Fault;

/// The harness reads at most the last `TAIL_BYTES` bytes of a command's capture file.
pub const TAIL_BYTES: u64 = 8000;

/// Bit `n` is set where descriptor `n` of 0, 1 and 2 was closed when the C library ran the
/// program's initializers, ahead of the Rust runtime, which opens each closed one on the null
/// device.
static CLOSED: AtomicU8 = AtomicU8::new(0);

extern "C" fn note_closed() {
    for descriptor in 0..3_u8 {
        // SAFETY: `fcntl` with `F_GETFD` takes three integers and reads no memory of the caller.
        // The zero is a `c_ulong`, the operand musl's `fcntl` reads.
        let status = unsafe { libc::fcntl(descriptor.into(), libc::F_GETFD, 0 as libc::c_ulong) };
        if status == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::EBADF) {
            CLOSED.fetch_or(1 << descriptor, Ordering::SeqCst);
        }
    }
}

// SAFETY: the C library calls each function of `.init_array` once, on the main thread, before
// `main` and so before the Rust runtime starts, in each Linux executable that keeps this entry.
// `note_closed` takes none of the arguments the C library passes. When `fcntl` returns `-1`,
// `note_closed` reads the calling thread's `errno` and sets the descriptor's bit in `CLOSED`
// only for `EBADF`. It allocates nothing and writes to no standard stream.
#[used]
#[unsafe(link_section = ".init_array")]
static NOTE_CLOSED: extern "C" fn() = note_closed;

/// `closed_at_start` holds where standard stream `descriptor`, one of 0, 1 and 2, was closed when
/// the process started. The script's interpreter gives such a stream no file object.
pub fn closed_at_start(descriptor: u8) -> bool {
    descriptor < 3 && CLOSED.load(Ordering::SeqCst) & (1 << descriptor) != 0
}

/// `unflushed` gives the two lines the script's interpreter writes on standard error when the
/// flush of its standard output at shutdown fails with `error`: a first line that names the
/// codec of the process's locale as `sys.stdout.encoding` holds it, then the error's class and
/// words.
pub(super) fn unflushed(error: &io::Error) -> String {
    let class = error.raw_os_error().map_or("OSError", os_error_class);
    let words = match error.raw_os_error() {
        Some(code) => os_error_text(code, None),
        None => error.to_string(),
    };
    let codec = locale::process().stream();
    format!(
        "Exception ignored in: <_io.TextIOWrapper name='<stdout>' mode='w' encoding='{codec}'>\n\
         {class}: {words}\n"
    )
}

/// A record the run needs is unreadable. `RunError` holds the sentence that names the record and
/// the cause.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunError(Text);

impl RunError {
    pub fn new(words: impl Into<Text>) -> Self {
        Self(words.into())
    }

    pub fn words(&self) -> &Text {
        &self.0
    }
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for RunError {}

/// `os_words` words a failed system call as the script's interpreter words an `OSError`:
/// `[Errno <code>] <the system's text>`, then `: <named>` where the call names a file. `named` is
/// the quoted path or the descriptor's number. An error without a system code keeps its own words.
pub(super) fn os_words(error: &io::Error, named: Option<&str>) -> Text {
    let Some(code) = error.raw_os_error() else {
        return Text::from(error.to_string());
    };
    let head = os_error_text(code, None);
    Text::from(named.map_or(head.clone(), |named| format!("{head}: {named}")))
}

pub(super) fn quoted(path: &Path) -> String {
    python::repr_3_9(&Value::String(decoded(path)))
}

/// `decoded` gives `path` as the script holds it in a line or a record: its bytes decoded with
/// the codec of the process's locale.
pub(super) fn decoded(path: &Path) -> Text {
    locale::decode(path.as_os_str())
}

pub(super) fn at<T>(result: io::Result<T>, path: &Path) -> Result<T, Fault> {
    result.map_err(|error| Fault::Named(error, quoted(path)))
}

fn unread(path: &Path, words: &Text) -> RunError {
    RunError(text!("cannot read ", decoded(path), ": ", words))
}

pub(super) fn absent(path: &Path) -> RunError {
    RunError(text!("cannot read ", decoded(path), ": it does not exist"))
}

/// `open_at` opens `path` with `flags`, through `openat` on `directory` where one is given. An open
/// that fails with `EINTR` is made again.
///
/// # Errors
///
/// The open's error, and `InvalidInput` for a path that holds a NUL or for flags that create a file.
pub fn open_at(
    directory: Option<BorrowedFd<'_>>,
    path: &Path,
    flags: libc::c_int,
) -> io::Result<File> {
    if flags & libc::O_CREAT != 0 || flags & libc::O_TMPFILE == libc::O_TMPFILE {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let Some(directory) = directory else {
        let access = flags & libc::O_ACCMODE;
        let mut options = File::options();
        options.read(access != libc::O_WRONLY);
        options.write(access != libc::O_RDONLY);
        return options.custom_flags(flags & !libc::O_ACCMODE).open(path);
    };
    let name = CString::new(path.as_os_str().as_bytes())?;
    loop {
        match opened_at(directory, &name, flags) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            opened => return opened.map(File::from),
        }
    }
}

/// `open_regular` opens the regular file at `path` for reading and returns `None` where no entry
/// stands there.
///
/// # Errors
///
/// `cannot read <path>: <error>` for any other failed open, a link at the last name included, and
/// `<path> is no regular file` for an opened entry whose metadata identifies it as neither a
/// regular file nor a directory. A directory is the system fault `EISDIR` that names the
/// descriptor's number.
pub fn open_regular(directory: Option<BorrowedFd<'_>>, path: &Path) -> Result<Option<File>, Fault> {
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let file = match open_at(directory, path, flags) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(unread(path, &os_words(&error, Some(&quoted(path)))).into()),
    };
    match file.metadata() {
        Ok(status) if status.is_file() => Ok(Some(file)),
        Ok(status) if status.is_dir() => {
            let error = io::Error::from_raw_os_error(libc::EISDIR);
            Err(Fault::Named(error, file.as_raw_fd().to_string()))
        }
        Ok(_) => Err(RunError(text!(decoded(path), " is no regular file")).into()),
        Err(error) => Err(Fault::Os(error)),
    }
}

/// # Errors
///
/// `parsed` returns [`parse`]'s error, a failed reservation of memory included.
pub fn parsed(data: &[u8]) -> Result<Value, ParseError> {
    parse(data)
}

/// The call levels the script's interpreter allows.
const CALLS: usize = 1000;
/// The script's calls that stand between its read of the ledger and its reads of a command's
/// output and of the root's checkpoint in `sweep`.
const SWEEP_CALLS: usize = 3;

/// `parsed_below` reads `data` as [`parsed`] does, with `calls` fewer levels of arrays and
/// objects: the script's reads that stand `calls` calls below its read of the ledger take that
/// many fewer.
pub(super) fn parsed_below(data: &[u8], calls: usize) -> Result<Value, ParseError> {
    parse_within(data, LEVELS.saturating_sub(calls))
}

/// `enclosed` gives the most arrays and objects that enclose one value of `value`, among the
/// values a copy without wall-clock members visits: `value` itself, each item of a visited array
/// and each member of a visited object that [`WALL_CLOCK_KEYS`] leaves.
fn enclosed(value: &Value) -> usize {
    let below = |value: &Value| enclosed(value).saturating_add(1);
    match value {
        Value::Object(object) => {
            let wall = |name: &Text| {
                WALL_CLOCK_KEYS
                    .iter()
                    .any(|key| name.as_bytes() == key.as_bytes())
            };
            let kept = object.iter().filter(|(name, _)| !wall(name));
            kept.map(|(_, member)| below(member)).max().unwrap_or(0)
        }
        Value::Array(items) => items.iter().map(below).max().unwrap_or(0),
        _ => 0,
    }
}

/// `walked` returns `Ok(())` when the script's `without_wall_clock` can finish processing `value`
/// and its caller
/// stands at call level `caller`. The script's walk takes two call levels for each array and
/// object that encloses a value and one more for a test of the value's kind.
///
/// # Errors
///
/// `walked` returns a `RecursionError` fault when the walk exceeds [`CALLS`], with the
/// words of a call where a test of a value's kind is the level past the limit, else those of a
/// frame.
pub(super) fn walked(value: &Value, caller: usize) -> Result<(), Fault> {
    let first = caller.saturating_add(1);
    let deepest = first.saturating_add(enclosed(value).saturating_mul(2));
    if deepest < CALLS {
        return Ok(());
    }
    let words = match (CALLS - first.min(CALLS)) % 2 {
        0 => "maximum recursion depth exceeded while calling a Python object",
        _ => "maximum recursion depth exceeded",
    };
    Err(Fault::Shape("RecursionError", Text::from(words)))
}

/// `unparsed` separates the parse errors a reader of the harness words from the one it lets pass: a
/// failed reservation of memory is the fault `MemoryError` with no words.
pub(super) fn unparsed(error: ParseError) -> Result<ParseError, Fault> {
    match error.memory() {
        true => Err(Fault::Shape("MemoryError", Text::new())),
        false => Ok(error),
    }
}

/// `raised` gives the class and the words of `error`, which [`parsed_below`] returned for `data`
/// and `calls`. Nesting past its levels is the interpreter's `RecursionError`, worded for the
/// array or the object whose opening first exceeds them. For `ParseError::Deep` with all
/// openings within the levels,
/// `raised` returns `("RecursionError", "maximum recursion depth exceeded")`.
pub(super) fn raised(data: &[u8], error: &ParseError, calls: usize) -> (&'static str, String) {
    if !matches!(error, ParseError::Deep) {
        return (error.class(), error.to_string());
    }
    let levels = LEVELS.saturating_sub(calls);
    let head = "maximum recursion depth exceeded";
    let (mut open, mut quoted, mut escaped) = (0_usize, false, false);
    for &byte in data {
        match (quoted, byte) {
            (true, _) if escaped => escaped = false,
            (true, b'\\') => escaped = true,
            (_, b'"') => quoted = !quoted,
            (false, b'[' | b'{') if open >= levels => {
                let kind = if byte == b'[' { "array" } else { "object" };
                let words = format!("{head} while decoding a JSON {kind} from a unicode string");
                return ("RecursionError", words);
            }
            (false, b'[' | b'{') => open = open.saturating_add(1),
            (false, b']' | b'}') => open = open.saturating_sub(1),
            _ => {}
        }
    }
    ("RecursionError", head.to_owned())
}

/// `read_bounded` refuses an absent, linked, special or unreadable file and one of more than
/// `bound` bytes. A directory is the system fault of [`open_regular`].
pub fn read_bounded(path: &Path, bound: u64) -> Result<Vec<u8>, Fault> {
    let mut file = open_regular(None, path)?.ok_or_else(|| absent(path))?;
    let mut data = Vec::new();
    let read = (&mut file)
        .take(bound.saturating_add(1))
        .read_to_end(&mut data);
    let closed = close(file).and(read.map(drop));
    closed.map_err(|error| unread(path, &os_words(&error, None)))?;
    if u64::try_from(data.len()).map_or(true, |length| length > bound) {
        let bound = bound.to_string();
        return Err(RunError(text!(decoded(path), " holds more than ", bound, " bytes")).into());
    }
    Ok(data)
}

/// `read_json` reads one JSON document of at most `bound` bytes whose objects name each member
/// once, nested as far as the script's reads in `sweep` take one.
///
/// # Errors
///
/// The errors of [`read_bounded`], `cannot read <path>: <class>: <words>` with the first 200
/// code points of the parse error's words, and the fault `MemoryError` for a failed reservation.
pub fn read_json(path: &Path, bound: u64) -> Result<Value, Fault> {
    read_json_below(path, bound, SWEEP_CALLS)
}

/// `read_json_below` is [`read_json`] for a read that stands `calls` calls below the script's
/// read of the ledger.
pub(super) fn read_json_below(path: &Path, bound: u64, calls: usize) -> Result<Value, Fault> {
    let data = read_bounded(path, bound)?;
    parsed_below(&data, calls).or_else(|error| {
        let error = unparsed(error)?;
        let (class, words) = raised(&data, &error, calls);
        let words: String = words.chars().take(200).collect();
        Err(RunError(text!(
            "cannot read ",
            decoded(path),
            ": ",
            class,
            ": ",
            words
        ))
        .into())
    })
}

/// `hashed` reads `source` to its end, writes each block to `copy` where one is given, and returns
/// the SHA-256 of the bytes read.
pub(super) fn hashed(source: &mut File, mut copy: Option<&mut File>) -> io::Result<String> {
    let mut digest = Sha256::new();
    let mut block = vec![0; 1 << 20];
    loop {
        let count = match source.read(&mut block) {
            Ok(0) => return Ok(hex(&digest.finalize())),
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        digest.update(&block[..count]);
        if let Some(copy) = copy.as_mut() {
            copy.write_all(&block[..count])?;
        }
    }
}

/// # Errors
///
/// `sha256` refuses an absent, linked, special or unreadable file, a directory included.
pub fn sha256(path: &Path) -> Result<String, RunError> {
    let opened = match open_regular(None, path) {
        Ok(opened) => opened,
        Err(Fault::Run(error)) => return Err(error),
        Err(fault) => return Err(unread(path, &fault.words())),
    };
    let mut file = opened.ok_or_else(|| absent(path))?;
    hashed(&mut file, None).map_err(|error| unread(path, &os_words(&error, None)))
}

/// `create_new` creates the file at `path` with `mode` and opens it for writing.
///
/// # Errors
///
/// The open's error. An existing entry at `path`, a link or a FIFO included, is `AlreadyExists`.
pub fn create_new(path: &Path, mode: u32) -> io::Result<File> {
    let mut options = File::options();
    options.write(true).create_new(true).mode(mode);
    options.custom_flags(libc::O_NOFOLLOW).open(path)
}

/// `write_new` writes `text` to a new file of mode 0644 at `path`.
///
/// # Errors
///
/// The errors of [`create_new`], which name `path`, of the write and of the close. A write past the
/// soft file size limit returns `EFBIG` in a process that ignores `SIGXFSZ`.
pub fn write_new(path: &Path, text: impl AsRef<[u8]>) -> Result<(), Fault> {
    let mut file = at(create_new(path, 0o644), path)?;
    file.write_all(text.as_ref())?;
    Ok(close(file)?)
}

/// `replace_file` writes `text` whole to the new file `.<name>.new` beside `path`, syncs it, renames
/// it over `path` and syncs the directory, so a process that stops during the write leaves the
/// earlier version of `path`.
///
/// One caller at a time may replace a path: `replace_file` removes an entry at `.<name>.new`
/// before it creates its own, so a second call that overlaps the first can have its unfinished file
/// renamed over `path` by the first.
///
/// # Errors
///
/// `InvalidInput` for a `path` without a file name, ahead of any change. Else the error of the
/// removal of an entry at `.<name>.new`, of the exclusive create, the write, the sync, the close,
/// the rename or the directory's sync. The removal and the create name `.<name>.new`, and the
/// rename names both paths. A write past the soft file size limit returns `EFBIG` in a process
/// that ignores `SIGXFSZ`.
pub fn replace_file(path: &Path, text: &str) -> Result<(), Fault> {
    let Some(file_name) = path.file_name() else {
        return Err(io::Error::from(io::ErrorKind::InvalidInput).into());
    };
    let mut name = std::ffi::OsString::from(".");
    name.push(file_name);
    name.push(".new");
    let beside = path.with_file_name(name);
    match fs::remove_file(&beside) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(Fault::Named(error, quoted(&beside)));
        }
        _ => {}
    }
    let mut file = at(create_new(&beside, 0o644), &beside)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    close(file)?;
    fs::rename(&beside, path)
        .map_err(|error| Fault::Named(error, format!("{} -> {}", quoted(&beside), quoted(path))))?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    Ok(File::open(parent.unwrap_or(Path::new(".")))?.sync_all()?)
}

/// `text_of` returns the last 2,000 code points of the last [`TAIL_BYTES`] bytes of a capture file,
/// each invalid UTF-8 sequence read as U+FFFD, or `unreadable: <cause>`.
pub fn text_of(path: &Path) -> Text {
    let tail = |mut file: File| -> io::Result<Vec<u8>> {
        let size = file.metadata()?.len();
        file.seek(SeekFrom::Start(size.saturating_sub(TAIL_BYTES)))?;
        let mut bytes = Vec::new();
        file.take(TAIL_BYTES).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let bytes = match open_regular(None, path) {
        Ok(None) => return Text::from("unreadable: no capture file"),
        Ok(Some(file)) => tail(file).map_err(|error| os_words(&error, None)),
        Err(fault) => Err(fault.words()),
    };
    match bytes {
        Ok(bytes) => {
            let decoded = String::from_utf8_lossy(&bytes);
            let skipped = decoded.chars().count().saturating_sub(2000);
            Text::from(decoded.chars().skip(skipped).collect::<String>())
        }
        Err(cause) => text!("unreadable: ", cause),
    }
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
