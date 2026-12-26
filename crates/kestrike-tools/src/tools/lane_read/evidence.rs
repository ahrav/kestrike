//! `evidence` checks `EVIDENCE` before the lane writes, removes, or opens any entry beneath it.
//! `evidence` performs a read-only check of the physical path: the nearest existing entry with
//! its links resolved, followed by the remaining steps as named.
//!
//! Invariant: every path `evidence` passes lies outside each repository's Git directory and
//! common directory.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::environ::Environ;
use crate::git::{caller_environ, git_spawned};
use crate::judge_quint::own;
use crate::process::{Interrupt, captured_within, refuse_ignored_sigchld};
use crate::tools::json_field::document::Stop;

/// Each Git child has this long to exit and close both streams.
const GIT_LIMIT: Duration = Duration::from_secs(60);

/// After the Git timeout, the caller allows 10 seconds for the child to exit and be reaped.
const REAP_GRACE: Duration = Duration::from_secs(10);

/// The exit status of a refusal that the lane reports on standard error.
const REFUSED: u8 = 1;

/// The exit status of a refusal that the lane records in `failure.txt` under `EVIDENCE`.
const RECORDED: u8 = 3;

/// A Quint run or shard removes these records before its first step.
const RUN_RECORDS: [&str; 10] = [
    "results.json",
    "quint.exit",
    "quint.argv",
    "report.json",
    "receipt.json",
    "credit.json",
    "exit.txt",
    "failure.txt",
    "cargo-config.json",
    "config.txt",
];

const RUN_ALONE: [&str; 4] = ["results.json", "quint.exit", "quint.argv", "quint"];

/// A Quint join removes the first seven entries, and its judge writes the last four.
const JOINED: [&str; 9] = [
    "failure.txt",
    "cargo-config.json",
    "config.txt",
    "credit.json",
    "exit.txt",
    "report.json",
    "receipt.json",
    "quint-shards.json",
    "pins.txt",
];

/// The caller's use of `EVIDENCE`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    /// A lane writes and removes records by name.
    Lane,
    /// A Quint run or shard removes entries anywhere under `EVIDENCE`.
    Run,
    /// A Quint join removes the first seven [`JOINED`] entries, and its judge writes the last four.
    Join,
}

impl Kind {
    fn of(word: &OsStr) -> Option<Self> {
        match word.to_str()? {
            "lane" => Some(Self::Lane),
            "run" => Some(Self::Run),
            "join" => Some(Self::Join),
            _ => None,
        }
    }

    fn lead(self) -> &'static str {
        match self {
            Self::Lane => "a lane writes and removes its records under EVIDENCE",
            Self::Run => "a Quint run removes the earlier records under EVIDENCE",
            Self::Join => "a Quint join removes the earlier records under EVIDENCE",
        }
    }

    fn whose(self) -> &'static str {
        match self {
            Self::Lane => "whose records a lane writes and removes",
            Self::Run => "whose earlier records a Quint run removes",
            Self::Join => "whose earlier records a Quint join removes",
        }
    }
}

/// `recorded` is true when the lane writes `sentence` to `failure.txt` under `EVIDENCE`.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Refusal {
    pub(super) sentence: String,
    pub(super) recorded: bool,
}

fn refused(sentence: String) -> Refusal {
    Refusal {
        sentence,
        recorded: false,
    }
}

/// `environ` is the environment of each Git child, `top` the directory a Quint lane runs in, and
/// `limit` the time each Git child has to exit and close both streams. `said` collects text for
/// standard error.
pub(super) struct Reader<'a> {
    pub(super) environ: &'a Environ,
    pub(super) top: &'a Path,
    pub(super) limit: Duration,
    pub(super) grace: Duration,
    pub(super) start: Start,
    pub(super) said: Vec<u8>,
}

pub(super) type Start = fn(&Environ, &[OsString], Duration) -> Result<Output, String>;

fn bytes(path: &Path) -> &[u8] {
    path.as_os_str().as_bytes()
}

fn path_of(bytes: &[u8]) -> PathBuf {
    PathBuf::from(OsString::from_vec(bytes.to_vec()))
}

