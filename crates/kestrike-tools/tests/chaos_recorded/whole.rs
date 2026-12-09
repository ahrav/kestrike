//! `harness_stop_command_recorded.json` holds 24 whole runs of `chaos/harness/run_scenario.py`:
//! each row starts the script on a tree with a stand-in for the campaign binary, and the stop rows
//! send the script a signal once the file the row names exists. A case that replays the rows
//! compares both streams, the exit status, the run record, the receipts and every other entry the
//! run left.
//!
//! In three rows the stand-in ignores SIGTERM, so the run lasts until the harness sends SIGKILL
//! 120 seconds behind the first stop signal. One row stops the run by one signal, one by two and
//! one by three signals of different kinds. The replay sends each signal of the row's `then`
//! `after` seconds behind the first. The run record names the last signal sent, and its `seconds`
//! lie between the `least` and `below` of the row's `seconds`, so the SIGKILL follows the first
//! signal's grace. The stand-in writes the ids of its two processes into the file the row names as
//! `processes`, and neither runs in the stand-in's process group once the run has ended. The three
//! rows hold the same script's results at the same commit under `python3 -I -B` in a delegated
//! cgroup, and `recorded` in a row's `seconds` is the script's own count.
//!
//! The first case starts the built `chaos-run-scenario` through the launcher with a new group of a
//! delegated cgroup as its root. `systemd-run --user --scope -p Delegate=yes` gives the delegated
//! cgroup. The second case runs `chaos_harness::run::run_under` in a process of its own, a second
//! start of this test executable, with `Root::open_directory` on a scratch directory that holds an
//! empty `cgroup.procs`. On a host whose service manager gives no delegated cgroup the first case
//! fails with the reason the scope did not open.
//!
//! A row fails if its run ends while the replay still has a signal to send. A row whose run
//! differs in a stream, the exit status or an entry fails. Each case that replays must run 24 rows
//! and send ten signals. A case runs the three rows that last to the SIGKILL at once, each on a
//! thread of its own, beside the other rows.
//!
//! Expected records use the tool's identity in place of the script's. The ledger names the judge
//! tools, so each row digest is the digest of the row with the tool's name. The run record and
//! each receipt name `chaos-run-scenario` with the digest of `chaos_harness`, each receipt names
//! its judge tool with the digest of `chaos_judges`, and `interpreter` names the tool with the
//! package's version. A recorded `<time>` takes a time between the case's start and its end,
//! `<seconds>` a count of seconds, and `<sha256:path>` the digest of the file at `path` after the
//! run.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::chaos_contract::tools::judge_tools;
use kestrike_tools::chaos_harness::judging::tree_sources;
use kestrike_tools::chaos_harness::run::run_under;
use kestrike_tools::chaos_harness::{Judge, Root, Start, on_cgroup2};
use kestrike_tools::chaos_judges::core::forms::{row_digest, stamp};
use kestrike_tools::environ::Environ;
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::judges::digest;
use kestrike_tools::python::hexdigest;
use kestrike_tools::tools::chaos_run_scenario::NAME;

use super::command::{ENVIRONMENT, TOOLS, judges_named, launcher, named};
use super::judges::now;
use super::support::{
    Document, Outcome, Part, Snapshot, Tree, array, document, items_of, object, snapshot, string,
    text_of, with_exit, with_text,
};
use crate::chaos_receipt_replay::defaulted;
use crate::pre_push_checks::push::fresh;
use crate::restart::{Start as Token, started_again};
use crate::scratch_support::{executable_on, scratch_root};

const FILE: &str = "harness_stop_command_recorded.json";

/// The variable that names the token's directory to the process that runs one row.
const ROLE: &str = "KESTRIKE_CHAOS_RECORDED_WHOLE_RUN";

/// The case a second start of this test executable runs for one row.
const CASE: &str =
    "chaos_recorded::whole::the_harness_gives_each_recorded_whole_run_in_a_process_of_its_own";

/// A case treats a run still going 120 seconds past the row's bound as hung.
const LIMIT: Duration = Duration::from_secs(120);

/// How long a case waits for the stand-in's processes to leave its process group behind a run.
const GONE: Duration = Duration::from_secs(10);

/// SIGXFSZ, which a process that calls `run_under` ignores.
const FILE_SIZE: &str = "25";

/// The directories one row's run names beside its tree.
struct Places {
    cgroup: PathBuf,
    runtime: PathBuf,
}

impl Places {
    fn fill(&self, tree: &Tree, text: &str) -> String {
        let shown = |path: &Path| path.to_str().expect("a scratch path is UTF-8").to_owned();
        tree.fill(text)
            .replace("<cgroup>", &shown(&self.cgroup))
            .replace("<runtime>", &shown(&self.runtime))
    }
}

/// `beside` gives the row's scratch directory, which holds the tree.
fn beside(tree: &Tree) -> &Path {
    tree.root
        .parent()
        .expect("a tree stands in its scratch directory")
}

fn arguments(tree: &Tree, row: &Object, places: &Places) -> Vec<OsString> {
    let words = items_of(row, "args").iter();
    words
        .map(|word| OsString::from(places.fill(tree, string(word).expect("an argument is text"))))
        .collect()
}

/// `environment` gives the recorder's variables and the row's, as the harness's whole environment.
fn environment(tree: &Tree, row: &Object, places: &Places) -> Environ {
    let own = row.get("env").and_then(object);
    let mut environ: Environ = ENVIRONMENT
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
    for (name, value) in own.into_iter().flat_map(Object::iter) {
        let value = places.fill(tree, string(value).expect("a variable's value is text"));
        let name = name.to_os().expect("a variable's name");
        assert!(environ.iter().all(|(held, _)| *held != name));
        environ.push((name, OsString::from(value)));
    }
    environ
}

