//! `neutral_whole_recorded.json` holds 24 whole runs of `chaos/harness/run_scenario.py`:
//! each row starts the script on a tree with a stand-in for the campaign binary, and the stop rows
//! send the script a signal once the file the row names exists. A case that replays the rows
//! compares both streams, the exit status, the run record, the receipts and every other entry the
//! run left.
//!
//! In three rows the stand-in ignores SIGTERM, so the run lasts until the harness sends SIGKILL
//! 120 seconds behind the first stop signal. One row stops the run by one signal, one by two and
//! one by three signals of different kinds. The replay sends each signal of the row's `then`
//! `after` seconds behind the first. The run record names the last stop signal the harness
//! handled. The row's `seconds` bound the `seconds` of the run record, the harness's own count
//! from the run's start to the sweep's end: at least `least` and below `below`. In these rows the
//! first signal follows the start within a fraction of a second, and `below` is at most the 120
//! seconds plus the row's first `after`, so a grace counted from a later signal fails the row. The
//! stand-in writes the ids of its two processes into the file the row names as `processes`, and
//! neither runs in the stand-in's process group once the run has ended. The three rows hold the
//! same script's results at the same commit under `python3 -I -B` in a delegated cgroup, and
//! `recorded` in a row's `seconds` is the script's own count.
//!
//! `the_built_harness_gives_each_recorded_whole_run_under_a_delegated_cgroup` starts the built
//! `chaos-run-scenario` through the launcher with a new group of a delegated cgroup as its root.
//! `systemd-run --user --scope -p Delegate=yes` gives the delegated cgroup. On a host whose
//! service manager gives no delegated cgroup this case fails with the reason the scope did not
//! open. With only `sh` on `PATH`, a control case checks for exit code 101 and that reason. One
//! exception: the case reads `/proc/self/uid_map` ahead of the scope, and where the map holds one
//! line that maps one user ID, the case prints one line that opens with `skipped:`, gives the
//! map's line and the reason, and replays no row in two events. One: the case's own reading of
//! the scratch root's lineage, made ahead of the scope and of the scratch root's preparation,
//! refuses a directory. Two: no scope opens. Every other failure of the set-up fails the case. A
//! scope that opens is replayed whole under every map. The control case holds a second start
//! under a map of one user ID to that line.
//! `the_harness_gives_each_recorded_whole_run_in_a_process_of_its_own` runs
//! `chaos_harness::run::run_under` in a process of its own, a second start of this test
//! executable, with `Root::open_directory` on a scratch directory that holds an empty
//! `cgroup.procs`.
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
//! package's version. The script recorded each path of the run record whole, and the harness writes it
//! relative to the row's tree, which is the campaign's directory, and the cgroup root by its last
//! name. A recorded `<time>` takes a time between the case's start and its end,
//! `<seconds>` a count of seconds, and `<sha256:path>` the digest of the file at `path` after the
//! run.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::Read as _;
use std::os::fd::AsRawFd as _;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::fs::OpenOptionsExt as _;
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

use super::command::{ENVIRONMENT, TOOLS, displaced, judges_named, launcher, named};
use super::judges::now;
use super::roots::{CAPTURED, Capture, read};
use super::support::{
    Document, Outcome, Part, Snapshot, Tree, array, capped, created, document, items_of, object,
    regular, snapshot, string, text_of, with_exit, with_text,
};
use crate::chaos_receipt_replay::defaulted;
use crate::pre_push_checks::push::{fresh, signal};
use crate::process_support::{Stat, marker};
use crate::restart::{
    Start as Token, bounded, own_proc, started_again, waitable, without_token_under,
    without_token_with,
};
use crate::scratch_support::{executable_on, judgment, scratch_root};

const FILE: &str = "neutral_whole_recorded.json";

/// The variable that names the token's directory to the process that runs one row.
const ROLE: &str = "KESTRIKE_CHAOS_RECORDED_WHOLE_RUN";

/// The case a second start of this test executable runs for one row.
const CASE: &str =
    "chaos_recorded::whole::the_harness_gives_each_recorded_whole_run_in_a_process_of_its_own";

/// A case treats a run still going 120 seconds past the row's bound as hung.
const LIMIT: Duration = Duration::from_secs(120);

/// How long a case waits for the stand-in's processes to leave its process group behind a run.
const GONE: Duration = Duration::from_secs(10);

/// The harness's stop wait in seconds, `constants.stop_wait_s` of each recorded run record.
const GRACE: f64 = 120.0;

