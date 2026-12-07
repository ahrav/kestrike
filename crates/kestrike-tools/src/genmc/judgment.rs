//! `judge` evaluates one GenMC lane run on the lane's host and writes its report and the receipt that
//! the report supports. It reads each entry of the evidence directory once, judges those bytes and
//! hashes the same bytes for the receipt. Each rule reads the declaration, litmus tests, recipe,
//! patches and declared sources it names; [`inputs`] reads them again to hash them.
//!
//! `judge` trusts the directories that `--evidence` and `--toolchain` name, their ancestors and the
//! records it reads there: it looks entries up, reads and writes them by name, so a writer of one of
//! those directories can change what a later step finds.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::case::{EXPECTED, Graph, Judged, judge_run};
use super::correspondence::{LITMUS, check_correspondence};
use super::evidence::{Roots, Site, check_command, config_held, lookup_error, resolved};
use super::identity::{Host, PATCHES, RECIPE, check_identity, joined, pin_lines, write};
use super::profile::profile_cases;
use super::refusal::{
    DRIFT, Error, lines, listed, member, parse_json, read_json, string, tool_failure,
};
use super::sources::package_sources;
use super::transcription::check_transcription;
use crate::environ::{Environ, get};
use crate::git::GitError;
use crate::json::{self, Integer, Object, Value};
use crate::ownership::{Opened, PathError, open_regular, status};
use crate::python::{ascii_digits, hexdigest, int, repr};
use crate::text::{Text, newlines};

/// The entries of the evidence directory that the receipt hashes ahead of its `genmc-*` entries.
const FIXED: [&str; 4] = [
    "identity.json",
    "pins.txt",
    "report.json",
    "cargo-config.json",
];

/// The committed records the receipt hashes ahead of the declarations.
const RECORDS: [&str; 3] = [
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
];

const ASSUMPTIONS: [&str; 2] = [
    "finite RC11 exploration of the standalone cases under GenMC's experimental Rust frontend",
    "no exploration bound and no loop unrolling option; loops run as compiled",
];

const CI: [&str; 3] = ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB"];

const NO_UTF8: &str = "the evidence holds an entry whose name is no UTF-8";

pub(super) fn verdict(code: u8) -> &'static str {
    match code {
        0 => "credited",
        1 => "outcome mismatch",
        2 => "tool failure",
        _ => "incomplete",
    }
}

/// An entry of the evidence directory as its one look found it, links followed.
enum Found {
    Absent,
    File(io::Result<Vec<u8>>),
    Directory,
    /// A FIFO, a socket or a device, which the first rule that needs its bytes reads by name.
    Special(Option<io::Result<Vec<u8>>>),
    /// A lookup that failed for a reason other than an absent path.
    Unknown(io::Error),
}

fn lossy(bytes: &[u8]) -> String {
    newlines(String::from_utf8_lossy(bytes).into_owned())
}

fn again(error: &io::Error) -> io::Error {
    error.raw_os_error().map_or_else(
        || io::Error::new(error.kind(), error.to_string()),
        io::Error::from_raw_os_error,
    )
}

fn looked(path: &Path) -> Found {
    match status(path) {
        Err(error) => Found::Unknown(error.into_error()),
        Ok(None) => Found::Absent,
        Ok(Some(found)) if found.is_dir() => Found::Directory,
        Ok(Some(found)) if !found.is_file() => Found::Special(None),
        Ok(Some(_)) => Found::File(regular(path)),
    }
}

fn regular(path: &Path) -> io::Result<Vec<u8>> {
    match open_regular(path).map_err(PathError::into_error)? {
        Opened::File(mut file) => {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            Ok(bytes)
        }
        Opened::Absent => Err(io::Error::from_raw_os_error(libc::ENOENT)),
        Opened::Other => Err(io::Error::from_raw_os_error(libc::EISDIR)),
    }
}

/// The evidence directory of one judgment.
struct Evidence {
    directory: Vec<u8>,
    /// The `genmc-*` entries in byte order.
    listed: Vec<String>,
    /// The names of links that resolve outside the evidence directory.
    outside: Vec<String>,
    refusal: Option<String>,
    found: RefCell<BTreeMap<String, Found>>,
}

