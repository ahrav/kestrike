//! `sim-host publish`: the loop that builds each new head of `origin/verified`
//! once and stores it. A head's objects are written create-once in the
//! order archive, binary, commit record, and `current.json` is replaced
//! last, so every commit record names objects already stored. A head that
//! is refused is skipped while `origin/verified` names it. Its content
//! refuses it at once, and a build step that fails at the third failure.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};

use crate::build::{self, Commit};
use crate::capture::{self, Halt};
use crate::cli::Publish;
use crate::store::{Bucket, Error, LONG, SHORT};
use crate::{file, host, signal};

const GIT_WAIT: Duration = Duration::from_secs(600);
const BUILD_WAIT: Duration = Duration::from_secs(4 * 3600);
const OUTPUT: u64 = 16 << 20;
/// The failures of a head's two build steps at which it is refused. A
/// compiler that the kernel ended, a full disk and a failed download end a
/// step with the same exit as a head that does not build.
const BUILD_FAILURES: u32 = 3;
const HOST_FAULT: i32 = 4;
const INTERRUPTED: i32 = 5;

pub const RECORD: &str = "publisher.json";
pub const RECORD_BOUND: u64 = 1 << 20;

/// The age in seconds past which the report reads a record of a
/// publisher with this `--interval` as stale: two intervals and
/// [`SHORT`], the wait of one put. The helper measures `--interval` from
/// the return of each put, and the loop measures it from the return of a
/// pass's last put to the start of the next pass.
pub fn stale_after(interval: u64) -> u64 {
    interval.saturating_mul(2).saturating_add(SHORT.as_secs())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Running,
    Published,
    Current,
    Skipped,
    Refused,
    Failed,
}

impl Outcome {
    pub const ALL: [Self; 6] = [
        Self::Running,
        Self::Published,
        Self::Current,
        Self::Skipped,
        Self::Refused,
        Self::Failed,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Published => "published",
            Self::Current => "current",
            Self::Skipped => "skipped",
            Self::Refused => "refused",
            Self::Failed => "failed",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|outcome| outcome.name() == name)
    }

    pub fn failing(self) -> bool {
        match self {
            Self::Refused | Self::Skipped | Self::Failed => true,
            Self::Running | Self::Published | Self::Current => false,
        }
    }
}

#[derive(Default)]
struct Pass {
    step: &'static str,
    head: Option<String>,
    ended: bool,
}

struct Progress {
    pass: Mutex<Pass>,
    changed: Condvar,
}

impl Progress {
    fn new() -> Self {
        let pass = Pass {
            step: "fetch",
            ..Pass::default()
        };
        Self {
            pass: Mutex::new(pass),
            changed: Condvar::new(),
        }
    }

    fn update(&self, change: impl FnOnce(&mut Pass)) {
        change(&mut self.pass.lock().unwrap_or_else(PoisonError::into_inner));
        self.changed.notify_all();
    }

    fn head(&self) -> Option<String> {
        let pass = self.pass.lock().unwrap_or_else(PoisonError::into_inner);
        pass.head.clone()
    }
}

struct Joined<'scope, 'pass> {
    progress: &'pass Progress,
    helper: Option<std::thread::ScopedJoinHandle<'scope, ()>>,
}

impl Drop for Joined<'_, '_> {
    fn drop(&mut self) {
        self.progress.update(|pass| pass.ended = true);
        if let Some(helper) = self.helper.take()
            && helper.join().is_err()
            && !std::thread::panicking()
        {
            eprintln!("sim-host publish: the record's helper thread panicked");
        }
    }
}

fn accompanied<T>(
    progress: &Progress,
    helper: impl FnOnce() + Send,
    pass: impl FnOnce() -> T,
) -> T {
    std::thread::scope(|scope| {
        let helper = match std::thread::Builder::new().spawn_scoped(scope, helper) {
            Ok(helper) => Some(helper),
            Err(error) => {
                eprintln!("sim-host publish: the record's helper thread: {error}");
                None
            }
        };
        let _joined = Joined { progress, helper };
        pass()
    })
}