/// A symbolic link with a missing target counts as an entry.
fn stands(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// The `.` lookup requires search permission on the resolved directory itself.
fn entered(path: &Path) -> Option<PathBuf> {
    let resolved = fs::canonicalize(path).ok()?;
    fs::metadata(resolved.join(".")).is_ok().then_some(resolved)
}

/// `physical` preserves every byte of the suffix following the resolved directory.
pub(super) fn physical(evidence: &Path) -> Option<PathBuf> {
    let mut standing = bytes(evidence).to_vec();
    let mut absent = Vec::new();
    while !standing.is_empty() && !stands(&path_of(&standing)) {
        let cut = standing.iter().rposition(|byte| *byte == b'/')?;
        absent.splice(0..0, standing[cut..].iter().copied());
        standing.truncate(cut);
    }
    if standing.is_empty() {
        standing.push(b'/');
    }
    let mut resolved = bytes(&entered(&path_of(&standing))?).to_vec();
    if resolved == b"/" {
        resolved.clear();
    }
    resolved.extend(absent);
    if resolved.is_empty() {
        resolved.push(b'/');
    }
    Some(path_of(&resolved))
}

fn looked(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)) => {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

fn shaped(directory: &Path) -> io::Result<bool> {
    Ok(looked(&directory.join("HEAD"))?
        && (looked(&directory.join("objects"))? || looked(&directory.join("commondir"))?))
}

fn line(output: &Output) -> Option<&[u8]> {
    output
        .status
        .success()
        .then(|| output.stdout.strip_suffix(b"\n"))
        .flatten()
}

pub(super) fn read(
    environ: &Environ,
    words: &[OsString],
    limit: Duration,
) -> Result<Output, String> {
    within(limit, || {
        git_spawned(environ, |git| {
            git.args(words)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            Ok(())
        })
    })
}

pub(super) fn within(
    limit: Duration,
    started: impl FnOnce() -> io::Result<Child>,
) -> Result<Output, String> {
    refuse_ignored_sigchld()?;
    let cutoff = Instant::now().checked_add(limit);
    let child = started().map_err(|error| format!("git did not start: {error}"))?;
    let left = cutoff.map_or(limit, |cutoff| {
        cutoff.saturating_duration_since(Instant::now())
    });
    match captured_within(child, left, &Interrupt::new()) {
        Ok(Ok(Some(output))) => Ok(output),
        Ok(Ok(None)) => Err(format!(
            "git did not end within {} seconds",
            limit.as_secs_f64()
        )),
        Ok(Err(error)) => Err(format!("git's capture failed: {error}")),
        Err(stop) => Err(format!("signal {} interrupted git", stop.0)),
    }
}

/// `bounded` returns `None` if `wait` expires before `work` produces a result.
pub(super) fn bounded<T: Send + 'static>(
    wait: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> io::Result<Option<T>> {
    let (answer, answered) = mpsc::channel();
    thread::Builder::new().spawn(move || drop(answer.send(work())))?;
    Ok(answered.recv_timeout(wait).ok())
}

impl Reader<'_> {
    fn git(&mut self, words: &[&OsStr]) -> Option<Output> {
        let environ = self.environ.clone();
        let owned: Vec<OsString> = words.iter().map(|word| (*word).to_owned()).collect();
        let (limit, start) = (self.limit, self.start);
        let wait = limit.saturating_add(self.grace);
        let ended = match bounded(wait, move || start(&environ, &owned, limit)) {
            Ok(Some(ended)) => ended,
            Ok(None) => Err(format!(
                "cleanup timeout: git gave no answer within {} seconds of its start",
                wait.as_secs_f64()
            )),
            Err(error) => Err(format!("the thread that starts git was not made: {error}")),
        };
        ended
            .map_err(|reason| {
                self.said
                    .extend_from_slice(format!("lane-read: {reason}\n").as_bytes());
            })
            .ok()
    }
}

