//! Loading and verifying an archive before and after each use.
//!
//! [`Archive::load`] reads the build record once; the SHA-256 of its bytes
//! is the archive's identity. [`Archive::verify`] checks the archive
//! against that record before a use and returns the [`Approved`] use. A
//! full check confirms the record's bytes, every file's digest, the
//! library set, the executable's owner execute permission, this host's
//! machine, the interpreter the executable requests and its digest, and
//! the interpreter's resolution of every library into the archive, all
//! between two readings of the files' [identities](Identity), which must
//! agree. Every `verify` runs the full check, whatever identities the
//! files keep, and refuses system preload entries. The interpreter's
//! resolution also reads host files outside the archive.
//!
//! A check reads the digest of the executable, of the lockfile, of each
//! library and of the interpreter from the file its opening identities
//! name, and it starts what it starts through the descriptors those
//! digests were read through. The interpreter's listing starts the
//! interpreter on the executable by their descriptors, and
//! [`Approved::command`] and [`Approved::program`] start the executable by
//! its descriptor. A file that takes the executable's or the
//! interpreter's name behind its digest is therefore neither listed nor
//! started by this crate. Three starts go by path. When a use starts the
//! executable, the kernel maps the interpreter from the path the
//! executable requests; the interpreter maps each library from the
//! archive's library directory by name; and a start the executable's own
//! process makes of itself goes by the path that process reads as its
//! own. A descriptor keeps a file across a replacement at its name, and
//! the file's bytes stay writable in place. [`Approved::finish`] reads
//! every file again after the use: it refuses a replaced or rewritten
//! file that still stands, and one put back whose identity differs.
//!
//! Every reading of the identities also requires the archive's path to
//! name the directory the archive was loaded from, whose own identity is
//! among them, since a use runs the files at that path. The view checks
//! that every ancestor is a directory the running user or root owns, is
//! group- and world-unwritable or sticky, and is no symlink, at load and
//! at every identity reading.
//! [`Approved::finish`] repeats the full check after the use and requires
//! the identities the use began with.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{
    Invalid, LIBRARIES, LIBRARY_BOUND, LOCK, RECORD, Unfinished, WORKER, elf, host, loader, name,
    searchable,
};
use crate::record::{BOUND, Build, Digest, Pins, Text};
use crate::store::{self, Dir, Identity, Name, Opened, Pinned, Unreadable, View};
use crate::sys;

/// A loaded archive: its view, its build record and its identity.
#[derive(Debug)]
pub struct Archive {
    view: View,
    record: Build,
    /// The record's libraries as names, with their digests, in name order.
    libraries: Vec<(Name, Digest)>,
    id: Digest,
}

/// A use of an archive that passed verification. Its executable and
/// library directory are those the verification approved, and
/// [`Approved::finish`] checks them again after the use. The use keeps
/// the descriptor the verification read the executable's digest through,
/// and [`Approved::command`] starts the executable by it.
#[derive(Debug)]
#[must_use = "a use ends with `finish`, the check after it"]
pub struct Approved<'a> {
    archive: &'a Archive,
    began: Identities,
    program: Program,
}

/// The archived executable of one approved use, as a process starts it:
/// the descriptor the verification read the executable's digest through.
/// A start at [`Program::path`] runs that file, even when another file has
/// taken the worker's name in the archive. A program and each command it
/// was passed to keep the descriptor open, so the path names that file in
/// this process for as long as either lives. A start made after the
/// use's [`Approved::finish`] runs the same file outside that check.
#[derive(Debug, Clone)]
pub struct Program(Pinned);

impl Program {
    /// The descriptor's path, `/proc/self/fd/<n>`: the program of a
    /// command that starts the executable, and the word a gate is given to
    /// start it.
    pub fn path(&self) -> &Path {
        self.0.path()
    }

    /// Sets up `command` so the process it starts inherits the
    /// executable's descriptor and passes it on across its own `exec`.
    /// A command that starts a gate, or an executable that is a script,
    /// needs this; the kernel opens an ELF executable a command names by
    /// [`Program::path`] before it closes the descriptor.
    /// If the process that called `pass` calls `command.exec()`, the hook
    /// returns `EINVAL`.
    pub fn pass(&self, command: &mut Command) {
        self.0.pass(command);
    }

    pub(crate) fn carry(&self, command: &mut crate::sys::Passed) {
        self.0.carry(command);
    }
}

#[cfg(test)]
impl From<PathBuf> for Program {
    /// The file at `path`, pinned as a verification pins the worker.
    fn from(path: PathBuf) -> Self {
        let opened = store::open_host(&path).expect("the program opens");
        Self(opened.pinned().expect("the program is pinned"))
    }
}