struct Paths {
    checkout: PathBuf,
    state: PathBuf,
}

fn put_record(
    bucket: &Bucket,
    state: &Path,
    interval: u64,
    head: Option<&str>,
    outcome: Outcome,
    reason: Option<&str>,
) -> Result<(), String> {
    let reason = reason.map(|reason| file::cut(reason, crate::health::TEXT_MAX));
    let record = json!({
        "format": 1, "written": host::now_s(), "interval": interval, "head": head,
        "outcome": outcome.name(), "reason": reason,
    });
    let path = state.join(RECORD);
    file::save_json(&path, &record, RECORD_BOUND)?;
    bucket
        .replace(RECORD, &path, SHORT)
        .map_err(|error| format!("{RECORD}: {error}"))
}

fn beat(interval: u64, progress: &Progress, put: impl Fn(&'static str, Option<&str>)) {
    let mut first = Some(("fetch", None));
    while !signal::stopping() {
        let (step, head) = match first.take() {
            Some(start) => start,
            None => {
                let pass = progress.pass.lock().unwrap_or_else(PoisonError::into_inner);
                if pass.ended {
                    return;
                }
                (pass.step, pass.head.clone())
            }
        };
        put(step, head.as_deref());
        let pass = progress.pass.lock().unwrap_or_else(PoisonError::into_inner);
        let wait = Duration::from_secs(interval);
        let (pass, _) = progress
            .changed
            .wait_timeout_while(pass, wait, |pass| !pass.ended)
            .unwrap_or_else(PoisonError::into_inner);
        if pass.ended {
            return;
        }
    }
}

pub fn publish(options: &Publish) -> u8 {
    if let Err(error) = signal::install() {
        eprintln!("sim-host publish: signal handlers: {error}");
        return 2;
    }
    let resolved = std::path::absolute(&options.checkout)
        .and_then(|checkout| Ok((checkout, std::path::absolute(&options.state)?)));
    let paths = match resolved {
        Ok((checkout, state)) => Paths { checkout, state },
        Err(error) => {
            eprintln!("sim-host publish: the working directory: {error}");
            return 2;
        }
    };
    if let Err(error) = file::private_dir(&paths.state) {
        eprintln!("sim-host publish: {}: {error}", paths.state.display());
        return 2;
    }
    let lock_path = paths.state.join("publisher.lock");
    let _lock = match file::lock(&lock_path) {
        Ok(lock) => lock,
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
            eprintln!(
                "sim-host publish: another publisher holds {}",
                paths.state.display()
            );
            return 2;
        }
        Err(error) => {
            eprintln!("sim-host publish: {}: {error}", lock_path.display());
            return 2;
        }
    };
    let bucket = Bucket::new(&options.bucket);
    let mut tried = Tried::default();
    while !signal::stopping() {
        let progress = Progress::new();
        let running = |step: &'static str, head: Option<&str>| {
            let outcome = Outcome::Running;
            let interval = options.interval;
            let stored = put_record(&bucket, &paths.state, interval, head, outcome, Some(step));
            if let Err(error) = stored {
                eprintln!("sim-host publish: {error}");
            }
        };
        let ended = accompanied(
            &progress,
            || beat(options.interval, &progress, running),
            || once(&paths, &bucket, &mut tried, &progress),
        );
        let head = progress.head();
        let kept = || tried.refused.clone();
        let (outcome, reason) = match ended {
            Ok((outcome, report)) => {
                // The publisher records the pass's `outcome` even when writing `report` to stdout fails.
                let _ = writeln!(std::io::stdout().lock(), "{report}");
                (outcome, kept().filter(|_| outcome == Outcome::Skipped))
            }
            Err(Failure::Refused(error)) => {
                eprintln!("sim-host publish: {error}");
                (Outcome::Refused, kept())
            }
            Err(Failure::Retry(error)) => {
                eprintln!("sim-host publish: {error}");
                (Outcome::Failed, Some(error))
            }
        };
        if !signal::stopping() {
            let stored = put_record(
                &bucket,
                &paths.state,
                options.interval,
                head.as_deref(),
                outcome,
                reason.as_deref(),
            );
            if let Err(error) = stored {
                eprintln!("sim-host publish: {error}");
            }
        }
        signal::wait(options.interval);
    }
    0
}

