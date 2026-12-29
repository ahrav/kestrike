//! [`rerun`] runs the game-day judge on one evidence directory as a child through a caller-supplied
//! launcher and reads the child's exit status, the record it wrote, at most 73 bytes of its
//! standard output, and its standard error where a sentence of the result quotes it.
//!
//! [`rerun`] trusts the caller's `target` directory. It creates its scratch directory there
//! exclusively and sets the scratch and `build` directories to mode 0700 after creating each. Once the
//! scratch directory exists, [`rerun`] attempts to remove it before every return, and a failed removal
//! replaces the result with a fault. A signal that ends this process during the wait on the child
//! leaves the scratch directory in place. Each of the child's two output streams goes to a file that
//! [`rerun`] opens before the child starts: as an anonymous file of the scratch directory or, where
//! that open fails, as a file it creates exclusively under a fresh name there and unlinks. The
//! creation's name is gone when the child starts. A file system that renames an open file on unlink,
//! as an NFS client does, keeps the renamed entry in the scratch directory until the file's last
//! close. Beside such an entry, the scratch directory holds `build`, `catalog.json`, `profiles.json`
//! and what the child writes there.
//! [`ended`] reads the results of a child that has already ended.

use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus, Stdio};

use crate::environ::{self, Environ};
use crate::fixtures::{close, fits};
use crate::git;
use crate::hit_gate::{Form, Refusal, found_no_room, read_file};
use crate::json::{self, Object, Value};
use crate::measure::sha256::is_hex;
use crate::plants::files::strerror;
use crate::process::{SIGCHLD_IGNORED, refuse_ignored_sigchld};
use crate::python;
use crate::recovery_packages;
use crate::temp_dir::{TempDirError, fresh, make_temp_dir, random_letters};
use crate::text::{Text, text};
use crate::tools::gameday_judge;

const NO_EVIDENCE: &str = "the inputs entry names no evidence directory, so no rerun of the game-day \
                           judge confirms the record";
const IGNORED: &str = "SIGCHLD is ignored, so the game-day judge's exit status cannot be read and no \
                       rerun confirms the record";
const LOST: &str = "the game-day judge's exit status was lost, so no rerun confirms the record";
const UNCONFIRMED: &str = ", so no rerun of the game-day judge confirms the record";

const LEAD: &str = "gameday-judge: ";
const UNWRITTEN: &str = "; no record written";

const SCRATCH_PREFIX: &str = "readiness-rerun-";
/// `OUTPUT_PREFIX` keeps the name of an output file distinct from `build`, `catalog.json`,
/// `profiles.json` and `record.json`.
const OUTPUT_PREFIX: &[u8] = b"output-";
const RECORD_WHAT: &str = "the game-day judge's record";
/// `JUDGED_RECORD_LIMIT` exceeds every file size, so the rerun reads its own record whole: the
/// game-day judge that the rerun built from the checkout wrote the record into a directory of mode
/// 0700 that the rerun made.
const JUDGED_RECORD_LIMIT: u64 = u64::MAX;
/// The bytes [`rerun`] reads of the child's standard output: one more than the image line, which
/// is `sha256 `, 64 digits and a line feed. The 73rd byte shows output behind that line, which
/// gives no digest.
const PRINTED_MOST: usize = 73;

