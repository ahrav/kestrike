//! [`sweep`] runs the roles a host is provisioned for, profile by profile, each as a child that
//! shares the host's reservation, and keeps custody of the host when a role or the sweep fails.
//!
//! The sweep takes the reservation before it reads the custody markers and holds it until it
//! returns; each role starts with the reservation's descriptor. A role is a child this process
//! holds unreaped from its start until the sweep has read its exit, and the sweep signals a role
//! only in that state, by its process id. When `sweep` returns, it has waited for every role it
//! started.
//!
//! A role that exits 4 holds the host, and so does a role that a signal ended: the sweep writes the
//! marker `supervisor-<pid>.json` for that role, stops starting roles and returns 4. A sweep whose
//! kill role sent its kill returns 4 as well. A recorded SIGTERM or SIGINT reaches each role the
//! sweep holds unreaped once for each delivery, under the first signal's number, at the next poll
//! of the roles; the sweep then stops starting roles and returns 5 unless status 4 takes precedence.
//!
//! A role's standard output and standard error are one pipe, which a thread of the sweep reads to
//! its end while the role runs, so a role's line is whole however much the role writes. The wait
//! for a role lasts until the role has exited and its pipe has ended: a role ends at its own
//! deadlines, and its pipe ends once every process that inherited it has closed it.
//!
//! Each line the sweep composes goes out through [`answer`], so it is one line whatever a name or
//! a path in it holds. Two kinds of text are no such line. The help, fixed text of several lines,
//! and the text of a usage fault, which the option reader composes, go out through [`written`].
//! The report of an ended role is `- <label> (episode <episode>): ` and the role's output as the
//! sweep decoded it: each ill-formed sequence replaced by U+FFFD, `\r\n` and `\r` read as `\n`,
//! and the white space at both ends stripped. [`write_report`] writes that report with no
//! character escaped, several lines where the role wrote several.
//!
//! The caller supplies directories whose owners it trusts. The sweep makes the custody directory
//! with its missing parents, opens `fis.lock` and the markers in it, reads each role's environment
//! file, and reads the receipt a kill role's output names, each with the caller's authority.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::thread::{self, JoinHandle};
use std::time::SystemTime;

use super::entry::{RoleHost, cases, object, readiness_wait, written};
use super::environment::assignments;
use super::lane::seconds_of;
use super::options::{local_episode, option, seconds as seconds_given};
use super::role::{CREDITED, REJECTED, answer};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::environ::{self, Environ};
use crate::fis_controller::SystemError;
use crate::fixtures::close;
use crate::hardware_host::{
    CustodyError, Holding, POLL, RECEIPT_BYTES, Reservation, bytes_within, held_custody_strict,
    holding_custody, mark_dead_supervisor, reserve_host,
};
use crate::hardware_lane as hl;
use crate::host_stop_controller::os_error_class;
use crate::json::{self, Object, Value};
use crate::paths::pure_bytes;
use crate::process::{Environment, Interrupt, blocked, drain, exit_code, joined, mask};
use crate::python::{iterated, repr, repr_float};
use crate::text::{Text, newlines, text};
use crate::tools::fis_controller::writable_and_searchable;

const TOOL: &str = "hardware-lane sweep";
const USAGE: &str = "usage: hardware-lane sweep [options]";
const HELP: &str = "usage: hardware-lane sweep [options]\n\n\
Run the roles this host is provisioned for, profile by profile.\n\n\
Options: -h, --help; --manifest PATH; --artifacts DIR; --custody DIR;\n\
         --budget-seconds SECONDS; --cargo PROGRAM; --platform ROW\n";

/// The sweep's first line once its own checks passed.
const OPERATORS_BIND: &str = "- the bind each mappings file records, and the read ahead of it \
    (scripts/bind-holders.sh exits 0 for the volume's controller), are the operator's; this lane \
    starts and checks neither";

/// The observer operations a case may wait on, each for [`hl::OBSERVER_SECONDS`]: the readiness
/// poll that overruns its deadline, the acknowledgement, the start, the readiness and the exit.
const OBSERVER_OPERATIONS: f64 = 5.0;

/// After a case's grace, the close budget of a role with a controller covers the stop proof, the
/// controller's window, then the longer of two waits: 20 seconds for a kill, or 10 seconds to reap
/// a killed controller plus the stop proof that follows it.
const CLOSE_SECONDS: f64 = hl::STOP_SECONDS + hl::CONTROLLER_SECONDS + 20.0;

const OPTIONS: &[Opt] = &[
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    option(&["--manifest"], false, any),
    option(&["--artifacts"], false, any),
    option(&["--custody"], false, any),
    option(&["--budget-seconds"], false, |text| {
        seconds_given(text).map(drop)
    }),
    option(&["--cargo"], false, any),
    option(&["--platform"], false, any),
];

/// `budget` holds `--budget-seconds` as parsed seconds when supplied. Each other word a role
/// receives stays in the bytes its option or its default gave.
struct Options {
    manifest: OsString,
    artifacts: OsString,
    custody: OsString,
    budget: Option<f64>,
    cargo: OsString,
    platform: Option<Text>,
}

