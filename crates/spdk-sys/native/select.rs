//! An install record associates the install's header digest with the output generated from those headers and the [`Lineage`] recorded by the controlled native build.
//! Selection normalizes the install's include root, so a relocated install
//! matches the record of the same headers, and [`prefixes`] gives the two
//! prefixes the header digest of such an install is taken with.
//! [`install_patches`] reads the build record that the controlled build left
//! in the install itself, which is no install record of the checkout.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use std::string::{String, ToString};
use std::time::{Duration, Instant};
use std::vec::Vec;
use std::{fs, io, thread};

/// Stands in for the install's include root in a normalized target line.
pub const INCLUDE_ROOT: &str = "-I<includedir>";

/// The name of an include root under its prefix, with the slash ahead of it.
/// [`prefixes`] takes a prefix from an include root that ends in it.
const INCLUDE: &str = "/include";

/// The directory of install records under `src/generated`.
pub const INSTALLS: &str = "installs";

/// The directory of generated outputs under `src/generated`.
pub const OUTPUTS: &str = "outputs";

/// The file under `src/generated` that each writer of an install record locks exclusively and
/// the build locks shared through [`shared`].
pub const LOCK: &str = "lock";

/// The build uses a 60-second deadline when polling for the shared lock. [`shared`] reports a
/// timeout if an attempt at or after the deadline still blocks. A writer holds the lock across
/// its record's write, its rename and the sweep.
pub const LOCK_WAIT: Duration = Duration::from_secs(60);

const TARGET: &str = "Target: ";
const SANITIZER: &str = "Sanitizer: ";
const HEADER_DIGEST: &str = "Header digest: ";
const OUTPUT: &str = "Output: ";
/// The lineage line prefixes, in [`Lineage::values`] order. A record with a
/// lineage holds each of them once with a nonempty value other than
/// `unrecorded` or `stale`.
const LINEAGE: [&str; 2] = ["Source: ", "Patches: "];
/// The line prefixes of one build's measurement. The build's receipt
/// `build.txt` holds these lines, and [`lineage`] refuses a record that
/// holds one.
const MEASUREMENT: [&str; 4] = ["Build inputs: ", "Compilers: ", "Configure: ", "Archive: "];
/// The directory of an install's build record, under the install's prefix:
/// `native/install.sh build` writes the receipt `build.txt` there, and no
/// other writer.
const RECORD_DIRECTORY: &str = "/share/spdk-sys";
/// The name of an install's library directory under its prefix, with the
/// slash ahead of it, as the controlled build installs it.
const LIB: &str = "/lib";
/// The most bytes of an install's build record that [`install_patches`]
/// takes, 1 MiB: the controlled build writes about ten kilobytes.
const RECORD_BYTES_MAX: usize = 1 << 20;
/// Linux's `O_NONBLOCK` on x86-64 and AArch64, the architectures the crate's
/// install records name: the standard library holds no constant for it, and
/// the crate has no dependency that does. A host other than Linux, where
/// the flag has another value, opens without it.
#[cfg(target_os = "linux")]
const O_NONBLOCK: i32 = 0o4000;
/// Linux's `O_NOFOLLOW`, under which an open refuses a link at the last name of its path, or
/// under `O_PATH` gives the link itself. The two architectures the crate's install records name
/// give it two values, and [`entry`] opens by it on a Linux host of either whose C library is
/// not musl.
#[cfg(all(target_os = "linux", target_arch = "aarch64", not(target_env = "musl")))]
const O_NOFOLLOW: i32 = 0o100_000;
#[cfg(all(target_os = "linux", target_arch = "x86_64", not(target_env = "musl")))]
const O_NOFOLLOW: i32 = 0o400_000;

/// The controlled native build's record of an install's source and patch
/// set: `values[i]` is the value of the `LINEAGE[i]` line.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Lineage {
    pub values: [String; 2],
}

/// One checked-in install record.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Install {
    /// The record file under [`INSTALLS`].
    pub record: PathBuf,
    /// The install's target line, as [`flags_line`] forms it.
    pub target: String,
    /// The digest of the install's headers at generation.
    pub header_digest: String,
    /// The name of the output under [`OUTPUTS`] the install's headers generate.
    pub output: String,
    /// The controlled build's lineage, or `None` for a record with no lineage line.
    pub lineage: Option<Lineage>,
}