fn shown(path: &Path) -> String {
    path.display().to_string()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn holds(path: &[u8], step: &[u8]) -> bool {
    let mut whole = Vec::with_capacity(path.len() + 2);
    whole.push(b'/');
    whole.extend_from_slice(path);
    whole.push(b'/');
    whole.windows(step.len()).any(|window| window == step)
}

fn same_entry(first: &Path, second: &Path) -> bool {
    match (fs::metadata(first), fs::metadata(second)) {
        (Ok(first), Ok(second)) => first.dev() == second.dev() && first.ino() == second.ino(),
        _ => false,
    }
}

/// `names` accepts a `.git` file of at most 1 MiB.
const GIT_FILE: u64 = 1 << 20;

/// `names` returns true when `above/.git` is the directory `found`, or is a regular file whose
/// `gitdir: ` path, resolved against `above`, is `found`. `names` opens the entry once, checks
/// the opened file's type and reads through the same descriptor.
fn names(above: &Path, found: &Path) -> bool {
    let opened = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(above.join(".git"));
    let Some((mut entry, kind)) = opened
        .and_then(|entry| entry.metadata().map(|kind| (entry, kind)))
        .ok()
    else {
        return false;
    };
    if kind.is_dir() {
        return fs::metadata(found)
            .is_ok_and(|found| found.dev() == kind.dev() && found.ino() == kind.ino());
    }
    let mut line = Vec::new();
    let whole = kind.is_file()
        && entry
            .by_ref()
            .take(GIT_FILE + 1)
            .read_to_end(&mut line)
            .is_ok_and(|read| u64::try_from(read).is_ok_and(|read| read <= GIT_FILE));
    let end = line
        .iter()
        .rposition(|byte| !matches!(byte, b'\n' | b'\r'))
        .map_or(0, |last| last + 1);
    match line[..end].strip_prefix(b"gitdir: ") {
        Some(named) if whole && !named.is_empty() => same_entry(found, &above.join(path_of(named))),
        _ => false,
    }
}

fn found(
    root: &Path,
    hit: &dyn Fn(&fs::DirEntry) -> io::Result<bool>,
) -> io::Result<Option<PathBuf>> {
    let mut pending = vec![fs::read_dir(root)?];
    while let Some(entries) = pending.last_mut() {
        let Some(entry) = entries.next() else {
            pending.pop();
            continue;
        };
        let entry = entry?;
        if hit(&entry)? {
            return Ok(Some(entry.path()));
        }
        if entry.file_type()?.is_dir() {
            pending.push(fs::read_dir(entry.path())?);
        }
    }
    Ok(None)
}

fn nested(root: &Path) -> io::Result<Option<PathBuf>> {
    found(root, &|entry| Ok(entry.file_name() == ".git"))
}

fn shape_under(tree: &Path) -> io::Result<Option<PathBuf>> {
    if shaped(tree)? {
        return Ok(Some(tree.to_path_buf()));
    }
    found(tree, &|entry| {
        Ok(entry.file_name() == ".git" || entry.file_type()?.is_dir() && shaped(&entry.path())?)
    })
}

impl Reader<'_> {
    fn heard(&mut self, words: &[&OsStr]) -> Option<Output> {
        let output = self.git(words)?;
        self.said.extend_from_slice(&output.stderr);
        Some(output)
    }

    fn named(&mut self, directory: &Path, words: &[&str]) -> Option<PathBuf> {
        let mut all = vec![OsStr::new("-C"), directory.as_os_str()];
        all.extend(words.iter().map(OsStr::new));
        let output = self.heard(&all)?;
        line(&output)
            .filter(|found| found.starts_with(b"/"))
            .map(path_of)
    }

    fn tracked(
        &mut self,
        kind: Kind,
        evidence: &str,
        above: &Path,
        resolved: &Path,
    ) -> Option<String> {
        let (lead, whose, at) = (kind.lead(), kind.whose(), shown(above));
        let index = ["rev-parse", "--path-format=absolute", "--git-path", "index"];
        let Some(index) = self.named(above, &index) else {
            return Some(format!(
                "git rev-parse --git-path could not name the index at {at} for {evidence}, {whose}"
            ));
        };
        if !index.exists() {
            let read = [
                OsStr::new("-C"),
                above.as_os_str(),
                OsStr::new("symbolic-ref"),
                OsStr::new("HEAD"),
            ];
            let branch = self
                .heard(&read)
                .filter(|output| output.status.success())
                .map(|output| {
                    let end = output
                        .stdout
                        .iter()
                        .rposition(|byte| *byte != b'\n')
                        .map_or(0, |last| last + 1);
                    output.stdout[..end].to_vec()
                });
            let Some(branch) = branch.filter(|branch| branch.starts_with(b"refs/")) else {
                return Some(format!(
                    "git symbolic-ref could not name the branch of HEAD at {at} for {evidence}, {whose}"
                ));
            };
            let exists = [
                OsStr::new("-C"),
                above.as_os_str(),
                OsStr::new("show-ref"),
                OsStr::new("--exists"),
                OsStr::from_bytes(&branch),
            ];
            match self.git(&exists).and_then(|output| output.status.code()) {
                Some(0) => {
                    return Some(format!(
                        "{lead}, and the repository at {at} holds a commit and no index, so Git lists \
                         no tracked entry under {evidence}"
                    ));
                }
                Some(2) => {}
                _ => {
                    return Some(format!(
                        "git show-ref could not read {} at {at} for {evidence}, {whose}",
                        text(&branch)
                    ));
                }
            }
        }
        let paths: Vec<PathBuf> = match kind {
            Kind::Join => JOINED.iter().map(|name| resolved.join(name)).collect(),
            Kind::Lane | Kind::Run => vec![resolved.to_path_buf()],
        };
        for pin in [Some("--work-tree=."), None] {
            let mut words: Vec<&OsStr> =
                ["-c", "core.fsmonitor=false", "--literal-pathspecs", "-C"]
                    .iter()
                    .map(OsStr::new)
                    .collect();
            words.push(above.as_os_str());
            words.extend(pin.map(OsStr::new));
            words.extend(["ls-files", "--full-name", "--"].iter().map(OsStr::new));
            words.extend(paths.iter().map(|path| path.as_os_str()));
            let unlisted = format!("git ls-files could not list {evidence}, {whose}");
            let Some(output) = self.git(&words) else {
                return Some(unlisted);
            };
            let first = output
                .stdout
                .split(|byte| *byte == b'\n')
                .next()
                .unwrap_or_default();
            if output.status.success() && !first.is_empty() {
                return Some(format!(
                    "{lead}, and Git tracks {} under {evidence}",
                    text(first)
                ));
            }
            if !output.status.success() || !output.stderr.is_empty() || !output.stdout.is_empty() {
                self.said.extend_from_slice(&output.stdout);
                self.said.extend_from_slice(&output.stderr);
                return Some(unlisted);
            }
        }
        None
    }

    fn git_directory(&mut self, kind: Kind, evidence: &str, resolved: &Path) -> Option<String> {
        let (lead, whose) = (kind.lead(), kind.whose());
        if holds(bytes(resolved), b"/.git/") {
            return Some(format!(
                "{lead}, and {evidence} stands in a directory named .git"
            ));
        }
        for above in resolved.ancestors() {
            let at = shown(above);
            let marks = shaped(above).and_then(|shape| Ok((shape, looked(&above.join(".git"))?)));
            let (shape, marked) = match marks {
                Ok(marks) => marks,
                Err(error) => return Some(self.unsearched(&at, kind, &error)),
            };
            if shape {
                return Some(format!(
                    "{lead}, and {evidence} stands in the Git directory {at}"
                ));
            }
            if !marked {
                continue;
            }
            let entry = above.join(".git");
            let filed = fs::metadata(&entry).is_ok_and(|status| status.is_file());
            for (word, name) in [
                ("--git-dir", "Git directory"),
                ("--git-common-dir", "common directory"),
            ] {
                let found = self
                    .named(above, &["rev-parse", "--path-format=absolute", word])
                    .and_then(|found| entered(&found));
                let Some(found) = found else {
                    return Some(format!(
                        "git rev-parse {word} could not name a directory at {at} for {evidence}, {whose}"
                    ));
                };
                if word == "--git-dir" && !filed && entered(&entry).as_ref() != Some(&found) {
                    return Some(format!(
                        "git rev-parse --git-dir passes over {} and names {} for {evidence}, {whose}",
                        shown(&entry),
                        shown(&found)
                    ));
                }
                if resolved.starts_with(&found) {
                    return Some(format!(
                        "{lead}, and {evidence} stands in the {name} {}",
                        shown(&found)
                    ));
                }
                if word == "--git-dir" && !names(above, &found) {
                    return Some(format!(
                        "{lead}, and at {at} git rev-parse --git-dir names {}, neither the entry \
                         .git there nor the directory that entry's gitdir line names, so Git \
                         lists the tracked entries of another repository than the one at {at}",
                        shown(&found)
                    ));
                }
            }
            if let Some(refusal) = self.tracked(kind, evidence, above, resolved) {
                return Some(refusal);
            }
        }
        None
    }
}