/// What this process remembers of the head that it saw last.
#[derive(Default)]
struct Tried {
    head: String,
    /// The failures of its two build steps.
    failures: u32,
    /// Why it publishes nothing, once it is refused.
    refused: Option<String>,
}

enum Failure {
    Refused(String),
    Retry(String),
}

impl From<String> for Failure {
    fn from(error: String) -> Self {
        Self::Retry(error)
    }
}

/// The most bytes of a failed build step's standard error that the publisher passes on to its own.
const SAID: usize = 64 << 10;

/// The most characters of one line that a reason takes.
const LINE: usize = 512;

/// `text` with less of each word that can hold a user, a secret or a token of a URL. Cargo, a build script
/// and Git print the URL of a registry or a remote as they were given it, and the record and the log are
/// read by more people. A word ends at white space.
fn scrubbed(text: &str) -> String {
    text.split_inclusive(char::is_whitespace)
        .flat_map(|word| {
            let bare = word.trim_end();
            [shown(bare), word[bare.len()..].to_owned()]
        })
        .collect()
}

/// Of a URL the scheme and the host stand, and `/...` is everything behind the host. The scheme stands
/// alone where no host follows two slashes, and where an `@` stands behind the host, since what looks
/// like the host can then be a part of the secret. Another word that holds an `@` and a `:` is `...`, as
/// `user@host:path` is, but for the `name@version:` of a crate, which ends at its `:`.
fn shown(word: &str) -> String {
    let Some(at) = word.find(":/") else {
        let hidden = word.contains('@') && word.trim_end_matches(':').contains(':');
        return if hidden { "..." } else { word }.to_owned();
    };
    let (scheme, rest) = word.split_at(at + 1);
    if scheme.contains('@') {
        return "...".to_owned();
    }
    let rest = rest.strip_prefix("//").unwrap_or_default();
    let (named, behind) = rest.split_at(rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len()));
    let named = &named[named.rfind('@').map_or(0, |at| at + 1)..];
    let end = named.find(|next: char| !next.is_alphanumeric() && !".-_".contains(next));
    let host = &named[..end.unwrap_or(named.len())];
    if host.is_empty() || behind.contains('@') {
        format!("{scheme}...")
    } else if host.len() == named.len() && behind.is_empty() {
        format!("{scheme}//{host}")
    } else {
        format!("{scheme}//{host}/...")
    }
}

/// What the standard error `said` of a command that failed gives as its cause, in at most `room` bytes:
/// its first `most` lines that `named` picks, which is given the line ahead and the line, and its last
/// line, which alone often names none. Each is cut at [`LINE`] characters. The last line takes its room
/// first, so no line ahead of it puts it out.
fn cause(said: &str, room: usize, most: usize, named: impl Fn(&str, &str) -> bool) -> String {
    let mut picked = Vec::with_capacity(most);
    let (mut pick, mut last) = (false, "");
    for line in said.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if pick && picked.len() < most {
            picked.push(last);
        }
        pick = named(last, line);
        last = line;
    }
    let short = |line: &str, room: usize| {
        let end = line.char_indices().nth(LINE).map_or(line.len(), |at| at.0);
        file::cut(&line[..end], room)
    };
    let ending = short(last, room);
    let mut room = room - ending.len();
    let mut cause = String::new();
    for line in picked.into_iter().filter(|line| *line != last) {
        let line = short(line, room.saturating_sub(2));
        if !line.is_empty() {
            room -= line.len() + 2;
            cause = cause + &line + "; ";
        }
    }
    cause + &ending
}