/// `rerun` runs the game-day judge on `evidence` under the parsed game-day `catalog`, null where the
/// catalog is absent, and the parsed fault-injection `profiles`. `Ok` holds one of three objects:
///
/// - `{missing}` where `evidence` is `None`, where [`Text::to_os`] returns `None` for it, where
///   `fs::symlink_metadata` returns an error for its path, or where SIGCHLD is ignored. `rerun`
///   returns it before it reads `command`, creates a directory or starts the child.
/// - `{missing, image_sha256}` where [`ended`] reads a refusal, a failure, an exit against the
///   record's verdict or a lost status. `image_sha256` is the digest the child printed, or null.
/// - `{record, identity, image_sha256}` where [`ended`] admits the child's record. `identity` holds
///   `seal_sha256`, `run_status` and `verdict`.
///
/// `rerun` tests the evidence path and passes it to the child as the bytes [`Text::to_os`] gives. It
/// resolves a relative `target` against the working directory, so the child receives absolute paths
/// of the scratch directory's entries.
///
/// The child is `command`, then `--fresh-build <scratch>/build`, the tool's name and its arguments
/// `--evidence`, `--record`, `--catalog`, `--profiles` and `--identity`, started through
/// [`git::spawned`] in `environ` less `BASH_ENV` and `SHELLOPTS`, with the null device as standard
/// input, in the caller's working directory. The one wait on that child has no deadline, so `rerun`
/// blocks for as long as the child runs.
///
/// # Errors
///
/// Behind the three `{missing}` returns, `rerun` returns a [`Refusal::fault`] if `command` is empty or
/// its first word is empty, and then if `target` is empty, has no absolute path or cannot be created;
/// if a scratch file or directory cannot be created, written, closed or set to its mode, or a scratch
/// file is longer than the soft `RLIMIT_FSIZE`; if an output file can neither be opened as an
/// anonymous file nor be created under a fresh name, or its name cannot be unlinked; if an output file
/// cannot be shared with the child; if a variable name holds `=` behind its first byte; if the child
/// fails to start; if the wait reports a stopped child or returns an error other than `ECHILD`; or if
/// an output file cannot be rewound or closed, or cannot be read where `rerun` reads it: at most
/// 73 bytes of standard output, one more than an image line holds, and standard error whole at
/// exit 2 and where the result names the exit and the last line. The read of standard output asks
/// nothing of the allocator. `rerun` returns [`Refusal::unfit`], which holds no sentence, where the
/// read of standard error finds no room in memory, or where the reader or the
/// parser of the record the child wrote at exit 0 or 1 returns that fault. Standard error of any
/// length stays unread where `rerun` admits the record or refuses its verdict against the exit.
///
/// A fault of the start, of the wait, of a rewind or of a read, and the marked fault of the
/// record, go ahead of a failed close of an output file. A failed close replaces the object of a
/// rerun that ended without such a fault. A symbolic link at the scratch directory's name, or a
/// failed removal of the scratch directory, replaces every earlier result, a fault included, with
/// a fault.
///
/// # Panics
///
/// Where the standard library starts the child by fork and exec, a failed exec under a SIGCHLD
/// disposition with `SA_NOCLDWAIT` panics inside `Command::spawn`; the unwind attempts to remove the
/// scratch directory and ignores a failed removal.
pub fn rerun(
    command: &[OsString],
    target: &Path,
    evidence: Option<&Text>,
    catalog: &Value,
    profiles: &Value,
    environ: &Environ,
) -> Result<Value, Refusal> {
    let Some(evidence) = evidence else {
        return Ok(missing(Text::from(NO_EVIDENCE)));
    };
    let found = evidence
        .to_os()
        .filter(|path| fs::symlink_metadata(path).is_ok());
    let Some(path) = found else {
        return Ok(missing(text!(
            "the evidence directory ",
            evidence.repr(),
            " is absent",
            UNCONFIRMED
        )));
    };
    let request = Request {
        command,
        target,
        evidence,
        path,
        catalog,
        profiles,
        environ,
        close: &close,
        unnamed: &unnamed,
    };
    reran(&request, refuse_ignored_sigchld())
}