/// `digests` gives the digest of each row of the ledger at `path` under the row's id.
pub(super) fn digests(path: &Path) -> BTreeMap<String, String> {
    let text = fs::read_to_string(path).expect("the tree's ledger reads");
    let Ok(Value::Object(ledger)) = json::parse(&text) else {
        panic!("the tree's ledger is a JSON object");
    };
    let mut found = BTreeMap::new();
    for section in ["invariants", "scenarios"] {
        let rows = ledger.get(section).and_then(array).unwrap_or_default();
        for row in rows.iter().filter_map(object) {
            found.insert(text_of(row, "id").to_owned(), row_digest(row));
        }
    }
    found
}

fn library(name: &str) -> &'static str {
    digest(name).expect("the build hashes the library")
}

/// What one row's run owes, from the row's recorded texts.
struct Owed<'a> {
    tree: &'a Tree,
    places: &'a Places,
    /// Each row digest of the ledger that names the judge scripts, with the digest of the same row
    /// in the ledger that names the judge tools.
    rows: &'a [(String, String)],
    since: &'a str,
    /// The row's bounds on the run record's `seconds`.
    seconds: Option<(f64, f64)>,
}

/// `value_at` returns `Some(middle)` for the first line of `gave` matching `lead + middle + end`,
/// or `None` if no line matches.
fn value_at<'a>(gave: &'a str, lead: &str, end: &str) -> Option<&'a str> {
    gave.lines()
        .find_map(|line| line.strip_prefix(lead)?.strip_suffix(end))
}

impl Owed<'_> {
    /// `digested` writes the digest of the file at `path` below the tree for each
    /// `<sha256:path>` of `text`.
    fn digested(&self, text: &str) -> Result<String, String> {
        const LEAD: &str = "<sha256:";
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find(LEAD) {
            let (before, behind) = rest.split_at(at);
            let end = behind.find('>').ok_or("a digest's place has no end")?;
            let path = &behind[LEAD.len()..end];
            if !Tree::plain(path) {
                return Err(format!("{path} names no entry below the tree"));
            }
            let data = fs::read(self.tree.below(path))
                .map_err(|error| format!("{path} has no digest: {error}"))?;
            out.push_str(before);
            out.push_str(&hexdigest(&data));
            rest = &behind[end + 1..];
        }
        out.push_str(rest);
        Ok(out)
    }

    /// `file` gives the text a written file owes for its `recorded` text, with the times and the
    /// count of seconds of `gave`.
    fn file(&self, recorded: &str, gave: &[u8]) -> Result<String, String> {
        let mut text = self.digested(recorded)?;
        for (script, tool) in self.rows {
            text = text.replace(script, tool);
        }
        let gave = String::from_utf8_lossy(gave);
        let version = env!("CARGO_PKG_VERSION");
        let now = now();
        let mut owed = String::with_capacity(text.len());
        let mut judge = None;
        let mut inside: Option<usize> = None;
        for line in text.split_inclusive('\n') {
            let member = line.trim_start_matches(' ');
            let indent = &line[..line.len() - member.len()];
            if let Some(depth) = inside {
                if indent.len() == depth && member.starts_with('}') {
                    inside = None;
                    owed.push_str(line);
                }
                continue;
            }
            let script = TOOLS.iter().find(|(script, _)| {
                script.starts_with("chaos/judges/") && member == format!("\"{script}\",\n")
            });
            if member == "\"harness\": {\n" {
                let digest = library("chaos_harness");
                owed.push_str(&format!("{line}{indent}  \"{NAME}\": \"{digest}\"\n"));
                inside = Some(indent.len());
            } else if member == "\"judge\": {\n" {
                let tool = judge.ok_or("a receipt names its judge ahead of the judge's digest")?;
                let digest = library("chaos_judges");
                owed.push_str(&format!("{line}{indent}  \"{tool}\": \"{digest}\"\n"));
                inside = Some(indent.len());
            } else if let Some((_, tool)) = script {
                judge = Some(*tool);
                owed.push_str(&format!("{indent}\"{tool}\",\n"));
            } else if member.starts_with("\"interpreter\": ") {
                let tool = judge.unwrap_or(NAME);
                owed.push_str(&format!("{indent}\"interpreter\": \"{tool} {version}\",\n"));
            } else if let Some((lead, end)) = line.split_once("<time>") {
                let time = value_at(&gave, lead, end.trim_end_matches('\n'))
                    .ok_or_else(|| format!("no line gives the time of {lead}"))?;
                let formed = stamp(&Value::String(time.into()));
                if !formed || time < self.since || time > now.as_str() {
                    return Err(format!("{lead}{time} lies outside the replay's time"));
                }
                owed.push_str(&format!("{lead}{time}{end}"));
            } else if let Some((lead, end)) = line.split_once("<seconds>") {
                let seconds = value_at(&gave, lead, end.trim_end_matches('\n'))
                    .ok_or_else(|| format!("no line gives the seconds of {lead}"))?;
                let counted = seconds.parse::<f64>().ok();
                let Some(count) = counted.filter(|count| count.is_finite() && *count >= 0.0) else {
                    return Err(format!("{lead}{seconds} is no count of seconds"));
                };
                if let Some((least, below)) = self.seconds
                    && !(least <= count && count < below)
                {
                    return Err(format!(
                        "{lead}{seconds} lies outside the row's {least} to {below} seconds"
                    ));
                }
                owed.push_str(&format!("{lead}{seconds}{end}"));
            } else {
                owed.push_str(line);
            }
        }
        Ok(owed)
    }

    /// `part` gives the text one part of `row` owes: a stream under the tool's name, a file by
    /// [`Owed::file`].
    fn part(
        &self,
        row: &Object,
        part: Part<'_>,
        recorded: &str,
        gave: &[u8],
    ) -> Result<String, String> {
        let recorded = self.places.fill(self.tree, recorded);
        match part {
            Part::Stdout | Part::Stderr => Ok(named(row, &recorded)),
            Part::File(_) => self.file(&recorded, gave),
        }
    }
}