fn run(
    program: &Path,
    checkout: &Path,
    args: &[&str],
    env: &[(&str, &str)],
    wait: Duration,
) -> Result<String, Failure> {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(checkout)
        .envs(env.iter().copied());
    let name = program.display().to_string();
    let output =
        capture::run(&name, &mut command, wait, OUTPUT, Halt::OnStop).map_err(Failure::Retry)?;
    if output.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let said = scrubbed(&String::from_utf8_lossy(&output.stderr));
    let ended = format!("{name} {} exited {}: ", args.join(" "), output.code);
    let room = crate::health::TEXT_MAX.saturating_sub(ended.len());
    let detail = if program == Path::new("git") {
        // Git's first error names the failure, as the file of a lock that stands in the way. Its last
        // line can name what the first does not, as the index behind a bad signature, and can be advice
        // or a second failure, as of the maintenance behind a fetch.
        let marks = ["error:", "fatal:", "!"];
        cause(&said, room, 1, |_, line| {
            marks.iter().any(|mark| line.starts_with(mark))
        })
    } else {
        // The reason holds four lines at most, so the log takes what a person reads behind them.
        let kept = said.len().saturating_sub(SAID);
        eprintln!("{}", said[said.ceil_char_boundary(kept)..].trim_end());
        cause(&said, room, 3, |ahead, line| {
            line.starts_with("error") || ahead == "Caused by:"
        })
    };
    let reason = ended + &detail;
    let archive = args.first() == Some(&"sim");
    if output.code > 128 || (archive && [HOST_FAULT, INTERRUPTED].contains(&output.code)) {
        Err(Failure::Retry(reason))
    } else {
        Err(Failure::Refused(reason))
    }
}

/// Git's text is asked for in the C locale, whose words [`run`] looks for. What a command that succeeded
/// printed is [`scrubbed`] too, since a refusal can quote it, as the name of a file that makes the checkout
/// dirty. A commit id has no byte that this takes.
fn git(checkout: &Path, args: &[&str]) -> Result<String, String> {
    let env = [("LC_ALL", "C")];
    match run(Path::new("git"), checkout, args, &env, GIT_WAIT) {
        Ok(said) => Ok(scrubbed(&said)),
        Err(Failure::Refused(reason) | Failure::Retry(reason)) => Err(reason),
    }
}

fn read_record(bucket: &Bucket, key: &str, scratch: &Path) -> Result<Vec<u8>, Error> {
    bucket.read(key, scratch, 1 << 20, SHORT)
}

fn point(bucket: &Bucket, scratch: &Path, record: &[u8]) -> Result<bool, String> {
    match read_record(bucket, "current.json", scratch) {
        Ok(current) if current == record => return Ok(false),
        Ok(_) | Err(Error::Missing) => {}
        Err(error) => return Err(format!("current.json: {error}")),
    }
    let path = scratch.join("current.json");
    file::replace(&path, record).map_err(|error| format!("{}: {error}", path.display()))?;
    let replaced = bucket
        .replace("current.json", &path, SHORT)
        .map_err(|error| format!("current.json: {error}"));
    let _ = std::fs::remove_file(&path);
    replaced.map(|()| true)
}

fn put_or_keep(bucket: &Bucket, key: &str, body: &Path) -> Result<bool, String> {
    match bucket.put_once(key, body, LONG) {
        Ok(()) => Ok(true),
        Err(Error::Present) => Ok(false),
        Err(error) => Err(format!("{key}: {error}")),
    }
}

fn record_of(bytes: &[u8], key: &str, head: &str) -> Result<(), String> {
    let record = Commit::parse(bytes).map_err(|error| format!("{key}: {error}"))?;
    if record.commit != head {
        return Err(format!("{key} names commit {}, not {head}", record.commit));
    }
    Ok(())
}

/// Whether the file at `path` holds at most `bound` bytes, the bound every
/// host's fetch applies to it.
fn within(path: &Path, bound: u64) -> Result<bool, String> {
    std::fs::metadata(path)
        .map(|meta| meta.len() <= bound)
        .map_err(|error| format!("{}: {error}", path.display()))
}

