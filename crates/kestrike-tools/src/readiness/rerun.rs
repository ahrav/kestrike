//! [`rerun`] runs the game-day judge on one evidence directory as a child through a caller-supplied
//! launcher and reads the child's exit status, its two output streams and the record it wrote.
//!
//! [`rerun`] trusts the caller's `target` directory. It creates its scratch directory there
//! exclusively and sets the scratch and `build` directories to mode 0700 after creating each. Once the
//! scratch directory exists, [`rerun`] attempts to remove it before every return, and a failed removal
//! replaces the result with a fault. A signal that ends this process during the wait on the child
//! leaves the scratch directory in place. The child's two output streams go to
//! anonymous files, so the
//! scratch directory holds `build`, `catalog.json`, `profiles.json` and what the child writes there.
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
use crate::fixtures::close;
use crate::git;
use crate::hit_gate::{Form, Refusal, read_file};
use crate::json::{self, Object, Value};
use crate::measure::sha256::is_hex;
use crate::plants::files::strerror;
use crate::process::{SIGCHLD_IGNORED, refuse_ignored_sigchld};
use crate::python;
use crate::recovery_packages;
use crate::temp_dir::{TempDirError, make_temp_dir};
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
const RECORD_WHAT: &str = "the game-day judge's record";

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
/// [`git::command`] in `environ` less `BASH_ENV` and `SHELLOPTS`, with the null device as standard
/// input, in the caller's working directory. The one wait on that child has no deadline, so `rerun`
/// blocks for as long as the child runs.
///
/// # Errors
///
/// Behind the three `{missing}` returns, `rerun` returns a [`Refusal::fault`] if `command` is empty or
/// its first word is empty, and then if `target` has no absolute path or cannot be created; if a
/// scratch file or directory cannot be created, written, closed or set to its mode; if an output file
/// cannot be shared with the child; if a variable name holds `=` behind its first byte; if the child
/// fails to start; if the wait reports a stopped child or returns an error other than `ECHILD`; or if
/// an output file cannot be read or closed. A symbolic link at the scratch directory's name, or a
/// failed removal of the scratch directory, replaces the earlier result with a fault.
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
    };
    reran(&request, refuse_ignored_sigchld())
}

/// `ended` interprets the result of [`rerun`]'s child as `{missing, image_sha256}` or
/// `{record, identity, image_sha256}`. `code` is `python::returncode` of the child's status, or `None`
/// where its status was lost. `printed` and `said` are the child's standard output and standard
/// error, `written` is the path the child was given for its record, and `evidence` is the path a
/// `missing` sentence quotes.
///
/// - `None` gives `{missing, image_sha256: null}`.
/// - The image contains the digest when `printed` consists of `sha256 `, 64 lower-case hexadecimal
///   digits and a line feed, and the code is neither 126 nor 127; otherwise it is null.
/// - `ended` decodes `said` as UTF-8, writes each byte outside a well-formed sequence as `\x` and two
///   lower-case hexadecimal digits, and drops one trailing line feed. A line starts at the start of
///   that text and after each line feed. A carriage return and U+2028 stay inside their line.
/// - At code 2 the refusal runs from the first line starting with `gameday-judge: ` to the end of the
///   text, or is the last line if no line starts with that prefix. `ended` strips the prefix and the
///   suffix `; no record written` when the refusal has both, and gives `missing` with the rest.
/// - For a record from [`judged_record`], `ended` admits the record if code 0 accompanies the verdict
///   `HELD` or code 1 accompanies another verdict. It refuses mismatched code and verdict pairs.
/// - Every other code, and code 0 or 1 without such a record, gives `missing` with the code and the
///   last line.
pub fn ended(
    code: Option<i32>,
    printed: &[u8],
    said: &[u8],
    written: &Path,
    evidence: &Text,
) -> Value {
    let Some(code) = code else {
        return with_image(Text::from(LOST), Value::Null);
    };
    // A launcher's exit 126 or 127 reports that the tool did not run, so `printed` names no image.
    let image = match image_line(printed) {
        Some(digits) if code != 126 && code != 127 => Value::String(Text::from(digits)),
        _ => Value::Null,
    };
    let mut said = backslashed(said);
    if said.ends_with('\n') {
        said.pop();
    }
    let last = &said[said.rfind('\n').map_or(0, |at| at + 1)..];
    if code == 2 {
        // The refusal runs to the end of `said`: a name the judge quotes can hold a line feed.
        let whole = lead_at(&said).map_or(last, |at| &said[at..]);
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
        return with_image(sentence, image);
    }
    if matches!(code, 0 | 1)
        && let Some((record, identity)) = judged(written)
    {
        return admitted(code, record, identity, image);
    }
    let sentence = text!(
        "the game-day judge fails on the evidence directory ",
        evidence.repr(),
        ": exit ",
        code,
        ": ",
        last
    );
    with_image(sentence, image)
}