/// The lineage `text` records, or `None` when the record carries no lineage line.
///
/// # Errors
///
/// [`lineage`] rejects [`MEASUREMENT`] lines because they measure a single build.
pub fn lineage(text: &str) -> Result<Option<Lineage>, String> {
    let starts = |prefix: &str| lines(text).any(|line| line.starts_with(prefix));
    if let Some(prefix) = MEASUREMENT.iter().find(|prefix| starts(prefix)) {
        return Err(std::format!(
            "the record holds a `{prefix}` line, which measures one build; a lineage holds the \
             `Source` and `Patches` lines alone, as \
             crates/spdk-sys/native/install.sh record writes them"
        ));
    }
    if !LINEAGE.iter().any(|prefix| starts(prefix)) {
        return Ok(None);
    }
    let mut values = LINEAGE.map(|_| String::new());
    for (value, prefix) in values.iter_mut().zip(LINEAGE) {
        let mut found = lines(text).filter_map(|line| line.strip_prefix(prefix));
        let first = found.next();
        let count = usize::from(first.is_some()).saturating_add(found.count());
        match (count, first) {
            (1, Some("")) => return Err(std::format!("the lineage line `{prefix}` is empty")),
            (1, Some("unrecorded" | "stale")) => {
                return Err(std::format!("the lineage line `{prefix}` names no digest"));
            }
            (1, Some(one)) => *value = one.to_string(),
            _ => return Err(std::format!("the lineage records `{prefix}` {count} times")),
        }
    }
    Ok(Some(Lineage { values }))
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split(['\n', '\r'])
}

/// The directory that holds the build record of the install whose archives
/// the build links, or `None` for an install that has none: `prefix` is
/// the `prefix` variable of the install's libdpdk metadata and `libdir` its
/// library directory, each the one word of its answer. The directory is
/// [`RECORD_DIRECTORY`] under
/// a prefix that opens with a slash and whose [`LIB`] is `libdir` byte for
/// byte, the layout of a controlled build: a record under a prefix whose
/// archives stand elsewhere is no record of the linked archives, and a
/// relative prefix names a place outside any install.
pub fn record_directory(prefix: &str, libdir: &str) -> Option<String> {
    let layout = prefix.starts_with('/') && libdir.strip_suffix(LIB) == Some(prefix);
    layout.then(|| std::format!("{prefix}{RECORD_DIRECTORY}"))
}

/// The file of an install's build record in `directory`, the install's
/// [`record_directory`].
pub fn record_file(directory: &str) -> String {
    std::format!("{directory}/build.txt")
}

/// Opens the regular file at `path` for reading, or gives `None` for an entry
/// of another type. The path's type is read first, so a FIFO that stands
/// there is never opened; [`opened`] then opens the path and reads the type
/// again of the opened file, which the caller reads from: an entry exchanged
/// for another behind the first read is not read unchecked, and on Linux a
/// FIFO so exchanged is not waited on.
///
/// # Errors
///
/// The system's error for a path whose type is not read or that is not
/// opened.
pub fn regular(path: &Path) -> io::Result<Option<fs::File>> {
    if !fs::metadata(path)?.is_file() {
        return Ok(None);
    }
    opened(path)
}

/// Opens `path` for reading and hands the opened file on only where that
/// file itself is a regular file: `None` for a directory, a FIFO or a
/// device that the path names at the open, whatever it named before. On
/// Linux the open does not wait at a FIFO, where a plain open would wait for
/// a writer; on every other host, the build script's among them, the open
/// is a plain one behind the same two checks of the type, and a FIFO
/// exchanged in behind the path's check is waited on there.
///
/// Two limits stand on Linux as well. A device exchanged in behind the
/// path's check reaches its driver's open ahead of the check of the opened
/// file. A regular file under another process's write lease is not opened,
/// which is an error here: it gives no digest of an install's record and
/// fails the build where the file is a patch.
///
/// # Errors
///
/// The system's error for a path that is not opened or an opened file whose
/// type is not read.
pub fn opened(path: &Path) -> io::Result<Option<fs::File>> {
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(target_os = "linux")]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, O_NONBLOCK);
    let opened = options.open(path)?;
    Ok(opened.metadata()?.is_file().then_some(opened))
}

/// Creates the file at `path`, open for reading and writing, with the permission bits of `like`
/// and the owner's read bit. The file is made exclusively, so an entry that stands at the path
/// fails the call with [`io::ErrorKind::AlreadyExists`]. On Unix the file's mode at its creation
/// is no wider than those bits, which the mask of the process may narrow, so a copy of a file
/// that others may not read is at no moment open to them; the bits are then set whole, and its
/// owner reads the file where `like` is read through a group alone.
///
/// # Errors
///
/// The system's error for a file that is not created or whose permissions are not set.
pub fn created(path: &Path, like: &fs::Metadata) -> io::Result<fs::File> {
    let mut options = fs::File::options();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    let permissions = {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        let bits = like.permissions().mode() & 0o777 | 0o400;
        options.mode(bits);
        fs::Permissions::from_mode(bits)
    };
    #[cfg(not(unix))]
    let permissions = like.permissions();
    let file = options.open(path)?;
    file.set_permissions(permissions).map(|()| file)
}