/// `ended` interprets the result of [`rerun`]'s child and returns `Ok` of `{missing, image_sha256}`
/// or of `{record, identity, image_sha256}`. `code` is `python::returncode` of the status of a
/// child that exited or that a signal ended, or `None` where its status was lost; a stopped child
/// has no code.
/// `printed` and `said` are the child's standard output and standard
/// error, `written` is the path the child was given for its record, and `evidence` is the path a
/// `missing` sentence quotes.
///
/// - `None` gives `{missing, image_sha256: null}`.
/// - The image contains the digest when `printed` consists of `sha256 `, 64 lower-case hexadecimal
///   digits and a line feed, and the code is neither 126 nor 127; otherwise it is null.
/// - At code 2, and where it gives `missing` with the code and the last line, `ended` decodes `said`
///   as UTF-8, writes each byte outside a well-formed sequence as `\x` and two lower-case hexadecimal
///   digits, and drops one trailing line feed. A line starts at the start of that text and after each
///   line feed. A carriage return and U+2028 stay inside their line. `ended` leaves `said` undecoded
///   where it admits a record and where the code contradicts the record's verdict.
/// - At code 2 the refusal runs from the first line starting with `gameday-judge: ` to the end of the
///   text, or is the last line if no line starts with that prefix. `ended` strips the prefix and the
///   suffix `; no record written` when the refusal has both, and gives `missing` with the rest.
///   `ended` reads `said` in these two places alone.
/// - For a record from [`judged_record`], `ended` admits the record if code 0 accompanies the verdict
///   `HELD` or code 1 accompanies another verdict. It refuses mismatched code and verdict pairs.
/// - Every other code, and code 0 or 1 without such a record, gives `missing` with the code and the
///   last line.
///
/// # Errors
///
/// `ended` returns the marked fault ([`Refusal::unfit`]) as it came where, at code 0 or 1, the
/// reader or the parser of the record at `written` returns it for a failed reservation of memory.
/// Every other failure of that read or parse gives `missing` with the code and the last line, as
/// for a child that wrote no record. A failed close of the record is one of them, also over a read
/// that found no room: the reader returns the close's fault first.
pub fn ended(
    code: Option<i32>,
    printed: &[u8],
    said: &[u8],
    written: &Path,
    evidence: &Text,
) -> Result<Value, Refusal> {
    let Some(code) = code else {
        return Ok(with_image(Text::from(LOST), Value::Null));
    };
    concluded(code, image_line(printed), || Ok(said), written, evidence)
}

/// `concluded` is [`ended`] for a child that ended with `code`, where `image` is the digest of its
/// image line and `said` gives the child's standard error. `concluded` calls `said` once, and only
/// where a sentence quotes that text: at code 2, and where the result names the code and the last
/// line. It returns the fault of `said` and the marked fault of [`parsed`] as they came.
fn concluded<S: AsRef<[u8]>>(
    code: i32,
    image: Option<&str>,
    said: impl FnOnce() -> Result<S, Refusal>,
    written: &Path,
    evidence: &Text,
) -> Result<Value, Refusal> {
    // A launcher's exit 126 or 127 reports that the tool did not run, so `image` names no image of
    // the tool and the result holds null.
    let image = match image {
        Some(digits) if code != 126 && code != 127 => Value::String(Text::from(digits)),
        _ => Value::Null,
    };
    let decoded = || -> Result<String, Refusal> {
        let mut said = backslashed(said()?.as_ref());
        if said.ends_with('\n') {
            said.pop();
        }
        Ok(said)
    };
    if code == 2 {
        let said = decoded()?;
        // The refusal runs to the end of `said`: a name the judge quotes can hold a line feed.
        let whole = lead_at(&said).map_or(last_line(&said), |at| &said[at..]);
        let refused = whole
            .strip_prefix(LEAD)
            .and_then(|rest| rest.strip_suffix(UNWRITTEN))
            .unwrap_or(whole);
        let sentence = text!(
            "the game-day judge refuses the evidence directory ",
            evidence.repr(),
            ": ",
            refused
        );
        return Ok(with_image(sentence, image));
    }
    if matches!(code, 0 | 1)
        && let Some(record) = parsed(written)?
        && let Some([seal, run_status, verdict]) = identity(&record)
    {
        if (code == 0) != (*verdict == "HELD") {
            let sentence = text!(
                "the game-day judge's exit ",
                code,
                " contradicts its record's verdict ",
                verdict.clone()
            );
            return Ok(with_image(sentence, image));
        }
        let mut named = Object::new();
        named.insert("seal_sha256", Value::String(seal.clone()));
        named.insert("run_status", Value::String(run_status.clone()));
        named.insert("verdict", Value::String(verdict.clone()));
        let mut result = Object::new();
        result.insert("record", record);
        result.insert("identity", Value::Object(named));
        result.insert("image_sha256", image);
        return Ok(Value::Object(result));
    }
    let said = decoded()?;
    let sentence = text!(
        "the game-day judge fails on the evidence directory ",
        evidence.repr(),
        ": exit ",
        code,
        ": ",
        last_line(&said)
    );
    Ok(with_image(sentence, image))
}