impl Evidence {
    fn new(directory: &OsStr) -> Result<Self, Error> {
        let directory = directory.as_bytes().to_vec();
        let path = joined(&directory, "");
        let mut listed = Vec::new();
        let mut refusal = None;
        if let Ok(entries) = fs::read_dir(&path) {
            for entry in entries {
                let name = entry.map_err(Error::Os)?.file_name();
                if !name.as_bytes().starts_with(b"genmc-") {
                    continue;
                }
                match name.to_str() {
                    Some(name) => listed.push(name.to_owned()),
                    None => refusal = Some(NO_UTF8.to_owned()),
                }
            }
        }
        listed.sort_unstable();
        let mut outside = Vec::new();
        if let Ok(base) = fs::canonicalize(&path) {
            for name in FIXED
                .iter()
                .copied()
                .chain(listed.iter().map(String::as_str))
            {
                let entry = path.join(name);
                let linked = fs::symlink_metadata(&entry).is_ok_and(|kind| kind.is_symlink());
                let target = if linked {
                    fs::canonicalize(&entry).ok()
                } else {
                    None
                };
                if target.is_some_and(|target| !target.starts_with(&base)) {
                    outside.push(name.to_owned());
                }
            }
        }
        if refusal.is_none() {
            refusal = outside
                .first()
                .map(|name| format!("{name} is a symbolic link out of the evidence directory"));
        }
        Ok(Self {
            directory,
            listed,
            outside,
            refusal,
            found: RefCell::new(BTreeMap::new()),
        })
    }

    fn path(&self, name: &str) -> PathBuf {
        joined(&self.directory, name)
    }

    fn held(&self) -> Result<(), Error> {
        self.refusal
            .clone()
            .map_or(Ok(()), |reason| Err(tool_failure(reason)))
    }

    fn is_outside(&self, name: &str) -> bool {
        self.outside.iter().any(|link| link == name)
    }

    fn read<R>(&self, name: &str, then: impl FnOnce(&mut Found) -> R) -> R {
        let mut found = self.found.borrow_mut();
        let entry = found
            .entry(name.to_owned())
            .or_insert_with(|| looked(&self.path(name)));
        then(entry)
    }

    /// Python's `Path.exists` of the entry `name`.
    fn exists(&self, name: &str) -> Result<bool, Error> {
        self.read(name, |found| match found {
            Found::Absent => Ok(false),
            Found::Unknown(error) => Err(Error::Os(again(error))),
            _ => Ok(true),
        })
    }

    /// Python's `Path.is_file` of the entry `name`.
    fn is_file(&self, name: &str) -> Result<bool, Error> {
        self.read(name, |found| match found {
            Found::File(_) => Ok(true),
            Found::Unknown(error) => Err(Error::Os(again(error))),
            _ => Ok(false),
        })
    }

    fn with_bytes<R>(&self, name: &str, then: impl FnOnce(&[u8]) -> R) -> Result<R, Error> {
        let path = self.path(name);
        self.read(name, |found| match found {
            Found::File(Ok(bytes)) => Ok(then(bytes)),
            Found::File(Err(error)) | Found::Unknown(error) => Err(Error::Os(again(error))),
            Found::Absent => Err(Error::Os(io::Error::from_raw_os_error(libc::ENOENT))),
            Found::Directory => Err(Error::Os(io::Error::from_raw_os_error(libc::EISDIR))),
            Found::Special(read) => match read.get_or_insert_with(|| fs::read(&path)) {
                Ok(bytes) => Ok(then(bytes)),
                Err(error) => Err(Error::Os(again(error))),
            },
        })
    }

    /// `strict` decodes `name` as UTF-8 and converts `\r\n` and a lone `\r` to `\n`.
    fn strict(&self, name: &str) -> Result<String, Error> {
        self.with_bytes(name, |bytes| {
            std::str::from_utf8(bytes).map(|text| newlines(text.to_owned()))
        })?
        .map_err(|_| Error::Value("stream did not contain valid UTF-8".to_owned()))
    }

    fn replaced(&self, name: &str) -> Result<String, Error> {
        self.with_bytes(name, lossy)
    }

    fn digest(&self, name: &str) -> Result<String, Error> {
        self.with_bytes(name, hexdigest)
    }

