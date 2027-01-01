use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use super::constants::FILE_LIMIT;
use super::evidence::read_evidence;
use super::judge::{encode, judge, parse_input};
use super::package::FleetBounds;
use super::read::{ReadError, read_file};
use super::refusal::{Refusal, said};
use crate::host_stop::{Files, Links, RecordFiles, Unput, put, within};
use crate::json::Value;
use crate::plants::files::strerror;
use crate::python::hex;
use crate::text::Text;
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileId {
    device: libc::dev_t,
    inode: libc::ino_t,
}

impl FileId {
    /// The numbers `fstat` reports for the file open on `file`.
    ///
    /// # Errors
    ///
    /// `of` returns the error of the read.
    pub fn of(file: &File) -> io::Result<Self> {
        file_id(file, c"", libc::AT_EMPTY_PATH)
    }

    /// `standing` reads the entry at `to` once and compares its numbers with `self`, which the
    /// caller read from the open descriptor of the file it wrote. `directory` anchors a relative
    /// `to`. The lookup follows symbolic links in intermediate components and reads the final entry
    /// itself, so a caller passes one normal component. The numbers identify the created file on a
    /// local file system while a name or a descriptor holds it.
    ///
    /// # Errors
    ///
    /// `standing` returns an error if `to` contains a NUL byte or if the read fails with an error
    /// other than `ENOENT`. `ENOENT` yields `Standing::Absent`. A caller reads an error as an unknown
    /// outcome of the link and reports that the file may stand at the name.
    pub fn standing(self, directory: &File, to: &OsStr) -> io::Result<Standing> {
        let name = CString::new(to.as_bytes())?;
        match file_id(directory, &name, libc::AT_SYMLINK_NOFOLLOW) {
            Ok(stands) if stands == self => Ok(Standing::Linked),
            Ok(_) => Ok(Standing::Other),
            Err(error) if error.raw_os_error() == Some(libc::ENOENT) => Ok(Standing::Absent),
            Err(error) => Err(error),
        }
    }
}

/// `Standing` classifies the entry at a name after a link of a created file to that name returns an
/// error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// The entry at the name has the device and inode numbers of the created file.
    Linked,
    Absent,
    /// The writer preserves the entry at the name when its device or inode number differs from the
    /// created file's. A symbolic link there is read as itself, so one that resolves to the created
    /// file is `Other`.
    Other,
}

/// `link_outcome` reads what a link of the file open on `held` to `name` in `directory` left,
/// given that the link returned an error. It takes `created`, the caller's read of the file's
/// identity through [`Files::file_id`], and looks once at `name`. `Ok(Standing::Linked)` means the
/// name holds the file. Where the name reads absent or as another file, `link_outcome` removes
/// `own`, the one other name the writer itself gave the file in `directory` (`None` for an unnamed
/// file), and then reads the file's link count. `Ok(Standing::Absent)` and `Ok(Standing::Other)`
/// mean the name reads so and the count is 0: no entry holds the file. The removal comes first so
/// that the count holds no link for `own`. Linux refuses a new link to a file that had a name and
/// whose count is 0; an unnamed file that no link has named can still take its first name.
///
/// # Errors
///
/// `link_outcome` returns the error of a failed identity read, look or count read. For an `own`
/// that is not one plain component, for a removal of `own` that fails with an error other than
/// `ENOENT`, and for a link count above 0 beside a name that reads absent or as another file, it
/// returns an error whose text states the failed removal or both readings. A caller reports each
/// error as a link of unknown outcome.
pub fn link_outcome(
    files: &impl Files,
    directory: &File,
    held: &File,
    created: io::Result<FileId>,
    name: &OsStr,
    own: Option<&OsStr>,
) -> io::Result<Standing> {
    let created = created?;
    let standing = files.standing(directory, created, name)?;
    let reads = match standing {
        Standing::Linked => return Ok(standing),
        Standing::Absent => "absent",
        Standing::Other => "another file",
    };
    if let Some(own) = own {
        let removed = if crate::paths::single(own) {
            files.unlink(directory, own)
        } else {
            Err(io::Error::other("it is not one path component"))
        };
        if let Err(kept) = removed
            && kept.raw_os_error() != Some(libc::ENOENT)
        {
            return Err(io::Error::other(Undecided::Kept(reads, kept)));
        }
    }
    let count = files.link_count(held)?;
    if count > 0 {
        return Err(io::Error::other(Undecided::Counted(reads, count)));
    }
    Ok(standing)
}