fn last_line(said: &str) -> &str {
    &said[said.rfind('\n').map_or(0, |at| at + 1)..]
}

/// `judged_record` reads the entire file at `path` and returns its record if it parses as a JSON
/// object whose `seal` is an object and whose `run_status`, `verdict` and `seal.sha256` are strings.
/// It returns `Ok(None)` if reading, parsing or shape validation fails, and checks the record's
/// shape alone.
///
/// # Errors
///
/// `judged_record` returns [`Refusal::unfit`] as it came where the reader or the parser of the
/// file returns it for a failed reservation of memory.
pub fn judged_record(path: &Path) -> Result<Option<Value>, Refusal> {
    Ok(parsed(path)?.filter(|record| identity(record).is_some()))
}

/// `parsed` returns the JSON value of the whole file at `path`, and `Ok(None)` where the file fails
/// to read or to parse. A fault of [`Refusal::unfit`] from either step goes on as it came: a record
/// that finds no room is not a record the judge failed to write.
fn parsed(path: &Path) -> Result<Option<Value>, Refusal> {
    let what = Text::from(RECORD_WHAT);
    let read = read_file(path, Form::Text, &what, Some(JUDGED_RECORD_LIMIT));
    match read.and_then(|bytes| recovery_packages::parse(&bytes, &what)) {
        Ok(record) => Ok(Some(record)),
        Err(refusal) if refusal.is_unfit() => Err(refusal),
        Err(_) => Ok(None),
    }
}

/// `identity` returns `seal.sha256`, `run_status` and `verdict` of `record` where each is a string and
/// `record` and its `seal` are objects.
fn identity(record: &Value) -> Option<[&Text; 3]> {
    let Value::Object(members) = record else {
        return None;
    };
    let Some(Value::Object(seal)) = members.get("seal") else {
        return None;
    };
    fn text(member: Option<&Value>) -> Option<&Text> {
        match member {
            Some(Value::String(text)) => Some(text),
            _ => None,
        }
    }
    Some([
        text(seal.get("sha256"))?,
        text(members.get("run_status"))?,
        text(members.get("verdict"))?,
    ])
}

struct Request<'a> {
    command: &'a [OsString],
    target: &'a Path,
    evidence: &'a Text,
    path: OsString,
    catalog: &'a Value,
    profiles: &'a Value,
    environ: &'a Environ,
    /// `dumped` calls the callback once for each scratch file it opens, and `inside` calls it once
    /// for each output file after `started` returns; [`rerun`] passes [`close`].
    close: &'a dyn Fn(File) -> io::Result<()>,
    /// [`capture`] calls the callback once for each output file, as the first open of that file;
    /// [`rerun`] passes [`unnamed`].
    unnamed: &'a dyn Fn(&Path) -> io::Result<File>,
}

