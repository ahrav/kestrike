//! `harness_stop_command_recorded.json` holds 21 whole runs of `chaos/harness/run_scenario.py`:
//! each row starts the script on a tree with a stand-in for the campaign binary, and the stop rows
//! send the script a signal once the file the row names exists. A case that replays the rows
//! compares both streams, the exit status, the run record, the receipts and every other entry the
//! run left.
//!
//! The first case starts the built `chaos-run-scenario` through the launcher with a new group of a
//! delegated cgroup as its root. `systemd-run --user --scope -p Delegate=yes` gives the delegated
//! cgroup. The second case runs `chaos_harness::run::run_under` in a process of its own, a second
//! start of this test executable, with `Root::open_directory` on a scratch directory that holds an
//! empty `cgroup.procs`. A host whose service manager gives no delegated cgroup runs the 21 rows in
//! the second case alone, and the first case returns after its probe.
//!
//! A row that names a signal fails where the run ends before the signal is sent. A row whose run
//! differs in a stream, the exit status or an entry fails. Each case that replays must run 21
//! rows and send four signals.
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
    Document, Outcome, Part, Tree, array, document, items_of, object, snapshot, string, text_of,
    with_exit, with_text,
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

/// A case treats a run still going after 120 seconds as hung.
const LIMIT: Duration = Duration::from_secs(120);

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
    rows: Vec<(String, String)>,
    since: &'a str,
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
        for (script, tool) in &self.rows {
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
                if !counted.is_some_and(|count| count.is_finite() && count >= 0.0) {
                    return Err(format!("{lead}{seconds} is no count of seconds"));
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

/// `waited` waits for the run and sends the row's signal to the started process once the file the
/// row names exists. It returns the run's status and whether it sent the signal.
///
/// # Panics
///
/// `waited` kills the started process and panics where the run passes [`LIMIT`].
fn waited(mut child: Child, tree: &Tree, row: &Object) -> (std::process::ExitStatus, bool) {
    let signal = row.get("signal").and_then(object).map(|signal| {
        let number = match signal.get("number") {
            Some(Value::Integer(number)) => number.to_string().parse::<i32>(),
            other => panic!("a signal's number is an integer: {other:?}"),
        };
        let when = tree.root.join(text_of(signal, "when"));
        (number.expect("a signal's number fits"), when)
    });
    let begun = Instant::now();
    let mut sent = false;
    loop {
        if let Some(status) = child.try_wait().expect("the run is waited for") {
            return (status, sent);
        }
        if let Some((number, when)) = &signal
            && !sent
            && when.exists()
        {
            let id = i32::try_from(child.id()).expect("a process id fits");
            // SAFETY: `kill` takes two integers. `waited` receives `child` from its caller and
            // holds it unreaped, so the number names that process.
            let done = unsafe { libc::kill(id, *number) };
            assert_eq!(done, 0, "the row's signal is sent");
            sent = true;
        }
        if begun.elapsed() > LIMIT {
            let killed = child.kill();
            let ended = child.wait();
            let id = text_of(row, "id");
            panic!("{id}: the run passed {LIMIT:?}: {killed:?}, {ended:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct Ran {
    outcome: Outcome,
    sent: bool,
    faults: Vec<String>,
}

fn stream(folder: &Path, name: &str) -> (PathBuf, File) {
    let path = folder.join(name);
    let file = File::create_new(&path).expect("a stream's file is made");
    (path, file)
}

/// `tool` starts `bash scripts/tool.sh chaos-run-scenario <arguments>` from the tree's top in a
/// process group of its own, with the stand-ins first on `PATH`.
fn tool(tree: &Tree, row: &Object, places: &Places, stand_ins: &Path) -> Ran {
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
    let (status, sent) = waited(child, tree, row);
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
/// the started process writes both streams and the exit code of `run_under`.
fn process(tree: &Tree, row: &Object, places: &Places) -> Ran {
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
    let (status, sent) = waited(child, tree, row);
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

/// `differences` builds the row's tree with the judge tools named in its ledger and the judges'
/// sources at their paths, starts the harness by `arm` and lists each difference from the row. It
/// also returns whether the row's signal was sent.
fn differences(
    document: &Document,
    row: &Object,
    arm: &Arm<'_>,
    since: &str,
) -> (Vec<String>, bool) {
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
    if let Some(signal) = row.get("signal").and_then(object) {
        let _ = tree.below(text_of(signal, "when"));
    }
    let before = snapshot(&tree.root);
    let ran = match &stand_ins {
        Some(stand_ins) => tool(&tree, row, &places, stand_ins),
        None => process(&tree, row, &places),
    };
    let owed = Owed {
        tree: &tree,
        places: &places,
        rows,
        since,
    };
    let adapt = |row: &Object, part: Part<'_>, recorded: String, gave: &[u8]| {
        owed.part(row, part, &recorded, gave)
    };
    let mut found = ran.faults;
    found.extend(ran.outcome.differs(&tree, &before, row, &adapt));
    if row.get("signal").is_some() && !ran.sent {
        found.push(String::from(
            "signal: the run ended before the row's signal was sent",
        ));
    }
    found.extend(left(arm, &places.cgroup));
    (found, ran.sent)
}

/// `replayed` runs each row by `arm`.
///
/// # Panics
///
/// `replayed` reports all differing rows in one panic. It also panics if the row count differs
/// from the file's count or the signal count differs from four.
fn replayed(arm: &Arm<'_>) {
    let (document, rows) = document(FILE);
    let since = now();
    let (mut ran, mut sent) = (0, 0);
    let mut faults = Vec::new();
    for row in document.rows() {
        assert_eq!(text_of(row, "tool"), "chaos/harness/run_scenario.py");
        let (found, signalled) = differences(&document, row, arm, &since);
        ran += 1;
        sent += usize::from(signalled);
        if !found.is_empty() {
            faults.push(format!("{}: {}", text_of(row, "id"), found.join("; ")));
        }
    }
    assert!(
        faults.is_empty(),
        "{} rows differ\n{}",
        faults.len(),
        faults.join("\n")
    );
    assert_eq!((ran, sent), (rows, 4));
}

#[test]
fn the_built_harness_gives_each_recorded_whole_run_under_a_delegated_cgroup() {
    let scope = match Scope::open() {
        Ok(scope) => scope,
        Err(why) => {
            eprintln!("the host gives no delegated cgroup: {why}");
            return;
        }
    };
    replayed(&Arm::Tool(&scope));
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
        ["signal: the run ended before the row's signal was sent"]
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
}