/// The identities one reading takes: the archive's directory, the record,
/// the executable, the lockfile, the library directory, each library in
/// name order, and the host's interpreter through its symlinks.
#[derive(Debug, PartialEq, Eq)]
struct Identities {
    directory: Identity,
    record: Identity,
    worker: Identity,
    lock: Identity,
    library_directory: Identity,
    libraries: Vec<Identity>,
    interpreter: Option<Identity>,
}

impl Archive {
    /// Loads the archive at `path` and reads its build record.
    ///
    /// # Errors
    ///
    /// [`Invalid::Path`] for a path the loader's search path cannot carry,
    /// [`Invalid::Missing`] when it holds no build record,
    /// [`Invalid::Record`] for a held record, [`Invalid::Libraries`] for a
    /// record naming a library no archive file can hold,
    /// [`Invalid::Unreadable`] when the directory cannot be opened,
    /// [`Invalid::Refused`] for a directory on another filesystem type
    /// than ext4 or xfs or with no mount record, or that the running user
    /// does not own with mode 0700, and [`Invalid::Io`] when the mount
    /// table cannot be read or the build record or the archive's directory
    /// fails its `fsync`.
    pub fn load(path: &Path) -> Result<Self, Invalid> {
        Self::load_checked(path, None)
    }

    pub(super) fn load_as(path: &Path, expected: (u64, u64)) -> Result<Self, Invalid> {
        Self::load_checked(path, Some(expected))
    }

    fn load_checked(path: &Path, expected: Option<(u64, u64)>) -> Result<Self, Invalid> {
        let opened = match expected {
            Some(_) => View::open_no_symlinks(path),
            None => View::open(path),
        };
        let view = opened.map_err(|error| match error {
            store::Error::Unreadable(why) => Invalid::Unreadable(path.display().to_string(), why),
            error => Invalid::store(error),
        })?;
        if expected.is_some_and(|expected| view.root().identity() != expected) {
            return Err(Invalid::Changed);
        }
        searchable(view.path())?;
        let verified = view
            .read_record::<Build>(view.root(), &name(RECORD))
            .map_err(Invalid::Record)?
            .ok_or_else(|| Invalid::Missing(RECORD.to_owned()))?;
        view.barrier(verified.read()).map_err(Invalid::store)?;
        let record = verified.record().clone();
        let libraries = record
            .libraries
            .iter()
            .map(|(library, digest)| Some((Name::new(library.as_str())?, *digest)))
            .collect::<Option<_>>()
            .ok_or(Invalid::Libraries)?;
        Ok(Self {
            id: Digest::of(verified.read().bytes()),
            record,
            libraries,
            view,
        })
    }

    /// The archive's canonical path.
    pub fn path(&self) -> &Path {
        self.view.path()
    }

    /// The archive's identity: the SHA-256 of its build record's bytes.
    pub fn id(&self) -> Digest {
        self.id
    }

    pub fn record(&self) -> &Build {
        &self.record
    }

    /// The values a manifest run under this archive pins.
    pub fn pins(&self) -> Pins {
        let text = |text: &str| Text::new(text).expect("record text and digests are ASCII");
        Pins {
            build: text(&self.id.to_string()),
            executable: text(&self.record.executable.to_string()),
            platform: text(&format!("{}-linux", self.record.machine.as_str())),
            toolchain: self.record.provenance.toolchain.clone(),
        }
    }