/// `reran` takes one reading of SIGCHLD's disposition, made before any directory or child. Only the
/// sentence [`SIGCHLD_IGNORED`] stops the rerun; every other reading lets it go on.
fn reran(request: &Request<'_>, reading: Result<(), String>) -> Result<Value, Refusal> {
    if reading.is_err_and(|sentence| sentence == SIGCHLD_IGNORED) {
        return Ok(missing(Text::from(IGNORED)));
    }
    let launcher = request.command.split_first();
    let Some((program, words)) = launcher.filter(|(program, _)| !program.is_empty()) else {
        return Err(Refusal::fault(Text::from(
            "the launcher's words are empty, so the game-day judge cannot start",
        )));
    };
    if request.target.as_os_str().is_empty() {
        return Err(Refusal::fault(Text::from(
            "the directory '' is an empty path and holds no scratch directory",
        )));
    }
    let target = std::path::absolute(request.target).map_err(|error| {
        failed(
            "the directory ",
            request.target,
            " has no absolute path: ",
            &error,
        )
    })?;
    fs::create_dir_all(&target)
        .map_err(|error| failed("the directory ", &target, " cannot be made: ", &error))?;
    let scratch = make_temp_dir(SCRATCH_PREFIX, &target).map_err(|error| match error {
        TempDirError::Create(error) => failed(
            "the directory ",
            error.path(),
            " cannot be made: ",
            error.error(),
        ),
        TempDirError::Random(error) => Refusal::fault(text!(
            "the rerun's scratch directory cannot be made: ",
            strerror(&error)
        )),
        TempDirError::Exhausted => Refusal::fault(Text::from(
            "the rerun's scratch directory cannot be made: no usable temporary directory name found",
        )),
    })?;
    let result = guarded(&scratch, || inside(request, program, words, &scratch));
    match removed(&scratch) {
        Ok(()) => result,
        Err(error) => Err(failed(
            "the directory ",
            &scratch,
            " cannot be removed: ",
            &error,
        )),
    }
}

/// `guarded` arms an [`Unwound`] for `scratch` before calling `body`. If `body` unwinds, [`Unwound`]
/// attempts to remove `scratch`; if `body` returns, `guarded` disarms it and leaves `scratch` to the
/// checked removal in [`reran`].
fn guarded<T>(scratch: &Path, body: impl FnOnce() -> T) -> T {
    let mut unwound = Unwound {
        scratch,
        armed: true,
    };
    let value = body();
    unwound.armed = false;
    value
}

/// `Unwound` attempts to remove `scratch` on drop while `armed` holds, and ignores cleanup errors.
struct Unwound<'a> {
    scratch: &'a Path,
    armed: bool,
}

impl Drop for Unwound<'_> {
    fn drop(&mut self) {
        if self.armed {
            let _ = removed(self.scratch);
        }
    }
}

/// `removed` refuses a symbolic link at `scratch`: `fs::remove_dir_all` unlinks such a link and
/// reports success while the directory it names stands.
fn removed(scratch: &Path) -> io::Result<()> {
    if fs::symlink_metadata(scratch)?.file_type().is_symlink() {
        return Err(io::Error::other("a symbolic link stands at its name"));
    }
    fs::remove_dir_all(scratch)
}

fn inside(
    request: &Request<'_>,
    program: &OsStr,
    words: &[OsString],
    scratch: &Path,
) -> Result<Value, Refusal> {
    owner_only(scratch)?;
    let build = scratch.join("build");
    fs::create_dir(&build)
        .map_err(|error| failed("the directory ", &build, " cannot be made: ", &error))?;
    owner_only(&build)?;
    let catalog = dumped(scratch.join("catalog.json"), request.catalog, request.close)?;
    let profiles = dumped(
        scratch.join("profiles.json"),
        request.profiles,
        request.close,
    )?;
    let paths = Paths {
        build,
        catalog,
        profiles,
        record: scratch.join("record.json"),
    };
    let out = capture(scratch, request.unnamed)?;
    let err = capture(scratch, request.unnamed)?;
    let ran = started(request, program, words, &paths, &out, &err);
    let out_closed = (request.close)(out);
    let (result, err_closed, reader_closed) = match ran {
        Ok(Ran::Ended {
            code: code @ (0 | 1),
            image,
        }) => {
            // The record is read behind the checked close of both output files, and the sentence
            // for a child that wrote no record still quotes standard error. `reader` is a second
            // descriptor of that file, taken ahead of the file's checked close and closed behind
            // the conclusion, which reads through it only for that sentence.
            let reader = err.try_clone();
            let err_closed = (request.close)(err);
            let said = || match &reader {
                Ok(reader) => read_all(reader),
                Err(error) => Err(unread(error)),
            };
            let value = concluded(
                code,
                image.as_deref(),
                said,
                &paths.record,
                request.evidence,
            );
            (value, err_closed, reader.map_or(Ok(()), close))
        }
        Ok(Ran::Ended { code, image }) => {
            let said = || read_all(&err);
            let value = concluded(
                code,
                image.as_deref(),
                said,
                &paths.record,
                request.evidence,
            );
            (value, (request.close)(err), Ok(()))
        }
        Ok(Ran::Lost) => {
            let value = ended(None, &[], &[], &paths.record, request.evidence);
            (value, (request.close)(err), Ok(()))
        }
        Err(fault) => (Err(fault), (request.close)(err), Ok(())),
    };
    let value = result?;
    out_closed
        .and(err_closed)
        .and(reader_closed)
        .map_err(|error| {
            Refusal::fault(text!(
                "an output file of the game-day judge cannot be closed: ",
                strerror(&error)
            ))
        })?;
    Ok(value)
}