/// `top` supplies the default manifest, and `KESTRIKE_HARDWARE_PLATFORM` of `environ` the default
/// platform row.
fn read(top: &Path, arguments: &[OsString], environ: &Environ) -> Parsed<Options> {
    Reader::new(TOOL, USAGE, HELP, Prefixes::Select, OPTIONS)
        .parse(arguments)
        .map(|given| {
            let word = |name: &str, default: &str| {
                given.get(name).unwrap_or(OsStr::new(default)).to_owned()
            };
            let ambient = environ::get(environ, "KESTRIKE_HARDWARE_PLATFORM");
            Options {
                manifest: given
                    .get("--manifest")
                    .map_or_else(|| hl::manifest_path(top).into_os_string(), OsStr::to_owned),
                artifacts: word("--artifacts", "target/hardware"),
                custody: word("--custody", hl::CUSTODY_DIR),
                budget: given
                    .get("--budget-seconds")
                    .map(|text| seconds_given(&Text::from_os(text)).expect("checked seconds")),
                cargo: word("--cargo", "cargo"),
                platform: given
                    .get("--platform")
                    .or(ambient.map(OsString::as_os_str))
                    .map(Text::from_os),
            }
        })
}

/// Why a sweep ends ahead of its first role.
#[derive(Debug)]
enum Refusal {
    /// The sentence behind `rejected input: `, with exit 2.
    Rejected(Text),
    /// The whole line of a host that is reserved or holds custody, with exit 4.
    Held(Text),
}

/// One declared role: its name, its label `<profile>/<role>`, whether the host is provisioned for
/// it, the environment file its entry names, and whether it declares a kill.
struct Planned {
    name: Text,
    label: Text,
    provisioned: bool,
    environment: Option<OsString>,
    kills: bool,
}

/// One profile in the manifest's order; `eligible` holds where the manifest lets it run on the row.
struct Profile {
    name: Text,
    eligible: bool,
    roles: Vec<Planned>,
}

/// What the checks ahead of the first role settle. The reservation lasts as long as this value.
struct Admitted {
    profiles: Vec<Profile>,
    platform: Text,
    reservation: Reservation,
    episode: Text,
    observer: OsString,
    controller: Option<OsString>,
}

fn pure(path: &Path) -> PathBuf {
    PathBuf::from(OsString::from_vec(pure_bytes(path.as_os_str().as_bytes())))
}

fn sentence(error: hl::Error) -> Text {
    match error {
        hl::Error::Refused(sentence) => sentence,
        other => Text::from(other.to_string()),
    }
}

/// A failed system call as `<class>: [Errno N] <words>: '<name>'`.
fn fault(error: &io::Error, names: &[&Path]) -> Text {
    let class = error.raw_os_error().map_or("OSError", os_error_class);
    text!(class, ": ", SystemError::of(error, names).to_string())
}

/// A role's output as text: UTF-8 with each ill-formed sequence replaced by U+FFFD, and `\r\n`
/// and `\r` read as `\n`.
fn decoded(bytes: &[u8]) -> Text {
    Text::from(newlines(String::from_utf8_lossy(bytes).into_owned()))
}

fn seconds(case: &Value, member: &str) -> f64 {
    object(case)
        .get(member)
        .and_then(seconds_of)
        .expect("a checked case holds a finite deadline and grace")
}

/// The longest the cases of `role` may take: per case the wait for the readiness of every role in
/// its `after` chain, the deadline, the grace, [`CLOSE_SECONDS`] and the observer operations' lock
/// waits, plus the lock wait of the role's end event. A predecessor's readiness may come in its
/// last case, so the wait sums every case deadline and observer wait of each predecessor.
fn role_seconds(profile: &Text, roles: &Object, name: &Text, role: &Value) -> f64 {
    let observed = OBSERVER_OPERATIONS * hl::OBSERVER_SECONDS;
    let wait = readiness_wait(profile, name, roles, role);
    let own = cases(object(role)).iter().map(|case| {
        wait + seconds(case, "deadline") + seconds(case, "grace") + CLOSE_SECONDS + observed
    });
    hl::OBSERVER_SECONDS + own.sum::<f64>()
}

/// Whether `case` names `killed`: as a key of an object, an item of an array or a part of a
/// string. Every other kind gives `None`.
fn names_kill(case: &Value) -> Option<bool> {
    match case {
        Value::Object(entry) => Some(entry.get("killed").is_some()),
        Value::Array(items) => Some(
            items
                .iter()
                .any(|item| matches!(item, Value::String(item) if *item == "killed")),
        ),
        Value::String(text) => Some(text.contains(&Text::from("killed"))),
        _ => None,
    }
}

/// `sent_kill` selects the first line that `Text::to_os` converts and whose bytes start with
/// `receipt: `. If the suffix is nonempty, `sent_kill` reads the named path once, through the
/// host module's reader: without a wait for a FIFO's writer, as a regular file alone and within
/// its budget of a receipt. A path whose last component is empty or `.` names no regular file,
/// and `sent_kill` reads none for it: the reader opens a path's pure form, which drops such a
/// component, and would read the file ahead of it. One limit stands with that form: a printed
/// path longer than the kernel takes, which only its pure form shortens, is read by that form,
/// where the read of the path as printed failed and held the host. The lane prints no such
/// path. It returns
/// `false` only when the file contains valid UTF-8 JSON, its `hardware.cases` iterates, and
/// [`names_kill`] is `Some(false)` for each case. Every other output and receipt returns `true`,
/// which holds the host: a receipt the reader does not return and one past the budget among them.
fn sent_kill(output: &Text) -> bool {
    let lines = output.splitlines();
    let named = lines
        .iter()
        .filter_map(Text::to_os)
        .find_map(|line| Some(line.as_bytes().strip_prefix(b"receipt: ")?.to_vec()));
    let Some(path) = named.filter(|path| !path.is_empty()) else {
        return true;
    };
    if matches!(path.rsplit(|byte| *byte == b'/').next(), Some(b"" | b".")) {
        return true;
    }
    let Ok(Some(bytes)) = bytes_within(Path::new(OsStr::from_bytes(&path)), RECEIPT_BYTES) else {
        return true;
    };
    let Ok(Ok(receipt)) = String::from_utf8(bytes).map(|text| json::parse(&text)) else {
        return true;
    };
    let cases = match &receipt {
        Value::Object(top) => match top.get("hardware") {
            Some(Value::Object(section)) => section.get("cases"),
            _ => None,
        },
        _ => None,
    };
    cases
        .and_then(iterated)
        .is_none_or(|cases| cases.iter().any(|case| names_kill(case).unwrap_or(true)))
}