/// When `own` is not one plain component or its removal fails with an error other than `ENOENT`,
/// [`link_outcome`] wraps how the name reads and the error in `Kept`. For a link count above 0,
/// it wraps how the name reads and the count in `Counted`. The text of either is its clause in
/// the sentence of a file that may stand.
#[derive(Debug)]
enum Undecided {
    Kept(&'static str, io::Error),
    Counted(&'static str, u64),
}

impl std::fmt::Display for Undecided {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Kept(reads, error) => write!(
                formatter,
                "its name reads as {reads} while the written file's temporary name cannot be \
                 removed ({})",
                strerror(error)
            ),
            Self::Counted(reads, count) => write!(
                formatter,
                "its name reads as {reads} while the written file's link count is {count}"
            ),
        }
    }
}

impl std::error::Error for Undecided {}

/// `unknown_outcome` returns the clause for `look` in the sentence of a file that may stand.
/// `look` is the error that leaves a link's outcome unknown: an error of [`link_outcome`], or of
/// the step that keeps the written file open for it. A failed removal and a name beside a link
/// count above 0 give their own words. Every other error gives `its name cannot be compared with
/// the file <wrote> (<error>)`, where `wrote` is the relative clause that names the writer, such
/// as `the judge wrote`.
pub fn unknown_outcome(look: &io::Error, wrote: &str) -> String {
    match look
        .get_ref()
        .and_then(|cause| cause.downcast_ref::<Undecided>())
    {
        Some(undecided) => undecided.to_string(),
        None => format!(
            "its name cannot be compared with the file {wrote} ({})",
            strerror(look)
        ),
    }
}

/// `AT_SYMLINK_NOFOLLOW` selects the final entry itself, including a symlink. With an empty `name`,
/// `AT_EMPTY_PATH` selects the file open at `at`.
fn file_id(at: &File, name: &CStr, flags: libc::c_int) -> io::Result<FileId> {
    let mut status = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `name` is a NUL-terminated string and `status` a writable `stat`, both live for the
    // call, and the borrow of `at` keeps its descriptor open across it; `fstatat` writes the whole
    // `stat` when it returns 0.
    let read = unsafe { libc::fstatat(at.as_raw_fd(), name.as_ptr(), status.as_mut_ptr(), flags) };
    if read != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fstatat` returned 0, so it initialized `status`.
    let status = unsafe { status.assume_init() };
    Ok(FileId {
        device: status.st_dev,
        inode: status.st_ino,
    })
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
    match files.lstat(&within(directory).join(name)) {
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
/// when [`put`] answers [`Unput::MayStand`].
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
    put(files, directory, name, data).map_err(|unput| unrecorded(shown, &unput))?;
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

fn unrecorded(shown: &Text, unput: &Unput) -> Unrecorded {
    let refused = |opening: Text, error| Refusal::new(said!(opening, ": ", strerror(error))).into();
    match unput {
        Unput::Undrawn(error) => {
            Unrecorded::fault(said!("no random name can be drawn: ", strerror(error)))
        }
        Unput::Unmade(error) => refused(said!("no file can be made beside ", shown), error),
        Unput::Unwritten(error) => refused(said!("the record cannot be written"), error),
        Unput::Taken => Refusal::new(said!(
            shown,
            " appeared while the judge wrote it; it is left as it stands"
        ))
        .into(),
        Unput::MayStand { link, look } => Unrecorded::may_stand(said!(
            shown,
            " may stand: the link to its name failed (",
            strerror(link),
            ") and ",
            unknown_outcome(look, "the judge wrote"),
            ", so the link's outcome is not known and it is no judged record"
        )),
    }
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