/// `judged_record` returns the record at `path` if it parses as a JSON object whose `seal` is an
/// object and whose `run_status`, `verdict` and `seal.sha256` are strings. It returns `None` if
/// reading, parsing or shape validation fails.
pub fn judged_record(path: &Path) -> Option<Value> {
    judged(path).map(|(record, _)| record)
}

struct Identity {
    seal: Text,
    run_status: Text,
    verdict: Text,
}

fn judged(path: &Path) -> Option<(Value, Identity)> {
    let what = Text::from(RECORD_WHAT);
    // `Some(u64::MAX)` lifts the size limit that `None` applies: the record is the output of the
    // child that `rerun` starts.
    let bytes = read_file(path, Form::Text, &what, Some(u64::MAX)).ok()?;
    let record = recovery_packages::parse(&bytes, &what).ok()?;
    let Value::Object(members) = &record else {
        return None;
    };
    let Some(Value::Object(seal)) = members.get("seal") else {
        return None;
    };
    let text = |member: Option<&Value>| match member {
        Some(Value::String(text)) => Some(text.clone()),
        _ => None,
    };
    let identity = Identity {
        seal: text(seal.get("sha256"))?,
        run_status: text(members.get("run_status"))?,
        verdict: text(members.get("verdict"))?,
    };
    Some((record, identity))
}

struct Request<'a> {
    command: &'a [OsString],
    target: &'a Path,
    evidence: &'a Text,
    path: OsString,
    catalog: &'a Value,
    profiles: &'a Value,
    environ: &'a Environ,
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
        other => Refusal::fault(text!(
            "the rerun's scratch directory cannot be made: ",
            other.to_string()
        )),
    })?;
    let result = {
        let _unwound = Unwound(&scratch);
        inside(request, program, words, &scratch)
    };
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

/// During unwinding, `Unwound` attempts to remove the scratch directory and ignores cleanup errors. A
/// drop outside a panic leaves the directory in place.
struct Unwound<'a>(&'a Path);