/// An install's prefix, resolved once and held open. [`Held::open`] resolves the prefix, each
/// link followed, and opens the directory at the resolved path; [`Held::record`] and
/// [`Held::archive`] resolve a file's name and open the resolved file beneath that directory,
/// which stays the one opened whatever is renamed over its path. On a host other than Linux on
/// AArch64 or x86-64, and on one whose C library is musl, nothing is opened beneath a
/// directory, [`Held::open`] gives `None`, and
/// an install gives no digest.
pub struct Held {
    root: PathBuf,
    directory: fs::File,
}

/// Opens `name`, an entry of the open directory `directory` or, with none, the directory at the
/// resolved path `name`. The entry is opened through the directory's descriptor under
/// `/proc/self/fd` and under `O_NOFOLLOW`, so a link at that name is not followed: with `named`
/// set under `O_PATH`, which gives a descriptor that names the entry, a link itself among them,
/// and asks no leave to read or list it, and else for reading without a wait. A directory
/// opened by its path is handed on only where its own name, read through its descriptor, is
/// that path: an ancestor exchanged for a link behind the path's resolution is refused.
///
/// The function is built for a C library other than musl. The standard library clears the bits
/// of the access mode from the flags it is handed, and musl's access mode holds the bit of
/// `O_PATH`: under musl an open with `named` set is an open for reading, which waits at a FIFO
/// that stands under the name.
#[cfg(all(
    target_os = "linux",
    any(target_arch = "aarch64", target_arch = "x86_64"),
    not(target_env = "musl")
))]
fn entry(directory: Option<&fs::File>, name: &Path, named: bool) -> io::Result<fs::File> {
    use std::os::fd::AsRawFd as _;
    const O_PATH: i32 = 0o10_000_000;
    let through = |held: &fs::File| std::format!("/proc/self/fd/{}", held.as_raw_fd());
    let place = directory.map_or_else(|| name.into(), |held| Path::new(&through(held)).join(name));
    let mut options = fs::File::options();
    options.read(true);
    let flags = if named { O_PATH } else { O_NONBLOCK };
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, flags | O_NOFOLLOW);
    let opened = options.open(place)?;
    if directory.is_none() && fs::read_link(through(&opened))? != name {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok(opened)
}

/// On every other host no entry is opened.
#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "aarch64", target_arch = "x86_64"),
    not(target_env = "musl")
)))]
fn entry(_: Option<&fs::File>, _: &Path, _: bool) -> io::Result<fs::File> {
    Err(io::ErrorKind::Unsupported.into())
}

impl Held {
    /// Resolves `prefix` and holds the directory it names, or gives `None` where either fails.
    pub fn open(prefix: &Path) -> Option<Self> {
        Self::at(fs::canonicalize(prefix).ok()?)
    }

    /// Holds the directory at `root`, a resolved prefix, as [`entry`] opens it: `None` where
    /// the path leads to no directory, or to one whose own name is another.
    pub fn at(root: PathBuf) -> Option<Self> {
        let directory = entry(None, &root, true).ok()?;
        let held = directory.metadata().ok()?.is_dir();
        held.then_some(Self { root, directory })
    }

    /// The install's `lib` under the resolved prefix.
    pub fn lib(&self) -> PathBuf {
        self.root.join(LIB.trim_start_matches('/'))
    }

