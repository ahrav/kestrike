//! The run uses `<artifacts>/<run>-<attempt>-guest`. If that name is taken, the run tries suffixes in
//! order: `.2`, `.3` and on. The backing lies in a private directory of mode 0700 that the run makes
//! under the parent named by `TMPDIR`, or `/tmp` where `TMPDIR` is unset or empty. The run trusts the
//! parent after checking its
//! status with [`exposed`]. The run trusts the directory `--artifacts` names and makes its entries by
//! name. [`Run::guest`] accepts QEMU's supervision and the private directory's removal as arguments.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::check::{Checked, check, sha256};
use super::inputs::{Args, guest_argv};
use super::outcome::{Ended, Outcome, RunFault, Stop};
use super::record::{Input, Record};
use crate::chaos_replay::{effective_user, exposed};
use crate::fixtures::close;
use crate::json;
use crate::paths;
use crate::temp_dir::make_temp_dir;
use crate::text::{Text, text};

#[derive(Clone, Debug)]
pub struct Environment {
    pub run_id: Option<OsString>,
    pub run_attempt: Option<OsString>,
    pub tmpdir: Option<OsString>,
    pub pid: u32,
    pub wall: fn() -> i64,
}

impl Environment {
    pub fn of_process() -> Self {
        Self::of_lookup(|name| std::env::var_os(name))
    }

    pub(super) fn of_lookup(lookup: impl Fn(&str) -> Option<OsString>) -> Self {
        Self {
            run_id: lookup("GITHUB_RUN_ID"),
            run_attempt: lookup("GITHUB_RUN_ATTEMPT"),
            tmpdir: lookup("TMPDIR"),
            pid: std::process::id(),
            wall: wall_seconds,
        }
    }
}

/// The seconds since the Unix epoch, truncated toward zero.
pub fn wall_seconds() -> i64 {
    seconds_since_epoch(SystemTime::now())
}

pub(super) fn seconds_since_epoch(time: SystemTime) -> i64 {
    let whole = |seconds: u64| i64::try_from(seconds).unwrap_or(i64::MAX);
    match time.duration_since(UNIX_EPOCH) {
        Ok(since) => whole(since.as_secs()),
        Err(before) => -whole(before.duration().as_secs()),
    }
}

/// The lines that end a run: `line` for standard output, `record_line` for standard error where the
/// run wrote `guest.json`, and the exit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finished {
    pub exit: u8,
    pub line: Text,
    pub record_line: Option<Text>,
}

/// [`Run::open`] creates the run's directory and sets `dir`. `close` closes each file the run writes
/// or hashes and returns the error of `close(2)`.
#[derive(Debug)]
pub struct Run {
    args: Args,
    record: Record,
    dir: Option<PathBuf>,
    pub(super) close: fn(File) -> io::Result<()>,
}

impl Run {
    pub fn new(args: Args) -> Self {
        let record = Record::new(&args);
        Self {
            args,
            record,
            dir: None,
            close,
        }
    }

    pub fn record(&self) -> &Record {
        &self.record
    }

