//! [`State`] is the replay's scratch directory with its Git tree, and [`State::start`] runs the tool
//! once in it. [`State::compared`] validates the run's raw port, seconds and date, writes the
//! recorder's markers and compares the run with a row.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use regex::Regex;

use super::corpus::{Corpus, Entry, Row, array, member, object, string, text};
use crate::pre_push_checks::push::{fresh, top};
use crate::restart::{bounded, executable};
use crate::scratch_support::scratch_root;

const TOOL: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const LIMIT: Duration = Duration::from_secs(120);
/// The time a start's processes have to leave the state directory once the tool has ended.
const QUIET: Duration = Duration::from_secs(5);

/// The stand-in of `python3`: a start of it leaves `python-started` in the state directory.
const PYTHON3: &str = "#!/bin/sh\n: > \"$HOME/python-started\"\nexit 97\n";
/// The entries of the state directory between two starts.
const HELD: [&str; 6] = ["bin", "out", "quint", "reports", "tmp", "tree"];
const GIT_ENV: [(&str, &str); 3] = [
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_ATTR_NOSYSTEM", "1"),
];

static PORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"127\.0\.0\.1:[0-9]+").unwrap());
static ENDPOINT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^127\.0\.0\.1:([1-9][0-9]{0,4})$").unwrap());
static PASS_SECONDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(PASS [^\n]+ \()[0-9]+\.[0-9]+(s\))$").unwrap());
static PASSED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^PASS ([^\n]+) \(((?:0|[1-9][0-9]*)\.[0-9][1-9]?)s\)$").unwrap()
});
static SECONDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^      "seconds": ([^,\n]*),$"#).unwrap());
static REVISION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""revision": "([0-9a-f]{40})""#).unwrap());
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    let day = "([0-9]{4})-([0-9]{2})-([0-9]{2})";
    let time = r"([0-9]{2}):([0-9]{2}):([0-9]{2})(\.[0-9]{6})?";
    Regex::new(&format!(r"^{day}T{time}\+00:00$")).unwrap()
});
static ERROR_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\berror\b").unwrap());
static RECORD: LazyLock<[(Regex, &str); 3]> = LazyLock::new(|| {
    [
        (r#""date": "[^"]+""#, r#""date": "{date}""#),
        (r#""seconds": [0-9.e-]+"#, r#""seconds": "{seconds}""#),
        (r#""port": [0-9]+"#, r#""port": "{port}""#),
    ]
    .map(|(pattern, marker)| (Regex::new(pattern).unwrap(), marker))
});

/// A scratch directory with the corpus's stand-ins and the Git tree `tree`, which holds the
/// launcher, the checkout's models and the corpus's model in one commit. Its drop removes the
/// directory.
pub(super) struct State {
    pub(super) dir: PathBuf,
    revision: String,
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// What one start left: the exit code, both streams, each entry under the output directory, a
/// directory's name ending in `/` and holding no bytes, whether the stand-in of `python3` left its
/// marker, each entry the start added to the state directory or to its `tmp`, and a process that
/// still works in the state directory.
#[derive(Clone)]
pub(super) struct Run {
    pub(super) code: Option<i32>,
    pub(super) stdout: String,
    pub(super) stderr: String,
    pub(super) files: BTreeMap<String, Option<Vec<u8>>>,
    pub(super) python: bool,
    pub(super) stray: Vec<String>,
    pub(super) process: Option<String>,
}

/// `usable` refuses a state path that changes what the tool judges or starts: the stand-in of
/// Quint writes the path into the log, where the word `error` fails a typecheck, and the path
/// stands in `PATH`, which a colon splits.
pub(super) fn usable(path: &str) -> Result<(), String> {
    if ERROR_WORD.is_match(path) {
        return Err(format!(
            "{path}: the scratch path holds the word error, which fails every typecheck's log"
        ));
    }
    if path.contains(':') {
        return Err(format!(
            "{path}: the scratch path holds a colon, which splits the search path"
        ));
    }
    Ok(())
}

impl State {
    pub(super) fn new(corpus: &Corpus<'_>) -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        Self::under(&root, corpus, None)
    }

    /// `under` makes the state in a new directory of `root`. The state owns the directory from its
    /// making, so a panic of a later step removes it. Git copies no template into the tree and
    /// runs no hook; `template` is the `GIT_TEMPLATE_DIR` its starts are given.
    pub(super) fn under(root: &Path, corpus: &Corpus<'_>, template: Option<&Path>) -> Self {
        let mut state = State {
            dir: fresh(root, "quint-starts-"),
            revision: String::new(),
        };
        let dir = state.dir.clone();
        if let Err(refusal) = usable(dir.to_str().expect("the state's path is text")) {
            panic!("{refusal}");
        }
        for sub in ["bin", "tmp", "tree/scripts", "tree/quint"] {
            fs::create_dir_all(dir.join(sub)).expect("the state's directories are made");
        }
        executable(&dir.join("quint"), corpus.quint);
        executable(&dir.join("bin/java"), corpus.java);
        executable(&dir.join("bin/python3"), PYTHON3);
        executable(&dir.join("tree/scripts/tool.sh"), corpus.launcher);
        crate::quint_check::pinned(&dir.join("tree"));
        let models = dir.join("tree/quint");
        let own = format!("{}.qnt", corpus.family);
        for entry in fs::read_dir(top().join("quint")).expect("the models list") {
            let path = entry.expect("the models list").path();
            let name = path.file_name().expect("a model has a name");
            if path.extension().is_some_and(|extension| extension == "qnt") && name != own.as_str()
            {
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
                .env("HOME", &dir)
                .envs(GIT_ENV)
                .stdin(Stdio::null());
            if let Some(template) = template {
                git.env("GIT_TEMPLATE_DIR", template);
            }
            let done = bounded(git, LIMIT);
            let shown = String::from_utf8_lossy(&done.stderr);
            assert!(done.status.success(), "git {words:?}: {shown}");
            String::from_utf8(done.stdout).expect("git writes UTF-8")
        };
        git(&["-c", "init.defaultBranch=main", "init", "-q", "--template="]);
        git(&["add", "."]);
        git(&[
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "-q",
            "-m",
            "tree",
        ]);
        state.revision = git(&["rev-parse", "HEAD"]).trim().to_owned();
        state
    }

    /// `working` names a process whose working directory lies in the state directory. A process
    /// whose directory the kernel does not show to this user, or that ended behind the listing, is
    /// none of the start's. Neither is a process whose directory's path is too long for the kernel
    /// to return, which reads as `ENAMETOOLONG`: the state directory's path is short and no start
    /// nests a directory that far below it, so that process works outside it.
    fn working(&self) -> Result<Option<String>, String> {
        let listed = |error: std::io::Error| format!("/proc: {error}");
        for entry in fs::read_dir("/proc").map_err(listed)? {
            let entry = entry.map_err(listed)?;
            let name = entry.file_name();
            let Some(id) = name.to_str() else { continue };
            if !id.bytes().all(|digit| digit.is_ascii_digit()) {
                continue;
            }
            match fs::read_link(entry.path().join("cwd")) {
                Ok(directory) if directory.starts_with(&self.dir) => {
                    return Ok(Some(format!("process {id} in {}", directory.display())));
                }
                Ok(_) => (),
                Err(error) => match error.raw_os_error() {
                    Some(libc::ENOENT | libc::ESRCH | libc::EACCES | libc::ENAMETOOLONG) => (),
                    _ => return Err(format!("/proc/{id}/cwd: {error}")),
                },
            }
        }
        Ok(None)
    }

    /// `lingering` looks for a process of [`State::working`] until none is left or `within` has
    /// passed, and names the one the last look found.
    pub(super) fn lingering(&self, within: Duration) -> Result<Option<String>, String> {
        let started = Instant::now();
        loop {
            let found = self.working()?;
            if found.is_none() || started.elapsed() >= within {
                return Ok(found);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// `stray` lists each entry of the state directory outside [`HELD`] and the marker of
    /// `python3`, and each entry of `tmp`.
    fn stray(&self) -> Result<Vec<String>, String> {
        let mut stray = Vec::new();
        for (directory, prefix) in [(self.dir.clone(), ""), (self.dir.join("tmp"), "tmp/")] {
            let listed = |error: std::io::Error| format!("{}: {error}", directory.display());
            for entry in fs::read_dir(&directory).map_err(listed)? {
                let name = entry.map_err(listed)?.file_name();
                let name = name
                    .to_str()
                    .ok_or("an entry's name is no UTF-8")?
                    .to_owned();
                let held = prefix.is_empty()
                    && (HELD.contains(&name.as_str()) || name == "python-started");
                if !held {
                    stray.push(format!("{prefix}{name}"));
                }
            }
        }
        stray.sort_unstable();
        Ok(stray)
    }
}

impl State {
    /// `start` runs `bash scripts/tool.sh quint-check` on the row's cases in the tree, under the
    /// recorder's environment with `TOOL_UNDER_TEST` set to the `kestrike-tools` binary of this
    /// build, over the row's reports and a new output directory.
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
        let process = self.lingering(QUIET)?;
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
                    let bytes = fs::read(&path).map_err(|error| format!("{name}: {error}"))?;
                    files.insert(name, Some(bytes));
                } else {
                    return Err(format!("the output {name} is no file and no directory"));
                }
            }
        }
        let marker = at("python-started");
        let python = marker
            .try_exists()
            .map_err(|error| format!("{}: {error}", marker.display()))?;
        Ok(Run {
            code: done.status.code(),
            stdout: stream(done.stdout)?,
            stderr: stream(done.stderr)?,
            files,
            python,
            stray: self.stray()?,
            process,
        })
    }
}

/// `unescaped` writes `{state}` for the spelling of the path `state` inside a JSON string, where
/// the tool's record escapes a quote, a backslash and each code point outside ASCII.
pub(super) fn unescaped(text: &str, state: &str) -> String {
    let quoted = json::indented_in_order(&Value::String(state.into()));
    let spelled = &quoted[1..quoted.len() - 1];
    text.replace(spelled, "{state}")
}

fn port(word: &str) -> Result<u16, String> {
    let digits = ENDPOINT.captures(word).map(|found| found[1].to_owned());
    let port = digits.and_then(|digits| digits.parse::<u16>().ok());
    port.ok_or_else(|| format!("{word:?} is no endpoint of a localhost port"))
}

/// `endpoint` reads the word behind `--server-endpoint` among `words` as a port.
fn endpoint<'a>(mut words: impl Iterator<Item = &'a str>) -> Result<Option<u16>, String> {
    if !words.by_ref().any(|word| word == "--server-endpoint") {
        return Ok(None);
    }
    port(words.next().ok_or("--server-endpoint stands last")?).map(Some)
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
    /// recorder's markers in place of the state's path as a JSON string spells it, the date, each
    /// result's seconds and port, and the revision.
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
        let mut text = self.marked(&unescaped(text, state));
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

    /// `raw` validates the values of `run` that the markers replace. Each case's log names a
    /// localhost endpoint of a port from 1 to 65535 behind `--server-endpoint` or no endpoint. The
    /// record's date is a UTC time in the form the script writes. Each result's port is the port
    /// of its command's endpoint and of its case's log, or null where neither names one, and its
    /// seconds are written as the case's `PASS` line writes them: the shortest decimal form of a
    /// value rounded to two places, which holds one decimal or two with a last digit above 0.
    fn raw(&self, row: &Row<'_>, run: &Run) -> Result<(), String> {
        let mut endpoints = BTreeMap::new();
        for case in &row.cases {
            let name = format!("{case}/quint.log");
            let Some(Some(bytes)) = run.files.get(&name) else {
                continue;
            };
            let log = std::str::from_utf8(bytes).map_err(|error| format!("{name}: {error}"))?;
            let words = log.lines().filter_map(|line| line.strip_prefix("arg="));
            if let Some(port) = endpoint(words).map_err(|error| format!("{name}: {error}"))? {
                endpoints.insert(*case, port);
            }
        }
        let Some(Some(bytes)) = run.files.get("results.json") else {
            return Ok(());
        };
        let written =
            std::str::from_utf8(bytes).map_err(|error| format!("results.json: {error}"))?;
        let record =
            json::parse_unique(written).map_err(|error| format!("results.json: {error}"))?;
        let seconds: Vec<&str> = SECONDS
            .captures_iter(written)
            .filter_map(|found| Some(found.get(1)?.as_str()))
            .collect();
        plausible(object(&record)?, &seconds, &endpoints, &run.stdout)
            .map_err(|error| format!("results.json: {error}"))
    }
}

/// `utc` passes a date of the form `YYYY-MM-DDTHH:MM:SS+00:00`, with six digits of a second's
/// fraction or none, that names a day of the calendar and a time of the day.
fn utc(date: &str) -> bool {
    let Some(found) = DATE.captures(date) else {
        return false;
    };
    let field = |at: usize| found[at].parse::<u32>().unwrap_or(u32::MAX);
    let (year, month, day) = (field(1), field(2), field(3));
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    year >= 1 && (1..=days).contains(&day) && field(4) < 24 && field(5) < 60 && field(6) < 60
}

/// `plausible` validates the record's date and each result's port and seconds, as [`State::raw`]
/// states. `seconds` holds the text of each result's seconds as the record writes it, in the
/// results' order.
fn plausible(
    record: &Object,
    seconds: &[&str],
    endpoints: &BTreeMap<&str, u16>,
    stdout: &str,
) -> Result<(), String> {
    let date = text(record, "date")?;
    if !utc(date) {
        return Err(format!(
            "the date {date:?} is no UTC time of the script's form"
        ));
    }
    let printed: BTreeMap<&str, &str> = PASSED
        .captures_iter(stdout)
        .filter_map(|found| Some((found.get(1)?.as_str(), found.get(2)?.as_str())))
        .collect();
    let results = array(record, "results")?;
    if results.len() != seconds.len() {
        let (written, results) = (seconds.len(), results.len());
        return Err(format!(
            "the record writes {written} seconds for {results} results"
        ));
    }
    for (result, seconds) in results.iter().zip(seconds) {
        let result = object(result)?;
        let case = text(result, "case")?;
        let words = array(result, "command")?
            .iter()
            .map(string)
            .collect::<Result<Vec<_>, _>>()?;
        let commanded = endpoint(words.into_iter()).map_err(|error| format!("{case}: {error}"))?;
        let held = match member(result, "port")? {
            Value::Null => None,
            Value::Integer(held) => match held.to_string().parse::<u16>() {
                Ok(held) if held != 0 => Some(held),
                _ => return Err(format!("{case}: {held} is no port")),
            },
            other => return Err(format!("{case}: {other:?} is no port")),
        };
        let logged = endpoints.get(case).copied();
        if held != commanded || held != logged {
            return Err(format!(
                "{case}: the port {held:?} is not the endpoint of the command, {commanded:?}, and of the log, {logged:?}"
            ));
        }
        let passed = printed.get(case).copied();
        if passed != Some(*seconds) {
            return Err(format!(
                "{case}: the seconds {seconds} are not those of the PASS line, {passed:?}"
            ));
        }
    }
    Ok(())
}

impl State {
    /// `compared` holds `run` to `row`: the exit code, standard output with the seconds of each
    /// `PASS` line written as `{seconds}`, standard error, and each entry under the output
    /// directory by its name, in both directions. Where the row's standard error is the
    /// interpreter's traceback, the tool's is the one line `quint-check: ` and the traceback's
    /// sentence. `compared` refuses a run that started the stand-in of `python3`, that left a
    /// process or an entry of its own in the state directory, or whose raw values [`State::raw`]
    /// refuses.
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
        let wanted = match row.refusal {
            Some((_, sentence)) if !row.stderr.is_empty() => format!("quint-check: {sentence}\n"),
            _ => row.stderr.to_owned(),
        };
        let stderr = self.marked(&run.stderr);
        if stderr != wanted {
            return Err(format!("standard error differs: {stderr:?}"));
        }
        if run.python {
            return Err("the run started python3".into());
        }
        if let Some(process) = &run.process {
            return Err(format!("the run left {process}"));
        }
        if let Some(name) = run.stray.first() {
            return Err(format!("the run left {name} in the state directory"));
        }
        self.raw(row, run)?;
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
                (Entry::Text(text), Some(bytes)) => self.shown(name, bytes)? == *text,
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

/// A sleeper works below twenty nested directories of 250 characters, outside a state directory
/// whose path is short, and the kernel answers a read of the sleeper's working directory with
/// `ENAMETOOLONG`. [`State::working`] passes over the sleeper. The case rejects a reader that ends
/// with an error at a working directory it cannot read: that reader fails a start while a process
/// of another case works below a path of that length.
///
/// Each half of the nesting stands under a path the kernel takes, and the sleeper starts in the
/// lower half before the rename that puts that half below the upper one.
#[test]
fn working_passes_over_a_process_whose_working_directory_is_too_long_to_read() {
    let deep = super::Kept::new("quint-starts-deep-");
    let state = State {
        dir: fresh(deep.0.parent().expect("the scratch root"), "quint-starts-"),
        revision: String::new(),
    };
    let name = "0".repeat(250);
    let nested = |top: &str| (0..10).fold(deep.0.join(top), |path, _| path.join(&name));
    let (upper, lower) = (nested("upper"), nested("lower"));
    fs::create_dir_all(&upper).expect("the upper half is made");
    fs::create_dir_all(&lower).expect("the lower half is made");
    let mut sleeper = Command::new("/usr/bin/sleep")
        .arg("30")
        .current_dir(&lower)
        .stdin(Stdio::null())
        .spawn()
        .expect("sleep starts");
    let moved = fs::rename(deep.0.join("lower"), upper.join("lower"));
    let link = format!("/proc/{}/cwd", sleeper.id());
    let unread = fs::read_link(link).map_err(|error| error.raw_os_error());
    let found = state.working();
    let ended = sleeper.kill().and_then(|()| sleeper.wait());
    moved.expect("the lower half moves below the upper half");
    assert_eq!(
        unread,
        Err(Some(libc::ENAMETOOLONG)),
        "the kernel returns no path for the sleeper's working directory"
    );
    assert_eq!(found, Ok(None));
    ended.expect("the sleeper is killed and reaped");
}