    fn graph(&self, name: &str) -> Graph<'static> {
        Graph::Read(self.read(name, |found| match found {
            Found::File(Ok(bytes)) if bytes.is_empty() => Ok(None),
            Found::File(Ok(bytes)) => Ok(Some(lossy(bytes))),
            Found::File(Err(error)) | Found::Unknown(error) => Err(Error::Os(again(error))),
            Found::Absent | Found::Directory | Found::Special(_) => Ok(None),
        }))
    }

    /// `record` parses `identity.json`, and reports a read, UTF-8 or JSON value error as a tool failure
    /// that names the path.
    fn record(&self) -> Result<Value, Error> {
        let path = self.path("identity.json");
        let unreadable =
            |error: &Error| tool_failure(format!("unreadable {}: {error}", path.display()));
        let text = self
            .strict("identity.json")
            .map_err(|error| unreadable(&error))?;
        match parse_json(&text) {
            Err(error @ Error::Value(_)) => Err(unreadable(&error)),
            parsed => parsed,
        }
    }
}

/// `Lane` holds the checkout's top, the command's arguments as spelled and the environment its
/// children start with.
pub(super) struct Lane<'a> {
    pub(super) top: &'a Path,
    pub(super) profile: &'a OsStr,
    pub(super) toolchain: &'a OsStr,
    pub(super) evidence: &'a OsStr,
    pub(super) environ: &'a Environ,
    pub(super) site: Site,
}

fn refused<T>(reason: String) -> Result<T, Error> {
    Err(tool_failure(reason))
}

/// `judgment` returns the result of each case of the profile. It checks, in order, the evidence's
/// names, the declaration, `identity.json`, the transcription, the correspondence, the identity, the
/// pins, the recorded configuration, the outputs outside the profile, and then each case.
fn judgment(lane: &Lane<'_>, evidence: &Evidence) -> Result<Object, Error> {
    evidence.held()?;
    let expected = read_json(&lane.top.join(EXPECTED))?;
    let record = evidence.record()?;
    check_transcription(lane.top, &expected)?;
    check_correspondence(lane.top, &expected)?;
    identified(lane, &expected, &record)?;
    let pins = Text::from(evidence.replaced("pins.txt")?.as_str()).splitlines();
    if pins != pin_lines(&record)? {
        return refused("pins.txt is not the provenance identity.json records".to_owned());
    }
    config_held(match evidence.is_file("cargo-config.json")? {
        true => Some(evidence.strict("cargo-config.json")),
        false => None,
    })?;
    let profile = Text::from_os(lane.profile);
    let names = profile_cases(&expected, &Value::String(profile.clone()))?;
    let mut outputs: Vec<&str> = evidence
        .listed
        .iter()
        .filter_map(|name| output(name))
        .collect();
    outputs.sort_unstable();
    outputs.dedup();
    let extra: Vec<Value> = outputs
        .into_iter()
        .filter(|output| {
            !names
                .iter()
                .any(|name| matches!(name, Value::String(name) if name.to_str() == Some(*output)))
        })
        .map(|output| Value::String(output.into()))
        .collect();
    if !extra.is_empty() {
        return refused(format!(
            "outputs for cases outside the {profile} profile {}",
            repr(&Value::Array(extra))
        ));
    }
    let mut results = Object::new();
    let mut first: Option<Roots> = None;
    for name in &names {
        let declared = member(member(&expected, "cases")?, string(name, "a case name")?)?;
        let name = string(name, "a case name")?;
        let [argv, env, txt, exit] =
            ["argv", "env", "txt", "exit"].map(|kind| format!("genmc-{name}.{kind}"));
        for file in [&argv, &env, &txt, &exit] {
            if !evidence.exists(file)? {
                return refused(format!("{name} has no recorded run"));
            }
        }
        let mut recorded = Object::new();
        for line in lines(&evidence.strict(&env)?) {
            if let Some((key, value)) = line.split_once('=') {
                recorded.insert(key, Value::String(value.into()));
            }
        }
        let argv = lines(&evidence.strict(&argv)?);
        let path = joined(&evidence.directory, "");
        let roots = check_command(
            lane.top, name, &expected, &record, &argv, &recorded, &path, lane.site,
        )?;
        match &first {
            None => first = Some(roots),
            Some(kept) if *kept != roots => {
                return refused(format!(
                    "{name} ran under another evidence directory or checkout than the cases before it"
                ));
            }
            Some(_) => {}
        }
        let code = exit_code(name, evidence.strict(&exit))?;
        let text = evidence.replaced(&txt)?;
        let called = format!("genmc-{name}.intrinsics");
        let mut intrinsics: Vec<String> = if evidence.exists(&called)? {
            let called = evidence.strict(&called)?;
            Text::from(called.as_str())
                .split()
                .iter()
                .map(ToString::to_string)
                .collect()
        } else {
            Vec::new()
        };
        intrinsics.sort_unstable();
        intrinsics.dedup();
        let graph = evidence.graph(&format!("genmc-{name}.dot"));
        let judged = judge_run(lane.top, name, declared, &text, &code, graph, &intrinsics)?;
        results.insert(name, result(&judged));
    }
    Ok(results)
}