    pub fn record_mut(&mut self) -> &mut Record {
        &mut self.record
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// `open` uses a nonempty `GITHUB_RUN_ID` or falls back to `local-<seconds>-<pid>` from one
    /// reading of `wall`, and `GITHUB_RUN_ATTEMPT` as given, `1` where it is unset. `open` creates
    /// missing parent directories. Where `mkdir` reports that an entry stands at a name, `open` tries
    /// the next suffix. A symbolic link to nothing at `--artifacts` or above it makes `mkdir` report
    /// `AlreadyExists` for every candidate, so `open` calls `mkdir` for each suffix from `.2` up to
    /// `u64::MAX`, about 1.8e19 calls, before it rejects the path.
    ///
    /// # Errors
    ///
    /// `open` returns `Stop::rejected` if `mkdir` reports an error other than `AlreadyExists` or if
    /// the base name and every suffix from `.2` through `u64::MAX` are taken.
    pub fn open(&mut self, environment: &Environment) -> Result<(), Stop> {
        let run_id = match environment.run_id.as_ref().filter(|id| !id.is_empty()) {
            Some(id) => id.clone(),
            None => OsString::from(format!(
                "local-{}-{}",
                (environment.wall)(),
                environment.pid
            )),
        };
        let attempt = environment
            .run_attempt
            .clone()
            .unwrap_or_else(|| OsString::from("1"));
        let mut name = run_id.as_bytes().to_vec();
        name.push(b'-');
        name.extend_from_slice(attempt.as_bytes());
        name.extend_from_slice(b"-guest");
        let artifacts = self.args.artifacts.as_os_str().as_bytes();
        let base = paths::pure_os(&paths::join(artifacts, &name));
        let mut candidate = base.clone();
        let mut suffix: u64 = 1;
        loop {
            let path = PathBuf::from(OsString::from_vec(candidate));
            let refused = |error: &dyn std::fmt::Display| {
                Stop::rejected(text!("--artifacts refused ", path, ": ", error.to_string()))
            };
            match mkdir(&path, true, false) {
                Ok(()) => {
                    self.dir = Some(path);
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    let Some(next) = suffix.checked_add(1) else {
                        return Err(refused(&"every suffix is taken"));
                    };
                    suffix = next;
                    candidate = [&base[..], format!(".{suffix}").as_bytes()].concat();
                }
                Err(error) => return Err(refused(&error)),
            }
        }
        self.record.run = Some((Text::from_os(&run_id), Text::from_os(&attempt)));
        Ok(())
    }

    /// `guest` runs [`check`], hashes the three inputs, opens the run's directory, makes the private
    /// directory and its sparse `volume.raw`, and passes the words [`guest_argv`] returns to
    /// `supervise`. `remove` then runs once on the private directory whatever `supervise` returned,
    /// also where `supervise` panics, and `backing_removed` is `Some(true)` where `fs::metadata` of
    /// that directory then fails. A panic of `supervise` or of `remove` resumes behind that lookup,
    /// the one of `supervise` where both panic. A `Run` holds one attempt: a second call of `guest`
    /// writes into the same record and keeps `dir` until `open` sets it again.
    ///
    /// A soft `RLIMIT_FSIZE` below the backing's size ends the process by SIGXFSZ at the backing's
    /// `set_len` where SIGXFSZ keeps its default action; the caller ignores it or installs a handler
    /// such as [`crate::stream::catch_file_size_signal`] first. The caller keeps the SIGCHLD
    /// disposition as [`check`](fn@check) requires it and leaves `check` the sole waiter of the
    /// `<qemu> --version` child until `check` reaps it, since the cleanup kills and waits by the
    /// child's id.
    ///
    /// # Errors
    ///
    /// `guest` returns the error from the first step that fails. If `supervise` returns an outcome
    /// and `fs::metadata` succeeds after `remove`, `guest` rejects the kept backing. `guest`
    /// propagates a `supervise` error unchanged.
    pub fn guest(
        &mut self,
        environment: &Environment,
        supervise: impl FnOnce(&mut Run, &[OsString]) -> Result<Outcome, Ended>,
        remove: impl FnOnce(&Path),
    ) -> Result<Outcome, Ended> {
        let Checked {
            version,
            backing_bytes: bytes,
        } = check(&self.args)?;
        let inputs = self.inputs().map_err(|error| Stop::resource(&error))?;
        self.record.inputs = Some(inputs);
        self.record.qemu_version = Some(version);
        self.open(environment)?;
        let private = private(environment)?;
        let backing = private.join("volume.raw");
        self.record.backing = Some((Text::from_os(backing.as_os_str()), bytes));
        let supervised = panic::catch_unwind(AssertUnwindSafe(|| -> Result<Outcome, Ended> {
            let file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&backing)
                .map_err(|error| Stop::resource(&error))?;
            let sized = file.set_len(bytes);
            sized
                .and_then(|()| (self.close)(file))
                .map_err(|error| Stop::resource(&error))?;
            let argv = guest_argv(&self.args, &backing);
            self.record.argv = Some(argv.iter().map(|word| Text::from_os(word)).collect());
            supervise(self, &argv)
        }));
        let removal = panic::catch_unwind(AssertUnwindSafe(|| remove(&private)));
        let removed = fs::metadata(&private).is_err();
        self.record.backing_removed = Some(removed);
        let outcome = match (supervised, removal) {
            (Err(panicked), removal) => {
                // A payload whose drop panics would abort the process while the supervision's
                // panic unwinds, so `guest` forgets the removal's panic payload.
                if let Err(payload) = removal {
                    std::mem::forget(payload);
                }
                panic::resume_unwind(panicked)
            }
            (Ok(_), Err(panicked)) => panic::resume_unwind(panicked),
            (Ok(outcome), Ok(())) => outcome?,
        };
        if !removed {
            return Err(Stop::rejected(text!("the host kept the backing under ", private)).into());
        }
        Ok(outcome)
    }

    /// `inputs` opens `--qemu`, the kernel and the initrd in that order, each once, and hashes each
    /// opened file through its descriptor once [`regular`] admits it.
    pub(super) fn inputs(&self) -> io::Result<Vec<Input>> {
        let named = [
            ("qemu", &self.args.qemu),
            ("kernel", &self.args.kernel),
            ("initrd", &self.args.initrd),
        ];
        let mut inputs = Vec::new();
        for (name, path) in named {
            let absolute = abspath(path)?;
            let file = File::open(path)?;
            let digest = regular(&file).and_then(|()| sha256(&file));
            let digest = digest.and_then(|digest| (self.close)(file).map(|()| digest))?;
            inputs.push(Input {
                name,
                path: Text::from_os(absolute.as_os_str()),
                sha256: digest,
            });
        }
        Ok(inputs)
    }

