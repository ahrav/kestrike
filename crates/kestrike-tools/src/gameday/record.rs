use std::ffi::{CString, OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use super::constants::FILE_LIMIT;
use super::evidence::read_evidence;
use super::judge::{encode, judge, parse_input};
use super::package::FleetBounds;
use super::read::{ReadError, read_file};
use super::refusal::{Refusal, said};
use crate::host_stop::{Disk, Files, Links};
use crate::json::Value;
use crate::plants::files::strerror;
use crate::python::hex;
use crate::text::Text;
use sha2::{Digest, Sha256};

/// `Standing` classifies the entry at a record's name after `link_name` returns an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// The record's name and the source name of the link identify the same inode on the same
    /// device.
    Linked,
    Absent,
    Other,
}

/// A test implements `RecordFiles` to fail or observe one step of a record's publication, and keeps
/// the system's call for every other step.
pub trait RecordFiles: Files {
    /// The file takes the mode the umask leaves of 0666, and an entry at `name` fails the call.
    fn create_new(&self, directory: &File, name: &OsStr) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o666)
            .open(entry(directory, name))
    }

    fn directory_path(&self, directory: &File) -> io::Result<PathBuf> {
        std::fs::read_link(descriptor_path(directory))
    }

    /// `link_name` preserves an existing entry at `to` and returns `EEXIST`.
    fn link_name(&self, directory: &File, from: &OsStr, to: &OsStr) -> io::Result<()> {
        std::fs::hard_link(entry(directory, from), entry(directory, to))
    }

    fn standing(&self, directory: &File, from: &OsStr, to: &OsStr) -> io::Result<Standing> {
        let Some(stands) = file_id(directory, to)? else {
            return Ok(Standing::Absent);
        };
        let own =
            file_id(directory, from)?.ok_or_else(|| io::Error::from_raw_os_error(libc::ENOENT))?;
        Ok(if stands == own {
            Standing::Linked
        } else {
            Standing::Other
        })
    }

    /// `close` returns errors from `close(2)` that dropping `file` discards.
    fn close(&self, file: File) -> io::Result<()> {
        crate::fixtures::close(file)
    }
}

impl RecordFiles for Disk {}

fn descriptor_path(directory: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()))
}

fn entry(directory: &File, name: &OsStr) -> PathBuf {
    descriptor_path(directory).join(name)
}