/// `run` holds the program and leading arguments used to start one role.
#[derive(Clone, Copy)]
struct Sweep<'a> {
    args: &'a Options,
    environ: &'a Environ,
    run: &'a [OsString],
    host: &'a RoleHost<'a>,
    interrupt: &'a Interrupt,
}

fn roles_of(profile: &Value) -> &Object {
    object(object(profile).get("roles").expect("checked roles"))
}

impl Sweep<'_> {
    /// The checks ahead of the first role, in order: the manifest, the platform row, each entry of
    /// `KESTRIKE_HARDWARE_ROLES` with the form of its environment file, the declared labels, the
    /// custody directory, the reservation, the custody markers, each environment file against its
    /// role, the budget, the episode's name and its observer log. `identity` gives the wall time and
    /// the process id that name a local episode.
    fn admit(&self, identity: impl FnOnce() -> (SystemTime, u32)) -> Result<Admitted, Refusal> {
        let rejected = Refusal::Rejected;
        let args = self.args;
        let manifest = Path::new(&args.manifest);
        let (document, _) = hl::read_checked(manifest, close).map_err(|error| {
            rejected(match error {
                hl::Error::System(cause) => text!(
                    "the hardware manifest ",
                    Text::from_os(&args.manifest).repr(),
                    " cannot be read: ",
                    cause.to_string()
                ),
                other => sentence(other),
            })
        })?;
        let platforms = object(document.get("platforms").expect("checked platforms"));
        let profiles = object(document.get("profiles").expect("checked profiles"));
        let row = args
            .platform
            .as_ref()
            .and_then(|name| Some((name, object(platforms.get_text(name)?))));
        let Some((platform, row)) = row else {
            let named = args.platform.as_ref();
            return Err(rejected(sentence(hl::platform_refusal(
                named,
                hl::PLATFORM_NAMED_BY,
            ))));
        };
        let mut unbound = Object::new();
        unbound.insert("cases", Value::Array(Vec::new()));
        let mut provisioned = BTreeSet::new();
        let mut files: Vec<(Text, OsString)> = Vec::new();
        let entries = environ::get(self.environ, "KESTRIKE_HARDWARE_ROLES")
            .map(|entries| Text::from_os(entries))
            .unwrap_or_default();
        for entry in entries.split() {
            let (label, path) = entry.partition(b'=');
            if let Some(path) = path.to_os().filter(|path| !path.is_empty()) {
                assignments(Path::new(&path), &unbound, &label).map_err(rejected)?;
                match files.iter_mut().find(|(known, _)| *known == label) {
                    Some(file) => file.1 = path,
                    None => files.push((label.clone(), path)),
                }
            }
            provisioned.insert(label);
        }
        let declared: Vec<(Text, &Value)> = profiles
            .iter()
            .flat_map(|(name, profile)| {
                let roles = roles_of(profile).iter();
                roles.map(move |(role, value)| (text!(name, "/", role), value))
            })
            .collect();
        let undeclared: Vec<Value> = provisioned
            .iter()
            .filter(|label| !declared.iter().any(|(known, _)| known == *label))
            .cloned()
            .map(Value::String)
            .collect();
        if !undeclared.is_empty() {
            return Err(rejected(text!(
                "KESTRIKE_HARDWARE_ROLES names undeclared roles ",
                repr(&Value::Array(undeclared))
            )));
        }
        if provisioned.is_empty() {
            return Err(rejected(Text::from(
                "KESTRIKE_HARDWARE_ROLES names no role: this host is provisioned for no hardware \
                 case",
            )));
        }
        let reservation = self.reserve()?;
        for (label, path) in &files {
            let role = declared.iter().find(|(known, _)| known == label);
            let (_, role) = role.expect("a provisioned label is declared");
            assignments(Path::new(path), object(role), label).map_err(rejected)?;
        }
        let mut needed = 0.0;
        let mut planned = Vec::new();
        for (name, profile) in profiles.iter() {
            let refusal = hl::manifest_refusal(platform, row, object(profile));
            let eligible = refusal.map_err(rejected)?.is_none();
            let roles = roles_of(profile);
            let mut longest: f64 = 0.0;
            let mut plans = Vec::new();
            for (role_name, role) in roles.iter() {
                let label = text!(name, "/", role_name);
                let provisioned = provisioned.contains(&label);
                if provisioned {
                    longest = longest.max(if eligible {
                        role_seconds(name, roles, role_name, role)
                    } else {
                        hl::OBSERVER_SECONDS
                    });
                }
                let file = files.iter().find(|(known, _)| *known == label);
                plans.push(Planned {
                    name: role_name.clone(),
                    environment: file.map(|(_, path)| path.clone()),
                    kills: object(role).get("kill").is_some(),
                    label,
                    provisioned,
                });
            }
            needed += longest;
            planned.push(Profile {
                name: name.clone(),
                eligible,
                roles: plans,
            });
        }
        if let Some(budget) = args.budget.filter(|budget| needed > *budget) {
            return Err(rejected(text!(
                "the provisioned roles need up to ",
                repr_float(needed),
                " s, past the ",
                repr_float(budget),
                " s budget"
            )));
        }
        let named = |name: &str| environ::get(self.environ, name).filter(|value| !value.is_empty());
        let episode = match (named("KESTRIKE_EPISODE"), named("GITHUB_RUN_ID")) {
            (Some(name), _) => Text::from_os(name),
            (None, Some(run)) => {
                let attempt = environ::get(self.environ, "GITHUB_RUN_ATTEMPT");
                let attempt = attempt.map_or(OsStr::new("1"), OsString::as_os_str);
                text!(run.as_os_str(), "-", attempt, "-", platform)
            }
            (None, None) => {
                let (now, pid) = identity();
                Text::from_os(&local_episode(now, pid))
            }
        };
        hl::episode_name(&episode)
            .map_err(|error| rejected(text!("KESTRIKE_EPISODE ", sentence(error))))?;
        let observer = named("KESTRIKE_HARDWARE_OBSERVER")
            .cloned()
            .unwrap_or_else(|| pure(&Path::new(&args.artifacts).join("observer")).into_os_string());
        let mut log = episode.to_os().expect("a checked episode name is ASCII");
        log.push(".jsonl");
        let log = pure(&Path::new(&observer).join(log));
        match fs::metadata(&log) {
            Ok(_) => {
                return Err(rejected(text!(
                    "episode ",
                    &episode,
                    " already has an observer log under ",
                    observer.as_os_str()
                )));
            }
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP)
                ) => {}
            Err(error) => return Err(rejected(fault(&error, &[&log]))),
        }
        Ok(Admitted {
            profiles: planned,
            platform: platform.clone(),
            reservation,
            episode,
            observer,
            controller: named("KESTRIKE_HARDWARE_CONTROLLER").cloned(),
        })
    }

    /// `reserve` makes the custody directory with its missing parents, lists it, checks that this
    /// account may write and search it, takes the host's reservation and reads the markers under
    /// it by the strict reading: a directory whose status or listing does not read behind the
    /// reservation refuses the sweep as one that is unusable, and is no directory with no
    /// marker. A reservation another process holds and a marker that still holds the host each give
    /// [`Refusal::Held`].
    fn reserve(&self) -> Result<Reservation, Refusal> {
        let rejected = Refusal::Rejected;
        let custody = Path::new(&self.args.custody);
        let unusable = |error: io::Error| {
            rejected(text!(
                "the custody directory ",
                custody,
                " is unusable: ",
                SystemError::of(&error, &[custody]).to_string()
            ))
        };
        fs::create_dir_all(custody).map_err(unusable)?;
        for entry in fs::read_dir(custody).map_err(unusable)? {
            entry.map_err(unusable)?;
        }
        if !writable_and_searchable(custody.as_os_str()) {
            return Err(rejected(text!(
                "the custody directory ",
                custody,
                " is not writable by this account, so a held group could leave no marker"
            )));
        }
        let lock = pure(&custody.join("fis.lock"));
        let reserved = reserve_host(custody).map_err(|error| rejected(fault(&error, &[&lock])))?;
        let Some(reservation) = reserved else {
            return Err(Refusal::Held(text!(
                "another sweep or FIS controller holds this host through ",
                &lock
            )));
        };
        let held =
            held_custody_strict(custody, self.host.proc_root, self.host.boot).map_err(|error| {
                match error {
                    // A directory whose status or listing does not read behind the preflight is
                    // no reading of a directory with no marker.
                    CustodyError::Listing(cause) => unusable(cause),
                    other => rejected(Text::from(other.to_string())),
                }
            })?;
        if !held.is_empty() {
            let held = Value::Array(held.into_iter().map(Value::String).collect());
            return Err(Refusal::Held(text!(
                "custody held on this host: ",
                repr(&held),
                "; contain the groups and remove their markers under ",
                custody,
                " before any role runs here"
            )));
        }
        Ok(reservation)
    }
}