    /// Whether an entry of whatever type stands under `name`, one plain file name, in the
    /// prefix's own `lib`, asked
    /// beneath the held directory with no link followed, and not by the library directory's
    /// path: `None` where that `lib` is no directory or the lookup fails other than as not
    /// found.
    pub fn stands(&self, name: &str) -> Option<bool> {
        let lib = Path::new(LIB.trim_start_matches('/'));
        let lib = entry(Some(&self.directory), lib, true).ok()?;
        if !lib.metadata().ok()?.is_dir() {
            return None;
        }
        match entry(Some(&lib), Path::new(name), true) {
            Ok(_) => Some(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Some(false),
            Err(_) => None,
        }
    }

    /// The place below the resolved prefix of the install's build record, `build.txt` in
    /// [`RECORD_DIRECTORY`], where its name resolves to a regular file under that prefix: a link
    /// at `share`, at the record's directory or at `build.txt` is followed where it stays under
    /// the prefix, and a record that a link leads to outside it gives `None`, as does a prefix
    /// that resolves to a name that is no UTF-8.
    pub fn record_below(&self) -> Option<PathBuf> {
        let directory = std::format!("{}{RECORD_DIRECTORY}", self.root.to_str()?);
        self.resolved(Path::new(&record_file(&directory)), &self.root)
    }

    /// The install's build record at [`Held::record_below`], opened as [`Held::beneath`] opens it.
    pub fn record(&self) -> Option<fs::File> {
        self.beneath(&self.record_below()?)
    }

    /// The archive at `path`, opened as [`Held::beneath`] opens it, where the path resolves to a
    /// file under the prefix's own [`Held::lib`], and `None` for every other.
    pub fn archive(&self, path: &Path) -> Option<fs::File> {
        self.beneath(&self.resolved(path, &self.lib())?)
    }

    /// The place below the resolved prefix of the regular file that `path` resolves to, each
    /// link followed, where that file stands under `within`, a directory under the prefix. The
    /// resolved path's type is read here, so a FIFO or a device that stands there is not opened.
    fn resolved(&self, path: &Path, within: &Path) -> Option<PathBuf> {
        let file = fs::canonicalize(path).ok()?;
        if !file.starts_with(within) || !fs::metadata(&file).ok()?.is_file() {
            return None;
        }
        Some(file.strip_prefix(&self.root).ok()?.to_path_buf())
    }

    /// Opens for reading the regular file at `below`, a place of plain names under the held
    /// directory, or gives `None`, as it does for a place that holds another component than a
    /// plain name. Each name is opened in turn as an entry of the directory opened before it,
    /// as [`entry`] opens it, and the opened entry's own type is read: the last name exchanged
    /// for a link, a FIFO or a directory behind the resolution that gave `below` is refused, and
    /// so is a name ahead of it exchanged for a link. A name ahead of it exchanged for another
    /// directory is opened, as the last name exchanged for another regular file is.
    /// `None` is also a host whose `/proc` is not mounted.
    pub fn beneath(&self, below: &Path) -> Option<fs::File> {
        let plain = |name: &Component| matches!(name, Component::Normal(_));
        let mut names = below.components().peekable();
        let mut directory = None;
        while let Some(name) = names.next().filter(plain) {
            let file = names.peek().is_none();
            let held = directory.as_ref().unwrap_or(&self.directory);
            let opened = entry(Some(held), Path::new(&name), !file).ok()?;
            let kind = opened.metadata().ok()?;
            match (file, kind.is_file(), kind.is_dir()) {
                (true, true, _) => return Some(opened),
                (false, _, true) => directory = Some(opened),
                _ => return None,
            }
        }
        None
    }
}

/// Locks [`LOCK`] of the generated tree `root` shared and returns the locked file. Dropping the
/// file releases the lock.
///
/// Each output remains available for as long as a record names it, and from a reader's read of
/// its record through that reader's last read of the output. Each writer of a record,
/// `regenerate.sh` and `native/install.sh record`, holds [`LOCK`] exclusively across its
/// record's write, its rename and the sweep of unnamed outputs. A reader holds it shared across
/// its reads, so each sweep runs before the first of them or after the last.
///
/// The reader opens [`LOCK`] for reading alone, so a build in a read-only checkout takes the
/// lock.
///
/// # Errors
///
/// `shared` propagates system errors from opening or locking [`LOCK`]; a tree without the file
/// gives [`io::ErrorKind::NotFound`]. It returns [`io::ErrorKind::InvalidInput`] for a
/// non-regular entry at [`LOCK`] and [`io::ErrorKind::TimedOut`] if a shared-lock attempt
/// returns `WouldBlock` and the subsequent deadline check finds that `wait` has elapsed.
pub fn shared(root: &Path, wait: Duration) -> io::Result<fs::File> {
    let path = root.join(LOCK);
    let file = regular(&path)?.ok_or_else(|| {
        let reason = std::format!("{} is no regular file", path.display());
        io::Error::new(io::ErrorKind::InvalidInput, reason)
    })?;
    let started = Instant::now();
    loop {
        match file.try_lock_shared() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::Error(error)) => return Err(error),
            Err(fs::TryLockError::WouldBlock) if started.elapsed() < wait => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(fs::TryLockError::WouldBlock) => {
                let reason = std::format!("a writer holds {} after {wait:?}", path.display());
                return Err(io::Error::new(io::ErrorKind::TimedOut, reason));
            }
        }
    }
}

/// What an install's build record states of the build that made it.
#[derive(Debug, PartialEq, Eq)]
pub struct Recorded {
    /// The digest of the patch set the controlled build applied: the value
    /// of the record's one `Patches: ` line.
    pub patches: String,
    /// The record's `Archive: ` lines in its order, each ended by one line
    /// feed: the checksums of the library archives the controlled build
    /// installed. A record that holds no such line gives no byte.
    pub archives: String,
}