    /// Verifies the archive for one use. Every call runs the full check,
    /// each file's digest and the interpreter's resolution included. The
    /// caller gives this
    /// method ownership of the process's SIGCHLD disposition, as the
    /// [module doc](super#sigchld) states.
    ///
    /// # Errors
    ///
    /// The [`Invalid`] reason the archive fails verification; `Invalid::exit`
    /// gives the use's exit: 2 before a worker ran, or 4 for a host fault
    /// or after a worker ran.
    pub fn verify(&mut self) -> Result<Approved<'_>, Invalid> {
        let (began, program) = self.check()?;
        Ok(Approved {
            archive: self,
            began,
            program,
        })
    }

    /// Reads the [`Identities`].
    ///
    /// # Errors
    ///
    /// [`Invalid::Changed`] when the archive's path names another
    /// directory than the one loaded; [`Invalid::Refused`] when its owner
    /// or mode changed.
    fn identities(&self) -> Result<Identities, Invalid> {
        if !self.view.current().map_err(Invalid::Io)? {
            return Err(Invalid::Changed);
        }
        let directory = self.view.status().map_err(Invalid::store)?;
        let root = self.view.root();
        let identity = |entry: &str| present(self.view.identity(root, &name(entry)), entry);
        let (record, worker, lock) = (identity(RECORD)?, identity(WORKER)?, identity(LOCK)?);
        let library_directory = identity(LIBRARIES)?;
        let libraries = self.library_dir(library_directory)?;
        let libraries = (self.libraries.iter())
            .map(|(library, _)| present(self.view.identity(&libraries, library), library.as_str()))
            .collect::<Result<_, _>>()?;
        let interpreter = match &self.record.loader {
            Some(loader) => Some(host(Path::new(loader.path.as_str()))?.identity()),
            None => None,
        };
        Ok(Identities {
            directory,
            record,
            worker,
            lock,
            library_directory,
            libraries,
            interpreter,
        })
    }

    /// The full check. It returns the identities it opened with and the
    /// executable it read, pinned. Each digest is read from the file the
    /// opening identities name. The executable's digest, permission and
    /// program headers are read through one descriptor, a library's
    /// digest and program headers through one, and the interpreter's
    /// digest through one; the listing starts the interpreter and the
    /// executable by their descriptors.
    fn check(&self) -> Result<(Identities, Program), Invalid> {
        let before = self.identities()?;
        let root = self.view.root();
        let record = present(self.view.open_file(root, &name(RECORD)), RECORD)?;
        if record.identity() != before.record {
            return Err(Invalid::Changed);
        }
        let bytes = self.view.read_opened(&record, BOUND);
        let bytes = bytes.map_err(|why| Invalid::Unreadable(RECORD.to_owned(), why))?;
        if Digest::of(&bytes) != self.id {
            return Err(Invalid::Digest(RECORD.to_owned()));
        }
        let host_machine = sys::machine().map_err(Invalid::Io)?;
        if host_machine != self.record.machine.as_str() {
            return Err(Invalid::Machine(self.record.machine.as_str().to_owned()));
        }
        let executable = (self.record.executable, before.worker);
        let worker = self.digested(root, &name(WORKER), executable)?;
        self.digested(root, &name(LOCK), (self.record.lock, before.lock))?;
        let directory = self.library_dir(before.library_directory)?;
        let listed = self
            .view
            .list(&directory, LIBRARY_BOUND)
            .map_err(|error| match error {
                store::Error::Io(error) => Invalid::Io(error),
                _ => Invalid::Libraries,
            })?;
        if !listed
            .iter()
            .eq(self.libraries.iter().map(|(library, _)| library))
        {
            return Err(Invalid::Libraries);
        }
        for ((library, digest), named) in self.libraries.iter().zip(&before.libraries) {
            elf::library(&self.digested(&directory, library, (*digest, *named))?)?;
        }
        if worker.current_mode().map_err(Invalid::Io)? & 0o100 == 0 {
            let why = "it has no owner execute permission".to_owned();
            return Err(Invalid::Elf(why));
        }
        let requested = elf::interpreter(&worker)?;
        let recorded = self.record.loader.as_ref();
        if requested.as_deref() != recorded.map(|loader| loader.path.as_str()) {
            let why = format!("it requests the interpreter {requested:?}");
            return Err(Invalid::Elf(why));
        }
        let worker = worker.pinned().map_err(Invalid::Io)?;
        if let Some(recorded) = recorded {
            let mut interpreter = host(Path::new(recorded.path.as_str()))?;
            if Some(interpreter.identity()) != before.interpreter {
                return Err(Invalid::Changed);
            }
            if Digest::read(&mut interpreter).map_err(Invalid::Io)? != recorded.sha256 {
                return Err(Invalid::Digest(recorded.path.as_str().to_owned()));
            }
            let interpreter = interpreter.pinned().map_err(Invalid::Io)?;
            let directory = self.library_path();
            let search = Some(directory.as_os_str());
            let found = loader::resolve(&interpreter, recorded.path.as_str(), &worker, search)?;
            resolves_into(found, &directory, &self.libraries)?;
        }
        if self.identities()? != before {
            return Err(Invalid::Changed);
        }
        if worker.current_mode().map_err(Invalid::Io)? & 0o100 == 0 {
            return Err(Invalid::Changed);
        }
        Ok((before, Program(worker)))
    }

    /// The archived library directory's path, a use's whole
    /// `LD_LIBRARY_PATH`.
    fn library_path(&self) -> PathBuf {
        self.view.path().join(LIBRARIES)
    }

    fn library_dir(&self, named: Identity) -> Result<Dir, Invalid> {
        let root = self.view.root();
        let directory = present(self.view.open_dir(root, &name(LIBRARIES)), LIBRARIES)?;
        let held = self.view.held(&directory);
        let held = held.map_err(|why| Invalid::Unreadable(LIBRARIES.to_owned(), why))?;
        if held != named {
            return Err(Invalid::Changed);
        }
        Ok(directory)
    }

    /// Opens the regular file `entry` beneath `dir` and returns it once it
    /// is the file the opening identities name as `named` and its bytes
    /// hash to `expected`, so each later read and start of the entry goes
    /// through the descriptor its digest was read through.
    ///
    /// # Errors
    ///
    /// [`Invalid::Changed`] for another file than `named`, and
    /// [`Invalid::Digest`] for other bytes.
    fn digested(
        &self,
        dir: &Dir,
        entry: &Name,
        (expected, named): (Digest, Identity),
    ) -> Result<Opened, Invalid> {
        let mut file = present(self.view.open_file(dir, entry), entry.as_str())?;
        if file.identity() != named {
            return Err(Invalid::Changed);
        }
        if Digest::read(&mut file).map_err(Invalid::Io)? != expected {
            return Err(Invalid::Digest(entry.as_str().to_owned()));
        }
        Ok(file)
    }
}