/// What this process knows of a started role's exit.
enum Exit {
    /// This process holds the role unreaped.
    Running,
    Ended(ExitStatus),
    /// A wait for the role failed with this error, so the role's id may name another process.
    Unread(String),
}

/// A started role. `output` holds the thread that reads the role's pipe until the role's line is
/// written.
struct Role {
    label: Text,
    kills: bool,
    child: Child,
    output: Option<JoinHandle<io::Result<Vec<u8>>>>,
    exit: Exit,
}

impl Role {
    /// Sends `signal` to the role's process while the role is [`Exit::Running`]. The sweep is the
    /// role's one waiter, and each start refuses an ignored SIGCHLD and one set with
    /// `SA_NOCLDWAIT`.
    ///
    /// # Errors
    ///
    /// The role's id names no one process, or the kernel refuses the signal.
    fn send(&self, signal: i32) -> io::Result<()> {
        if !matches!(self.exit, Exit::Running) {
            return Ok(());
        }
        let pid = libc::pid_t::try_from(self.child.id())
            .ok()
            .filter(|pid| *pid > 0);
        let Some(pid) = pid else {
            let reason = "the role's id names no one process";
            return Err(io::Error::new(io::ErrorKind::InvalidInput, reason));
        };
        // SAFETY: `kill` takes two integers and touches no memory of the caller. `pid` is above
        // zero, so it names one process and no group. The role is `Exit::Running`, so this process
        // has not reaped the child, and `pid` names that child and no other process.
        if unsafe { libc::kill(pid, signal) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

/// `started` holds the roles of the group in hand. `forward` sets `forwarded` to the observed
/// delivery count before sending signals, so a send error leaves that count advanced.
struct Progress {
    started: Vec<Role>,
    forwarded: usize,
    worst: u8,
    killed: bool,
    /// The names of the files of the custody directory that a read of the sweep has reported
    /// as holding the host, so each is reported once.
    reported: Vec<Text>,
}

fn unnamed(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, what)
}

/// `write_report` writes the report of an ended role, `line`, as it stands, with a line feed
/// behind it, and flushes `out`: several lines where the role's output holds several, since no
/// character of the report is escaped. A report that [`Text::to_os`] cannot encode is written as
/// its [`Text::repr`].
fn write_report(out: &mut dyn Write, line: &Text) -> io::Result<()> {
    let mut bytes = match line.to_os() {
        Some(os) => os.into_vec(),
        None => line.repr().into_bytes(),
    };
    bytes.push(b'\n');
    out.write_all(&bytes)?;
    out.flush()
}

impl Sweep<'_> {
    /// The words that start `role`: `run`, then the profile, the role, the manifest, the platform
    /// row, the artifacts directory, the Cargo program, the episode, the observer directory and the
    /// custody directory, each behind its option, then the controller and the role's environment
    /// file where the sweep has one.
    fn words(
        &self,
        plan: &Admitted,
        profile: &Profile,
        role: &Planned,
    ) -> io::Result<Vec<OsString>> {
        let word = |text: &Text| {
            text.to_os()
                .ok_or_else(|| unnamed("a role's word encodes as no argument"))
        };
        let args = self.args;
        let values = [
            ("--profile", word(&profile.name)?),
            ("--role", word(&role.name)?),
            ("--manifest", args.manifest.clone()),
            ("--platform", word(&plan.platform)?),
            ("--artifacts", args.artifacts.clone()),
            ("--cargo", args.cargo.clone()),
            ("--episode", word(&plan.episode)?),
            ("--observer", plan.observer.clone()),
            ("--custody", args.custody.clone()),
        ];
        let mut words = self.run.to_vec();
        for (option, value) in values {
            words.extend([OsString::from(option), value]);
        }
        if let Some(controller) = &plan.controller {
            words.extend([OsString::from("--controller"), controller.clone()]);
        }
        if let Some(file) = &role.environment {
            words.extend([OsString::from("--environment"), file.clone()]);
        }
        Ok(words)
    }

    /// Sends each delivery the record has counted since the last call, as the first signal's
    /// number, to every started role whose exit is unread.
    fn forward(&self, progress: &mut Progress) -> io::Result<()> {
        let seen = self.interrupt.deliveries();
        let fresh = progress.forwarded..seen;
        progress.forwarded = seen;
        if let Some(signal) = self.interrupt.recorded() {
            for _ in fresh {
                progress
                    .started
                    .iter()
                    .try_for_each(|role| role.send(signal))?;
            }
        }
        Ok(())
    }

    /// Starts `role` with the reservation's descriptor and one pipe as its standard output and
    /// standard error, then forwards the signals recorded meanwhile. The thread that reads the pipe
    /// starts ahead of the role; where the start fails, the pipe's write ends close with the
    /// command and the thread ends.
    fn start(
        &self,
        plan: &Admitted,
        progress: &mut Progress,
        profile: &Profile,
        role: &Planned,
    ) -> io::Result<()> {
        let words = self.words(plan, profile, role)?;
        let (program, arguments) = words
            .split_first()
            .ok_or_else(|| unnamed("no program is named to start a role"))?;
        let (reader, writer) = io::pipe()?;
        let mut command = Command::new(program);
        command
            .args(arguments)
            .stdout(writer.try_clone()?)
            .stderr(writer);
        let output = drain(Some(reader))?;
        let child = plan
            .reservation
            .spawn_holding(command, Environment::Inherited)?;
        progress.started.push(Role {
            label: role.label.clone(),
            kills: role.kills,
            child,
            output: Some(output),
            exit: Exit::Running,
        });
        self.forward(progress)
    }

    /// Starts each provisioned role of `group` in order and reports each role as it ends. A role
    /// the host is not provisioned for, and every role once custody is held or a signal is
    /// recorded, gets its `unrun` line in place of a start.
    fn group(
        &self,
        plan: &Admitted,
        progress: &mut Progress,
        group: &[&Profile],
        out: &mut dyn Write,
    ) -> io::Result<()> {
        for profile in group {
            for role in &profile.roles {
                let stopping = self.interrupt.recorded().is_some();
                if role.provisioned && !stopping && progress.worst != hl::HELD {
                    self.start(plan, progress, profile, role)?;
                    continue;
                }
                let reason = if progress.worst == hl::HELD {
                    "custody is held or unknown"
                } else if stopping {
                    "the sweep was interrupted"
                } else {
                    "this host is not provisioned for it"
                };
                answer(out, &text!("- ", &role.label, ": unrun; ", reason))?;
            }
        }
        let mut pending: Vec<usize> = (0..progress.started.len()).collect();
        while !pending.is_empty() {
            self.forward(progress)?;
            let mut done = Vec::new();
            for &at in &pending {
                let role = &mut progress.started[at];
                match role.child.try_wait() {
                    Ok(None) => {}
                    Ok(Some(status)) => {
                        role.exit = Exit::Ended(status);
                        done.push(at);
                    }
                    Err(error) => {
                        role.exit = Exit::Unread(error.to_string());
                        return Err(error);
                    }
                }
            }
            if done.is_empty() {
                thread::sleep(POLL);
            }
            pending.retain(|at| !done.contains(at));
            for at in done {
                self.report(plan, progress, at, out)?;
            }
        }
        Ok(())
    }

    /// Writes the marker of a role whose supervisor's custody is unknown. A failed write gives a
    /// line, which `mark` writes to `out` with that write's own failure dropped.
    fn mark(&self, plan: &Admitted, role: &Role, custody: &Text, out: &mut dyn Write) {
        let unwritten = mark_dead_supervisor(
            Path::new(&self.args.custody),
            &role.label,
            role.child.id(),
            &plan.episode,
            custody,
            self.host.boot,
        );
        if let Some(line) = unwritten {
            let _ = answer(out, &line);
        }
    }

    /// Reports the ended role at `at`: its line once its pipe has ended, with the recorded signals
    /// forwarded at each poll of that wait. A role that a signal ended gets a custody line and its
    /// marker and counts as exit 4. On exit 4, `report` calls `send(SIGTERM)` on each started role
    /// until a call fails or all calls succeed.
    fn report(
        &self,
        plan: &Admitted,
        progress: &mut Progress,
        at: usize,
        out: &mut dyn Write,
    ) -> io::Result<()> {
        let reader = progress.started[at].output.take();
        let reader = reader.expect("a role is reported once");
        while !reader.is_finished() {
            self.forward(progress)?;
            thread::sleep(POLL);
        }
        let output = decoded(&joined(reader)?);
        let role = &progress.started[at];
        let episode = &plan.episode;
        let line = text!(
            "- ",
            &role.label,
            " (episode ",
            episode,
            "): ",
            output.strip()
        );
        write_report(out, &line)?;
        let Exit::Ended(status) = role.exit else {
            unreachable!("a reported role has ended")
        };
        let mut code = exit_code(status);
        if code < 0 {
            let custody = text!(
                "unknown; its supervisor died by signal ",
                -code,
                " and its case's process group may still run"
            );
            answer(out, &text!("- ", &role.label, ": custody ", &custody))?;
            self.mark(plan, role, &custody, out);
            // The marker that the sweep wrote is reported by the line above.
            let marker = text!("supervisor-", role.child.id().to_string(), ".json");
            progress.reported.push(marker);
            code = i32::from(hl::HELD);
        }
        // A role counts as held whatever its exit where a file of the custody directory
        // holds the host and names the role's process: the fence of a case whose ending
        // step unwound, as one case. The read is told apart from the file of a role that
        // still runs beside this one by the process that the file names.
        let role = &progress.started[at];
        let (label, supervisor) = (role.label.clone(), role.child.id());
        if self.left_by(progress, &label, supervisor, out)? {
            code = i32::from(hl::HELD);
        }
        let role = &progress.started[at];
        let code = u8::try_from(code).expect("an exit status is a byte");
        if code == hl::HELD {
            let term = |other: &Role| other.send(libc::SIGTERM);
            progress.started.iter().try_for_each(term)?;
        }
        progress.worst = if progress.worst == hl::HELD || code == hl::HELD {
            hl::HELD
        } else {
            progress.worst.max(code)
        };
        progress.killed = progress.killed || (role.kills && sent_kill(&output));
        Ok(())
    }

    /// Reads the custody directory behind the end of the role `label`, whose process was
    /// `supervisor`, by the judgment of the sweep's admission, and removes nothing. It writes
    /// one line for each file that holds the host and names that process as its `supervisor`,
    /// and returns whether there is one. The marker of the role's own kill is no such file:
    /// it is the hold that the role's profile declares, by which the sweep ends with 4 behind
    /// its last batch while the other roles of the profile run on. A directory that cannot be
    /// read counts as a file that holds, with its line.
    fn left_by(
        &self,
        progress: &mut Progress,
        label: &Text,
        supervisor: u32,
        out: &mut dyn Write,
    ) -> io::Result<bool> {
        let holding = match self.holding() {
            Ok(holding) => holding,
            Err(error) => {
                let line = text!(
                    "- ",
                    label,
                    ": custody unknown; the custody directory could not be read behind its end: ",
                    error.to_string()
                );
                answer(out, &line)?;
                return Ok(true);
            }
        };
        let own = crate::json::Integer::from(u64::from(supervisor));
        let mut left = false;
        for file in holding {
            let names = file.supervisor().is_some_and(|(named, _)| named == own);
            if !names || file.name.as_bytes().starts_with(b"killed-") {
                continue;
            }
            left = true;
            if !progress.reported.contains(&file.name) {
                answer(out, &text!("- ", label, ": custody ", &file.line))?;
                progress.reported.push(file.name);
            }
        }
        Ok(left)
    }

    /// The files of the custody directory that hold the host, by the judgment of the sweep's
    /// admission, with nothing removed.
    fn holding(&self) -> Result<Vec<Holding>, CustodyError> {
        let custody = Path::new(&self.args.custody);
        holding_custody(custody, self.host.proc_root, self.host.boot)
    }

    /// Reads the custody directory behind a batch of roles, each of which has ended, by the
    /// judgment of the sweep's admission, and removes nothing. Every file that holds the host
    /// is a hold of this host then: the sweep writes its line where no read reported the file
    /// before, starts no further role and ends with 4. A directory that cannot be read counts
    /// as held. A line that cannot be written changes nothing of that.
    fn held_behind(&self, progress: &mut Progress, out: &mut dyn Write) {
        match self.holding() {
            Ok(holding) => {
                for file in holding {
                    progress.worst = hl::HELD;
                    if !progress.reported.contains(&file.name) {
                        let _ = answer(out, &text!("- custody is held: ", &file.line));
                        progress.reported.push(file.name);
                    }
                }
            }
            Err(error) => {
                progress.worst = hl::HELD;
                let line = text!(
                    "- custody is unknown: the custody directory could not be read behind a \
                     batch of roles: ",
                    error.to_string()
                );
                let _ = answer(out, &line);
            }
        }
    }

    /// `failed` keeps custody when the start or the report of a role in `group` failed with
    /// `error`. It attempts to send SIGTERM to every started role and waits for each role that is
    /// still `Exit::Running`. For each role with an exit status and an unread pipe, it attempts to
    /// write the role's output line; it ignores errors writing those lines. It marks roles that
    /// ended by signal and roles whose wait failed. `failed` treats a role as held if it ended by
    /// signal, exited with code 4, or returned a wait error. If any role is held, the sweep
    /// attempts the line that names them and returns 4. Otherwise it writes the refusal and
    /// returns 2.
    ///
    /// # Errors
    ///
    /// `failed` returns an I/O error if writing the refusal line fails.
    fn failed(
        &self,
        plan: &Admitted,
        progress: &mut Progress,
        group: &[&Profile],
        error: &io::Error,
        out: &mut dyn Write,
    ) -> io::Result<u8> {
        for role in &progress.started {
            let _ = role.send(libc::SIGTERM);
        }
        let reason = text!(
            "profile ",
            Text::join(", ", group.iter().map(|profile| &profile.name)),
            " failed while its roles started or reported (",
            SystemError::of(error, &[]).to_string(),
            "); its ",
            progress.started.len(),
            " started roles were stopped and collected"
        );
        let mut held = Vec::new();
        // The markers that the sweep writes here are reported by the line that names the
        // roles with which custody stays.
        let mut marked = Vec::new();
        for role in &mut progress.started {
            let held_as =
                |custody: Text| Value::String(text!(&role.label, " (custody ", custody, ")"));
            if matches!(role.exit, Exit::Running) {
                role.exit = match role.child.wait() {
                    Ok(status) => Exit::Ended(status),
                    Err(error) => Exit::Unread(error.to_string()),
                };
            }
            let status = match &role.exit {
                Exit::Ended(status) => *status,
                Exit::Unread(error) => {
                    let custody = text!("unknown; its supervisor's exit was not read: ", error);
                    self.mark(plan, role, &custody, out);
                    let marker = text!("supervisor-", role.child.id().to_string(), ".json");
                    marked.push(marker);
                    held.push(held_as(custody));
                    continue;
                }
                Exit::Running => unreachable!("each started role was waited for"),
            };
            if let Some(reader) = role.output.take() {
                let output = decoded(&joined(reader).unwrap_or_default());
                let episode = &plan.episode;
                let line = text!(
                    "- ",
                    &role.label,
                    " (episode ",
                    episode,
                    "): ",
                    output.strip()
                );
                let _ = write_report(out, &line);
            }
            let code = exit_code(status);
            if code < 0 {
                let custody = text!("unknown; its supervisor died by signal ", -code);
                self.mark(plan, role, &custody, out);
                let marker = text!("supervisor-", role.child.id().to_string(), ".json");
                marked.push(marker);
                held.push(held_as(custody));
            } else if code == i32::from(hl::HELD) {
                held.push(held_as(Text::from("held")));
            }
        }
        progress.reported.append(&mut marked);
        if held.is_empty() {
            answer(out, &text!("rejected input: ", reason))?;
            return Ok(REJECTED);
        }
        let line = text!(
            "- ",
            reason,
            "; custody stays with ",
            repr(&Value::Array(held)),
            "; contain the groups before releasing their memory"
        );
        let _ = answer(out, &line);
        Ok(hl::HELD)
    }

    /// Runs the profiles of `plan` group by group. Consecutive profiles the manifest keeps off the
    /// row are one group, and every other profile is a group of its own. A group error returns
    /// `self.failed`'s result. Behind every group, the last among them and one that failed, the
    /// sweep reads the custody directory ([`Sweep::held_behind`]). After all groups complete, the
    /// sweep returns 4 when custody is held
    /// or a kill was sent, else 5 when a signal is recorded, else the largest exit of its roles.
    /// A 4 that the sweep read once, from a role or from the custody directory, stays its
    /// result: no later line that cannot be written and no later group turns it into another
    /// number or into an error.
    fn swept(&self, plan: &Admitted, out: &mut dyn Write) -> io::Result<u8> {
        let mut progress = Progress {
            started: Vec::new(),
            forwarded: 0,
            worst: CREDITED,
            killed: false,
            reported: Vec::new(),
        };
        let ended = self.groups(plan, &mut progress, out);
        if progress.worst == hl::HELD {
            return Ok(hl::HELD);
        }
        ended
    }

    /// The groups of [`Sweep::swept`], with what they read of custody left in `progress`.
    fn groups(
        &self,
        plan: &Admitted,
        progress: &mut Progress,
        out: &mut dyn Write,
    ) -> io::Result<u8> {
        answer(out, &Text::from(OPERATORS_BIND))?;
        let mut groups: Vec<Vec<&Profile>> = Vec::new();
        for profile in &plan.profiles {
            match groups.last_mut() {
                Some(group)
                    if !profile.eligible && group.last().is_some_and(|last| !last.eligible) =>
                {
                    group.push(profile);
                }
                _ => groups.push(vec![profile]),
            }
        }
        for group in &groups {
            progress.started.clear();
            if let Err(error) = self.group(plan, progress, group, out) {
                let failed = self.failed(plan, progress, group, &error, out);
                if matches!(failed, Ok(hl::HELD)) {
                    progress.worst = hl::HELD;
                }
                self.held_behind(progress, out);
                return failed;
            }
            self.held_behind(progress, out);
        }
        if progress.killed {
            let line = "- the killed owner's host awaits the deployment owner's containment";
            answer(out, &Text::from(line))?;
        }
        let line = "- a profile credits only through `judge` over every role's receipt; a sweep \
                    credits none";
        answer(out, &Text::from(line))?;
        Ok(if progress.worst == hl::HELD || progress.killed {
            hl::HELD
        } else if self.interrupt.recorded().is_some() {
            hl::INTERRUPTED
        } else {
            progress.worst
        })
    }

    /// Admits the sweep, calls `record` once the checks have passed and ahead of the first role,
    /// and runs the roles. A refused check returns `hl::HELD` after writing the held line, or
    /// `REJECTED` after writing the rejection reason prefixed with `rejected input: `. A `record`
    /// error takes the rejection path. A failed write returns an I/O error.
    fn conduct(
        &self,
        identity: impl FnOnce() -> (SystemTime, u32),
        record: impl FnOnce() -> io::Result<()>,
        out: &mut dyn Write,
    ) -> io::Result<u8> {
        let refusal = match self.admit(identity) {
            Ok(plan) => match record() {
                Ok(()) => return self.swept(&plan, out),
                Err(error) => Refusal::Rejected(text!(
                    "the signal handlers are not installed: ",
                    error.to_string()
                )),
            },
            Err(refusal) => refusal,
        };
        match refusal {
            Refusal::Rejected(reason) => {
                answer(out, &text!("rejected input: ", reason))?;
                Ok(REJECTED)
            }
            Refusal::Held(line) => {
                answer(out, &line)?;
                Ok(hl::HELD)
            }
        }
    }
}

/// `record_signals` makes SIGTERM and SIGINT record into `interrupt`, whatever disposition each
/// had, then unblocks the two in the calling thread. The calling thread blocks the two while the
/// handlers register. Unblocking lets the calling thread handle a pending SIGTERM or SIGINT. A
/// process-directed signal can reach another unblocked thread during registration.
///
/// # Errors
///
/// A handler fails to register or the signal mask fails to change.
pub(super) fn record_signals(interrupt: &'static Interrupt) -> io::Result<()> {
    let registered = blocked(|| {
        [libc::SIGTERM, libc::SIGINT]
            .into_iter()
            .try_for_each(|signal| {
                // SAFETY: the action calls `Interrupt::record` alone, a compare-exchange and a
                // bounded increment of two atomics, which take no lock and allocate nothing,
                // so the action is async-signal-safe.
                let action = move || interrupt.record(signal);
                unsafe { signal_hook::low_level::register(signal, action) }.map(drop)
            })
    })?;
    registered?;
    // SAFETY: zero bytes are a valid `sigset_t`, which `sigemptyset` initializes; `sigaddset`
    // adds a valid signal number to that initialized set, and neither call fails on these
    // arguments.
    let handled = unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
        set
    };
    mask(libc::SIG_UNBLOCK, &handled)
}