/// What the build record of an install states, `opened`, the open file of `build.txt` in the
/// install's [`record_directory`], as [`Held::record`] opens it:
/// the digest of the patch set that the
/// controlled build applied, the value of the record's one line that opens
/// with `Patches: `, 64 lowercase
/// hexadecimal digits, and its `Archive: ` lines. A line ends at a line feed, with a carriage return
/// ahead of it dropped, so a carriage return elsewhere stays in its line.
/// `None` is a record that gives no digest: one that is not
/// read, one of more than [`RECORD_BYTES_MAX`] bytes, one that holds no such
/// line or several, and a line of another value. The function reads no more
/// of a record than that bound and one byte, into one buffer of that size.
pub fn install_patches(opened: fs::File) -> Option<Recorded> {
    use io::Read as _;
    // The byte above the bound tells a longer record from one of the bound's bytes.
    let mut bytes = Vec::with_capacity(RECORD_BYTES_MAX + 1);
    let mut bounded = opened.take(RECORD_BYTES_MAX as u64 + 1);
    bounded.read_to_end(&mut bytes).ok()?;
    if bytes.len() > RECORD_BYTES_MAX {
        return None;
    }
    let record = String::from_utf8(bytes).ok()?;
    let mut stated = record
        .lines()
        .filter_map(|line| line.strip_prefix(LINEAGE[1]));
    let digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    let digest = stated
        .next()
        .filter(|value| value.len() == 64 && value.bytes().all(digit))?;
    let measured = record
        .lines()
        .filter(|line| line.starts_with(MEASUREMENT[3]));
    let archives = measured.map(|line| std::format!("{line}\n")).collect();
    stated.next().is_none().then(|| Recorded {
        patches: digest.to_string(),
        archives,
    })
}

/// The digest and the file name of each row of `rows`, a record's [`Recorded::archives`]: of each
/// line that is `Archive: `, a digest, two spaces and a name, as `native/install.sh measure`
/// writes one for each archive of a library directory. The rows are split at line feeds alone,
/// so a row whose name ends in a carriage return is no row of the name without it.
fn described(rows: &str) -> impl Iterator<Item = (&str, &str)> {
    let rows = rows.split('\n');
    rows.filter_map(|line| line.strip_prefix(MEASUREMENT[3])?.split_once("  "))
}

/// The digests that `rows` state for the archive of the installed file name `name`, one for each
/// row of that name.
fn stated<'r>(rows: &'r str, name: &'r str) -> impl Iterator<Item = &'r str> {
    described(rows).filter_map(move |(digest, file)| (file == name).then_some(digest))
}

/// Whether `rows` hold two rows of one file name, whatever digests the two state and whatever
/// archive the name is, one that the link does not take among them: such a record gives no
/// digest, as the reader of the receipts refuses it.
pub fn repeats(rows: &str) -> bool {
    let mut names = std::collections::BTreeSet::new();
    !described(rows).all(|(_, file)| names.insert(file))
}

/// Whether `rows` state the SHA-256 `digest` for the archive of the installed file name `name`
/// by the one line they hold of that name: a record that holds two lines of one name states no
/// digest for it, whatever the two state.
pub fn states(rows: &str, name: &str, digest: &str) -> bool {
    let mut stated = stated(rows, name);
    stated.next() == Some(digest) && stated.next().is_none()
}

/// Whether `rows` hold a line for the archive of the installed file name `name`, whatever
/// digest it states: the record then describes an archive under that name.
pub fn names(rows: &str, name: &str) -> bool {
    stated(rows, name).next().is_some()
}

/// The lane records archive digests in `rows`. `digest`, the SHA-256 of the build's copy of
/// `libdir.join(name)`, must match the digest in the sole row for `name`.
pub fn measured(rows: &str, libdir: &Path, name: &str, digest: &str) -> Result<(), String> {
    let archive = libdir.join(name);
    let mut stated = stated(rows, name);
    match (stated.next(), stated.next()) {
        (Some(row), None) if row == digest => Ok(()),
        (Some(row), None) => Err(std::format!(
            "the copy of {} has the SHA-256 {digest}, and the lane measured {row} for that \
             archive, so the archive changed behind the lane's measure",
            archive.display()
        )),
        (None, _) => Err(std::format!(
            "the lane's measure holds no row for {}, which the build copies",
            archive.display()
        )),
        (Some(_), Some(_)) => Err(std::format!(
            "the lane's measure holds two rows for {}",
            archive.display()
        )),
    }
}