fn output(name: &str) -> Option<&str> {
    name.strip_suffix(".txt")?.strip_prefix("genmc-")
}

fn exit_code(name: &str, read: Result<String, Error>) -> Result<Integer, Error> {
    let unread = |words: &str| tool_failure(format!("{name} records no exit code: {words}"));
    let text = match read {
        Ok(text) => text,
        Err(Error::Value(words)) => return Err(unread(&words)),
        Err(error) => return Err(error),
    };
    let digits = ascii_digits(&text);
    int(&Value::String(Text::from(digits.as_str()).strip())).map_err(|words| unread(&words))
}

fn result(judged: &Judged) -> Value {
    let mut result = Object::new();
    result.insert("result", Value::String(judged.result().into()));
    if let Some(at) = judged.at() {
        result.insert("at", Value::String(at.into()));
    }
    result.insert("executions", Value::Integer(judged.executions().clone()));
    Value::Object(result)
}

/// `identified` checks `record` against the declaration, and on the lane's host against the record
/// provisioned under the lane's toolchain, which it reads once. Where that read fails, `identified`
/// returns the read's error in the place of `check_identity`'s refusal of the comparison with the
/// provisioned record.
fn identified(lane: &Lane<'_>, expected: &Value, record: &Value) -> Result<(), Error> {
    if lane.site == Site::Away {
        return check_identity(lane.top, expected, record, &Host::Away);
    }
    let toolchain = Text::from_os(lane.toolchain);
    let provisioned = read_json(&joined(lane.toolchain.as_bytes(), "identity.json"));
    let unequal = Value::Null;
    let host = Host::Lane {
        toolchain: &toolchain,
        provisioned: provisioned.as_ref().unwrap_or(&unequal),
        environ: lane.environ,
    };
    let checked = check_identity(lane.top, expected, record, &host);
    let differs =
        format!("the toolchain record differs from the identity provisioned at {toolchain}");
    match (checked, provisioned) {
        (Err(Error::Refusal(refusal)), Err(unread)) if refusal.reason() == differs => Err(unread),
        (checked, _) => checked,
    }
}

/// The receipt records `completion` and `reason`; `results` holds the result of each case, which a
/// judgment that ends short of its last case leaves empty.
struct Ended {
    code: u8,
    verdict: &'static str,
    completion: &'static str,
    reason: Option<String>,
    results: Object,
}

impl Ended {
    fn credited(results: Object) -> Self {
        Self {
            code: 0,
            verdict: verdict(0),
            completion: "completed",
            reason: None,
            results,
        }
    }

    /// A refusal gives its own code, reason and completion, and `correspondence drift` as the verdict of
    /// a drift. `Error::Os(error)` gives code 2 and the reason `the judgment cannot read an input:
    /// {error}`, and every other error gives code 2 and the reason `malformed evidence: {error}`.
    fn refused(error: Error) -> Self {
        let failed = |reason: String| Self {
            code: 2,
            verdict: verdict(2),
            completion: "tool failure",
            reason: Some(reason),
            results: Object::new(),
        };
        match error {
            Error::Refusal(refusal) => {
                let code = refusal.code().exit();
                Self {
                    code,
                    verdict: if refusal.is_drift() {
                        DRIFT
                    } else {
                        verdict(code)
                    },
                    completion: refusal.completion(),
                    reason: Some(refusal.reason().to_owned()),
                    results: Object::new(),
                }
            }
            Error::Os(error) => failed(format!("the judgment cannot read an input: {error}")),
            error => failed(format!("malformed evidence: {error}")),
        }
    }