impl Drop for Unwound<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let _ = removed(self.0);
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
    let catalog = dumped(scratch.join("catalog.json"), request.catalog)?;
    let profiles = dumped(scratch.join("profiles.json"), request.profiles)?;
    let record = scratch.join("record.json");
    let mut out = unnamed(scratch)?;
    let mut err = unnamed(scratch)?;
    let mut given = request.environ.clone();
    // Under `bash`, a launcher sources the file `BASH_ENV` names and `SHELLOPTS` can trace its
    // commands onto standard error, where `ended` reads the refusal.
    environ::remove(&mut given, "BASH_ENV");
    environ::remove(&mut given, "SHELLOPTS");
    environ::check(&given).map_err(|error| {
        Refusal::fault(text!(
            "the game-day judge cannot start: ",
            error.to_string()
        ))
    })?;
    let mut judge = git::command(&given, program);
    judge
        .args(words)
        .arg("--fresh-build")
        .arg(&build)
        .arg(gameday_judge::NAME)
        .arg(joined("--evidence=", &request.path))
        .arg(joined("--record=", record.as_os_str()))
        .arg(joined("--catalog=", catalog.as_os_str()))
        .arg(joined("--profiles=", profiles.as_os_str()))
        .arg("--identity")
        .stdin(Stdio::null())
        .stdout(cloned(&out)?)
        .stderr(cloned(&err)?);
    let started = judge.spawn();
    // The command holds a descriptor of each output file; dropping it makes the two closes below
    // the last of each file in this process.
    drop(judge);
    let result = started
        .map_err(|error| {
            Refusal::fault(text!("the game-day judge cannot start: ", strerror(&error)))
        })
        .and_then(|child| reaped(child, &mut out, &mut err, &record, request.evidence));
    let closed = [close(out), close(err)];
    let value = result?;
    for closing in closed {
        closing.map_err(|error| {
            Refusal::fault(text!(
                "an output file of the game-day judge cannot be closed: ",
                strerror(&error)
            ))
        })?;
    }
    Ok(value)
}

fn reaped(
    mut child: Child,
    out: &mut File,
    err: &mut File,
    record: &Path,
    evidence: &Text,
) -> Result<Value, Refusal> {
    let code = match waited(child.wait()) {
        Waited::Code(code) => code,
        Waited::Lost => return Ok(ended(None, &[], &[], record, evidence)),
        Waited::Stopped(signal) => {
            return Err(Refusal::fault(text!(
                "the game-day judge stopped on signal ",
                signal,
                " and has not ended"
            )));
        }
        Waited::Failed(error) => return Err(killed(&mut child, &error)),
    };
    let printed = whole(out)?;
    let said = whole(err)?;
    Ok(ended(Some(code), &printed, &said, record, evidence))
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

fn admitted(code: i32, record: Value, identity: Identity, image: Value) -> Value {
    if (code == 0) != (identity.verdict == "HELD") {
        let sentence = text!(
            "the game-day judge's exit ",
            code,
            " contradicts its record's verdict ",
            identity.verdict
        );
        return with_image(sentence, image);
    }
    let mut named = Object::new();
    named.insert("seal_sha256", Value::String(identity.seal));
    named.insert("run_status", Value::String(identity.run_status));
    named.insert("verdict", Value::String(identity.verdict));
    let mut result = Object::new();
    result.insert("record", record);
    result.insert("identity", Value::Object(named));
    result.insert("image_sha256", image);
    Value::Object(result)
}

fn image_line(printed: &[u8]) -> Option<&str> {
    let digits = printed.strip_prefix(b"sha256 ")?.strip_suffix(b"\n")?;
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

fn dumped(path: PathBuf, value: &Value) -> Result<PathBuf, Refusal> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .and_then(|mut file| {
            let written = file.write_all(json::line(value).as_bytes());
            written.and(close(file))
        })
        .map_err(|error| failed("the file ", &path, " cannot be written: ", &error))?;
    Ok(path)
}

/// `unnamed` opens an anonymous file in `scratch` with requested mode 0600; the filesystem reclaims it
/// when its last descriptor closes.
fn unnamed(scratch: &Path) -> Result<File, Refusal> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_TMPFILE | libc::O_EXCL)
        .open(scratch)
        .map_err(|error| failed("an output file in ", scratch, " cannot be made: ", &error))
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

/// `whole` reads `file` from its start; the ended child shared its offset.
fn whole(file: &mut File) -> Result<Vec<u8>, Refusal> {
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(0))
        .and_then(|_| file.read_to_end(&mut bytes))
        .map_err(|error| {
            Refusal::fault(text!(
                "an output of the game-day judge cannot be read: ",
                strerror(&error)
            ))
        })?;
    Ok(bytes)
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