/// `copies` pairs each staged path with its archive's installed file name. `digest` receives the
/// staged path, and [`measured`] receives the staged file's digest under the archive's installed
/// name.
pub fn each_measured(
    rows: &str,
    libdir: &Path,
    copies: &[(PathBuf, String)],
    digest: impl Fn(&Path) -> io::Result<String>,
) -> Result<(), String> {
    for (copy, name) in copies {
        let archive = libdir.join(name);
        let digest = digest(copy)
            .map_err(|error| std::format!("reading the copy of {}: {error}", archive.display()))?;
        measured(rows, libdir, name, &digest)?;
    }
    Ok(())
}

/// The install's digest as the build hands it to the library: `patches`,
/// the record's, where the record describes the archives the build links,
/// and `None` where it does not. `measured` is the value of
/// `SPDK_SYS_ARCHIVES` as the environment holds it, by which the lane that
/// starts the build states the SHA-256 of the `Archive: ` lines it measured
/// of the install's library directory, and `archives` the SHA-256 of the
/// record's own [`Recorded::archives`], `None` for a record that holds no
/// such line. The two are held to one digest wherever the variable is set.
/// With the variable unset the lane states nothing of the linked archives:
/// the build holds each copy to the record's own rows where the record
/// holds any, and a record with none is bound to the archives by its place
/// under the install's prefix alone.
/// The variable is read as Cargo keys a rerun on it, as text: a value that
/// is no UTF-8 reads as unset, so one key of Cargo's gives one result.
pub fn agreed(patches: String, archives: Option<&str>, measured: Option<&OsStr>) -> Option<String> {
    match measured.and_then(OsStr::to_str) {
        Some(measured) => (archives == Some(measured)).then_some(patches),
        None => Some(patches),
    }
}

/// The target line an install record holds for an install of `target`
/// with `sanitizer` (`Some("address")` for an ASan install) whose ordered
/// pkg-config flags are `cflags`.
pub fn flags_line(target: &str, sanitizer: Option<&str>, cflags: &[String]) -> String {
    match sanitizer {
        Some(sanitizer) => std::format!(
            "{TARGET}{target}. {SANITIZER}{sanitizer}. Flags: {} -Inative",
            cflags.join(" ")
        ),
        None => std::format!("{TARGET}{target}. Flags: {} -Inative", cflags.join(" ")),
    }
}

/// Whether `token` of a target line names an include root other than the
/// crate's own `-Inative`. The first such token of a line is the install's.
fn names_include_root(token: &str) -> bool {
    token.starts_with("-I") && token != "-Inative"
}