    fn reason(&self) -> Value {
        self.reason
            .as_deref()
            .map_or(Value::Null, |reason| Value::String(reason.into()))
    }

    fn report(&self, profile: &OsStr) -> Value {
        let mut report = Object::new();
        report.insert("code", Value::Integer(Integer::from(u64::from(self.code))));
        report.insert("verdict", Value::String(self.verdict.into()));
        report.insert("credited", Value::Bool(self.code == 0));
        report.insert("reason", self.reason());
        report.insert("profile", Value::String(Text::from_os(profile)));
        report.insert("cases", Value::Object(self.results.clone()));
        Value::Object(report)
    }
}

/// `derive` ends with the judgment's [`Ended`], or with the error of a link loop, which the script's
/// interpreter raises as a `RuntimeError` that propagates through the judgment and out of the command.
fn derive(lane: &Lane<'_>, evidence: &Evidence) -> Result<Ended, Error> {
    match judgment(lane, evidence) {
        Ok(results) => Ok(Ended::credited(results)),
        Err(Error::Runtime(words)) if words.starts_with("symlink loop from ") => {
            Err(Error::Runtime(words))
        }
        Err(error) => Ok(Ended::refused(error)),
    }
}

fn digest_of(path: &Path) -> Result<String, Error> {
    fs::read(path)
        .map(|bytes| hexdigest(&bytes))
        .map_err(Error::Os)
}

fn source_error(error: io::Error) -> Error {
    if error.kind() == io::ErrorKind::InvalidData {
        Error::Value(error.to_string())
    } else {
        lookup_error(error)
    }
}

/// `declared_sources` returns the files of the package `declared` names with the production files its
/// `#[path]` attributes include, then its transcribed files, each resolved and each once.
pub(super) fn declared_sources(top: &Path, declared: &Value) -> Result<Vec<PathBuf>, Error> {
    let package = string(member(declared, "package")?, "the declared package")?;
    let mut sources = package_sources(&top.join(package), top).map_err(source_error)?;
    for path in listed(member(declared, "transcribed")?, "the transcribed files")?.iter() {
        sources.push(top.join(string(path, "a transcribed file")?));
    }
    let mut unique: Vec<PathBuf> = Vec::new();
    for source in sources {
        let source = resolved(&source)?;
        if !unique.contains(&source) {
            unique.push(source);
        }
    }
    Ok(unique)
}

/// `inputs` returns the digest of each input the judgment read, by name for the evidence's regular files
/// and by its path under `top` for each committed file. `inputs` skips the names `Evidence::outside`
/// holds ahead of their lookup.
fn inputs(top: &Path, evidence: &Evidence) -> Result<Object, Error> {
    let declared = read_json(&top.join(EXPECTED))?;
    let mut digests = Object::new();
    let names = FIXED
        .iter()
        .copied()
        .chain(evidence.listed.iter().map(String::as_str));
    for name in names.filter(|name| !evidence.is_outside(name)) {
        if evidence.is_file(name)? {
            digests.insert(name, Value::String(evidence.digest(name)?.into()));
        }
    }
    let mut committed: Vec<(Text, PathBuf)> = Vec::new();
    for path in RECORDS.iter().chain(&[EXPECTED, LITMUS, RECIPE]) {
        committed.push((Text::from(*path), top.join(path)));
    }
    let mut patches: Vec<_> = match fs::read_dir(top.join(PATCHES)) {
        Ok(entries) => entries
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<io::Result<_>>()
            .map_err(Error::Os)?,
        Err(_) => Vec::new(),
    };
    patches.retain(|name| name.as_bytes().ends_with(b".patch"));
    patches.sort_unstable();
    for name in patches {
        let path = Path::new(PATCHES).join(&name);
        committed.push((Text::from_os(path.as_os_str()), top.join(path)));
    }
    let root = resolved(top)?;
    let sources = declared_sources(top, &declared)?;
    for (name, path) in committed {
        digests.insert(name, Value::String(digest_of(&path)?.into()));
    }
    for source in sources {
        let digest = digest_of(&source)?;
        let Ok(below) = source.strip_prefix(&root) else {
            return Err(Error::Value(format!(
                "{} is not in the subpath of {} OR one path is relative and the other is absolute.",
                Text::from_os(source.as_os_str()).repr(),
                Text::from_os(root.as_os_str()).repr()
            )));
        };
        let name = if below.as_os_str().is_empty() {
            Path::new(".")
        } else {
            below
        };
        digests.insert(
            Text::from_os(name.as_os_str()),
            Value::String(digest.into()),
        );
    }
    Ok(digests)
}