impl Reader<'_> {
    fn quint(
        &mut self,
        kind: Kind,
        evidence: &Path,
        named: &str,
        shard: Option<&str>,
        names: &[&str],
    ) -> Option<Refusal> {
        let lead = kind.lead();
        let run = kind == Kind::Run;
        if run && bytes(evidence).contains(&b'\n') {
            return Some(refused(format!(
                "a Quint run writes its records under EVIDENCE, and the name of {named} holds a line feed"
            )));
        }
        if run && evidence.is_symlink() {
            return Some(refused(format!("{lead}, and {named} is a symbolic link")));
        }
        if holds(bytes(evidence), b"/../") {
            return Some(refused(format!("{lead}, and {named} holds a .. step")));
        }
        if same_entry(evidence, self.top) {
            return Some(refused(format!(
                "{lead}, and {named} is the checkout's top"
            )));
        }
        let Some(resolved) = physical(evidence) else {
            return Some(refused(format!(
                "EVIDENCE cannot be entered at {named}, {}",
                kind.whose()
            )));
        };
        if let Some(sentence) = self.git_directory(kind, named, &resolved) {
            return Some(refused(sentence));
        }
        if !run {
            return stands(&resolved.join(".git")).then(|| {
                refused(format!(
                    "{lead}, and {named} holds a Git work tree at {}",
                    shown(&resolved)
                ))
            });
        }
        if stands(&evidence.join("shards")) {
            if let Some(sentence) = self.entries(kind, named, &resolved, names) {
                return Some(refused(sentence));
            }
            let sentence = match shard {
                Some(shard) => format!(
                    "Quint shard {shard} writes its own evidence, and {named} holds shards; name \
                     another evidence directory"
                ),
                None => format!(
                    "a single Quint run judges its own evidence, and {named} holds shards; name \
                     another evidence directory"
                ),
            };
            return Some(Refusal {
                sentence,
                recorded: true,
            });
        }
        if resolved.is_dir() {
            match nested(&resolved) {
                Ok(None) => {}
                Ok(Some(found)) => {
                    let tree = found.parent().map_or_else(String::new, shown);
                    return Some(refused(format!(
                        "{lead}, and {named} holds a Git work tree at {tree}"
                    )));
                }
                Err(error) => {
                    self.said
                        .extend_from_slice(format!("lane-read: {error}\n").as_bytes());
                    return Some(refused(format!(
                        "find could not search {named}, whose earlier records a Quint run removes"
                    )));
                }
            }
        }
        RUN_RECORDS
            .iter()
            .rev()
            .find(|name| {
                let record = resolved.join(name);
                record.is_dir() && !record.is_symlink()
            })
            .map(|name| refused(format!("{lead}, and {named}/{name} is a directory")))
    }

    fn unsearched(&mut self, entry: &str, kind: Kind, error: &io::Error) -> String {
        self.said
            .extend_from_slice(format!("lane-read: {entry}: {error}\n").as_bytes());
        format!("{entry} could not be searched, {}", kind.whose())
    }

    fn entries(
        &mut self,
        kind: Kind,
        named: &str,
        resolved: &Path,
        names: &[&str],
    ) -> Option<String> {
        let lead = kind.lead();
        for name in names {
            let entry = format!("{named}/{name}");
            let status = match fs::symlink_metadata(resolved.join(name)) {
                Ok(status) => status,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Some(self.unsearched(&entry, kind, &error)),
            };
            if status.file_type().is_symlink() {
                return Some(format!("{lead}, and {entry} is a symbolic link"));
            }
            if status.is_file() && status.nlink() == 1 {
                continue;
            }
            if !status.is_dir() {
                return Some(format!(
                    "{lead}, and {entry} is no directory and no regular file with one link"
                ));
            }
            match shape_under(&resolved.join(name)) {
                Ok(None) => {}
                Ok(Some(held)) if held.file_name().is_some_and(|last| last == ".git") => {
                    let tree = held.parent().map_or_else(String::new, shown);
                    return Some(format!(
                        "{lead}, and {entry} holds a Git work tree at {tree}"
                    ));
                }
                Ok(Some(held)) => {
                    return Some(format!(
                        "{lead}, and {entry} holds the Git directory {}",
                        shown(&held)
                    ));
                }
                Err(error) => return Some(self.unsearched(&entry, kind, &error)),
            }
        }
        None
    }

    fn shards(&mut self, named: &str, evidence: &Path) -> Option<String> {
        let lead = format!("the Quint join reads each shard's evidence under {named}/shards");
        let shards = evidence.join("shards");
        let status = fs::symlink_metadata(&shards).ok()?;
        if status.file_type().is_symlink() {
            return Some(format!("{lead}, and {named}/shards is a symbolic link"));
        }
        if !status.is_dir() {
            return None;
        }
        let holds_directory = |entry: io::Result<fs::DirEntry>| {
            entry
                .and_then(|entry| entry.file_type())
                .map(|kind| kind.is_dir())
        };
        let listed = fs::read_dir(&shards).and_then(|entries| {
            entries
                .map(holds_directory)
                .collect::<io::Result<Vec<bool>>>()
        });
        match listed {
            Ok(kinds) if kinds.contains(&true) => RUN_ALONE
                .iter()
                .find(|name| stands(&evidence.join(name)))
                .map(|name| format!("{lead}, and {named}/{name} is a record of a single run")),
            Ok(_) => Some(format!("{lead}, and {named}/shards holds no directory")),
            Err(error) => Some(self.unsearched(&format!("{named}/shards"), Kind::Join, &error)),
        }
    }

    pub(super) fn judged(
        &mut self,
        kind: Kind,
        evidence: &Path,
        shard: Option<&str>,
        names: &[&str],
    ) -> Option<Refusal> {
        let named = shown(evidence);
        let lead = kind.lead();
        if kind == Kind::Lane && holds(bytes(evidence), b"/../") {
            return Some(refused(format!("{lead}, and {named} holds a .. step")));
        }
        if kind != Kind::Lane
            && let Some(refusal) = self.quint(kind, evidence, &named, shard, names)
        {
            return Some(refusal);
        }
        let Some(resolved) = physical(evidence) else {
            return Some(refused(format!(
                "EVIDENCE cannot be entered at {named}, {}",
                kind.whose()
            )));
        };
        if kind == Kind::Lane
            && let Some(sentence) = self.git_directory(kind, &named, &resolved)
        {
            return Some(refused(sentence));
        }
        if kind == Kind::Join
            && let Some(sentence) = self.shards(&named, evidence)
        {
            return Some(refused(sentence));
        }
        let mut all = names.to_vec();
        if kind == Kind::Run {
            all.push("quint");
        }
        self.entries(kind, &named, &resolved, &all).map(refused)
    }
}