/// Checks that the archive's build record was made from a clean checkout
/// of `head`. The build file is `campaign`'s record envelope, `{"format",
/// "kind", "record", "sha256"}`, and the record's `provenance` must name
/// `head` as the revision, with `dirty` false and no untracked file. A
/// missing or mistyped field fails.
fn clean_record(record: &[u8], head: &str) -> Result<(), String> {
    let parsed: Value = serde_json::from_slice(record)
        .map_err(|error| format!("the archive's build record is no JSON: {error}"))?;
    let provenance = &parsed["record"]["provenance"];
    let revision = provenance["revision"].as_str();
    let dirty = provenance["dirty"].as_bool();
    let untracked = provenance["untracked"].as_u64();
    if revision == Some(head) && dirty == Some(false) && untracked == Some(0) {
        Ok(())
    } else {
        Err(format!(
            "the archive's build record names revision {revision:?}, dirty {dirty:?} and \
             untracked {untracked:?}, not a clean checkout of {head}"
        ))
    }
}

fn once(
    paths: &Paths,
    bucket: &Bucket,
    tried: &mut Tried,
    progress: &Progress,
) -> Result<(Outcome, Value), Failure> {
    let checkout = &paths.checkout;
    let work = paths.state.join("publish");
    let scratch = paths.state.join("scratch");
    for dir in [&work, &scratch] {
        file::remove_entry(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        file::private_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }
    // A single-branch clone can track only main. Name both ends so a
    // successful fetch updates the same ref that this pass will read.
    // Leave off the leading `+` so a rewind needs an operator's check.
    git(
        checkout,
        &[
            "fetch",
            "--no-tags",
            "origin",
            "refs/heads/verified:refs/remotes/origin/verified",
        ],
    )?;
    let head = git(
        checkout,
        &[
            "rev-parse",
            "--verify",
            "refs/remotes/origin/verified^{commit}",
        ],
    )?
    .trim()
    .to_owned();
    if !build::is_commit(&head) {
        return Err(format!("origin/verified names {head:?}, which is no commit id").into());
    }
    progress.update(|pass| pass.head = Some(head.clone()));
    // A head's failures and its refusal count only while `origin/verified` still names it.
    if tried.head != head {
        *tried = Tried {
            head: head.clone(),
            ..Tried::default()
        };
    }
    let commit_key = format!("commits/{head}.json");
    match read_record(bucket, &commit_key, &scratch) {
        Ok(record) => {
            record_of(&record, &commit_key, &head)?;
            let pointed = point(bucket, &scratch, &record)?;
            let report = json!({"head": head, "published": false, "current": pointed});
            return Ok((Outcome::Current, report));
        }
        Err(Error::Missing) => {}
        Err(error) => return Err(format!("{commit_key}: {error}").into()),
    }
    if tried.refused.is_some() {
        return Ok((Outcome::Skipped, json!({"head": head, "skipped": true})));
    }
    let refused = |tried: &mut Tried, reason: String| {
        let error = format!("{head} publishes nothing: {reason}");
        tried.refused = Some(reason);
        Err(Failure::Refused(error))
    };
    let failed = |tried: &mut Tried, reason: String| {
        tried.failures += 1;
        if tried.failures < BUILD_FAILURES {
            return Err(Failure::Retry(reason));
        }
        refused(tried, reason)
    };
    let dirty = git(checkout, &["status", "--porcelain"])?;
    if !dirty.trim().is_empty() {
        return refused(
            tried,
            format!(
                "the checkout is dirty: {}",
                dirty.lines().next().unwrap_or("")
            ),
        );
    }
    progress.update(|pass| pass.step = "build");
    git(checkout, &["checkout", "--quiet", "--detach", &head])?;
    let program = checkout.join("target/release/campaign");
    file::remove_file(&program).map_err(|error| format!("{}: {error}", program.display()))?;
    let built = run(
        Path::new("cargo"),
        checkout,
        &[
            "build",
            "--locked",
            "--release",
            "-p",
            "campaign-supervisor",
        ],
        &[],
        BUILD_WAIT,
    );
    match built {
        Ok(_) => {}
        Err(Failure::Refused(reason)) => return failed(tried, reason),
        Err(retry) => return Err(retry),
    }
    match file::exists(&program) {
        Ok(true) => {}
        Ok(false) => {
            let reason = format!("cargo build wrote no {}", program.display());
            return refused(tried, reason);
        }
        Err(error) => return Err(format!("{}: {error}", program.display()).into()),
    }
    progress.update(|pass| pass.step = "archive");
    let archive = work.join("archive");
    let archived = run(
        &program,
        checkout,
        &["sim", "archive", "--output", &archive.to_string_lossy()],
        &[("CARGO_PROFILE_DEV_OPT_LEVEL", "3")],
        BUILD_WAIT,
    );
    match archived {
        Ok(_) => {}
        Err(Failure::Refused(reason)) => return failed(tried, reason),
        Err(retry) => return Err(retry),
    }
    let record = file::read(&archive.join("build"), 1 << 20)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "the archive holds no build record".to_owned())?;
    if let Err(reason) = clean_record(&record, &head) {
        return refused(tried, reason);
    }
    let build = file::sha256(&record);
    let tarball = work.join("archive.tar");
    build::pack(&work, "archive", &tarball, Halt::OnStop)?;
    for (path, bound) in [
        (&tarball, build::ARCHIVE_BOUND),
        (&program, build::BINARY_BOUND),
    ] {
        match within(path, bound) {
            Ok(true) => {}
            Ok(false) => {
                let reason = format!("{} is longer than {bound} bytes", path.display());
                return refused(tried, reason);
            }
            Err(error) => return Err(error.into()),
        }
    }
    progress.update(|pass| pass.step = "upload");
    let archive_put = put_or_keep(bucket, &build::key(&build, "archive.tar"), &tarball)?;
    let campaign_key = build::key(&build, "campaign");
    let campaign_put = put_or_keep(bucket, &campaign_key, &program)?;
    let campaign = if campaign_put {
        file::sha256_file(&program)
            .map_err(|error| format!("{}: {error}", program.display()))?
            .ok_or_else(|| "the built campaign binary is missing".to_owned())?
    } else {
        bucket
            .sha256(&campaign_key)
            .map_err(|error| format!("{campaign_key}: {error}"))?
    };
    let commit = Commit {
        format: 1,
        commit: head.clone(),
        build: build.clone(),
        campaign,
    };
    let bytes = serde_json::to_vec_pretty(&commit).map_err(|error| error.to_string())?;
    let path = work.join("commit.json");
    file::replace(&path, &bytes).map_err(|error| format!("{}: {error}", path.display()))?;
    let record = if put_or_keep(bucket, &commit_key, &path)? {
        bytes
    } else {
        read_record(bucket, &commit_key, &scratch)
            .map_err(|error| format!("{commit_key}: {error}"))?
    };
    record_of(&record, &commit_key, &head)?;
    let pointed = point(bucket, &scratch, &record)?;
    file::remove_entry(&work).map_err(|error| format!("{}: {error}", work.display()))?;
    let report = json!({
        "head": head,
        "build": build,
        "published": true,
        "archive_stored": archive_put,
        "campaign_stored": campaign_put,
        "current": pointed,
    });
    Ok((Outcome::Published, report))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use super::{LINE, Progress, accompanied, beat, cause, clean_record, scrubbed, within};

    /// A record has room for 4,096 bytes, and three lines of 512 characters can hold more than that. The
    /// last line, which alone names the lacking package here, stands whole behind what fits of the others.
    /// No line is cut inside a character.
    #[test]
    fn a_cause_gives_its_last_line_room_ahead_of_the_lines_before_it() {
        let picked = |_: &str, line: &str| line.starts_with("error");
        let long = format!("error {}", "\u{1f980}".repeat(600));
        let said = format!("{long}\n{long}1\n{long}2\n\n  no package `openssl` found\n\n");
        let given = cause(&said, 4_000, 3, picked);
        assert!(given.len() <= 4_000, "{} bytes", given.len());
        let (ahead, last) = given.rsplit_once("; ").expect("two lines or more");
        assert_eq!(last, "no package `openssl` found");
        let first = ahead.split("; ").next().expect("a line");
        assert_eq!(first.chars().count(), LINE);
        assert!(!given.contains('\u{fffd}'));
        assert_eq!(cause("error: a\nerror: a\n", 99, 3, picked), "error: a");
        assert_eq!(cause("no mark\nthe end\n", 7, 3, picked), "the end");
        assert_eq!(cause("\n", 99, 3, picked), "");
    }

    #[test]
    fn a_url_shows_its_scheme_and_its_host_and_nothing_ahead_of_the_host_or_behind_it() {
        for (text, kept) in [
            (
                "get https://reader:mark@crates.example/x failed",
                "get https://crates.example/... failed",
            ),
            (
                "access 'https://a.example/repo.git?access_token=mark': The",
                "access 'https://a.example/... The",
            ),
            ("https://a.example/mark/x#mark", "https://a.example/..."),
            ("https://a.example\n", "https://a.example\n"),
            ("http://u:m@rk@a:80", "http://a/..."),
            ("ssh://git@a/b,https://u:mark@c/d", "ssh:..."),
            ("https:///reader:mark@a.example/repo", "https:..."),
            ("https:/reader:mark@a.example/repo", "https:..."),
            ("https://mark/mark@a.example/repo", "https:..."),
            (
                "crate x (registry+https://a.example/index#x@0.9.1)",
                "crate x (registry+https:...",
            ),
            ("'reader@a.example:mark' is no", "... is no"),
            ("reader:mark@a.example:/repo", "..."),
            ("reader:mark@a.example", "..."),
            (
                "error: openssl-sys@0.9.1: no\tlibrary\n\n",
                "error: openssl-sys@0.9.1: no\tlibrary\n\n",
            ),
            (
                "'/a/.git/index.lock': File exists.",
                "'/a/.git/index.lock': File exists.",
            ),
        ] {
            assert_eq!(scrubbed(text), kept);
        }
    }

    fn waits_for_the_end<'a>(
        progress: &'a Progress,
        seen: &'a AtomicBool,
    ) -> impl FnOnce() + Send + 'a {
        move || {
            let pass = progress.pass.lock().expect("the pass");
            let (pass, _) = progress
                .changed
                .wait_timeout_while(pass, Duration::from_secs(10), |pass| !pass.ended)
                .expect("the pass");
            seen.store(pass.ended, Ordering::SeqCst);
        }
    }

    #[test]
    fn a_pass_ends_and_joins_its_helper_where_it_returns_and_where_it_panics() {
        let before = kept_threads::detaches::detaches();
        let (progress, seen) = (Progress::new(), AtomicBool::new(false));
        let returned = accompanied(&progress, waits_for_the_end(&progress, &seen), || 7);
        assert_eq!(returned, 7);
        assert!(
            seen.load(Ordering::SeqCst),
            "the helper saw the end of a pass that returned"
        );
        let (progress, seen) = (Progress::new(), AtomicBool::new(false));
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            accompanied(&progress, waits_for_the_end(&progress, &seen), || {
                panic!("a pass that panics")
            })
        }));
        let payload = unwound.expect_err("the pass's panic leaves the scope");
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&"a pass that panics"),
            "the pass's own panic"
        );
        assert!(
            seen.load(Ordering::SeqCst),
            "the helper saw the end of a pass that panicked"
        );
        assert_eq!(
            kept_threads::detaches::detaches() - before,
            0,
            "each helper is joined, so this thread detaches none"
        );
    }

    #[test]
    fn the_helpers_first_record_is_the_pass_start_and_the_next_follows_one_interval_later() {
        type Put = (&'static str, Option<String>, Instant, Instant);
        let record = |puts: &Mutex<Vec<Put>>, step, head: Option<&str>| {
            let started = Instant::now();
            std::thread::sleep(Duration::from_millis(300));
            let put = (step, head.map(str::to_owned), started, Instant::now());
            puts.lock().expect("the puts").push(put);
        };
        let advanced = || {
            let progress = Progress::new();
            progress.update(|pass| {
                pass.step = "build";
                pass.head = Some("head".into());
            });
            progress
        };
        let progress = advanced();
        progress.update(|pass| pass.ended = true);
        let puts = Mutex::new(Vec::new());
        beat(3600, &progress, |step, head| record(&puts, step, head));
        let puts = puts.into_inner().expect("the puts");
        let shown: Vec<_> = puts.iter().map(|(step, head, ..)| (*step, head)).collect();
        assert_eq!(
            shown,
            [("fetch", &None)],
            "a pass that ended before its helper ran still gets its start record, and no other"
        );
        let progress = advanced();
        let puts = Mutex::new(Vec::new());
        accompanied(
            &progress,
            || beat(1, &progress, |step, head| record(&puts, step, head)),
            || {
                let until = Instant::now() + Duration::from_secs(10);
                while puts.lock().expect("the puts").len() < 2 && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(10));
                }
            },
        );
        let puts = puts.into_inner().expect("the puts");
        let shown: Vec<_> = puts
            .iter()
            .map(|(step, head, ..)| (*step, head.as_deref()))
            .collect();
        assert_eq!(
            shown.get(..2),
            Some(&[("fetch", None), ("build", Some("head"))][..]),
            "the first record is the pass's start, the second the pass as it stands"
        );
        assert!(
            puts[1].2 - puts[0].3 >= Duration::from_secs(1),
            "the second record starts one interval behind the return of the first put, \
             which took 300 ms"
        );
    }

    #[test]
    fn an_artifact_past_its_bound_is_refused_and_one_at_it_is_kept() {
        let dir = crate::file::scratch("publish-bound");
        let path = dir.join("archive.tar");
        let file = std::fs::File::create(&path).expect("a file");
        file.set_len(crate::build::ARCHIVE_BOUND)
            .expect("a sparse file at the bound");
        assert_eq!(within(&path, crate::build::ARCHIVE_BOUND), Ok(true));
        file.set_len(crate::build::ARCHIVE_BOUND + 1)
            .expect("a sparse file past the bound");
        assert_eq!(within(&path, crate::build::ARCHIVE_BOUND), Ok(false));
        assert!(within(&dir.join("absent"), 1).is_err());
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn only_a_record_of_a_clean_checkout_of_the_head_is_published() {
        let head = "a".repeat(40);
        let record = |provenance: serde_json::Value| {
            serde_json::json!({"format": 1, "kind": "build", "record": {"provenance": provenance},
                               "sha256": "0".repeat(64)})
            .to_string()
        };
        let clean = record(serde_json::json!({"revision": head, "dirty": false, "untracked": 0}));
        assert_eq!(clean_record(clean.as_bytes(), &head), Ok(()));
        // The compact form `campaign sim archive` stores, with every field of
        // the build record, as its record codec writes it.
        let digest = "1".repeat(64);
        let stored = format!(
            concat!(
                r#"{{"format":1,"kind":"build","record":{{"executable":"{d}","libraries":{{}},"#,
                r#""loader":null,"lock":"{d}","machine":"x86_64","provenance":{{"#,
                r#""cargo":"cargo 1.92.0","command":"build --release","dirty":false,"#,
                r#""environment":{{}},"native":{{"install_record":"x86_64.json","#,
                r#""install_record_sha256":"{d}","link_plan_sha256":"{d}","package":"spdk-sys"}},"#,
                r#""revision":"{h}","target":"x86_64-unknown-linux-gnu","toolchain":"rustc 1.92.0","#,
                r#""untracked":0}}}},"sha256":"{d}"}}"#
            ),
            d = digest,
            h = head
        );
        assert_eq!(clean_record(stored.as_bytes(), &head), Ok(()));
        for refused in [
            serde_json::json!({"provenance": {"revision": head, "dirty": false, "untracked": 0}})
                .to_string(),
            record(serde_json::json!({"revision": "b".repeat(40), "dirty": false, "untracked": 0})),
            record(serde_json::json!({"revision": head, "dirty": true, "untracked": 0})),
            record(serde_json::json!({"revision": head, "dirty": false, "untracked": 1})),
            record(serde_json::json!({"revision": head, "dirty": "false", "untracked": 0})),
            record(serde_json::json!({"revision": head, "untracked": 0})),
            "build of a head".to_owned(),
        ] {
            assert!(
                clean_record(refused.as_bytes(), &head).is_err(),
                "{refused}"
            );
        }
    }
}