/// `line` with its first `-I` token other than `-Inative`, the install's
/// include root, replaced by [`INCLUDE_ROOT`]; every other token stays as
/// recorded.
pub fn normalized(line: &str) -> String {
    let mut replaced = false;
    line.split(' ')
        .map(|token| {
            if !replaced && names_include_root(token) {
                replaced = true;
                INCLUDE_ROOT.to_string()
            } else {
                token.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Checks that `cflags` opens with the install's include root `includedir`
/// and names it there alone, so the normalized line stands for the install.
pub fn include_root(cflags: &[String], includedir: &str) -> Result<(), String> {
    let root = std::format!("-I{includedir}");
    let roots = cflags.iter().filter(|flag| **flag == root).count();
    match (cflags.first().map(String::as_str), roots) {
        (Some(first), 1) if first == root => Ok(()),
        _ => Err(std::format!(
            "the install's flags {cflags:?} name its include root {root} {roots} times, \
             and the flags open with {:?}",
            cflags.first()
        )),
    }
}

/// The install's prefix and the record's, for `native/header-digest.sh` to
/// take the install's header digest with the first replaced by the second,
/// or `None` for the digest of the raw bytes. `prefix` is the `prefix`
/// variable of the install's libdpdk metadata, which names the configured
/// prefix that the one line of the installed `rte_build_config.h` that holds
/// it is formed from, and `includedir` its include root. The record's prefix
/// is the include root of its target line `recorded` without [`INCLUDE`]. An
/// install whose include root is another path than its prefix and
/// [`INCLUDE`], and a record whose line names no include root or one that
/// does not end in [`INCLUDE`], give `None`. The word `digest-prefixes` of
/// the tool `native-install` holds the same rule for
/// `native/install.sh record`.
pub fn prefixes<'a>(prefix: &'a str, includedir: &str, recorded: &'a str) -> Option<[&'a str; 2]> {
    let root = recorded
        .split(' ')
        .find(|token| names_include_root(token))?
        .strip_prefix("-I")?;
    let record = root.strip_suffix(INCLUDE)?;
    (includedir.strip_suffix(INCLUDE) == Some(prefix)).then_some([prefix, record])
}

/// The words `native/header-digest.sh` takes ahead of the install's flags
/// for the digest the build compares with the record of the target line
/// `recorded`: the option `--prefixes` with the install's prefix and the
/// record's where [`prefixes`] gives them, then the include root. `prefix`
/// is the `prefix` variable of the install's libdpdk metadata and
/// `includedir` its include root, each the one word of its answer, as the
/// word `answer` of the tool `native-install` prints it for
/// `native/install.sh record`, which hands both to the word
/// `digest-prefixes`: both callers compare one value with the include root.
pub fn digest_words<'a>(prefix: &'a str, includedir: &'a str, recorded: &'a str) -> Vec<&'a str> {
    match prefixes(prefix, includedir, recorded) {
        Some([install, record]) => std::vec!["--prefixes", install, record, includedir],
        None => std::vec![includedir],
    }
}

/// A libdpdk install that links `-lasan` requires exactly one Rust sanitizer
/// selection: `address`, joined or as the two tokens `-Z sanitizer=address`.
/// `native` holds the words of libdpdk's static libraries, the ones the link
/// plan of `native/metadata.rs` reads: the install links `-lasan` where that
/// word is one of them.
pub fn sanitizer(native: &[String], rust: &[String]) -> Result<Option<&'static str>, String> {
    if !native.iter().any(|word| word == "-lasan") {
        return Ok(None);
    }
    let mut sanitizers: Vec<&str> = Vec::new();
    let mut flags = rust.iter().map(String::as_str);
    while let Some(flag) = flags.next() {
        let value = match flag {
            "-Z" => flags
                .next()
                .and_then(|next| next.strip_prefix("sanitizer=")),
            _ => flag.strip_prefix("-Zsanitizer="),
        };
        sanitizers.extend(value.into_iter().flat_map(|list| list.split(',')));
    }
    match sanitizers.as_slice() {
        ["address"] => Ok(Some("address")),
        [] => Err(
            "the install's libdpdk links -lasan, so it was built with --enable-asan, \
             while the Rust flags select no sanitizer; build with \
             RUSTFLAGS=\"-Zsanitizer=address -Cforce-frame-pointers=yes\" and -Zbuild-std, \
             or select an ordinary install"
                .to_string(),
        ),
        other => Err(std::format!(
            "the install's libdpdk links -lasan while the Rust flags select sanitizers \
             {other:?}; it needs `address`, once"
        )),
    }
}

/// Whether `line`, a record's target line, is words of the word bytes of `pkg-config`'s answers,
/// 0x21 to 0x7E without the backslash, parted by single spaces. [`normalized`] and [`prefixes`] part a
/// target line at single spaces and `native/install.sh normalize` at every blank; on a line of this
/// form the two give the same words.
fn spaced(line: &str) -> bool {
    let word = |word: &str| !word.is_empty() && word.bytes().all(crate::answer::word_byte);
    line.split(' ').all(word)
}

/// The install records under `root`, sorted. A record is read only where its target line stands
/// in the form [`spaced`] holds.
///
/// # Errors
///
/// The system's error for a directory or a record that is not read, and invalid data for a record
/// that is no regular file, that lacks a line, whose lineage [`lineage`] refuses, whose output's
/// name is no 16 lowercase hexadecimal digits, or whose target line holds a byte outside a word
/// other than a single space between two words.
pub fn recorded(root: &Path) -> io::Result<Vec<Install>> {
    let mut recorded = Vec::new();
    for entry in fs::read_dir(root.join(INSTALLS))? {
        let record = entry?.path();
        let mut text = String::new();
        let mut opened = regular(&record)?.ok_or_else(|| {
            let reason = std::format!("{} is no regular file", record.display());
            io::Error::new(io::ErrorKind::InvalidData, reason)
        })?;
        io::Read::read_to_string(&mut opened, &mut text)?;
        let line = |prefix: &str| {
            text.lines()
                .find(|line| line.starts_with(prefix))
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        std::format!("{} holds no `{prefix}` line", record.display()),
                    )
                })
        };
        let value = |prefix: &str| line(prefix).map(|line| line[prefix.len()..].to_string());
        let lineage = lineage(&text).map_err(|reason| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                std::format!("{}: {reason}", record.display()),
            )
        })?;
        let output = value(OUTPUT)?;
        let digit = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        if output.len() != 16 || !output.bytes().all(digit) {
            let reason = std::format!(
                "{} names the output `{}`, which is no 16 lowercase hexadecimal digits",
                record.display(),
                output.escape_default()
            );
            return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
        }
        let target = line(TARGET)?;
        if !spaced(target) {
            let reason = std::format!(
                "{} holds the target line `{}`, which is other than words of the bytes 0x21 to \
                 0x7e without the backslash, parted by single spaces",
                record.display(),
                target.escape_default()
            );
            return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
        }
        recorded.push(Install {
            target: target.to_string(),
            header_digest: value(HEADER_DIGEST)?,
            output,
            record,
            lineage,
        });
    }
    recorded.sort();
    Ok(recorded)
}