/// The entry `entry` a view lookup found, refusing a missing or
/// unreadable one.
fn present<T>(found: Result<Option<T>, Unreadable>, entry: &str) -> Result<T, Invalid> {
    found
        .map_err(|why| Invalid::Unreadable(entry.to_owned(), why))?
        .ok_or_else(|| Invalid::Missing(entry.to_owned()))
}

/// Checks that a listing `found` resolves exactly the archive's
/// `libraries`, each to its file in `directory`.
///
/// # Errors
///
/// [`Invalid::Resolution`] for any other name or path.
pub(super) fn resolves_into(
    found: BTreeMap<String, String>,
    directory: &Path,
    libraries: &[(Name, Digest)],
) -> Result<(), Invalid> {
    let expected = libraries.iter().map(|(library, _)| {
        let path = directory.join(library.as_str()).display().to_string();
        (library.as_str().to_owned(), path)
    });
    if !found.into_iter().eq(expected) {
        let why = "a library resolves outside the archive".to_owned();
        return Err(Invalid::Resolution(why));
    }
    Ok(())
}

impl Approved<'_> {
    /// A command running the archived executable in the environment the
    /// verification resolved its libraries in: this process's environment
    /// minus every `LD_*` variable and `GLIBC_TUNABLES`, the archived library directory as the
    /// whole `LD_LIBRARY_PATH`, and the null device as standard input.
    ///
    /// The command's program is [`Program::path`], and the command passes
    /// the executable's descriptor to the process it starts.
    /// If the process that called `command` calls `exec()` on the returned
    /// command, the hook returns `EINVAL`.
    pub fn command(&self) -> Command {
        let libraries = self.archive.library_path();
        let mut command = loader::command(
            self.program.path(),
            Some(libraries.as_os_str()),
            std::env::vars_os(),
        );
        self.program.pass(&mut command);
        command
    }

    /// The command of [`Approved::command`] for an armed spawn form: it
    /// carries the executable's descriptor in place of the hook.
    pub(crate) fn carried(&self) -> crate::sys::Passed {
        let libraries = self.archive.library_path();
        let mut command = crate::sys::Passed::from(loader::command(
            self.program.path(),
            Some(libraries.as_os_str()),
            std::env::vars_os(),
        ));
        self.program.carry(&mut command);
        command
    }

    /// The executable this use starts.
    pub fn program(&self) -> Program {
        self.program.clone()
    }

    /// The archived executable's canonical path. While the executable
    /// stands at that name, its process reads this path as its own,
    /// whichever path started it.
    pub fn executable(&self) -> PathBuf {
        self.archive.path().join(WORKER)
    }

    /// Verifies the archive in full after the use. The use's own
    /// reference to the executable's descriptor is dropped first, so the
    /// check opens its files beside no descriptor of the use's.
    ///
    /// # Errors
    ///
    /// [`Unfinished`] holding [`Invalid::Changed`] when a file's identity
    /// differs from the one the use began with, even when the file's bytes
    /// match the build record's digest, or holding the [`Invalid`] reason
    /// the full check returns.
    pub fn finish(self) -> Result<(), Unfinished> {
        let Self {
            archive,
            began,
            program,
        } = self;
        drop(program);
        let (now, _) = archive.check().map_err(Unfinished)?;
        if now != began {
            return Err(Unfinished(Invalid::Changed));
        }
        Ok(())
    }
}