/// Pass the words after `sweep`. Help returns 0 on `out`; usage faults return 2 on `err`. `top`
/// supplies the default manifest. `run` is the program and the leading words that start one
/// role; `sweep` appends the role's options to them. The process's environment names the
/// provisioned roles, the episode, the observer directory and the controller, and each role
/// inherits it. A refused check writes its line to `out` and returns 2, or 4 for a host that is
/// reserved or holds custody. Past the checks SIGTERM and SIGINT record into a signal record of
/// the sweep's own for the life of the process. A group error returns the result of that group's
/// custody step. After all groups complete, `sweep` returns 4 when custody is held or unknown or
/// a kill was sent, else 5 when a signal was recorded, else the largest exit of the roles.
///
/// `sweep` starts roles from the calling thread. The caller keeps descriptors 0, 1 and 2 open and
/// inheritable, keeps SIGCHLD at its default action or a handler with `SA_NOCLDWAIT` clear, and
/// leaves every wait for a child of this process to `sweep` while it runs.
///
/// # Errors
///
/// Returns a failed write or flush of either output stream, except for a write inside one group's
/// starts and reports, which ends the sweep with that group's roles stopped and collected.
pub fn sweep(
    top: &Path,
    arguments: &[OsString],
    run: &[OsString],
    host: &RoleHost<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> io::Result<u8> {
    let environ: Environ = std::env::vars_os().collect();
    let args = match read(top, arguments, &environ) {
        Parsed::Run(args) => args,
        Parsed::Help(help) => return written(out, help.as_bytes(), CREDITED),
        Parsed::Refused { code, text } => return written(err, text.as_bytes(), code),
    };
    let interrupt: &'static Interrupt = Box::leak(Box::new(Interrupt::new()));
    let sweep = Sweep {
        args: &args,
        environ: &environ,
        run,
        host,
        interrupt,
    };
    sweep.conduct(
        || (SystemTime::now(), std::process::id()),
        || record_signals(interrupt),
        out,
    )
}

#[cfg(test)]
#[path = "sweep_tests.rs"]
pub(super) mod tests;