struct Paths {
    build: PathBuf,
    catalog: PathBuf,
    profiles: PathBuf,
    record: PathBuf,
}

enum Ran {
    Lost,
    Ended { code: i32, image: Option<String> },
}

fn started(
    request: &Request<'_>,
    program: &OsStr,
    words: &[OsString],
    paths: &Paths,
    out: &File,
    err: &File,
) -> Result<Ran, Refusal> {
    let mut given = request.environ.clone();
    // Under `bash`, a launcher sources the file `BASH_ENV` names and `SHELLOPTS` can trace its
    // commands onto standard error, where `ended` reads the refusal.
    environ::remove(&mut given, "BASH_ENV");
    environ::remove(&mut given, "SHELLOPTS");
    environ::check(&given).map_err(|error| cannot_start(&error.to_string()))?;
    let mut unshared = None;
    // Each command holds a descriptor of each output file and is dropped inside the start, so the
    // two checked closes in `inside` are the last of standard output's file in this process, and
    // of standard error's file but for the reader that `inside` holds across the second of them
    // at exit 0 or 1.
    let spawned = git::spawned(&given, program, |judge| {
        let files = cloned(out).and_then(|stdout| Ok((stdout, cloned(err)?)));
        let (stdout, stderr) = files.map_err(|refusal| {
            unshared = Some(refusal);
            io::Error::other("an output file cannot be shared")
        })?;
        judge
            .args(words)
            .arg("--fresh-build")
            .arg(&paths.build)
            .arg(gameday_judge::NAME)
            .arg(joined("--evidence=", &request.path))
            .arg(joined("--record=", paths.record.as_os_str()))
            .arg(joined("--catalog=", paths.catalog.as_os_str()))
            .arg(joined("--profiles=", paths.profiles.as_os_str()))
            .arg("--identity")
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr);
        Ok(())
    });
    if let Some(refusal) = unshared {
        return Err(refusal);
    }
    let mut child = spawned.map_err(|error| cannot_start(&strerror(&error)))?;
    let status = waited(child.wait());
    reaped(&mut child, status, out, err)
}

fn cannot_start(reason: &str) -> Refusal {
    Refusal::fault(text!("the game-day judge cannot start: ", reason))
}

fn reaped(child: &mut Child, status: Waited, out: &File, err: &File) -> Result<Ran, Refusal> {
    let code = match status {
        Waited::Code(code) => code,
        Waited::Lost => return Ok(Ran::Lost),
        Waited::Stopped(signal) => {
            return Err(Refusal::fault(text!(
                "the game-day judge stopped on signal ",
                signal,
                " and has not ended"
            )));
        }
        Waited::Failed(error) => return Err(killed(child, &error)),
    };
    rewound(out)?;
    rewound(err)?;
    let (bytes, held) = printed(out)?;
    let image = image_line(&bytes[..held]).map(str::to_owned);
    Ok(Ran::Ended { code, image })
}