/// `executions` sums `max(count, 1)` over the cases' `executions` counts.
fn executions(results: &Object) -> Result<Integer, Error> {
    let one = Integer::from(1_u64);
    let mut counts = Vec::new();
    for (_, result) in results.iter() {
        let Value::Integer(count) = member(result, "executions")? else {
            return Err(Error::Type("a case's executions are no integer".to_owned()));
        };
        counts.push(count.max(&one).clone());
    }
    Integer::sum(&counts)
        .ok_or_else(|| Error::Value("the sum of the executions passes the digit limit".to_owned()))
}

fn receipt(
    lane: &Lane<'_>,
    evidence: &Evidence,
    revision: &Value,
    ended: &Ended,
) -> Result<(Object, Option<Error>), Error> {
    let profile = Text::from_os(lane.profile);
    let text = |words: &str| Value::String(words.into());
    let reason = ended.reason();
    let credited = ended.code == 0;
    let mut receipt = Object::new();
    receipt.insert("job", text("genmc"));
    receipt.insert("module", Value::String(profile.clone()));
    receipt.insert(
        "lane",
        Value::String(crate::text::text!("genmc ", profile.clone())),
    );
    receipt.insert("revision", revision.clone());
    receipt.insert("inputs", Value::Object(inputs(lane.top, evidence)?));
    let provenance = if !evidence.is_outside("pins.txt") && evidence.exists("pins.txt")? {
        let pins = evidence.with_bytes("pins.txt", lossy)?;
        let lines = Text::from(pins.as_str()).strip().splitlines();
        lines.into_iter().map(Value::String).collect()
    } else {
        Vec::new()
    };
    let mut tool = Object::new();
    tool.insert("name", text("genmc"));
    tool.insert("provenance", Value::Array(provenance));
    receipt.insert("tool", Value::Object(tool));
    receipt.insert("assumptions", Value::Array(ASSUMPTIONS.map(text).to_vec()));
    let mut bounds = Object::new();
    bounds.insert(
        "options",
        member(&read_json(&lane.top.join(EXPECTED))?, "options")?.clone(),
    );
    bounds.insert("cases", Value::Object(ended.results.clone()));
    receipt.insert("bounds", Value::Object(bounds));
    receipt.insert("completion", text(ended.completion));
    receipt.insert("violation", Value::Null);
    receipt.insert("detail", reason.clone());
    let mut selection = Object::new();
    selection.insert("credited", Value::Bool(credited));
    selection.insert("reason", reason);
    receipt.insert("selection", Value::Object(selection));
    let (mut executions, mut executed) = (Ok(Integer::from(0_u64)), Vec::new());
    if credited {
        executions = self::executions(&ended.results);
        executed = ended.results.iter().map(|(name, _)| name.clone()).collect();
    }
    executed.sort_unstable();
    let (executions, unwritable) = match executions {
        Ok(count) => (Value::Integer(count), None),
        Err(error) => (Value::Null, Some(error)),
    };
    receipt.insert("executions", executions);
    receipt.insert(
        "executed",
        Value::Array(executed.into_iter().map(Value::String).collect()),
    );
    receipt.insert("failed", Value::Array(Vec::new()));
    receipt.insert(
        "replay",
        Value::String(crate::text::text!(
            "bash scripts/rust-lane.sh genmc ",
            profile
        )),
    );
    let mut ci = Object::new();
    for name in CI {
        let value = get(lane.environ, name)
            .map_or(Value::Null, |value| Value::String(Text::from_os(value)));
        ci.insert(name, value);
    }
    receipt.insert("ci", Value::Object(ci));
    Ok((receipt, unwritable))
}