/// Target-line selection tolerates relocation of the install's include root.
pub fn matching<'a>(wanted: &str, recorded: &'a [Install]) -> Vec<&'a Install> {
    let wanted = normalized(wanted);
    recorded
        .iter()
        .filter(|install| normalized(&install.target) == wanted)
        .collect()
}

/// The sanitizer `install`'s target line records, as [`flags_line`] writes
/// it: `Some("address")` for the record of an ASan install.
pub fn recorded_sanitizer(install: &Install) -> Option<&str> {
    let (_, configuration) = install.target.split_once(". ")?;
    let (sanitizer, _) = configuration.strip_prefix(SANITIZER)?.split_once(". ")?;
    Some(sanitizer)
}

/// Whether `install` is the record `name` of `target`, a target other than
/// the build host `host`, whose own build checks and links its install.
pub fn bindings_only(install: &Install, name: &str, target: &str, host: &str) -> bool {
    let of_target = std::format!("{TARGET}{target}. ");
    let named = install.record.file_name().is_some_and(|file| file == name);
    target != host && named && install.target.starts_with(&of_target)
}

/// The registry query's source, which compiles with the installed PCI bus
/// object's size as `SPDK_SYS_PCI_BUS_SIZE`.
pub const REGISTRY_SOURCE: &str = "registry.c";
/// The ENA probe tests' program, compiled to `OUT_DIR/ena_probe.o` outside
/// the shim archive. It reads the PCI bus object as the registry query does
/// and compiles with the same size.
pub const ENA_PROBE_SOURCE: &str = "ena_probe.c";
/// The build archives [`CPU_SOURCE`]'s object alone so `+whole-archive` applies specifically to
/// the CPU check.
pub const CPU_SOURCE: &str = "cpu.c";
/// A compile's last `-mcpu` selects its core, so this option after the install's flags compiles
/// [`CPU_SOURCE`] for the base architecture.
const BASE_CORE: &str = "-mcpu=generic";

/// `shim_words` is the words of the build script's compile of `source`, a C source of `native/`,
/// between the source and its object, in the compile's order: `-Inative` and the compile's own
/// options, with the directory `generated` of the generated sources among them; the install's
/// flags; the source's own word, [`BASE_CORE`] for [`CPU_SOURCE`] and, for [`REGISTRY_SOURCE`]
/// and [`ENA_PROBE_SOURCE`], the define of `bus_size`, the PCI bus object's size; and under a
/// sanitizer its word and the frame pointers', which keep the shim's frame in a sanitizer
/// report's stack, so a report names the shim that made the access. Per-function and per-object
/// sections let the final link drop unused shims, and `-pipe` overlaps each source's assembly
/// with its compilation.
///
/// These words decide which files the compile's preprocessor reads: `-O2`, `-fPIC` and a
/// sanitizer's word each define a macro that a header can test, as the source's own word can.
/// The build script starts each compile of the shim with them, and the library's case that holds
/// the tools guide to the headers outside the header digest lists each source's headers under
/// them. The build script and the library's cases both compile this file, so the case reads the
/// words of the compile the build runs.
pub fn shim_words(
    source: &str,
    generated: &Path,
    cflags: &[String],
    sanitizer: Option<&str>,
    bus_size: Option<&str>,
) -> Vec<String> {
    let mut words: Vec<String> = ["-Inative", "-O2", "-fPIC", "-pipe"]
        .map(String::from)
        .into();
    words.push(std::format!("-I{}", generated.display()));
    words.extend(["-ffunction-sections", "-fdata-sections", "-Wall", "-Wextra"].map(String::from));
    words.extend_from_slice(cflags);
    match source {
        CPU_SOURCE => words.push(BASE_CORE.to_string()),
        REGISTRY_SOURCE | ENA_PROBE_SOURCE => {
            words.extend(bus_size.map(|size| std::format!("-DSPDK_SYS_PCI_BUS_SIZE={size}")));
        }
        _ => {}
    }
    if let Some(sanitizer) = sanitizer {
        words.push(std::format!("-fsanitize={sanitizer}"));
        words.push("-fno-omit-frame-pointer".to_string());
    }
    words
}