/// `printed` reads at most [`PRINTED_MOST`] bytes of `out` from its offset into an array and
/// returns the array with the count of bytes read. It asks nothing of the allocator.
fn printed(mut out: &File) -> Result<([u8; PRINTED_MOST], usize), Refusal> {
    let mut bytes = [0; PRINTED_MOST];
    let mut held = 0;
    while held < PRINTED_MOST {
        match out.read(&mut bytes[held..]) {
            Ok(0) => break,
            Ok(count) => held += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(unread(&error)),
        }
    }
    Ok((bytes, held))
}

enum Waited {
    Code(i32),
    Lost,
    Stopped(i32),
    Failed(io::Error),
}

/// `waited` maps `ECHILD` to `Waited::Lost`: the kernel can discard the child's exit status, as it
/// does under a SIGCHLD with `SA_NOCLDWAIT`. A status of a stopped child is `Waited::Stopped` with the
/// signal's number, since such a child has no exit code.
fn waited(result: io::Result<ExitStatus>) -> Waited {
    match result {
        Ok(status) => match status.stopped_signal() {
            Some(signal) => Waited::Stopped(signal),
            None => Waited::Code(python::returncode(status)),
        },
        Err(error) if error.raw_os_error() == Some(libc::ECHILD) => Waited::Lost,
        Err(error) => Waited::Failed(error),
    }
}

fn killed(child: &mut Child, error: &io::Error) -> Refusal {
    let mut sentence = text!("the wait for the game-day judge failed: ", strerror(error));
    if let Err(error) = child.kill() {
        sentence.push_str(&format!("; the kill failed: {}", strerror(&error)));
    }
    if let Err(error) = child.wait() {
        sentence.push_str(&format!(
            "; the wait behind the kill failed: {}",
            strerror(&error)
        ));
    }
    Refusal::fault(sentence)
}

fn missing(sentence: Text) -> Value {
    let mut result = Object::new();
    result.insert("missing", Value::String(sentence));
    Value::Object(result)
}

fn with_image(sentence: Text, image: Value) -> Value {
    let mut result = Object::new();
    result.insert("missing", Value::String(sentence));
    result.insert("image_sha256", image);
    Value::Object(result)
}

fn image_line(printed: &[u8]) -> Option<&str> {
    let digits = printed.strip_prefix(b"sha256 ")?.strip_suffix(b"\n")?;
    if digits.len() != 64 {
        return None;
    }
    let digits = std::str::from_utf8(digits).ok()?;
    is_hex(digits).then_some(digits)
}

fn backslashed(bytes: &[u8]) -> String {
    let mut decoded = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        decoded.push_str(chunk.valid());
        for byte in chunk.invalid() {
            let _ = write!(decoded, "\\x{byte:02x}");
        }
    }
    decoded
}

fn lead_at(said: &str) -> Option<usize> {
    if said.starts_with(LEAD) {
        return Some(0);
    }
    said.match_indices('\n')
        .map(|(at, _)| at + 1)
        .find(|&at| said[at..].starts_with(LEAD))
}

/// `owner_only` sets mode 0700 on a directory just made, whatever the umask took from its mode.
fn owner_only(path: &Path) -> Result<(), Refusal> {
    fs::set_permissions(path, Permissions::from_mode(0o700))
        .map_err(|error| failed("the directory ", path, " cannot take mode 0700: ", &error))
}

fn dumped(
    path: PathBuf,
    value: &Value,
    close: &dyn Fn(File) -> io::Result<()>,
) -> Result<PathBuf, Refusal> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .and_then(|mut file| {
            let line = json::line(value);
            // `fits` returns `EFBIG` for a line past the soft `RLIMIT_FSIZE`, whose write would
            // raise SIGXFSZ.
            let written = fits(line.len()).and_then(|()| file.write_all(line.as_bytes()));
            written.and(close(file))
        })
        .map_err(|error| failed("the file ", &path, " cannot be written: ", &error))?;
    Ok(path)
}

/// `unnamed` opens an anonymous file in `scratch` with requested mode 0600; the filesystem reclaims it
/// when its last descriptor closes. `O_EXCL` makes the kernel refuse a later `linkat` of the file.
fn unnamed(scratch: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_TMPFILE | libc::O_EXCL)
        .open(scratch)
}