/// The most bytes of a written file a recorded text takes a digest of: the harness's own bound on
/// a command's output, `constants.output_bytes` of each recorded run record.
const DIGESTED: u64 = 1 << 28;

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
    fn digested(tree: &Tree, text: &str) -> Result<String, String> {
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
            let data = regular(&tree.below(path), DIGESTED)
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
        let mut text = Self::digested(self.tree, recorded)?;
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
        let recorded = match part {
            Part::File(path) if path.ends_with("/run.json") => {
                let cgroup = self
                    .places
                    .cgroup
                    .to_str()
                    .expect("a scratch path is UTF-8");
                let group = cgroup.rsplit('/').next().unwrap_or(cgroup);
                let tree = self.tree.root.to_str().expect("a scratch path is UTF-8");
                recorded
                    .replace(cgroup, group)
                    .replace(&format!("{tree}/"), "")
            }
            _ => recorded,
        };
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
        waitable()?;
        let search = std::env::var_os("PATH").ok_or("the test process has no search path")?;
        let parent = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
        let scratch = fresh(&parent, "chaos-recorded-scope-");
        let printed = scratch.join("cgroup");
        let said = scratch.join("stderr");
        let mut command = Command::new("systemd-run");
        command
            .args(["--user", "--scope", "--quiet", "-p", "Delegate=yes", "--"])
            .arg(executable_on("sh", &search))
            .args(["-c", "cat /proc/self/cgroup && exec cat"])
            .stdin(Stdio::piped())
            .stdout(File::create(&printed).expect("the holder's output file is made"))
            .stderr(File::create(&said).expect("the holder's error file is made"));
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
            let words = || {
                let mut text = Vec::new();
                if let Ok(file) = File::open(&said) {
                    let _ = file.take(4096).read_to_end(&mut text);
                }
                String::from_utf8_lossy(&text).trim().to_owned()
            };
            if let Some(status) = ended {
                return Err(format!("systemd-run gave no scope: {status}: {}", words()));
            }
            if begun.elapsed() > Duration::from_secs(30) {
                let words = words();
                return Err(format!(
                    "systemd-run printed no cgroup in 30 seconds: {words}"
                ));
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
    let numbers = items(row, "ignored");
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

/// What a row asks of its replay: each signal's number, the later ones with their time behind the
/// first send, and the time the case lets the run take.
struct Plan {
    stops: Vec<(i32, Option<Duration>)>,
    limit: Duration,
}

/// `plan` reads the row's signals, bounds and `processes` ahead of its run.
///
/// # Errors
///
/// `plan` rejects a signal outside [`STOPS`] or a nonempty `then` with no `signal`. Each `after`
/// must be a positive `u64` count of seconds, strictly greater than every preceding `after`.
/// `plan` returns the errors of [`bounds`] and [`marker_name`]. A row that bounds its `seconds`
/// must name a signal and its `processes`. `plan` rejects a bounded row when
/// `below > GRACE + first_after`, where `first_after` is the first `then` entry's `after` in
/// seconds: a grace counted from a later signal gives at least that count.
fn plan(row: &Object) -> Result<Plan, String> {
    let number = |signal: &Value| {
        let number = match object(signal).and_then(|signal| signal.get("number")) {
            Some(Value::Integer(number)) => number.to_string().parse::<i32>().ok(),
            _ => None,
        };
        let stop = number.filter(|number| STOPS.contains(number));
        stop.ok_or_else(|| format!("{signal:?} names no stop signal"))
    };
    let later = items(row, "then");
    let mut stops = Vec::new();
    match row.get("signal") {
        Some(first) => stops.push((number(first)?, None)),
        None if later.is_empty() => {}
        None => return Err(String::from("a later signal follows no first one")),
    }
    let mut last = 0;
    for signal in later {
        let after = match object(signal).and_then(|signal| signal.get("after")) {
            Some(Value::Integer(seconds)) => seconds.to_string().parse::<u64>().ok(),
            _ => None,
        };
        let after = after.filter(|after| *after > last);
        let after = after.ok_or_else(|| format!("{signal:?} follows {last} seconds"))?;
        last = after;
        stops.push((number(signal)?, Some(Duration::from_secs(after))));
    }
    let marker = marker_name(row)?;
    let Some((_, below)) = bounds(row)? else {
        let limit = LIMIT;
        return Ok(Plan { stops, limit });
    };
    if stops.is_empty() || marker.is_none() {
        return Err(String::from(
            "a row that bounds its seconds names a signal and its processes",
        ));
    }
    let soonest = stops.get(1).and_then(|(_, after)| *after);
    if soonest.is_some_and(|after| below > GRACE + after.as_secs_f64()) {
        return Err(format!(
            "{below} seconds admit a grace counted from a later signal"
        ));
    }
    let past = Duration::try_from_secs_f64(below).ok();
    let limit = past.and_then(|past| LIMIT.checked_add(past));
    let limit = limit.ok_or_else(|| format!("{below} seconds are no time"))?;
    Ok(Plan { stops, limit })
}

/// `marker_name` gives the name of the file the row's `processes` names in its runtime directory.
///
/// # Errors
///
/// When present, `processes` must be a string of the form `<runtime>/<name>`, where `name` is a
/// single path component accepted by `Tree::plain`.
fn marker_name(row: &Object) -> Result<Option<&str>, String> {
    let Some(named) = row.get("processes") else {
        return Ok(None);
    };
    let name = string(named).and_then(|path| path.strip_prefix("<runtime>/"));
    let name = name.filter(|name| !name.contains('/') && Tree::plain(name));
    let name = name.ok_or_else(|| format!("{named:?} names no file of the runtime directory"))?;
    Ok(Some(name))
}

/// `dues` gives the signals of `plan` in the order the replay sends them: the first once the file
/// `when` of the row's `signal` stands below the tree, each later one at its time behind the first.
fn dues(tree: &Tree, row: &Object, plan: &Plan) -> Vec<(i32, Due)> {
    let due = |after: &Option<Duration>| match after {
        Some(after) => Due::Passed(*after),
        None => {
            let first = row.get("signal").and_then(object);
            let first = first.expect("a row's signal is an object");
            Due::Stands(tree.below(text_of(first, "when")))
        }
    };
    let stops = plan.stops.iter();
    stops.map(|(number, after)| (*number, due(after))).collect()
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

/// `bounds` gives the least count of `row`'s `seconds`, inclusive, and the count the run record's
/// `seconds` stay below.
///
/// # Errors
///
/// `bounds` requires a present `seconds` object to contain numeric `least`, `below` and `recorded`
/// fields. It rejects bounds that exclude the script's own count, `recorded`.
fn bounds(row: &Object) -> Result<Option<(f64, f64)>, String> {
    let held = match row.get("seconds") {
        None => return Ok(None),
        Some(Value::Object(held)) => held,
        Some(other) => return Err(format!("a row's seconds are an object: {other:?}")),
    };
    let count = |key: &str| match held.get(key) {
        Some(Value::Integer(count)) => count.to_string().parse::<f64>().ok(),
        Some(Value::Float(count)) => Some(*count),
        _ => None,
    };
    let (Some(least), Some(below), Some(recorded)) =
        (count("least"), count("below"), count("recorded"))
    else {
        return Err(format!("a row's seconds hold three numbers: {held:?}"));
    };
    if !(least <= recorded && recorded < below) {
        return Err(format!(
            "the script's {recorded} seconds lie outside {least} to {below}"
        ));
    }
    Ok(Some((least, below)))
}

/// `started` spawns `command` once [`waitable`] holds, so an exited child stays unreaped through
/// each scheduled send and the kill at the limit until [`waited`], its one waiter, reaps it. The
/// case must leave the action of SIGCHLD as `started` found it until `waited` returns.
fn started(command: &mut Command, what: &str) -> Child {
    waitable().unwrap_or_else(|reason| panic!("{what} is not started: {reason}"));
    let child = command.spawn();
    child.unwrap_or_else(|error| panic!("{what} is not started: {error}"))
}

/// `waited` waits for the run and sends each signal of `stops` to the started process once it is
/// due, a later signal at its time behind the first send. It returns the run's status and the
/// count of signals it sent.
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
            // `started` found that an exited child stays unreaped, and this loop is the child's
            // one waiter, so the id names the child `try_wait` just found running.
            signal(child.id(), *number);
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

struct Sends {
    stops: Vec<(i32, Due)>,
    limit: Duration,
}

/// `tool` starts `bash scripts/tool.sh chaos-run-scenario <arguments>` from the tree's top in a
/// process group of its own, with the stand-ins first on `PATH`. It sends the signals of `sends`.
fn tool(tree: &Tree, row: &Object, places: &Places, stand_ins: &Path, sends: &Sends) -> Ran {
    let search = std::env::var_os("PATH").expect("the test process has a search path");
    let kept = beside(tree);
    let ((stdout, out), (stderr, err)) =
        (Capture::made(kept, "stdout"), Capture::made(kept, "stderr"));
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
    let child = started(&mut command, "the launcher");
    let (status, sent) = waited(child, text_of(row, "id"), &sends.stops, sends.limit);
    let code = status.code().and_then(|code| u8::try_from(code).ok());
    let faults = match code {
        Some(_) => Vec::new(),
        None => vec![format!("start: the tool ended by {status}")],
    };
    Ran {
        outcome: Outcome {
            stdout: read(Some(&out)),
            stderr: read(Some(&err)),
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
/// of `sends` to the started process. `process` captures the started process's own two streams
/// apart from the `run_under` output that [`results`] reads from the token's directory.
fn process(tree: &Tree, row: &Object, places: &Places, sends: &Sends) -> Ran {
    let kept = beside(tree);
    let ((stdout, out), (stderr, err)) =
        (Capture::made(kept, "stdout"), Capture::made(kept, "stderr"));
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
    let child = started(&mut command, "the row's process");
    let (status, sent) = waited(child, text_of(row, "id"), &sends.stops, sends.limit);
    let text = |capture: &Capture| match capture.read(CAPTURED) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(fault) => fault,
    };
    let said = text(&out);
    let mut faults = Vec::new();
    if !status.success() || !said.contains("test result: ok. 1 passed") || !token.taken() {
        let more = text(&err);
        faults.push(format!(
            "start: the row's process ended by {status}: {said}{more}"
        ));
    }
    let outcome = results(place, &mut faults);
    Ran {
        outcome,
        sent,
        faults,
    }
}

/// The [`CAPTURED`] read limit applies separately to `exit`, `stdout` and `stderr` in the token's
/// directory `place`. `results` records read errors by filename in `faults`, and an `exit` that
/// is invalid as a decimal `u8`. `results` uses `u8::MAX` for an unreadable or malformed `exit`
/// and an empty byte sequence for each unreadable stream.
fn results(place: &Path, faults: &mut Vec<String>) -> Outcome {
    let mut taken = |name: &str| {
        let fault =
            |error: &std::io::Error| format!("start: the row's process left no {name}: {error}");
        let bytes = regular(&place.join(name), CAPTURED);
        bytes.inspect_err(|error| faults.push(fault(error))).ok()
    };
    let (exit, stdout, stderr) = (taken("exit"), taken("stdout"), taken("stderr"));
    let exit = exit.map_or(u8::MAX, |bytes| {
        let text = String::from_utf8_lossy(&bytes);
        text.parse::<u8>().unwrap_or_else(|_| {
            faults.push(format!("start: the row's process left the exit {text:?}"));
            u8::MAX
        })
    });
    Outcome {
        stdout: stdout.unwrap_or_default(),
        stderr: stderr.unwrap_or_default(),
        exit,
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
    created(&place.join("exit"), exit.to_string().as_bytes()).expect("the exit code is written");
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

/// `running` reads the two process ids the row's stand-in wrote into its `processes` file in
/// `runtime`, the stand-in's own and its child's, and reports each that still runs in the process
/// group the stand-in leads once [`GONE`] has passed. `running` treats the state `Z` as ended. It
/// reports a marker that [`marker`] refuses or that names other than two ids, and a process record
/// that does not read.
fn running(row: &Object, runtime: &Path) -> Option<String> {
    let name = match marker_name(row) {
        Ok(name) => name?,
        Err(why) => return Some(format!("processes: {why}")),
    };
    let listed = match marker(&runtime.join(name)) {
        Ok(listed) => String::from_utf8_lossy(&listed).into_owned(),
        Err(error) => return Some(format!("processes: the stand-in named none: {error}")),
    };
    let ids = listed.split_ascii_whitespace();
    let digits = |id: &&str| id.bytes().all(|byte| byte.is_ascii_digit());
    let ids: Vec<libc::pid_t> = ids
        .filter(digits)
        .filter_map(|id| id.parse().ok())
        .collect();
    let [leader, child] = ids[..] else {
        return Some(format!("processes: the stand-in named {listed:?}"));
    };
    if listed.split_ascii_whitespace().count() != 2 || leader <= 0 || child <= 0 || leader == child
    {
        return Some(format!("processes: the stand-in named {listed:?}"));
    }
    own_proc();
    let begun = Instant::now();
    loop {
        let mut left = Vec::new();
        for id in [leader, child] {
            match Stat::read(id) {
                Ok(Some(stat)) if stat.state != b'Z' && stat.group == leader => left.push(id),
                Ok(_) => {}
                Err(error) => return Some(format!("processes: {error}")),
            }
        }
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
    /// `start` reads the row's [`plan`], builds the row's tree with the judge tools named in its
    /// ledger and the judges' sources at their paths, and starts the harness by `arm`.
    ///
    /// # Panics
    ///
    /// `start` panics with the refusal of [`plan`] or of [`waitable`] ahead of the tree.
    fn start(document: &Document, row: &Object, arm: &Arm<'_>) -> Self {
        let id = text_of(row, "id");
        let plan = plan(row).unwrap_or_else(|why| panic!("{id}: {why}"));
        waitable().unwrap_or_else(|reason| panic!("{id}: the run is not started: {reason}"));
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
        let held = File::open(&places.runtime).expect("the runtime directory opens");
        let sends = Sends {
            stops: dues(&tree, row, &plan),
            limit: plan.limit,
        };
        let before = snapshot(&tree.root);
        let ran = match &stand_ins {
            Some(stand_ins) => tool(&tree, row, &places, stand_ins, &sends),
            None => process(&tree, row, &places, &sends),
        };
        let mut left: Vec<String> = left(arm, &places.cgroup).into_iter().collect();
        let through = PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
        left.extend(running(row, &through));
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
    /// cgroup root and of the stand-in's processes. It panics with the refusal of [`bounds`].
    fn differences(&self, row: &Object, since: &str) -> Vec<String> {
        let seconds = bounds(row).unwrap_or_else(|why| panic!("{why}"));
        let owed = Owed {
            tree: &self.tree,
            places: &self.places,
            rows: &self.rows,
            since,
            seconds,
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
/// from the file's count, the signal count differs from ten, or the rows that bound their
/// `seconds` are not three.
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
    assert_eq!(slow.len(), 3, "three rows last to the SIGKILL");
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

/// `one_user_of` takes a user ID map in the kernel's form, as `/proc/<pid>/uid_map` holds it:
/// lines of three numbers, the third the count of IDs the line maps. It is the map's one line,
/// its three numbers a space apart, where the map holds one line and that line's count is 1, and
/// `None` for every other map of that form. It judges no other text.
fn one_user_of(map: &str) -> Option<String> {
    let fields: Vec<&str> = map.split_whitespace().collect();
    (fields.len() == 3 && fields[2] == "1").then(|| fields.join(" "))
}

/// `one_user` is [`one_user_of`] the test process's own map, and `None` where the file does not
/// read.
fn one_user() -> Option<String> {
    one_user_of(&fs::read_to_string("/proc/self/uid_map").ok()?)
}

/// The judgment of a map, held to five maps written out by hand in the kernel's form of three
/// numbers a line, each ten columns wide. A map of one line that maps one user ID gives that
/// line, also where its two IDs differ. The initial namespace's map, one line of the full range,
/// gives none, and neither does one line of a range of 65536 IDs, nor a map of two lines whose
/// first maps one user ID.
#[test]
fn a_map_is_of_one_user_alone_where_it_holds_one_line_that_maps_one_id() {
    assert_eq!(
        one_user_of("      2000       2000          1\n"),
        Some("2000 2000 1".to_owned())
    );
    assert_eq!(
        one_user_of("         0     100000          1\n"),
        Some("0 100000 1".to_owned())
    );
    assert_eq!(one_user_of("         0          0 4294967295\n"), None);
    assert_eq!(one_user_of("         0     100000      65536\n"), None);
    assert_eq!(
        one_user_of("         0       1000          1\n         1     100000      65536\n"),
        None
    );
}

#[test]
fn the_built_harness_gives_each_recorded_whole_run_under_a_delegated_cgroup() {
    let alone = one_user();
    // `Scope::open` takes the scratch root, which panics where its lineage is refused. Under a map
    // of one user ID the case reads that lineage itself first, as a value, ahead of the scope and
    // of the preparation that the scratch root runs.
    let opened = match &alone {
        Some(_) => judgment(Path::new(env!("CARGO_TARGET_TMPDIR"))).and_then(|_| Scope::open()),
        None => Scope::open(),
    };
    match (opened, alone) {
        (Ok(scope), _) => replayed(&Arm::Tool(&scope)),
        (Err(why), Some(map)) => eprintln!(
            "skipped: the test process stands in a user namespace whose map holds one user ID \
             alone ({map}), and no delegated cgroup opened there, so no row ran: {why}"
        ),
        (Err(why), None) => {
            panic!("the host gives no delegated cgroup, so no row ran: {why}")
        }
    }
}

const DELEGATED: &str = "chaos_recorded::whole::\
                         the_built_harness_gives_each_recorded_whole_run_under_a_delegated_cgroup";

/// A second start of the delegated case with only `sh` on its search path opens no scope. Under
/// a map of one user ID it prints the line of a case that is not run, with the map's line and a
/// reason, on standard error, and passes; under every other map it ends at exit code 101 with
/// the reason. The case holds a second start in the test process's own namespace to the arm that
/// its map names. Where that map is not of one user ID, it also holds a second start that
/// `unshare` puts into a namespace of the test's user alone to the printed line, on a host that
/// starts one for that user. The reason behind that line is the host's, so the case asks only
/// that it is not empty: where a directory above the scratch root belongs to an account that the
/// map leaves out, the scratch root is refused ahead of the scope, and otherwise `systemd-run`
/// does not start.
#[test]
fn the_delegated_case_fails_on_a_search_path_that_holds_no_systemd_run() {
    let search = std::env::var_os("PATH").expect("the test process has a search path");
    let parent = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
    let folder = fresh(&parent, "chaos-recorded-no-scope-");
    std::os::unix::fs::symlink(executable_on("sh", &search), folder.join("sh"))
        .expect("the link to the shell is made");
    let path = folder.to_str().expect("a scratch path is UTF-8");
    let alone = one_user();
    let ran = without_token_with(DELEGATED, &[], &[("PATH", path)]);
    // SAFETY: `getuid` and `getgid` take no argument and touch no memory.
    let (user, group) = unsafe { (libc::getuid(), libc::getgid()) };
    let mapped = [
        "-U".to_owned(),
        format!("--map-user={user}"),
        format!("--map-group={group}"),
    ];
    let apart = alone.is_none().then(|| {
        let probe = Command::new("unshare")
            .args(&mapped)
            .arg("true")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output();
        match probe {
            Ok(probe) if probe.status.success() => {
                let unshare = executable_on("unshare", &search);
                let mut options = vec![format!("PATH={path}")];
                options.push(unshare.to_str().expect("a UTF-8 path").to_owned());
                options.extend(mapped.iter().cloned());
                let options: Vec<&str> = options.iter().map(String::as_str).collect();
                Some(without_token_under(DELEGATED, &[], &options))
            }
            Ok(probe) => {
                eprintln!(
                    "skipped: this host starts no user namespace for the test's user: {}",
                    String::from_utf8_lossy(&probe.stderr).trim()
                );
                None
            }
            Err(error) => {
                eprintln!("skipped: unshare does not start: {error}");
                None
            }
        }
    });
    fs::remove_dir_all(&folder).expect("the scratch directory is removed");
    // The line of a case that is not run stands on a line of its own on standard error, and the
    // reason behind it is not empty.
    let not_run = |said: &str, stderr: &[u8], code: Option<i32>, map: &str, reason: &str| {
        assert_eq!(code, Some(0), "{said}");
        let head = format!(
            "skipped: the test process stands in a user namespace whose map holds one user ID \
             alone ({map}), and no delegated cgroup opened there, so no row ran: "
        );
        let stderr = String::from_utf8_lossy(stderr);
        let given = stderr
            .lines()
            .find_map(|line| line.strip_prefix(head.as_str()))
            .unwrap_or_else(|| panic!("no line of standard error opens with {head:?}: {said}"));
        assert!(
            given.starts_with(reason) && !given.trim().is_empty(),
            "the line gives no reason, or another than {reason:?}: {said}"
        );
        assert!(
            said.contains("test result: ok. 1 passed; 0 failed"),
            "{said}"
        );
    };
    let said = &ran.shown;
    match &alone {
        Some(map) => not_run(
            said,
            &ran.output.stderr,
            ran.output.status.code(),
            map,
            "systemd-run does not start: ",
        ),
        None => {
            assert_eq!(ran.output.status.code(), Some(101), "{said}");
            let reason =
                "the host gives no delegated cgroup, so no row ran: systemd-run does not start: ";
            assert!(said.contains(reason), "{said}");
            assert!(
                said.contains("test result: FAILED. 0 passed; 1 failed"),
                "{said}"
            );
        }
    }
    if let Some(ran) = apart.flatten() {
        let map = format!("{user} {user} 1");
        not_run(
            &ran.shown,
            &ran.output.stderr,
            ran.output.status.code(),
            &map,
            "",
        );
    }
}

#[test]
fn a_replay_under_an_ignored_sigchld_is_refused_ahead_of_its_first_row() {
    let ran = without_token_under(CASE, &[], &["--ignore-signal=CHLD"]);
    let said = &ran.shown;
    assert_eq!(ran.output.status.code(), Some(101), "{said}");
    let reason = "the run is not started: SIGCHLD is ignored, so the kernel reaps the child";
    assert!(said.contains(reason), "{said}");
    assert!(!said.contains("rows differ"), "{said}");
}

#[test]
fn the_harness_gives_each_recorded_whole_run_in_a_process_of_its_own() {
    if let Some(place) = started_again(ROLE) {
        return one(&place);
    }
    replayed(&Arm::Process);
}

/// `rewritten` gives `row` with the text of the entry `path` in its list `list` changed by
/// `change`: a recorded file of `written`, or an input of `edits`.
fn rewritten(row: &Object, list: &str, path: &str, change: impl Fn(&str) -> String) -> Object {
    let mut row = row.clone();
    let Some(Value::Array(written)) = row.get_mut(list) else {
        panic!("a row holds its {list}");
    };
    let mut changed = 0;
    for entry in written {
        let Value::Object(entry) = entry else {
            panic!("an entry of {list} is an object");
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
    let unsignalled = rewritten(stop, "written", record, |text| {
        text.replace("\"signal\": 15,", "\"signal\": null,")
    });
    let differences = found(&unsignalled);
    assert_eq!(differences.len(), 1, "{differences:?}");
    assert!(starts(&differences, record), "{differences:?}");
    let complete = rewritten(stop, "written", record, |text| {
        text.replace("\"complete\": false,", "\"complete\": true,")
    });
    assert!(starts(&found(&complete), record));
    let receipt = "chaos/receipts/upload-live/ks-upload-no-fault.json";
    let held = rewritten(stop, "written", receipt, |text| {
        text.replace("\"outcome\": \"incomplete\"", "\"outcome\": \"held\"")
    });
    let differences = found(&held);
    assert_eq!(differences.len(), 1, "{differences:?}");
    assert!(starts(&differences, receipt), "{differences:?}");

    let mut later = stop.clone();
    let then = json::parse(r#"[{"number":1,"after":3600}]"#).expect("a later signal is JSON");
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

const THREE: &str = "a-campaign-that-ignores-sigterm-stopped-by-sighup-sigterm-then-sigint";

#[test]
fn a_row_whose_signals_offsets_bounds_or_marker_the_replay_cannot_hold_is_refused_ahead_of_a_run() {
    let (document, _) = document(FILE);
    let row = document.rows().find(|row| text_of(row, "id") == THREE);
    let row = row.unwrap_or_else(|| panic!("{FILE} holds the row {THREE}"));
    let read = plan(row).map(|plan| (plan.stops.len(), plan.limit));
    assert_eq!(read, Ok((3, LIMIT + Duration::from_secs(140))));
    let refusal = |row: &Object| plan(row).err().unwrap_or_default();
    let with = |key: &str, value: &str| {
        let mut row = row.clone();
        row.insert(key, json::parse(value).expect("a member is JSON"));
        refusal(&row)
    };
    let without = |key: &str| {
        let mut row = row.clone();
        row.remove(key).expect("the row holds the member");
        refusal(&row)
    };
    let refused = [
        (
            with(
                "then",
                r#"[{"number":0,"after":20},{"number":2,"after":40}]"#,
            ),
            "names no stop signal",
        ),
        (
            with(
                "signal",
                r#"{"number":9,"when":"roots/upload-live.started"}"#,
            ),
            "names no stop signal",
        ),
        (
            with(
                "then",
                r#"[{"number":15,"after":40},{"number":2,"after":20}]"#,
            ),
            "follows 40 seconds",
        ),
        (
            with("then", r#"[{"number":15,"after":0}]"#),
            "follows 0 seconds",
        ),
        (without("signal"), "a later signal follows no first one"),
        (
            with("seconds", r#"{"least":120,"below":141,"recorded":120.5}"#),
            "admit a grace counted from a later signal",
        ),
        (
            with("seconds", r#"{"least":121,"below":140,"recorded":120.5}"#),
            "lie outside 121 to 140",
        ),
        (
            with("seconds", r#"{"least":120,"below":140}"#),
            "hold three numbers",
        ),
        (
            with("processes", r#""/proc/self/environ""#),
            "names no file of the runtime directory",
        ),
        (
            with("processes", r#""<runtime>/../sweep""#),
            "names no file of the runtime directory",
        ),
        (without("processes"), "names a signal and its processes"),
    ];
    for (refusal, words) in refused {
        assert!(refusal.contains(words), "{words}: {refusal:?}");
    }
}

fn answered<T>(
    answer: &std::sync::mpsc::Receiver<T>,
    worker: std::thread::JoinHandle<()>,
    fifo: &Path,
) -> Result<T, std::sync::mpsc::RecvTimeoutError> {
    let answered = answer.recv_timeout(Duration::from_secs(10));
    let timeout = std::sync::mpsc::RecvTimeoutError::Timeout;
    let mut ended = answered.as_ref().err() != Some(&timeout);
    let begun = Instant::now();
    while !ended && begun.elapsed() < Duration::from_secs(20) {
        let writer = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(fifo);
        let pause = Duration::from_millis(if writer.is_ok() { 100 } else { 1 });
        drop(writer);
        ended = answer.recv_timeout(pause).err() != Some(timeout);
    }
    if ended {
        let _ = worker.join();
    }
    answered
}

#[test]
fn a_marker_that_is_a_fifo_or_names_other_than_two_processes_is_a_difference() {
    let parent = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
    let folder = fresh(&parent, "chaos-recorded-marker-");
    let row = json::parse(r#"{"processes":"<runtime>/sweep"}"#).expect("a row is JSON");
    let row = object(&row).expect("a row is an object");
    let marker = folder.join("sweep");
    let found = || running(row, &folder).unwrap_or_default();
    let absent = found();
    let mode = rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR;
    rustix::fs::mkfifoat(rustix::fs::CWD, &marker, mode).expect("the FIFO is made");
    let (told, answer) = std::sync::mpsc::channel();
    let (queued, at) = (row.clone(), folder.clone());
    let worker = std::thread::spawn(move || {
        let _ = told.send(running(&queued, &at).unwrap_or_default());
    });
    let queue = answered(&answer, worker, &marker);
    fs::remove_file(&marker).expect("the FIFO is removed");
    let mut others = Vec::new();
    for text in [
        "",
        "12\n",
        "12 x\n",
        "12 13 14\n",
        "12 12\n",
        "0 12\n",
        "+12 13\n",
    ] {
        fs::write(&marker, text).expect("the marker is written");
        others.push(found());
    }
    fs::remove_dir_all(&folder).expect("the scratch directory is removed");
    let none = "processes: the stand-in named none: ";
    assert!(absent.starts_with(none), "{absent}");
    let queue = queue.expect("the marker's read answers with no FIFO writer");
    assert!(queue.starts_with(none), "{queue}");
    for other in others {
        assert!(
            other.starts_with("processes: the stand-in named \""),
            "{other}"
        );
    }
}

/// [`results`] reports each refused entry by name, even when the `stdout` FIFO has no writer. It
/// retains each stream of at most [`CAPTURED`] bytes even when it rejects another entry, and it
/// reports a parse error when `exit` fails to parse as a decimal `u8`. The case fails if the
/// reader remains blocked when the timeout expires.
#[test]
fn a_fifo_a_link_or_a_flood_left_in_the_token_s_directory_is_a_fault_with_no_wait() {
    let parent = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
    let place = fresh(&parent, "chaos-recorded-place-");
    let names = ["first", "second", "third", "fourth"];
    let [first, second, third, fourth] = names.map(|name| place.join(name));
    for directory in [&first, &second, &second.join("stdout"), &third, &fourth] {
        fs::create_dir(directory).expect("a directory of the case is made");
    }
    let made = |path: &Path, bytes: &[u8]| {
        let mut file = File::create_new(path).expect("a file of the case is made");
        std::io::Write::write_all(&mut file, bytes).expect("a file of the case is written");
    };
    let cap = usize::try_from(CAPTURED).expect("the cap fits");
    let flood = vec![b'0'; cap + 1];
    made(&first.join("held"), b"err\n");
    made(&first.join("exit"), &flood);
    made(&second.join("stderr"), &flood);
    made(&third.join("exit"), b"256");
    made(&third.join("stdout"), &flood);
    made(&third.join("stderr"), &flood[..cap]);
    made(&fourth.join("exit"), b"7\n");
    made(&fourth.join("stdout"), b"out");
    made(&fourth.join("stderr"), b"");
    made(&place.join("bounded"), b"abc");
    std::os::unix::fs::symlink("held", first.join("stderr")).expect("the link is made");
    let fifo = first.join("stdout");
    let mode = rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR;
    rustix::fs::mkfifoat(rustix::fs::CWD, &fifo, mode).expect("the FIFO is made");
    let (told, answer) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let read = |at: &Path| {
            let mut faults = Vec::new();
            let outcome = results(at, &mut faults);
            (outcome.exit, outcome.stdout, outcome.stderr, faults)
        };
        let _ = told.send([first, second, third, fourth].map(|at| read(&at)));
    });
    let answered = answered(&answer, worker, &fifo);
    let bounded = place.join("bounded");
    let at = regular(&bounded, 3).map_err(|error| error.to_string());
    let over = regular(&bounded, 2).map_err(|error| error.to_string());
    fs::remove_dir_all(&place).expect("the scratch directory is removed");
    let [flooded, emptied, parsed, spaced] =
        answered.expect("the reads answer with no FIFO writer");
    let lead = "start: the row's process left no";
    let looped = std::io::Error::from_raw_os_error(libc::ELOOP);
    let absent = std::io::Error::from_raw_os_error(libc::ENOENT);
    let kind = "the entry is no regular file";
    let long = format!("the file holds more than {CAPTURED} bytes");
    let refused = |faults: [String; 3]| (u8::MAX, Vec::new(), Vec::new(), faults.to_vec());
    let in_first = [
        format!("{lead} exit: {long}"),
        format!("{lead} stdout: {kind}"),
        format!("{lead} stderr: {looped}"),
    ];
    let in_second = [
        format!("{lead} exit: {absent}"),
        format!("{lead} stdout: {kind}"),
        format!("{lead} stderr: {long}"),
    ];
    assert_eq!(flooded, refused(in_first));
    assert_eq!(emptied, refused(in_second));
    let in_third = vec![
        format!("{lead} stdout: {long}"),
        "start: the row's process left the exit \"256\"".to_owned(),
    ];
    let (exit, stdout, stderr, faults) = parsed;
    assert_eq!((exit, stdout, faults), (u8::MAX, Vec::new(), in_third));
    assert!(stderr == flood[..cap], "a stream at the cap reads whole");
    let ended = vec!["start: the row's process left the exit \"7\\n\"".to_owned()];
    assert_eq!(spaced, (u8::MAX, b"out".to_vec(), Vec::new(), ended));
    let bound = Err("the file holds more than 2 bytes".to_owned());
    assert_eq!((at, over), (Ok(b"abc".to_vec()), bound));
}

/// A longer input leaves [`capped`]'s reader one byte past the bound. At exactly the bound,
/// [`capped`] returns the entire input.
#[test]
fn a_capped_read_stops_one_byte_past_its_bound() {
    let mut longer = std::io::Cursor::new(vec![b'x'; 16]);
    let refused = capped(&mut longer, 4).map_err(|error| error.to_string());
    let mut exact = std::io::Cursor::new(b"abcd".to_vec());
    let kept = capped(&mut exact, 4).map_err(|error| error.to_string());
    let long = Err("the file holds more than 4 bytes".to_owned());
    assert_eq!((refused, longer.position()), (long, 5));
    assert_eq!((kept, exact.position()), (Ok(b"abcd".to_vec()), 4));
    let widest = capped(&b"ab"[..], u64::MAX).map_err(|error| error.to_string());
    assert_eq!(
        widest,
        Ok(b"ab".to_vec()),
        "the widest bound reads the input whole"
    );
}

#[test]
fn a_written_file_longer_than_a_captured_stream_takes_its_digest() {
    let tree = Tree::empty();
    let long = vec![b'0'; usize::try_from(CAPTURED).expect("the cap fits") + 1];
    let mut file = File::create_new(tree.below("long")).expect("the file is made");
    std::io::Write::write_all(&mut file, &long).expect("the file is written");
    assert_eq!(Owed::digested(&tree, "<sha256:long>"), Ok(hexdigest(&long)));
}

#[test]
fn the_exit_code_goes_into_a_new_file_and_never_through_a_link() {
    let parent = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
    let place = fresh(&parent, "chaos-recorded-exit-");
    let [linked, dangling, plain] = ["linked", "dangling", "plain"].map(|name| place.join(name));
    for directory in [&linked, &dangling, &plain] {
        fs::create_dir(directory).expect("a directory of the case is made");
    }
    let mut held = File::create_new(linked.join("held")).expect("the target is made");
    std::io::Write::write_all(&mut held, b"kept").expect("the target is written");
    drop(held);
    std::os::unix::fs::symlink("held", linked.join("exit")).expect("the link is made");
    std::os::unix::fs::symlink("made", dangling.join("exit")).expect("the link is made");
    let kind = |result: std::io::Result<()>| result.map_err(|error| error.kind());
    let refused = [
        kind(created(&linked.join("exit"), b"7")),
        kind(created(&dangling.join("exit"), b"7")),
    ];
    let target = fs::read(linked.join("held")).map_err(|error| error.kind());
    let made = fs::symlink_metadata(dangling.join("made")).map_err(|error| error.kind());
    let written = kind(created(&plain.join("exit"), b"7"));
    let exit = fs::read(plain.join("exit")).map_err(|error| error.kind());
    fs::remove_dir_all(&place).expect("the scratch directory is removed");
    let exists = Err(std::io::ErrorKind::AlreadyExists);
    assert_eq!(refused, [exists, exists]);
    assert_eq!(target, Ok(b"kept".to_vec()));
    assert_eq!(made.err(), Some(std::io::ErrorKind::NotFound));
    assert_eq!((written, exit), (Ok(()), Ok(b"7".to_vec())));
}

/// An empty `$place` would make `ln -sf` target `/$name`. With a nonempty relative `$place`,
/// `ln -sf` would resolve `$place/$name` from the working directory.
fn links() -> String {
    format!(
        "#!/bin/sh\n\
         refused() {{ printf 'links: %s\\n' \"$1\" >&2; exit \"$2\"; }}\n\
         records=$(tr '\\n\\0' '\\002\\n' < \"/proc/$PPID/environ\") || \
         refused 'the parent environment does not read' 97\n\
         place=$(printf '%s\\n' \"$records\" | sed -n 's/^{ROLE}=//p')\n\
         case \"$place\" in [!/]* | '') \
         refused 'the parent names no absolute {ROLE}' 125 ;; esac\n\
         case \"$place\" in *\"$(printf '\\002')\"*) \
         refused 'the parent names a {ROLE} with a line feed or the byte 2' 125 ;; esac\n\
         [ ! \"$place\" -ef / ] || refused 'the parent names the root directory as {ROLE}' 125\n\
         [ -f \"$place/environ\" ] && [ ! -h \"$place/environ\" ] || \
         refused \"$place holds no regular environ\" 125\n\
         if [ ! -h \"$place/exit\" ]; then\n\
         [ ! -e \"$place/exit\" ] || refused \"$place holds an exit\" 125\n\
         for name in stdout stderr; do\n\
         [ -f \"$place/$name\" ] && [ ! -L \"$place/$name\" ] || \
         refused \"$place holds no regular $name\" 125\n\
         done\n\
         # The refusals above stand ahead of this loop: -ef follows a link at stdout.\n\
         held=\n\
         for open in /proc/$PPID/fd/*; do [ \"$open\" -ef \"$place/stdout\" ] && held=1; done\n\
         [ -n \"$held\" ] || refused \"the parent holds no stdout of $place\" 125\n\
         for name in exit stdout stderr; do ln -sf environ \"$place/$name\" || exit 70; done\n\
         fi\n"
    )
}

#[test]
fn the_linking_lines_ask_for_links_only_in_the_token_s_directory_their_parent_holds() {
    own_proc();
    let parent = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
    let place = fresh(&parent, "chaos-recorded-links-");
    let directory = |name: &str, files: &[&str]| {
        let at = place.join(name);
        fs::create_dir(&at).expect("a directory of the case is made");
        for file in files {
            File::create_new(at.join(file)).expect("a file of the case is made");
        }
        at
    };
    let held = directory("held dir", &["environ", "stdout", "stderr"]);
    let decoy = directory("decoy", &["environ", "stdout", "stderr"]);
    let unheld = directory("unheld", &["environ", "stdout", "stderr"]);
    let bare = directory("bare", &["stdout", "stderr"]);
    let planted = directory("planted", &["environ", "stdout"]);
    std::os::unix::fs::symlink("environ", planted.join("exit")).expect("the link is made");
    let stale = directory("stale", &["stdout", "stderr"]);
    std::os::unix::fs::symlink("stdout", stale.join("exit")).expect("the link is made");
    let standing = directory("standing", &["environ", "stdout", "stderr"]);
    fs::create_dir(standing.join("exit")).expect("a directory of the case is made");
    let into = directory("into", &["environ", "stdout"]);
    let other = directory("other", &[]);
    fs::write(other.join("environ"), "kept").expect("the other environ is written");
    std::os::unix::fs::symlink(&other, into.join("stderr")).expect("the link is made");
    let null = directory("null", &["environ", "stderr"]);
    std::os::unix::fs::symlink("/dev/null", null.join("stdout")).expect("the link is made");
    let relinked = directory("relinked", &["environ", "stderr"]);
    std::os::unix::fs::symlink(decoy.join("stdout"), relinked.join("stdout"))
        .expect("the link is made");
    let nested = directory("nested", &["environ"]);
    fs::hard_link(decoy.join("stdout"), nested.join("stdout")).expect("the second name is made");
    fs::create_dir(nested.join("stderr")).expect("a directory of the case is made");
    let aliased = directory("aliased", &["stderr"]);
    fs::hard_link(decoy.join("stdout"), aliased.join("stdout")).expect("the second name is made");
    std::os::unix::fs::symlink(decoy.join("environ"), aliased.join("environ"))
        .expect("the link is made");
    let fed = directory("a\nb", &["environ", "stdout", "stderr"]);
    let marked = directory("a\u{2}b", &["environ", "stdout", "stderr"]);
    // A trailing `exit $?` keeps the outer shell the parent of the lines' shell and passes on its
    // exit status.
    let outer = format!(
        "exec 3< \"$2/standing/stdout\" 4< \"$2/into/stdout\" 5< \"$2/a\u{2}b/stdout\" \
         6< /dev/null 7< \"$2/bare/stdout\" 8< \"$2/decoy/stdout\" 9< \"$2/held dir/stdout\"\n\
         {ROLE}=\"$2/decoy\" /bin/sh -c \"$1\"; exit $?"
    );
    let asked = |stubs: &str, token: Option<&OsStr>| {
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", &outer, "sh"])
            .arg(format!(
                "ln() {{ printf '%s\\000' \"$#\" \"$@\"; }}\n{stubs}{}",
                links()
            ))
            .arg(&place)
            .current_dir(&place)
            .env_clear()
            .envs(ENVIRONMENT);
        if let Some(token) = token {
            command.env(ROLE, token);
        }
        let ran = bounded(command, Duration::from_secs(10));
        let said = String::from_utf8_lossy(&ran.stderr).into_owned();
        let asked = String::from_utf8(ran.stdout).expect("the requests are UTF-8");
        ((ran.status.code(), asked), said)
    };
    let mut newline = held.clone().into_os_string();
    newline.push("\nmore");
    let absolute = format!("the parent names no absolute {ROLE}");
    let root = format!("the parent names the root directory as {ROLE}");
    let byte = format!("the parent names a {ROLE} with a line feed or the byte 2");
    let lacks = |at: &Path, what: &str| format!("{} holds no {what}", at.display());
    let unopened = format!("the parent holds no stdout of {}", unheld.display());
    let refused = [
        (None, absolute.clone()),
        (Some(OsStr::new("")), absolute.clone()),
        (Some(OsStr::new("held dir")), absolute.clone()),
        (Some(OsStr::new("./held dir")), absolute),
        (Some(OsStr::new("/")), root.clone()),
        (Some(OsStr::new("//")), root),
        (Some(unheld.as_os_str()), unopened),
        (Some(bare.as_os_str()), lacks(&bare, "regular environ")),
        (Some(stale.as_os_str()), lacks(&stale, "regular environ")),
        (
            Some(standing.as_os_str()),
            format!("{} holds an exit", standing.display()),
        ),
        (Some(null.as_os_str()), lacks(&null, "regular stdout")),
        (
            Some(relinked.as_os_str()),
            lacks(&relinked, "regular stdout"),
        ),
        (Some(nested.as_os_str()), lacks(&nested, "regular stderr")),
        (
            Some(aliased.as_os_str()),
            lacks(&aliased, "regular environ"),
        ),
        (Some(fed.as_os_str()), byte.clone()),
        (Some(marked.as_os_str()), byte.clone()),
        (Some(newline.as_os_str()), byte),
    ];
    let refusal = |why: &str| ((Some(125), String::new()), format!("links: {why}\n"));
    let refusals = refused.map(|(token, why)| (token, asked("", token), refusal(&why)));
    let failed = asked("tr() { return 1; }\n", Some(held.as_os_str()));
    let again = asked("", Some(planted.as_os_str()));
    let through = asked("unset -f ln\n", Some(into.as_os_str()));
    let beyond = fs::read(other.join("environ")).map_err(|error| error.kind());
    let made = fs::symlink_metadata(into.join("exit")).map_err(|error| error.kind());
    let accepted = asked("", Some(held.as_os_str()));
    fs::remove_dir_all(&place).expect("the scratch directory is removed");
    let linked = (
        Some(into.as_os_str()),
        through,
        refusal(&lacks(&into, "regular stderr")),
    );
    let unrefused: Vec<_> = refusals
        .iter()
        .chain([&linked])
        .filter(|(_, ran, owed)| ran != owed)
        .collect();
    assert!(unrefused.is_empty(), "{unrefused:?}");
    let kept = (Ok(b"kept".to_vec()), Some(std::io::ErrorKind::NotFound));
    assert_eq!((beyond, made.err()), kept);
    assert_eq!(failed.0, (Some(97), String::new()), "{}", failed.1);
    assert_eq!(again.0, (Some(0), String::new()), "{}", again.1);
    let below = ["exit", "stdout", "stderr"].map(|name| {
        let to = held.join(name);
        let to = to.to_str().expect("a scratch path is UTF-8");
        format!("3\0-sf\0environ\0{to}\0")
    });
    assert_eq!(accepted.0, (Some(0), below.concat()), "{}", accepted.1);
}

/// The stand-in gets the token's directory from [`ROLE`] in the row process's environment and
/// links `exit`, `stdout` and `stderr` there to `environ`. [`process`] reports each link under
/// its file's name, and the row's process fails to write `exit`.
#[test]
fn a_link_the_run_leaves_at_each_file_of_the_token_s_directory_is_a_fault_of_its_row() {
    own_proc();
    let (document, _) = document(FILE);
    let id = "a-complete-live-run";
    let row = document.rows().find(|row| text_of(row, "id") == id);
    let row = row.unwrap_or_else(|| panic!("{FILE} holds the row {id}"));
    let links = links();
    let linked = rewritten(row, "edits", "campaign", |text| {
        text.replacen("#!/bin/sh\n", &links, 1)
    });
    let (found, _) = differences(&document, &linked, &Arm::Process, &now());
    let starts: Vec<&String> = found
        .iter()
        .filter(|one| one.starts_with("start: "))
        .collect();
    let [ended, read @ ..] = &starts[..] else {
        panic!(
            "the run raised no fault of its start; a refused link states its reason on the \
             stand-in's standard error: {found:?}"
        );
    };
    let lead = "start: the row's process ended by exit status: 101: ";
    assert!(ended.starts_with(lead), "{ended}");
    assert!(ended.contains("the exit code is written: "), "{ended}");
    assert!(ended.contains("AlreadyExists"), "{ended}");
    let looped = std::io::Error::from_raw_os_error(libc::ELOOP);
    let left = |name: &str| format!("start: the row's process left no {name}: {looped}");
    assert_eq!(read, [&left("exit"), &left("stdout"), &left("stderr")]);
}

#[test]
fn an_altered_signal_grace_or_survivor_makes_the_replay_of_a_campaign_that_ignores_sigterm_fail() {
    let (document, _) = document(FILE);
    let since = now();
    let row = document.rows().find(|row| text_of(row, "id") == THREE);
    let row = row.unwrap_or_else(|| panic!("{FILE} holds the row {THREE}"));
    let starts = |found: &[String], lead: &str| found.iter().any(|one| one.starts_with(lead));
    let record = "chaos/runs/upload-live/run.json";

    let survivor = rewritten(row, "edits", "campaign", |text| {
        let text = text.replace("sleep 300 &", "sleep 100 &");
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
    let first = rewritten(row, "written", record, |text| {
        text.replace("\"signal\": 2,", "\"signal\": 1,")
    });
    only(&found(&first), record);
    let named = with_text(row, "stderr", "run_scenario: stopped by signal 1\n");
    only(&found(&named), "stderr: ");
    let heeded = rewritten(row, "written", record, |text| {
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

#[test]
fn the_launcher_s_start_gives_what_its_streams_took_where_another_file_takes_their_names() {
    let (document, _) = document(FILE);
    let row = document.rows().next().expect("the file holds a row");
    let tree = Tree::build(&document, row);
    let kept = beside(&tree);
    displaced(&tree, "..");
    let places = Places {
        cgroup: kept.join("cgroup"),
        runtime: kept.join("runtime"),
    };
    let sends = Sends {
        stops: Vec::new(),
        limit: LIMIT,
    };
    let ran = tool(&tree, row, &places, &kept.join("launch"), &sends);
    assert_eq!((ran.faults, ran.sent), (Vec::new(), 0));
    let outcome = ran.outcome;
    assert_eq!(
        (outcome.stdout, outcome.stderr, outcome.exit),
        (b"out held\n".to_vec(), b"err held\n".to_vec(), 7)
    );
}
