//! Each family's tool runs share one scratch state. The harness compares each run's results with
//! its corpus row.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use kestrike_tools::json::{self, Value};
use kestrike_tools::python::hexdigest;
use regex::Regex;

use super::{Corpus, Entry, JAVA, LAUNCHER, LIMIT, QUINT, Row, TOOL, array, member, object, text};
use crate::pre_push_checks::push::{fresh, top};
use crate::restart::{bounded, executable};
use crate::scratch_support::scratch_root;

/// The stand-in of `python3`: a start of it leaves `python-started` in the state directory.
const PYTHON3: &str = "#!/bin/sh\n: > \"$HOME/python-started\"\nexit 97\n";
const GIT_ENV: [(&str, &str); 2] = [
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
];

static PORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"127\.0\.0\.1:[0-9]+").unwrap());
static PASS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^PASS ([^\n]+) \(([0-9]+\.[0-9]+)s\)$").unwrap());
static PASS_SECONDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(PASS [^\n]+ \()[0-9]+\.[0-9]+(s\))$").unwrap());
static REVISION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""revision": "([0-9a-f]{40})""#).unwrap());
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    let pattern =
        r"^([0-9]{4})-([0-9]{2})-([0-9]{2})T([0-9]{2}):([0-9]{2}):([0-9]{2})(\.[0-9]{6})?\+00:00$";
    Regex::new(pattern).unwrap()
});
static ENDPOINT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^arg=--server-endpoint\narg=(.*)$").unwrap());
static RECORD: LazyLock<[(Regex, &str); 3]> = LazyLock::new(|| {
    [
        (r#""date": "[^"]+""#, r#""date": "{date}""#),
        (r#""seconds": [0-9.e-]+"#, r#""seconds": "{seconds}""#),
        (r#""port": [0-9]+"#, r#""port": "{port}""#),
    ]
    .map(|(pattern, marker)| (Regex::new(pattern).unwrap(), marker))
});

/// A scratch directory with the stand-ins and the Git tree `tree`, which holds the launcher, the
/// checkout's models and the corpus's model in one commit. Its drop removes the directory.
pub(super) struct State {
    pub(super) dir: PathBuf,
    revision: String,
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// What one start left: the exit code, both streams, and each entry under the output directory,
/// a directory's name ending in `/` and holding no bytes.
#[derive(Clone)]
pub(super) struct Run {
    pub(super) code: Option<i32>,
    pub(super) stdout: String,
    pub(super) stderr: String,
    pub(super) files: BTreeMap<String, Option<Vec<u8>>>,
}

/// `regular` opens `path` once and returns `Err` if its final component is a symlink. It reads
/// from the opened handle only after verifying that it refers to a regular file.
fn regular(path: &Path) -> Result<Vec<u8>, String> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| format!("is not opened: {error}"))?;
    let status = file
        .metadata()
        .map_err(|error| format!("is not opened: {error}"))?;
    if !status.is_file() {
        return Err("is no regular file".into());
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| format!("is not read: {error}"))?;
    Ok(bytes)
}

/// `utc` passes a time of the form `YYYY-MM-DDTHH:MM:SS+00:00`, with six digits of a second's
/// fraction or none, whose day stands in its month of the proleptic Gregorian calendar and whose
/// hour, minute and second are below 24, 60 and 60.
fn utc(date: &str) -> bool {
    let Some(parts) = DATE.captures(date) else {
        return false;
    };
    let part = |at: usize| parts[at].parse::<u32>().unwrap_or(u32::MAX);
    let (year, month, day) = (part(1), part(2), part(3));
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    year >= 1 && (1..=days).contains(&day) && part(4) < 24 && part(5) < 60 && part(6) < 60
}

impl State {
    pub(super) fn new(corpus: &Corpus<'_>) -> Self {
        Self::named(corpus, "quint-replay-report-")
    }

    /// `named` makes the state in a new directory under the scratch root whose name opens with
    /// `prefix`.
    pub(super) fn named(corpus: &Corpus<'_>, prefix: &str) -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        let dir = fresh(&root, prefix);
        for sub in ["bin", "tmp", "tree/scripts", "tree/quint"] {
            fs::create_dir_all(dir.join(sub)).expect("the state's directories are made");
        }
        executable(&dir.join("quint"), QUINT);
        executable(&dir.join("bin/java"), JAVA);
        executable(&dir.join("bin/python3"), PYTHON3);
        executable(&dir.join("tree/scripts/tool.sh"), LAUNCHER);
        crate::quint_check::pinned(&dir.join("tree"));
        let models = dir.join("tree/quint");
        let own = format!("{}.qnt", corpus.family);
        for entry in fs::read_dir(top().join("quint")).expect("the models list") {
            let entry = entry.expect("the models list");
            let path = entry.path();
            let name = path.file_name().expect("a model has a name");
            let model = path.extension().is_some_and(|extension| extension == "qnt");
            let regular = entry.file_type().expect("a model has a kind").is_file();
            if model && regular && name != own.as_str() {
                fs::copy(&path, models.join(name)).expect("a model is copied");
            }
        }
        let mut model = File::create_new(models.join(&own)).expect("the recorded model is made");
        model
            .write_all(corpus.model.as_bytes())
            .expect("the recorded model is written");
        drop(model);
        let tree = dir.join("tree");
        let git = |words: &[&str]| {
            let mut git = Command::new("git");
            crate::git_support::unmaintained(&mut git)
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-C"])
                .arg(&tree)
                .args(words)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .envs(GIT_ENV)
                .stdin(Stdio::null());
            let done = bounded(git, LIMIT);
            let shown = String::from_utf8_lossy(&done.stderr);
            assert!(done.status.success(), "git {words:?}: {shown}");
            String::from_utf8(done.stdout).expect("git writes UTF-8")
        };
        git(&["-c", "init.defaultBranch=main", "init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "tree"]);
        let revision = git(&["rev-parse", "HEAD"]).trim().to_owned();
        State { dir, revision }
    }

    /// `start` runs `bash scripts/tool.sh quint-check` on the row's cases in the tree, under the
    /// recorder's environment with `TOOL_UNDER_TEST` set to the test binary, over the row's reports
    /// and a new output directory.
    pub(super) fn start(&self, row: &Row<'_>) -> Result<Run, String> {
        let at = |sub: &str| self.dir.join(sub);
        for sub in ["out", "reports", "python-started"] {
            let path = at(sub);
            let removed = match fs::symlink_metadata(&path) {
                Ok(entry) if entry.is_dir() => fs::remove_dir_all(&path),
                Ok(_) => fs::remove_file(&path),
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error),
            };
            removed.map_err(|error| format!("{}: {error}", path.display()))?;
        }
        let reports = at("reports");
        fs::create_dir(&reports).map_err(|error| format!("{}: {error}", reports.display()))?;
        for (case, report, exit) in &row.reports {
            let written = fs::write(reports.join(case), report).and_then(|()| match exit {
                Some(exit) => fs::write(reports.join(format!("{case}.exit")), format!("{exit}\n")),
                None => Ok(()),
            });
            written.map_err(|error| format!("the report of {case}: {error}"))?;
        }
        let state = self.dir.to_str().expect("the state's path is text");
        let mut command = Command::new("bash");
        command
            .args(["scripts/tool.sh", "quint-check", "--quint"])
            .arg(at("quint"))
            .args(["--workers", "2", "--output"])
            .arg(at("out"))
            .args(row.cases.iter().flat_map(|case| ["--case", *case]))
            .current_dir(at("tree"))
            .env_clear()
            .envs(GIT_ENV)
            .env("LC_ALL", "C.UTF-8")
            .env("PATH", format!("{state}/bin:/usr/bin:/bin"))
            .env("TMPDIR", at("tmp"))
            .env("QUINT_HOME", at("tmp"))
            .env("HOME", &self.dir)
            .env("PROBE", row.probe)
            .env("REPORT", &reports)
            .env("GITHUB_RUN_ID", "7")
            .env("GITHUB_RUN_ATTEMPT", "2")
            .env("QUINT_HOST_RUN", "replay")
            .env("TOOL_UNDER_TEST", TOOL)
            .stdin(Stdio::null());
        let done = bounded(command, LIMIT);
        let stream = |bytes: Vec<u8>| String::from_utf8(bytes).map_err(|error| error.to_string());
        let mut files = BTreeMap::new();
        let out = at("out");
        let mut directories = match fs::symlink_metadata(&out) {
            Ok(entry) if entry.is_dir() => vec![out.clone()],
            Ok(_) => return Err("the output directory is no directory".into()),
            Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(format!("{}: {error}", out.display())),
        };
        while let Some(directory) = directories.pop() {
            let listed = |error: std::io::Error| format!("{}: {error}", directory.display());
            for entry in fs::read_dir(&directory).map_err(listed)? {
                let entry = entry.map_err(listed)?;
                let path = entry.path();
                let name = path.strip_prefix(&out).expect("the entry stands under out");
                let name = name
                    .to_str()
                    .ok_or("an output's name is no UTF-8")?
                    .to_owned();
                let kind = entry.file_type().map_err(listed)?;
                if kind.is_dir() {
                    files.insert(format!("{name}/"), None);
                    directories.push(path);
                } else if kind.is_file() {
                    let bytes = regular(&path).map_err(|error| format!("{name} {error}"))?;
                    files.insert(name, Some(bytes));
                } else {
                    return Err(format!("the output {name} is no file and no directory"));
                }
            }
        }
        Ok(Run {
            code: done.status.code(),
            stdout: stream(done.stdout)?,
            stderr: stream(done.stderr)?,
            files,
        })
    }
}

impl State {
    /// `marked` writes the state's path as `{state}` and a port behind `127.0.0.1:` as `{port}`,
    /// the recorder's markers.
    fn marked(&self, text: &str) -> String {
        let state = self.dir.to_str().expect("the state's path is text");
        PORT.replace_all(&text.replace(state, "{state}"), "127.0.0.1:{port}")
            .into_owned()
    }

    /// `shown` is the marked text of the output `name`. For `results.json` it also writes the
    /// recorder's markers in place of the date, each result's seconds and port, and the revision,
    /// and marks the state's path in the spelling a JSON string gives it, which differs from the
    /// path's own text where the path holds a quote, a backslash or a character outside ASCII.
    ///
    /// # Errors
    ///
    /// `shown` refuses bytes that are no UTF-8 and a record whose revision is not the tree's.
    fn shown(&self, name: &str, bytes: &[u8]) -> Result<String, String> {
        let text = std::str::from_utf8(bytes).map_err(|error| format!("{name}: {error}"))?;
        if name != "results.json" {
            return Ok(self.marked(text));
        }
        let state = self.dir.to_str().expect("the state's path is text");
        let quoted = json::indented_in_order(&Value::String(state.into()));
        let spelled = quoted.trim_end().strip_prefix('"');
        let spelled = spelled.and_then(|rest| rest.strip_suffix('"'));
        let spelled = spelled.ok_or("the state's path has no JSON spelling")?;
        let mut text = self.marked(&text.replace(spelled, "{state}"));
        let revision = REVISION.captures(&text).map(|found| found[1].to_owned());
        if revision.as_deref() != Some(self.revision.as_str()) {
            return Err(format!(
                "{name} names the revision {revision:?}, where the tree stands at {}",
                self.revision
            ));
        }
        text = REVISION
            .replace(&text, regex::NoExpand(r#""revision": "{revision}""#))
            .into_owned();
        for (pattern, marker) in RECORD.iter() {
            text = pattern
                .replace_all(&text, regex::NoExpand(marker))
                .into_owned();
        }
        Ok(text)
    }

    /// `timed` holds the values that the markers replace to what a start gives them: in each log
    /// an endpoint on `127.0.0.1` with a port from 1 to 65,535, and in the record a date in UTC,
    /// one `PASS` line for each result with the result's seconds, and for each result with a port
    /// the number that the result's command and the case's log name as the endpoint.
    fn timed(run: &Run) -> Result<(), String> {
        for (name, bytes) in &run.files {
            let Some(bytes) = bytes.as_ref().filter(|_| name.ends_with("/quint.log")) else {
                continue;
            };
            for found in ENDPOINT.captures_iter(&String::from_utf8_lossy(bytes)) {
                let port = found[1].strip_prefix("127.0.0.1:");
                if !port.is_some_and(|port| matches!(port.parse::<u16>(), Ok(port) if port > 0)) {
                    let endpoint = &found[1];
                    return Err(format!("{name} names the endpoint {endpoint:?}"));
                }
            }
        }
        let Some(Some(bytes)) = run.files.get("results.json") else {
            return Ok(());
        };
        let record = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
        let record = json::parse_unique(record).map_err(|error| error.to_string())?;
        let record = object(&record)?;
        let date = text(record, "date")?;
        if !utc(date) {
            return Err(format!("the date {date:?} is no time in UTC"));
        }
        let results = array(record, "results")?;
        let passes: Vec<_> = PASS.captures_iter(&run.stdout).collect();
        if passes.len() != results.len() {
            let (lines, results) = (passes.len(), results.len());
            return Err(format!("{lines} PASS lines stand for {results} results"));
        }
        for (result, pass) in results.iter().zip(&passes) {
            let result = object(result)?;
            let case = text(result, "case")?;
            let seconds = member(result, "seconds")?;
            let passed = match seconds {
                Value::Float(seconds) if seconds.is_finite() && *seconds >= 0.0 => {
                    &pass[1] == case && pass[2].parse() == Ok(*seconds)
                }
                _ => false,
            };
            if !passed {
                let line = &pass[0];
                return Err(format!(
                    "{case}: the seconds {seconds:?} are not those of the line {line:?}"
                ));
            }
            let port = match member(result, "port")? {
                Value::Null => continue,
                Value::Integer(port) => port.to_string(),
                other => return Err(format!("{case}: {other:?} is no port")),
            };
            let endpoint = format!("127.0.0.1:{port}");
            let words = array(result, "command")?;
            let flag = Value::String("--server-endpoint".into());
            let at = words.iter().position(|word| *word == flag);
            let named = at.and_then(|at| words.get(at + 1));
            let log = match run.files.get(&format!("{case}/quint.log")) {
                Some(Some(log)) => String::from_utf8_lossy(log),
                _ => "".into(),
            };
            let logged = log.contains(&format!("arg=--server-endpoint\narg={endpoint}\n"));
            let valid = matches!(port.parse::<u16>(), Ok(port) if port > 0);
            if !valid || named != Some(&Value::String(endpoint.as_str().into())) || !logged {
                return Err(format!(
                    "{case}: the port {port} is not the endpoint of the command and the log"
                ));
            }
        }
        Ok(())
    }

    /// `compared` holds `run` to `row`. Where the row's standard error is the interpreter's
    /// traceback, the tool's is the one line `quint-check: ` and the row's `native` sentence, or
    /// the traceback's sentence for a row with no `native`.
    pub(super) fn compared(&self, row: &Row<'_>, run: &Run) -> Result<(), String> {
        if run.code != Some(row.exit) {
            let (code, exit) = (run.code, row.exit);
            return Err(format!("the exit is {code:?}, recorded {exit}"));
        }
        let stdout = self.marked(&run.stdout);
        let stdout = PASS_SECONDS.replace_all(&stdout, "${1}{seconds}${2}");
        if stdout != row.stdout {
            return Err(format!("standard output differs: {stdout:?}"));
        }
        let said = row
            .refusal
            .map(|(_, sentence)| (sentence, row.native.as_deref().unwrap_or(sentence)));
        let wanted = match said {
            Some((_, native)) if !row.stderr.is_empty() => format!("quint-check: {native}\n"),
            _ => row.stderr.to_owned(),
        };
        let stderr = self.marked(&run.stderr);
        if stderr != wanted {
            return Err(format!("standard error differs: {stderr:?}"));
        }
        let marker = self.dir.join("python-started");
        match fs::symlink_metadata(&marker) {
            Err(error) if error.kind() == ErrorKind::NotFound => (),
            Ok(_) => return Err("the run started python3".into()),
            Err(error) => return Err(format!("{}: {error}", marker.display())),
        }
        Self::timed(run)?;
        for (name, entry) in &row.files {
            let Some(found) = run.files.get(*name) else {
                return Err(format!("the output {name} is missing"));
            };
            let same = match (entry, found) {
                (Entry::Directory, None) => true,
                (Entry::Digest(digest), Some(bytes)) if name.ends_with(".qnt") => {
                    hexdigest(bytes) == *digest
                }
                (Entry::Digest(digest), Some(bytes)) => {
                    hexdigest(self.shown(name, bytes)?.as_bytes()) == *digest
                }
                (Entry::Text(text), Some(bytes)) => {
                    let shown = self.shown(name, bytes)?;
                    match said {
                        Some((sentence, native)) => shown == text.replace(sentence, native),
                        None => shown == *text,
                    }
                }
                (Entry::Directory, Some(_)) | (_, None) => false,
            };
            if !same {
                return Err(format!("the output {name} differs"));
            }
        }
        match run
            .files
            .keys()
            .find(|name| !row.files.contains_key(name.as_str()))
        {
            Some(name) => Err(format!("the output {name} is not recorded")),
            None => Ok(()),
        }
    }
}