/// `capture` returns a file for one output stream of the child. The file comes from `first(scratch)`
/// on success; [`rerun`]'s `first` is [`unnamed`], whose file is anonymous. `capture` makes its
/// second attempt on any error of `first`, because the error number of an unsupported anonymous open
/// varies by kernel and file system: it drops that error and returns the result of [`unlinked`],
/// which creates the file under a fresh name in `scratch` and unlinks that name before it returns
/// the file. A fault of the second attempt holds the second attempt's error.
fn capture(scratch: &Path, first: &dyn Fn(&Path) -> io::Result<File>) -> Result<File, Refusal> {
    match first(scratch) {
        Ok(file) => Ok(file),
        Err(_) => unlinked(scratch, random_letters, |path| fs::remove_file(path)),
    }
}

/// `unlinked` creates a file in `scratch` under `output-` and eight letters that `letters` draws, with
/// `O_CREAT`, `O_EXCL` and `O_NOFOLLOW` and requested mode 0600, and draws a new name while one is
/// taken, so every successful open creates a new entry. It returns the creating descriptor once
/// `unlink` has returned success for the name. `unlinked` relies on that result alone: where `unlink`
/// removes the file's one name, the filesystem reclaims the file when its last descriptor closes, and
/// where the file system renames an open file on unlink, the renamed entry stays in `scratch` until
/// that close.
///
/// # Errors
///
/// `unlinked` returns a [`Refusal::fault`] with the error of a failed draw or of a creation that fails
/// with another error than a taken name, and one if 10,000 names are all taken. If `unlink` fails,
/// `unlinked` returns a fault with that error and closes the descriptor as it returns; the entry stays
/// in `scratch`.
fn unlinked(
    scratch: &Path,
    letters: impl FnMut(&mut [u8]) -> io::Result<()>,
    unlink: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<File, Refusal> {
    let create = |path: &Path| {
        OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
    };
    let unmade =
        |error: &io::Error| failed("an output file in ", scratch, " cannot be made: ", error);
    let (path, file) =
        fresh(OUTPUT_PREFIX, scratch, letters, create).map_err(|error| match error {
            TempDirError::Create(error) => unmade(error.error()),
            TempDirError::Random(error) => unmade(&error),
            TempDirError::Exhausted => {
                unmade(&io::Error::other("no usable temporary file name found"))
            }
        })?;
    unlink(&path)
        .map_err(|error| failed("the output file ", &path, " cannot be unlinked: ", &error))?;
    Ok(file)
}

fn cloned(file: &File) -> Result<File, Refusal> {
    file.try_clone().map_err(|error| {
        Refusal::fault(text!(
            "an output file cannot be shared with the game-day judge: ",
            strerror(&error)
        ))
    })
}

fn joined(name: &str, value: &OsStr) -> OsString {
    let mut joined = OsString::from(name);
    joined.push(value);
    joined
}

/// `rewound` moves the offset of `file`, which the ended child shared, to the file's start.
fn rewound(mut file: &File) -> Result<(), Refusal> {
    file.seek(SeekFrom::Start(0))
        .map(drop)
        .map_err(|error| unread(&error))
}

/// `read_all` returns the bytes of `file` from its offset to its end, or [`Refusal::unfit`], which
/// builds no sentence, where they find no room in memory.
fn read_all(mut file: &File) -> Result<Vec<u8>, Refusal> {
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|error| {
        if found_no_room(&error) {
            Refusal::unfit()
        } else {
            unread(&error)
        }
    })?;
    Ok(bytes)
}

fn unread(error: &io::Error) -> Refusal {
    Refusal::fault(text!(
        "an output of the game-day judge cannot be read: ",
        strerror(error)
    ))
}

fn failed(what: &str, path: &Path, how: &str, error: &io::Error) -> Refusal {
    Refusal::fault(text!(
        what,
        Text::from_os(path.as_os_str()).repr(),
        how,
        strerror(error)
    ))
}

#[cfg(test)]
#[path = "rerun_tests.rs"]
mod tests;