/// `file_id` returns `None` when `name` is absent. With `AT_SYMLINK_NOFOLLOW`, `fstatat` reads the
/// symbolic link's own metadata when the final component of `name` is a symlink. `fstatat` resolves
/// relative paths from `directory`.
fn file_id(directory: &File, name: &OsStr) -> io::Result<Option<(libc::dev_t, libc::ino_t)>> {
    let name = CString::new(name.as_bytes())?;
    let mut status = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `name` is a NUL-terminated string and `status` a writable `stat`, both live for the
    // call, and the borrow of `directory` keeps its descriptor open across it; `fstatat` writes the
    // whole `stat` when it returns 0.
    let read = unsafe {
        libc::fstatat(
            directory.as_raw_fd(),
            name.as_ptr(),
            status.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if read != 0 {
        let error = io::Error::last_os_error();
        return match error.raw_os_error() {
            Some(libc::ENOENT) => Ok(None),
            _ => Err(error),
        };
    }
    // SAFETY: `fstatat` returned 0, so it initialized `status`.
    let status = unsafe { status.assume_init() };
    Ok(Some((status.st_dev, status.st_ino)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unrecorded {
    message: Text,
    written: bool,
}

impl Unrecorded {
    pub fn fault(message: Text) -> Self {
        Self {
            message,
            written: false,
        }
    }

    fn may_stand(message: Text) -> Self {
        Self {
            message,
            written: true,
        }
    }

    pub fn written(&self) -> bool {
        self.written
    }

    /// The text that follows `gameday-judge: ` on the run's line.
    pub fn line(&self) -> Text {
        if self.written {
            self.message.clone()
        } else {
            said!(self.message, "; no record written")
        }
    }
}

impl From<Refusal> for Unrecorded {
    fn from(refusal: Refusal) -> Self {
        Self::fault(refusal.message().clone())
    }
}

#[derive(Debug)]
pub struct Target {
    directory: File,
    name: OsString,
    record: Text,
}

pub fn check_target(
    evidence: &OsStr,
    record: &OsStr,
    files: &impl RecordFiles,
) -> Result<Target, Unrecorded> {
    let shown = Text::from_os(record);
    let (head, name) = crate::paths::split(record.as_bytes());
    if matches!(name.as_slice(), b"" | b"." | b"..") {
        return Err(Refusal::new(said!(shown, " names no file")).into());
    }
    let head: &[u8] = if head.is_empty() { b"." } else { &head };
    let directory = files
        .open_directory(Path::new(OsStr::from_bytes(head)), Links::Follow)
        .map_err(|error| {
            Refusal::new(said!(
                "the directory of ",
                shown,
                " cannot be opened: ",
                strerror(&error)
            ))
        })?;
    let name = OsStr::from_bytes(&name).to_owned();
    match checked(&directory, evidence, &name, &shown, files) {
        Ok(()) => Ok(Target {
            directory,
            name,
            record: shown,
        }),
        Err(refused) => match files.close(directory) {
            Ok(()) => Err(refused),
            Err(error) => Err(Unrecorded::fault(said!(
                "the directory of ",
                shown,
                " cannot be closed: ",
                strerror(&error)
            ))),
        },
    }
}

fn checked(
    directory: &File,
    evidence: &OsStr,
    name: &OsStr,
    shown: &Text,
    files: &impl RecordFiles,
) -> Result<(), Unrecorded> {
    let parent = files.directory_path(directory).map_err(|error| {
        Unrecorded::fault(said!(
            "the path of the directory of ",
            shown,
            " cannot be read: ",
            strerror(&error)
        ))
    })?;
    let root = crate::paths::realpath(Path::new(evidence)).map_err(|error| {
        Unrecorded::fault(said!(
            "the evidence directory's path cannot be resolved: ",
            strerror(&error)
        ))
    })?;
    match inside(root.as_os_str().as_bytes(), parent.as_os_str().as_bytes()) {
        Some(false) => {}
        Some(true) => {
            return Err(Refusal::new(said!(shown, " lies inside the evidence directory")).into());
        }
        None => {
            return Err(Unrecorded::fault(said!(
                "the directory of ",
                shown,
                " has the relative path ",
                parent.as_path()
            )));
        }
    }
    match files.lstat(&entry(directory, name)) {
        Ok(_) => Err(Refusal::new(said!(
            shown,
            " exists: the judge writes a new file and replaces none"
        ))
        .into()),
        Err(error) if error.raw_os_error() == Some(libc::ENOENT) => Ok(()),
        Err(error) => Err(Unrecorded::fault(said!(
            shown,
            " cannot be inspected: ",
            strerror(&error)
        ))),
    }
}

fn inside(root: &[u8], parent: &[u8]) -> Option<bool> {
    if !parent.starts_with(b"/") {
        return None;
    }
    let parts = |path: &'_ [u8]| -> Vec<Vec<u8>> {
        path.split(|byte| *byte == b'/')
            .filter(|part| !part.is_empty() && *part != b".")
            .map(<[u8]>::to_vec)
            .collect()
    };
    let (roots, parents) = (parts(root), parts(parent));
    let shared = roots
        .iter()
        .zip(&parents)
        .take_while(|(a, b)| a == b)
        .count();
    let mut common = b"/".to_vec();
    common.extend(roots[..shared].join(&b'/'));
    Some(common == root)
}

/// On an error, `Unrecorded::written` is true where this run's entry may remain at the target's name:
/// after a directory sync error that leaves the durability of the entry's removal uncertain, and
/// when `link_name` and the subsequent `standing` check both return errors.
pub fn write_record(
    target: &Target,
    data: &[u8],
    files: &impl RecordFiles,
) -> Result<(), Unrecorded> {
    let Target {
        directory,
        name,
        record: shown,
    } = target;
    let temporary = temporary_name(name)?;
    let file = files.create_new(directory, &temporary).map_err(|error| {
        Refusal::new(said!(
            "no file can be made beside ",
            shown,
            ": ",
            strerror(&error)
        ))
    })?;
    let published = catch_unwind(AssertUnwindSafe(|| {
        publish(files, target, file, &temporary, data)
    }));
    let _ = files.unlink(directory, &temporary);
    published.unwrap_or_else(|payload| std::panic::resume_unwind(payload))?;
    let Err(first) = files.fsync_directory(directory) else {
        return Ok(());
    };
    let removed = files
        .unlink(directory, name)
        .and_then(|()| files.fsync_directory(directory));
    Err(match removed {
        Ok(()) => Refusal::new(said!(
            "the record's directory cannot be synced, so the record is removed: ",
            strerror(&first)
        ))
        .into(),
        Err(second) => Unrecorded::may_stand(said!(
            shown,
            " may stand: its directory cannot be synced (",
            strerror(&first),
            ") and its removal is not known to be durable (",
            strerror(&second),
            "), so it is no judged record"
        )),
    })
}

fn publish(
    files: &impl RecordFiles,
    target: &Target,
    file: File,
    temporary: &OsStr,
    data: &[u8],
) -> Result<(), Unrecorded> {
    let unwritten = |error: io::Error| -> Unrecorded {
        Refusal::new(said!("the record cannot be written: ", strerror(&error))).into()
    };
    let written = write_all(files, &file, data).and_then(|()| files.fsync(&file));
    let closed = files.close(file);
    closed.map_err(unwritten)?;
    written.map_err(unwritten)?;
    let Err(error) = files.link_name(&target.directory, temporary, &target.name) else {
        return Ok(());
    };
    // A hard link can create the entry at the record's name and still return an error. Matching
    // device and inode numbers establish that the record's name holds this run's file.
    let exists = error.raw_os_error() == Some(libc::EEXIST);
    match files.standing(&target.directory, temporary, &target.name) {
        Ok(Standing::Linked) => Ok(()),
        Ok(Standing::Absent) if !exists => Err(unwritten(error)),
        Ok(Standing::Absent | Standing::Other) => Err(Refusal::new(said!(
            target.record,
            " appeared while the judge wrote it; it is left as it stands"
        ))
        .into()),
        Err(look) => Err(Unrecorded::may_stand(said!(
            target.record,
            " may stand: the link to its name failed (",
            strerror(&error),
            ") and the two names cannot be compared (",
            strerror(&look),
            "), so the link's outcome is not known and it is no judged record"
        ))),
    }
}

fn write_all(files: &impl RecordFiles, file: &File, mut data: &[u8]) -> io::Result<()> {
    while !data.is_empty() {
        match files.write(file, data) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
            Ok(taken) => data = &data[taken..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn temporary_name(name: &OsStr) -> Result<OsString, Unrecorded> {
    let mut drawn = [0_u8; 8];
    File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut drawn))
        .map_err(|error| {
            Unrecorded::fault(said!("no random name can be drawn: ", strerror(&error)))
        })?;
    let mut temporary = OsString::from(".");
    temporary.push(name);
    temporary.push(format!(".{}", hex(&drawn)));
    Ok(temporary)
}

pub fn run(
    evidence: &OsStr,
    record: &OsStr,
    catalog: &Value,
    profiles: &Value,
    bounds: &FleetBounds,
    files: &impl RecordFiles,
) -> Result<u8, Unrecorded> {
    let target = check_target(evidence, record, files)?;
    let judged = judged(evidence, &target, catalog, profiles, bounds, files);
    let _ = files.close(target.directory);
    judged
}

fn judged(
    evidence: &OsStr,
    target: &Target,
    catalog: &Value,
    profiles: &Value,
    bounds: &FleetBounds,
    files: &impl RecordFiles,
) -> Result<u8, Unrecorded> {
    let evidence = read_evidence(Path::new(evidence), FILE_LIMIT, bounds)
        .map_err(|error| unread(error, "a file of the evidence"))?;
    let record = judge(&evidence, catalog, profiles)?;
    let data = encode(&record).map_err(|_| {
        Unrecorded::fault(said!(
            "the record holds a lone surrogate, which UTF-8 cannot encode"
        ))
    })?;
    write_record(target, &data, files)?;
    let held = matches!(&record, Value::Object(fields)
        if fields.get("verdict") == Some(&Value::String(Text::from("HELD"))));
    Ok(if held { 0 } else { 1 })
}

fn unread(error: ReadError, what: &str) -> Unrecorded {
    match error {
        ReadError::Refused(refusal) => refusal.into(),
        ReadError::Closed(reason) => Unrecorded::fault(said!(what, " cannot be closed: ", reason)),
        ReadError::Nul => Unrecorded::fault(said!(what, " has a path that holds a NUL byte")),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Command<'a> {
    pub evidence: &'a OsStr,
    pub record: &'a OsStr,
    pub catalog: &'a Path,
    pub profiles: &'a Path,
    pub identity: bool,
}

pub fn command(
    top: &Path,
    request: &Command<'_>,
    files: &impl RecordFiles,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let ran = catch_unwind(AssertUnwindSafe(|| steps(top, request, files, out)));
    let outcome = ran.unwrap_or_else(|payload| {
        let message = payload
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic with no message".to_owned());
        if let Err(second) = catch_unwind(AssertUnwindSafe(|| drop(payload))) {
            std::mem::forget(second);
        }
        Err(Unrecorded::fault(said!("panic: ", message)))
    });
    match outcome {
        Ok(code) => code,
        Err(unrecorded) => {
            let line = format!("gameday-judge: {}\n", unrecorded.line());
            let _ = err.write_all(line.as_bytes()).and_then(|()| err.flush());
            2
        }
    }
}

fn steps(
    top: &Path,
    request: &Command<'_>,
    files: &impl RecordFiles,
    out: &mut dyn Write,
) -> Result<u8, Unrecorded> {
    if request.identity {
        identity(out)?;
    }
    let catalog = input(request.catalog, "the game-day catalog")?;
    let profiles = input(request.profiles, "the fault-injection profiles")?;
    let bounds = FleetBounds::new(top, FILE_LIMIT)
        .ok_or_else(|| Unrecorded::fault(said!("the top level holds a NUL byte")))?;
    run(
        request.evidence,
        request.record,
        &catalog,
        &profiles,
        &bounds,
        files,
    )
}

fn input(path: &Path, what: &str) -> Result<Value, Unrecorded> {
    let data = read_file(path, None, &Text::from(what), FILE_LIMIT, false)
        .map_err(|error| unread(error, what))?;
    parse_input(&data, what)
        .map_err(|refusal| Unrecorded::fault(said!("Refusal: ", refusal.message())))
}

fn identity(out: &mut dyn Write) -> Result<(), Unrecorded> {
    let unread = |error: io::Error| {
        Unrecorded::fault(said!(
            "the running image cannot be read: ",
            strerror(&error)
        ))
    };
    let mut image = File::open("/proc/self/exe").map_err(unread)?;
    let mut hash = Sha256::new();
    let mut block = vec![0_u8; 1 << 16];
    loop {
        match image.read(&mut block) {
            Ok(0) => break,
            Ok(taken) => hash.update(&block[..taken]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(unread(error)),
        }
    }
    let line = format!("sha256 {}\n", hex(&hash.finalize()));
    out.write_all(line.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|error| Unrecorded::fault(said!("standard output: ", strerror(&error))))
}