/// A delegated cgroup of the user's service manager, held by a process that waits on its standard
/// input. The drop closes that input and waits for the holder.
struct Scope {
    holder: Child,
    path: PathBuf,
    scratch: PathBuf,
}

impl Scope {
    /// `open` starts the holder under `systemd-run --user --scope -p Delegate=yes`, reads the
    /// holder's cgroup from the line it prints, and makes and removes one group there.
    ///
    /// # Errors
    ///
    /// `open` returns the reason the host gives no delegated cgroup: the start fails, the holder
    /// ends or prints no cgroup within 30 seconds, the cgroup's directory is on no cgroup v2 file
    /// system, or the group cannot be made.
    fn open() -> Result<Self, String> {
        let search = std::env::var_os("PATH").ok_or("the test process has no search path")?;
        let parent = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
        let scratch = fresh(&parent, "chaos-recorded-scope-");
        let printed = scratch.join("cgroup");
        let mut command = Command::new("systemd-run");
        command
            .args(["--user", "--scope", "--quiet", "-p", "Delegate=yes", "--"])
            .arg(executable_on("sh", &search))
            .args(["-c", "cat /proc/self/cgroup && exec cat"])
            .stdin(Stdio::piped())
            .stdout(File::create(&printed).expect("the holder's output file is made"))
            .stderr(Stdio::null());
        let holder = command.spawn().map_err(|error| {
            let _ = fs::remove_dir_all(&scratch);
            format!("systemd-run does not start: {error}")
        })?;
        let mut scope = Self {
            holder,
            path: PathBuf::new(),
            scratch,
        };
        let begun = Instant::now();
        let line = loop {
            let text = fs::read_to_string(&printed).unwrap_or_default();
            if let Some(line) = text.lines().find_map(|line| line.strip_prefix("0::")) {
                break line.to_owned();
            }
            let ended = scope.holder.try_wait().map_err(|error| error.to_string())?;
            if let Some(status) = ended {
                return Err(format!("systemd-run gave no scope: {status}"));
            }
            if begun.elapsed() > Duration::from_secs(30) {
                return Err(String::from("systemd-run printed no cgroup in 30 seconds"));
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        scope.path = Path::new("/sys/fs/cgroup").join(line.trim_start_matches('/'));
        let mounted = File::open(&scope.path).is_ok_and(|directory| on_cgroup2(&directory));
        if !mounted {
            return Err(format!(
                "{} is no cgroup v2 directory",
                scope.path.display()
            ));
        }
        let probe = scope.path.join("probe");
        fs::create_dir(&probe)
            .and_then(|()| fs::remove_dir(&probe))
            .map_err(|error| format!("{}: {error}", probe.display()))?;
        Ok(scope)
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        drop(self.holder.stdin.take());
        let begun = Instant::now();
        while !matches!(self.holder.try_wait(), Ok(Some(_))) {
            if begun.elapsed() > Duration::from_secs(10) {
                let _ = self.holder.kill();
                let _ = self.holder.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = fs::remove_dir_all(&self.scratch);
    }
}

/// How a case starts the harness on a row.
enum Arm<'a> {
    /// The built tool through the launcher, with a new group of the scope as the cgroup root.
    Tool(&'a Scope),
    /// `run_under` in a second start of this test executable, with a directory as the root.
    Process,
}

/// The signals that stop a run. A started harness takes each at its default action, whatever the
/// test process holds for it.
const STOPS: [libc::c_int; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];

/// `program` inherits ignored signal dispositions for the signals in `numbers`, and the default
/// disposition, unblocked, for each other signal of [`STOPS`]: the child takes the defaults ahead
/// of the shell that sets the ignored ones.
fn ignoring(numbers: &[String], program: &Path) -> Command {
    let mut command = if numbers.is_empty() {
        Command::new(program)
    } else {
        let search = std::env::var_os("PATH").expect("the test process has a search path");
        let mut command = Command::new(executable_on("sh", &search));
        let script = format!("trap '' {} && exec \"$@\"", numbers.join(" "));
        command.args(["-c", &script, "sh"]).arg(program);
        command
    };
    defaulted(&mut command, &STOPS);
    command
}

/// `ignored` gives the numbers of the signals the row's caller ignores.
fn ignored(row: &Object) -> Vec<String> {
    let numbers = row.get("ignored").and_then(array).unwrap_or_default();
    let number = |value: &Value| match value {
        Value::Integer(number) => number.to_string(),
        other => panic!("an ignored signal is a number: {other:?}"),
    };
    numbers.iter().map(number).collect()
}

enum Due {
    /// Once the file exists.
    Stands(PathBuf),
    /// Once the time has passed since the row's first signal was sent.
    Passed(Duration),
}

/// `stops` gives the row's signals in the order the replay sends them: `signal`, due once its file
/// `when` stands below the tree, then each signal of `then`, due `after` seconds behind the first.
fn stops(tree: &Tree, row: &Object) -> Vec<(i32, Due)> {
    let number = |signal: &Object| match signal.get("number") {
        Some(Value::Integer(number)) => {
            let number = number.to_string().parse::<i32>();
            number.expect("a signal's number fits")
        }
        other => panic!("a signal's number is an integer: {other:?}"),
    };
    let later = items(row, "then");
    let Some(first) = row.get("signal") else {
        assert!(later.is_empty(), "a later signal follows a first one");
        return Vec::new();
    };
    let first = object(first).expect("a row's signal is an object");
    let when = tree.below(text_of(first, "when"));
    let mut owed = vec![(number(first), Due::Stands(when))];
    for signal in later {
        let signal = object(signal).expect("a later signal is an object");
        let after = match signal.get("after") {
            Some(Value::Integer(seconds)) => seconds.to_string().parse::<u64>(),
            other => panic!("a later signal's time is a count of seconds: {other:?}"),
        };
        let after = Duration::from_secs(after.expect("a later signal's time fits"));
        owed.push((number(signal), Due::Passed(after)));
    }
    owed
}

fn items<'a>(row: &'a Object, key: &str) -> &'a [Value] {
    match row.get(key) {
        None => &[],
        Some(Value::Array(items)) => items,
        Some(other) => panic!("a row's {key} is a list: {other:?}"),
    }
}

fn signals(row: &Object) -> usize {
    usize::from(row.get("signal").is_some()) + items(row, "then").len()
}

/// `bounds` gives the least count of `row`'s `seconds` and the count the run record's `seconds`
/// stay below. It panics where the script's own count, `recorded`, lies outside them.
fn bounds(row: &Object) -> Option<(f64, f64)> {
    let held = match row.get("seconds")? {
        Value::Object(held) => held,
        other => panic!("a row's seconds are an object: {other:?}"),
    };
    let count = |key: &str| match held.get(key) {
        Some(Value::Integer(count)) => count.to_string().parse::<f64>().expect("a count"),
        Some(Value::Float(count)) => *count,
        other => panic!("a row's seconds hold {key} as a number: {other:?}"),
    };
    let (least, below, recorded) = (count("least"), count("below"), count("recorded"));
    assert!(
        least <= recorded && recorded < below,
        "the script's {recorded} seconds lie from {least} to {below}"
    );
    Some((least, below))
}

/// `waited` waits for the run and sends each signal of `stops` to the started process once it is
/// due. It returns the run's status and the count of signals it sent.
///
/// # Panics
///
/// `waited` kills the started process and panics where the run passes `limit`.
fn waited(
    mut child: Child,
    id: &str,
    stops: &[(i32, Due)],
    limit: Duration,
) -> (std::process::ExitStatus, usize) {
    let begun = Instant::now();
    let mut first: Option<Instant> = None;
    let mut sent = 0;
    loop {
        if let Some(status) = child.try_wait().expect("the run is waited for") {
            return (status, sent);
        }
        let due = stops.get(sent).filter(|(_, due)| match due {
            Due::Stands(file) => file.exists(),
            Due::Passed(after) => first.is_some_and(|first| first.elapsed() >= *after),
        });
        if let Some((number, _)) = due {
            let process = i32::try_from(child.id()).expect("a process id fits");
            // SAFETY: `kill` takes two integers. `waited` receives `child` from its caller and
            // holds it unreaped, so the number names that process.
            let done = unsafe { libc::kill(process, *number) };
            assert_eq!(done, 0, "the row's signal is sent");
            first.get_or_insert_with(Instant::now);
            sent += 1;
        }
        if begun.elapsed() > limit {
            let killed = child.kill();
            let ended = child.wait();
            panic!("{id}: the run passed {limit:?}: {killed:?}, {ended:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// `limit` gives the time a case lets the row's run take: [`LIMIT`] past the count the row's
/// `seconds` stay below.
fn limit(row: &Object) -> Duration {
    let below = bounds(row).map_or(0.0, |(_, below)| below);
    LIMIT + Duration::from_secs_f64(below)
}

struct Ran {
    outcome: Outcome,
    sent: usize,
    faults: Vec<String>,
}

fn stream(folder: &Path, name: &str) -> (PathBuf, File) {
    let path = folder.join(name);
    let file = File::create_new(&path).expect("a stream's file is made");
    (path, file)
}

/// `tool` starts `bash scripts/tool.sh chaos-run-scenario <arguments>` from the tree's top in a
/// process group of its own, with the stand-ins first on `PATH`. It sends the signals of `stops`.
fn tool(tree: &Tree, row: &Object, places: &Places, stand_ins: &Path, stops: &[(i32, Due)]) -> Ran {
    let search = std::env::var_os("PATH").expect("the test process has a search path");
    let kept = beside(tree);
    let ((out, stdout), (err, stderr)) = (stream(kept, "stdout"), stream(kept, "stderr"));
    let mut environ = environment(tree, row, places);
    let path = environ.iter_mut().find(|(name, _)| name == "PATH");
    let (_, path) = path.expect("the recorder names a search path");
    let mut first = OsString::from(stand_ins);
    first.push(":");
    first.push(&*path);
    *path = first;
    let mut command = ignoring(&ignored(row), &executable_on("bash", &search));
    command
        .arg("scripts/tool.sh")
        .arg(NAME)
        .args(arguments(tree, row, places))
        .current_dir(&tree.root)
        .env_clear()
        .envs(environ)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .process_group(0);
    let child = command.spawn().expect("the launcher starts");
    let (status, sent) = waited(child, text_of(row, "id"), stops, limit(row));
    let code = status.code().and_then(|code| u8::try_from(code).ok());
    let faults = match code {
        Some(_) => Vec::new(),
        None => vec![format!("start: the tool ended by {status}")],
    };
    Ran {
        outcome: Outcome {
            stdout: fs::read(out).expect("standard output reads"),
            stderr: fs::read(err).expect("standard error reads"),
            exit: code.unwrap_or(u8::MAX),
        },
        sent,
        faults,
    }
}

fn terminated(words: &[OsString]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for word in words {
        bytes.extend_from_slice(word.as_bytes());
        bytes.push(0);
    }
    bytes
}

fn words(place: &Path, name: &str) -> Vec<OsString> {
    let bytes = fs::read(place.join(name)).expect("the row's words read");
    let mut words: Vec<&[u8]> = bytes.split(|byte| *byte == 0).collect();
    assert_eq!(words.pop(), Some(&[][..]), "each word ends with a NUL");
    let word = |word: &[u8]| OsString::from_vec(word.to_vec());
    words.into_iter().map(word).collect()
}

/// `process` starts this test executable again on [`CASE`] from the tree's top with SIGXFSZ
/// ignored. It writes the top, the arguments and the variables into the token's directory, where
/// the started process writes both streams and the exit code of `run_under`. It sends the signals
/// of `stops` to the started process.
fn process(tree: &Tree, row: &Object, places: &Places, stops: &[(i32, Due)]) -> Ran {
    let kept = beside(tree);
    let ((out, stdout), (err, stderr)) = (stream(kept, "stdout"), stream(kept, "stderr"));
    let mut numbers = vec![FILE_SIZE.to_owned()];
    numbers.extend(ignored(row));
    let own = std::env::current_exe().expect("the test executable");
    let mut command = ignoring(&numbers, &own);
    command
        .args(["--exact", CASE, "--test-threads=1"])
        .current_dir(&tree.root)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr);
    let token = Token::of(&mut command, ROLE);
    let place = token.place();
    let pairs = environment(tree, row, places)
        .into_iter()
        .map(|(name, value)| {
            let mut pair = name;
            pair.push("=");
            pair.push(value);
            pair
        });
    let files = [
        ("top", vec![tree.root.clone().into_os_string()]),
        ("args", arguments(tree, row, places)),
        ("environ", pairs.collect()),
    ];
    for (name, words) in files {
        fs::write(place.join(name), terminated(&words)).expect("the row's words are written");
    }
    let child = command.spawn().expect("the test executable starts");
    let (status, sent) = waited(child, text_of(row, "id"), stops, limit(row));
    let said = fs::read_to_string(out).unwrap_or_default();
    let mut faults = Vec::new();
    if !status.success() || !said.contains("test result: ok. 1 passed") || !token.taken() {
        let more = fs::read_to_string(err).unwrap_or_default();
        faults.push(format!(
            "start: the row's process ended by {status}: {said}{more}"
        ));
    }
    let exit = fs::read_to_string(place.join("exit")).unwrap_or_default();
    let exit = exit.parse::<u8>().unwrap_or_else(|_| {
        faults.push(format!("start: the row's process left the exit {exit:?}"));
        u8::MAX
    });
    let mut stream = |name: &str| {
        fs::read(place.join(name)).unwrap_or_else(|error| {
            faults.push(format!("start: the row's process left no {name}: {error}"));
            Vec::new()
        })
    };
    let (stdout, stderr) = (stream("stdout"), stream("stderr"));
    Ran {
        outcome: Outcome {
            stdout,
            stderr,
            exit,
        },
        sent,
        faults,
    }
}

/// `one` is the started process's part of [`process`]: it calls `run_under` with the judge table
/// and the digests of the built tools, the built binary as the program that starts a judge,
/// `Root::open_directory` as the opener of the cgroup root, and `tree_sources` as the reader of the
/// judges' sources.
fn one(place: &Path) {
    let top = PathBuf::from(words(place, "top").remove(0));
    let table: Vec<Judge<'_>> = judge_tools()
        .map(|tool| Judge {
            tool,
            digest: library("chaos_judges"),
        })
        .collect();
    let program = [
        OsString::from(env!("CARGO_BIN_EXE_kestrike-tools")),
        top.clone().into_os_string(),
    ];
    let start = Start {
        top: &top,
        tool: NAME,
        digest: library("chaos_harness"),
        judges: &table,
        program: &program,
    };
    let pair = |pair: OsString| {
        let bytes = pair.into_vec();
        let at = bytes.iter().position(|byte| *byte == b'=');
        let at = at.expect("a variable holds its name and its value");
        let value = OsString::from_vec(bytes[at + 1..].to_vec());
        (OsString::from_vec(bytes[..at].to_vec()), value)
    };
    let environ: Environ = words(place, "environ").into_iter().map(pair).collect();
    let (_, mut out) = stream(place, "stdout");
    let (_, mut err) = stream(place, "stderr");
    let args = words(place, "args");
    let exit = run_under(
        &start,
        &args,
        &environ,
        Root::open_directory,
        tree_sources,
        &mut out,
        &mut err,
    );
    fs::write(place.join("exit"), exit.to_string()).expect("the exit code is written");
}

/// For `Arm::Tool`, `left` reports the failure to remove the group, which a child group or a
/// process causes. For `Arm::Process`, `left` reports all entry names and the bytes in
/// `cgroup.procs` when `cgroup.procs` contains bytes or another entry exists.
fn left(arm: &Arm<'_>, cgroup: &Path) -> Option<String> {
    match arm {
        Arm::Tool(_) => {
            let removed = fs::remove_dir(cgroup);
            removed.err().map(|error| format!("cgroup: {error}"))
        }
        Arm::Process => {
            let entries = fs::read_dir(cgroup).expect("the directory root lists");
            let name = |entry: std::io::Result<fs::DirEntry>| {
                let entry = entry.expect("the directory root lists");
                entry.file_name().to_string_lossy().into_owned()
            };
            let names: Vec<String> = entries.map(name).collect();
            let listed = fs::read(cgroup.join("cgroup.procs")).expect("the root's list reads");
            let clean = names == ["cgroup.procs"] && listed.is_empty();
            (!clean).then(|| format!("cgroup: the root holds {names:?} and lists {listed:?}"))
        }
    }
}

/// `running` reads the two process ids the row's stand-in wrote into its `processes` file, the
/// stand-in's own and its child's, and reports each that still runs in the process group the
/// stand-in leads once [`GONE`] has passed. `running` treats the state `Z` as ended.
fn running(row: &Object, places: &Places, tree: &Tree) -> Option<String> {
    let named = row.get("processes")?;
    let path = places.fill(tree, string(named).expect("a row's processes name a file"));
    let listed = match fs::read_to_string(&path) {
        Ok(listed) => listed,
        Err(error) => return Some(format!("processes: the stand-in named none: {error}")),
    };
    let ids: Vec<&str> = listed.split_ascii_whitespace().collect();
    let numbers = |id: &&str| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit());
    if ids.len() != 2 || !ids.iter().all(numbers) {
        return Some(format!("processes: the stand-in named {listed:?}"));
    }
    let runs = |id: &str| {
        let Ok(stat) = fs::read_to_string(format!("/proc/{id}/stat")) else {
            return false;
        };
        let behind = stat.rsplit_once(')').map_or("", |(_, behind)| behind);
        let mut fields = behind.split_ascii_whitespace();
        let (state, group) = (fields.next(), fields.nth(1));
        state != Some("Z") && group == Some(ids[0])
    };
    let begun = Instant::now();
    loop {
        let left: Vec<&str> = ids.iter().copied().filter(|id| runs(id)).collect();
        if left.is_empty() {
            return None;
        }
        if begun.elapsed() > GONE {
            return Some(format!(
                "processes: {left:?} of the stand-in's group still run"
            ));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct Run {
    tree: Tree,
    places: Places,
    /// Each row digest of the ledger that names the judge scripts, with the digest of the same row
    /// in the ledger that names the judge tools.
    rows: Vec<(String, String)>,
    before: Snapshot,
    ran: Ran,
    /// What [`left`] and [`running`] report behind the run.
    left: Vec<String>,
}

impl Run {
    /// `start` builds the row's tree with the judge tools named in its ledger and the judges'
    /// sources at their paths, and starts the harness by `arm`.
    fn start(document: &Document, row: &Object, arm: &Arm<'_>) -> Self {
        let tree = Tree::build(document, row);
        let ledger = tree.root.join("chaos/ledger.json");
        let scripts = digests(&ledger);
        let stand_ins = match arm {
            Arm::Tool(_) => Some(launcher(&tree)),
            Arm::Process => None,
        };
        judges_named(&tree);
        tree.sources("chaos_judges");
        let tools = digests(&ledger);
        let rows = scripts
            .into_iter()
            .filter_map(|(id, script)| Some((script, tools.get(&id)?.clone())))
            .collect();
        let kept = beside(&tree);
        let cgroup = match arm {
            Arm::Tool(scope) => scope
                .path
                .join(kept.file_name().expect("a scratch directory has a name")),
            Arm::Process => kept.join("cgroup"),
        };
        fs::create_dir(&cgroup).expect("the cgroup root is made");
        if matches!(arm, Arm::Process) {
            File::create_new(cgroup.join("cgroup.procs")).expect("the root's list is made");
        }
        let places = Places {
            cgroup,
            runtime: kept.join("runtime"),
        };
        fs::create_dir(&places.runtime).expect("the runtime directory is made");
        let stops = stops(&tree, row);
        let before = snapshot(&tree.root);
        let ran = match &stand_ins {
            Some(stand_ins) => tool(&tree, row, &places, stand_ins, &stops),
            None => process(&tree, row, &places, &stops),
        };
        let mut left: Vec<String> = left(arm, &places.cgroup).into_iter().collect();
        left.extend(running(row, &places, &tree));
        Self {
            tree,
            places,
            rows,
            before,
            ran,
            left,
        }
    }

    /// `differences` lists each difference of the run from `row`. It reports a count of signals
    /// the replay sent that differs from the count `row` names, and what the run left in its
    /// cgroup root and of the stand-in's processes.
    fn differences(&self, row: &Object, since: &str) -> Vec<String> {
        let owed = Owed {
            tree: &self.tree,
            places: &self.places,
            rows: &self.rows,
            since,
            seconds: bounds(row),
        };
        let adapt = |row: &Object, part: Part<'_>, recorded: String, gave: &[u8]| {
            owed.part(row, part, &recorded, gave)
        };
        let mut found = self.ran.faults.clone();
        let outcome = &self.ran.outcome;
        found.extend(outcome.differs(&self.tree, &self.before, row, &adapt));
        let (sent, named) = (self.ran.sent, signals(row));
        if sent != named {
            found.push(format!(
                "signal: the run took {sent} of the row's {named} signals"
            ));
        }
        found.extend(self.left.iter().cloned());
        found
    }
}

fn differences(
    document: &Document,
    row: &Object,
    arm: &Arm<'_>,
    since: &str,
) -> (Vec<String>, usize) {
    let run = Run::start(document, row, arm);
    (run.differences(row, since), run.ran.sent)
}

/// `replayed` runs each row by `arm`: each row that names bounds for its `seconds` on a thread of
/// its own, and the other rows serially alongside them.
///
/// # Panics
///
/// `replayed` reports all differing rows in one panic. It also panics if the row count differs
/// from the file's count or the signal count differs from ten.
fn replayed(arm: &Arm<'_>) {
    let (document, rows) = document(FILE);
    let since = now();
    let one = |row: &Object| {
        assert_eq!(text_of(row, "tool"), "chaos/harness/run_scenario.py");
        let (found, sent) = differences(&document, row, arm, &since);
        (text_of(row, "id").to_owned(), found, sent)
    };
    let (slow, quick): (Vec<&Object>, Vec<&Object>) = document
        .rows()
        .partition(|row| row.get("seconds").is_some());
    let outcomes = std::thread::scope(|threads| {
        let started: Vec<_> = slow.iter().map(|row| threads.spawn(|| one(row))).collect();
        let mut outcomes: Vec<_> = quick.iter().map(|row| one(row)).collect();
        for thread in started {
            let outcome = thread.join();
            outcomes.push(outcome.unwrap_or_else(|panic| std::panic::resume_unwind(panic)));
        }
        outcomes
    });
    let (mut ran, mut sent) = (0, 0);
    let mut faults = Vec::new();
    for (id, found, signalled) in outcomes {
        ran += 1;
        sent += signalled;
        if !found.is_empty() {
            faults.push(format!("{id}: {}", found.join("; ")));
        }
    }
    assert!(
        faults.is_empty(),
        "{} rows differ\n{}",
        faults.len(),
        faults.join("\n")
    );
    assert_eq!((ran, sent), (rows, 10));
}

#[test]
fn the_built_harness_gives_each_recorded_whole_run_under_a_delegated_cgroup() {
    let scope = Scope::open()
        .unwrap_or_else(|why| panic!("the host gives no delegated cgroup, so no row ran: {why}"));
    replayed(&Arm::Tool(&scope));
}

const DELEGATED: &str = "chaos_recorded::whole::\
                         the_built_harness_gives_each_recorded_whole_run_under_a_delegated_cgroup";

#[test]
fn the_delegated_case_fails_on_a_search_path_that_holds_no_systemd_run() {
    let search = std::env::var_os("PATH").expect("the test process has a search path");
    let parent = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
    let folder = fresh(&parent, "chaos-recorded-no-scope-");
    std::os::unix::fs::symlink(executable_on("sh", &search), folder.join("sh"))
        .expect("the link to the shell is made");
    let (out, stdout) = stream(&folder, "stdout");
    let own = std::env::current_exe().expect("the test executable");
    let mut command = Command::new(own);
    command
        .args(["--exact", DELEGATED, "--test-threads=1"])
        .env("PATH", &folder)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(Stdio::null());
    let child = command.spawn().expect("the test executable starts");
    let (status, _) = waited(child, DELEGATED, &[], LIMIT);
    let said = fs::read_to_string(out).expect("the case's output reads");
    fs::remove_dir_all(&folder).expect("the scratch directory is removed");
    assert_eq!(status.code(), Some(101), "{said}");
    let reason = "the host gives no delegated cgroup, so no row ran: systemd-run does not start: ";
    assert!(said.contains(reason), "{said}");
    assert!(
        said.contains("test result: FAILED. 0 passed; 1 failed"),
        "{said}"
    );
}

#[test]
fn the_harness_gives_each_recorded_whole_run_in_a_process_of_its_own() {
    if let Some(place) = started_again(ROLE) {
        return one(&place);
    }
    replayed(&Arm::Process);
}

/// `rewritten` gives `row` with the recorded text of its written file `path` changed by `change`.
fn rewritten(row: &Object, path: &str, change: impl Fn(&str) -> String) -> Object {
    let mut row = row.clone();
    let Some(Value::Array(written)) = row.get_mut("written") else {
        panic!("a row holds its written entries");
    };
    let mut changed = 0;
    for entry in written {
        let Value::Object(entry) = entry else {
            panic!("a written entry is an object");
        };
        if text_of(entry, "path") == path {
            let text = change(text_of(entry, "text"));
            assert_ne!(text, text_of(entry, "text"), "{path}");
            entry.insert("text", Value::String(text.as_str().into()));
            changed += 1;
        }
    }
    assert_eq!(changed, 1, "{path}");
    row
}

#[test]
fn a_skipped_and_an_altered_stop_outcome_make_the_whole_replay_fail() {
    let (document, _) = document(FILE);
    let since = now();
    let row = |id: &str| {
        let row = document.rows().find(|row| text_of(row, "id") == id);
        row.unwrap_or_else(|| panic!("{FILE} holds the row {id}"))
    };
    let found = |row: &Object| differences(&document, row, &Arm::Process, &since).0;
    let starts = |found: &[String], lead: &str| found.iter().any(|one| one.starts_with(lead));
    let record = "chaos/runs/upload-live/run.json";

    let ignores = row("a-stop-signal-its-caller-ignores");
    let mut heeded = ignores.clone();
    heeded
        .remove("ignored")
        .expect("the row names an ignored signal");
    let stopped = found(&heeded);
    for lead in ["stdout: ", "stderr: ", "exit: ", record] {
        assert!(starts(&stopped, lead), "{lead}: {stopped:?}");
    }
    let mut never = ignores.clone();
    let Some(Value::Object(signal)) = never.get_mut("signal") else {
        panic!("the row names its signal");
    };
    signal.insert("when", Value::String("roots/upload-live.absent".into()));
    assert_eq!(
        found(&never),
        ["signal: the run took 0 of the row's 1 signals"]
    );

    let stop = row("a-stop-by-sigterm");
    let silent = with_exit(&with_text(stop, "stderr", ""), 0);
    let differences = found(&silent);
    assert!(starts(&differences, "stderr: "), "{differences:?}");
    assert!(starts(&differences, "exit: "), "{differences:?}");
    let unsignalled = rewritten(stop, record, |text| {
        text.replace("\"signal\": 15,", "\"signal\": null,")
    });
    let differences = found(&unsignalled);
    assert_eq!(differences.len(), 1, "{differences:?}");
    assert!(starts(&differences, record), "{differences:?}");
    let complete = rewritten(stop, record, |text| {
        text.replace("\"complete\": false,", "\"complete\": true,")
    });
    assert!(starts(&found(&complete), record));
    let receipt = "chaos/receipts/upload-live/ks-upload-no-fault.json";
    let held = rewritten(stop, receipt, |text| {
        text.replace("\"outcome\": \"incomplete\"", "\"outcome\": \"held\"")
    });
    let differences = found(&held);
    assert_eq!(differences.len(), 1, "{differences:?}");
    assert!(starts(&differences, receipt), "{differences:?}");

    let mut later = stop.clone();
    let then = json::parse(r#"[{"number":1,"after":5}]"#).expect("a later signal is JSON");
    later.insert("then", then);
    later.insert("processes", Value::String("<runtime>/sweep".into()));
    let differences = found(&later);
    assert_eq!(differences.len(), 2, "{differences:?}");
    assert_eq!(
        differences[0],
        "signal: the run took 1 of the row's 2 signals"
    );
    assert!(differences[1].starts_with("processes: the stand-in named none: "));
}

/// `with_campaign` gives `row` with the text of its stand-in changed by `change`.
fn with_campaign(row: &Object, change: impl Fn(&str) -> String) -> Object {
    let mut row = row.clone();
    let Some(Value::Array(edits)) = row.get_mut("edits") else {
        panic!("a row holds its edits");
    };
    let stand_in = edits.iter_mut().find_map(|edit| match edit {
        Value::Object(edit) if text_of(edit, "path") == "campaign" => Some(edit),
        _ => None,
    });
    let stand_in = stand_in.expect("a row edits its stand-in");
    let text = change(text_of(stand_in, "text"));
    assert_ne!(text, text_of(stand_in, "text"));
    stand_in.insert("text", Value::String(text.as_str().into()));
    row
}

#[test]
fn an_altered_signal_grace_or_survivor_makes_the_replay_of_a_campaign_that_ignores_sigterm_fail() {
    let (document, _) = document(FILE);
    let since = now();
    let id = "a-campaign-that-ignores-sigterm-stopped-by-sighup-sigterm-then-sigint";
    let row = document.rows().find(|row| text_of(row, "id") == id);
    let row = row.unwrap_or_else(|| panic!("{FILE} holds the row {id}"));
    let starts = |found: &[String], lead: &str| found.iter().any(|one| one.starts_with(lead));
    let record = "chaos/runs/upload-live/run.json";

    let survivor = with_campaign(row, |text| {
        let text = text.replace("sleep 300 &", "sleep 20 &");
        text.replace("wait; exit 0", "exit 0")
    });
    let (left, _) = differences(&document, &survivor, &Arm::Process, &since);
    assert!(starts(&left, "processes: ["), "{left:?}");

    let run = Run::start(&document, row, &Arm::Process);
    let found = |row: &Object| run.differences(row, &since);
    assert_eq!(found(row), [""; 0]);
    let only = |found: &[String], lead: &str| {
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with(lead), "{found:?}");
    };
    let first = rewritten(row, record, |text| {
        text.replace("\"signal\": 2,", "\"signal\": 1,")
    });
    only(&found(&first), record);
    let named = with_text(row, "stderr", "run_scenario: stopped by signal 1\n");
    only(&found(&named), "stderr: ");
    let heeded = rewritten(row, record, |text| {
        text.replace("\"sweep_exit\": -9,", "\"sweep_exit\": -15,")
    });
    only(&found(&heeded), record);
    for (least, below) in [(100, 120), (140, 160)] {
        let bounds = format!(r#"{{"least":{least},"below":{below},"recorded":{least}}}"#);
        let mut bounded = row.clone();
        bounded.insert("seconds", json::parse(&bounds).expect("bounds are JSON"));
        only(&found(&bounded), record);
    }
    let mut fewer = row.clone();
    let then = json::parse(r#"[{"number":15,"after":20}]"#).expect("a later signal is JSON");
    fewer.insert("then", then);
    assert_eq!(
        found(&fewer),
        ["signal: the run took 3 of the row's 2 signals"]
    );
}