    /// `finish` writes `guest.json` into a directory [`Run::open`] made, by an exclusive create, as
    /// `json.dumps(record, indent=2, sort_keys=True)` and a line feed.
    ///
    /// A soft `RLIMIT_FSIZE` below the record's size ends the process by SIGXFSZ at the write where
    /// SIGXFSZ keeps its default action; the caller ignores it or installs a handler such as
    /// [`crate::stream::catch_file_size_signal`] first, and the write then fails with `EFBIG`.
    ///
    /// # Errors
    ///
    /// `finish` returns [`RunFault::Record`] if creating, writing or closing `guest.json` fails, and
    /// [`RunFault::Memory`] if the reservation for its text fails.
    pub fn finish(&mut self, outcome: Outcome, reason: Option<Text>) -> Result<Finished, RunFault> {
        self.record.ending = Some((outcome, reason.clone()));
        let record_line = match &self.dir {
            None => None,
            Some(dir) => {
                let path = dir.join("guest.json");
                let text = json::try_indented_by_nonfinite(&self.record.value(), 2)
                    .map_err(RunFault::Memory)?;
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .and_then(|mut file| {
                        let wrote = file
                            .write_all(text.as_bytes())
                            .and_then(|()| file.write_all(b"\n"));
                        wrote.and_then(|()| (self.close)(file))
                    })
                    .map_err(|error| RunFault::Record(path.clone(), error))?;
                Some(text!("record: ", path))
            }
        };
        let mut line = Text::from(outcome.words());
        if let Some(reason) = reason {
            line.push_str(": ");
            line.push_text(&reason);
        }
        Ok(Finished {
            exit: outcome.exit(),
            line,
            record_line,
        })
    }
}

/// The [`Run::guest`] removal a command passes: it removes the tree at `path` and ignores every error
/// of the removal. A symbolic link at `path` stays, so [`Run::guest`] judges the directory it names.
pub fn remove_tree(path: &Path) {
    if path.is_symlink() {
        return;
    }
    let _ = fs::remove_dir_all(path);
}

/// `regular` refuses a directory with `EISDIR` and every other entry that is no regular file with an
/// `InvalidInput` error.
fn regular(file: &File) -> io::Result<()> {
    let kind = file.metadata()?.file_type();
    if kind.is_file() {
        Ok(())
    } else if kind.is_dir() {
        Err(io::Error::from_raw_os_error(libc::EISDIR))
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the opened file is no regular file",
        ))
    }
}

pub(super) fn parent_named(tmpdir: Option<&OsStr>) -> &OsStr {
    tmpdir
        .filter(|dir| !dir.is_empty())
        .unwrap_or(OsStr::new("/tmp"))
}

/// `private` returns `Stop::rejected` before it makes the directory where [`exposed`] gives a reason
/// to refuse the parent.
fn private(environment: &Environment) -> Result<PathBuf, Stop> {
    let named = parent_named(environment.tmpdir.as_deref());
    let parent = abspath(Path::new(named)).map_err(|error| Stop::resource(&error))?;
    let judged = fs::metadata(&parent)
        .map_err(|error| error.to_string())
        .and_then(|status| {
            exposed(&status, effective_user()).map_or(Ok(()), |reason| Err(reason.to_owned()))
        });
    if let Err(reason) = judged {
        return Err(Stop::rejected(text!(
            "the private directory cannot be made under ",
            parent,
            ": ",
            reason
        )));
    }
    make_temp_dir("guest-binder-", &parent).map_err(|error| Stop::resource(&error))
}

pub(super) fn abspath(path: &Path) -> io::Result<PathBuf> {
    let named = path.as_os_str().as_bytes();
    let joined = if named.starts_with(b"/") {
        named.to_vec()
    } else {
        paths::join(std::env::current_dir()?.as_os_str().as_bytes(), named)
    };
    Ok(PathBuf::from(OsString::from_vec(paths::normalize(&joined))))
}

fn mkdir(path: &Path, parents: bool, exist_ok: bool) -> io::Result<()> {
    let Err(error) = fs::create_dir(path) else {
        return Ok(());
    };
    if error.kind() == io::ErrorKind::NotFound {
        let parent = paths::parent_os(path.as_os_str().as_bytes());
        if !parents || parent == path.as_os_str().as_bytes() {
            return Err(error);
        }
        mkdir(&PathBuf::from(OsString::from_vec(parent)), true, true)?;
        return mkdir(path, false, exist_ok);
    }
    if exist_ok && is_dir(path)? {
        Ok(())
    } else {
        Err(error)
    }
}

fn is_dir(path: &Path) -> io::Result<bool> {
    match fs::metadata(path) {
        Ok(status) => Ok(status.is_dir()),
        Err(error) if crate::ownership::ignored(&error) => Ok(false),
        Err(error) => Err(error),
    }
}