pub(super) fn evidence(
    kind: &OsStr,
    path: &OsStr,
    rest: &[OsString],
    usage: &str,
) -> Result<String, Stop> {
    let Some(kind) = Kind::of(kind) else {
        return Err(Stop::refused(format!(
            "{} is no use of EVIDENCE the word judges",
            Path::new(kind).display()
        )));
    };
    if !Path::new(path).is_absolute() {
        return Err(Stop::refused(format!(
            "EVIDENCE names no absolute path: {}",
            Path::new(path).display()
        )));
    }
    let rest: Option<Vec<&str>> = rest.iter().map(|word| word.to_str()).collect();
    let Some(rest) = rest else {
        return Err(Stop::refused("an operand behind PATH is no UTF-8 text"));
    };
    let (shard, names) = match (kind, rest.split_first()) {
        (Kind::Lane, _) => (None, &rest[..]),
        (_, None) => return Err(Stop::exit(2, usage)),
        (_, Some((shard, names))) => (Some(*shard).filter(|shard| !shard.is_empty()), names),
    };
    if let Some(name) = names
        .iter()
        .find(|name| name.is_empty() || name.contains('/') || [".", ".."].contains(*name))
    {
        return Err(Stop::refused(format!(
            "{name:?} names no entry of EVIDENCE"
        )));
    }
    let mut environ = own(&caller_environ());
    environ.retain(|(name, _)| !name.as_bytes().starts_with(b"GIT_TRACE"));
    for target in ["GIT_TRACE2", "GIT_TRACE2_EVENT", "GIT_TRACE2_PERF"] {
        crate::environ::set(&mut environ, target, "0".into());
    }
    let top = std::env::current_dir().unwrap_or_default();
    let mut reader = Reader {
        environ: &environ,
        top: &top,
        limit: GIT_LIMIT,
        grace: REAP_GRACE,
        start: read,
        said: Vec::new(),
    };
    match reader.judged(kind, Path::new(path), shard, names) {
        None => Ok(String::new()),
        Some(refusal) => Err(Stop {
            code: if refusal.recorded { RECORDED } else { REFUSED },
            stdout: format!("{}\n", refusal.sentence),
            stderr: text(&reader.said),
            named: false,
        }),
    }
}

#[cfg(test)]
#[path = "evidence_tests.rs"]
mod tests;