/// `revision` is the object id that `git -C <top> rev-parse --verify --quiet HEAD^{commit}` prints
/// where Git exits 0 and its output, white space stripped, is 40 or 64 lowercase hexadecimal digits,
/// and `null` otherwise.
///
/// # Errors
///
/// A tool failure where SIGCHLD is ignored, [`Error::Os`] for a Git that cannot start, and
/// [`Error::Value`] for an output that is no UTF-8.
fn revision(top: &Path, environ: &Environ) -> Result<Value, Error> {
    crate::process::refuse_ignored_sigchld().map_err(tool_failure)?;
    let args = [
        OsStr::new("-C"),
        top.as_os_str(),
        OsStr::new("rev-parse"),
        OsStr::new("--verify"),
        OsStr::new("--quiet"),
        OsStr::new("HEAD^{commit}"),
    ];
    let output = crate::git::output(environ, &args).map_err(|error| match error {
        GitError::Start(error) => Error::Os(error),
        error => tool_failure(error.to_string()),
    })?;
    let printed = String::from_utf8(output.stdout)
        .map_err(|error| Error::Value(format!("Git's output is no UTF-8: {error}")))?;
    let printed = Text::from(printed.as_str()).strip();
    let object = printed.to_str().is_some_and(|id| {
        (id.len() == 40 || id.len() == 64)
            && id
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    });
    Ok(if output.status.success() && object {
        Value::String(printed)
    } else {
        Value::Null
    })
}

/// `derived` returns the report and the receipt, in that order, for `lane.evidence`, with `revision` as
/// the receipt's revision, and leaves the evidence directory unchanged. The receipt's `report.json`
/// digest is that of the entry `report.json` as the judgment found it.
///
/// # Errors
///
/// `derived` propagates the errors of the receipt's construction and the error of a sum of executions
/// past the digit limit.
pub(super) fn derived(lane: &Lane<'_>, revision: &Value) -> Result<(Value, Value), Error> {
    let evidence = Evidence::new(lane.evidence)?;
    let ended = derive(lane, &evidence)?;
    let (receipt, unwritable) = receipt(lane, &evidence, revision, &ended)?;
    if let Some(error) = unwritable {
        return Err(error);
    }
    Ok((ended.report(lane.profile), Value::Object(receipt)))
}

/// The end of the command `judge`: `line` is the report with sorted keys and the line feed `judge`
/// prints, `reason` the report's reason and `code` its exit.
pub(super) struct Report {
    pub(super) line: Vec<u8>,
    pub(super) reason: Option<String>,
    pub(super) code: u8,
}

/// `judge` evaluates the evidence in `lane.evidence` and writes `report.json` and then `receipt.json`
/// in that directory, each with sorted keys at an indent of two and a final line feed. The receipt's
/// `report.json` digest covers the report's written bytes. `revision` is the receipt's revision where
/// it is nonempty and no `--`; [`revision`] gives it otherwise, ahead of the judgment.
///
/// # Errors
///
/// `judge` propagates the errors of [`revision`] and of the receipt's construction, and returns a tool
/// failure for a refused write. An error ahead of the first write leaves the evidence as it stood. If
/// the second write fails or the count of executions exceeds the digit limit, `judge` leaves the new
/// report in place beside the earlier receipt.
pub(super) fn judge(lane: &Lane<'_>, revision: Option<&OsStr>) -> Result<Report, Error> {
    let revision = match revision.filter(|given| !given.is_empty() && *given != "--") {
        Some(given) => Value::String(Text::from_os(given)),
        None => self::revision(lane.top, lane.environ)?,
    };
    let evidence = Evidence::new(lane.evidence)?;
    let ended = derive(lane, &evidence)?;
    let report = ended.report(lane.profile);
    let (mut receipt, unwritable) = receipt(lane, &evidence, &revision, &ended)?;
    let mut text = json::indented_by_nonfinite(&report, 2);
    text.push('\n');
    write(&evidence.path("report.json"), &text)?;
    if let Some(error) = unwritable {
        return Err(error);
    }
    let Some(Value::Object(inputs)) = receipt.get_mut("inputs") else {
        unreachable!("the receipt holds its inputs");
    };
    inputs.insert(
        "report.json",
        Value::String(hexdigest(text.as_bytes()).into()),
    );
    let mut written = json::indented_by_nonfinite(&Value::Object(receipt), 2);
    written.push('\n');
    write(&evidence.path("receipt.json"), &written)?;
    let mut line = json::line_sorted(&report).into_bytes();
    line.push(b'\n');
    Ok(Report {
        line,
        reason: ended.reason,
        code: ended.code,
    })
}

#[cfg(test)]
#[path = "judgment_tests.rs"]
mod tests;
