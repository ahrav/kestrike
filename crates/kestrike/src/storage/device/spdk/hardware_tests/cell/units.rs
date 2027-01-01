//! A cycle's owner runs as a transient systemd service.

use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::time::Duration;

use super::exercise::{
    DISK, OWNED, ending, entered, last_start, opening, ordinals, record_name, started,
};
use super::inputs::{Base, Launch, Reader};
use super::measure::{clock_us, inside};
use super::owner::{FORM, Opened};
use super::rules::Opening;
use super::state;
use super::subcommands::{Started, lane};
use super::tools::{Clock, Watched, stopped, threaded, until};

pub(crate) const POLL: Duration = Duration::from_millis(50);
pub(crate) const OWNER_CASE: &str = "storage::device::spdk::hardware_tests::cell::commands::owner";
/// `system_tool` searches only this path for the systemd tools.
pub(crate) const TOOL_PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin";
const ENDED: [(&str, &str); 2] = [("inactive", "dead"), ("failed", "failed")];
/// The state columns of a unit whose processes the service manager holds as running.
const RUNNING: [&str; 3] = ["active", "reloading", STOPPING];
/// The state column of a unit whose stop the service manager has under way.
const STOPPING: &str = "deactivating";
/// The state of a unit that the listing shows ended while the service manager still holds a control group for it.
const GIVEN_UP: &str = "failed with a process left in its control group";
/// The time a listing behind a stop's limit has to show whether a unit whose stop request failed still runs.
const WITNESS: Duration = Duration::from_secs(5);
const LOADS: [&str; 7] = [
    "loaded",
    "not-found",
    "bad-setting",
    "error",
    "masked",
    "merged",
    "stub",
];
const KINDS: [&str; 11] = [
    "service",
    "socket",
    "target",
    "device",
    "mount",
    "automount",
    "swap",
    "timer",
    "path",
    "slice",
    "scope",
];
const CHILD_POLL: Duration = Duration::from_millis(5);
pub(crate) const LISTING_BYTES: usize = 1 << 20;
/// `systemctl stop` returns 5 when systemd reports the unit as not loaded.
const NOT_LOADED: i32 = 5;

/// `Live` preserves the systemd state column for each unit that `live_units` classifies as live. When `named` is
/// false, `unit` holds the row's columns joined by single spaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Live {
    pub(crate) unit: String,
    pub(crate) state: Option<String>,
    pub(crate) named: bool,
}

impl Live {
    pub(crate) fn may_be(&self, unit: &str) -> bool {
        !self.named || self.unit == unit
    }

    /// A unit in an ended state whose control group the service manager still holds. The manager keeps the group
    /// of a unit whose stop it gave up at the stop timeout for as long as a process of the group runs, so this
    /// unit is not ended: every reader of a listing takes it for a unit that may run.
    pub(crate) fn given_up(unit: String) -> Self {
        Self {
            unit,
            state: Some(GIVEN_UP.to_owned()),
            named: true,
        }
    }

    pub(crate) fn gave_up(&self) -> bool {
        self.named && self.state.as_deref() == Some(GIVEN_UP)
    }

    /// Whether the row names a unit in a state of `RUNNING`. A queued job's row, a row that names no unit and a
    /// unit the manager gave up are none.
    pub(crate) fn runs(&self) -> bool {
        let running = |state: &str| RUNNING.contains(&state);
        self.named && self.state.as_deref().is_some_and(running)
    }

    /// Whether the row names a unit whose stop the manager has under way: a stop was asked of it and its
    /// processes have not ended.
    pub(crate) fn stopping(&self) -> bool {
        self.named && self.state.as_deref() == Some(STOPPING)
    }
}

impl std::fmt::Display for Live {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (&self.state, self.named) {
            (_, false) => write!(f, "a row that names no unit ({})", self.unit),
            (Some(state), true) => write!(f, "{} in state {state}", self.unit),
            (None, true) => write!(f, "{} with no state column", self.unit),
        }
    }
}

pub(crate) fn named(live: &[Live]) -> String {
    let named: Vec<String> = live.iter().map(Live::to_string).collect();
    named.join(", ")
}

/// `Absent` means `systemctl stop` returned 5 (unit not loaded).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stopped {
    Ended,
    Absent,
}

pub(crate) trait Units {
    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String>;

    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, String>;

    /// Whether [`Units::stop`] ends a unit by a kill, as the units of an ordered kill do. Every other `stop` asks
    /// the service manager to stop the unit, and the manager sends the unit's processes its stop signal.
    fn kills(&self) -> bool {
        false
    }

    /// `launched_over` returns `Ok(())` when it reads the unit's environment within `limit_us` and [`stated_over`]
    /// accepts it for `state`. It returns the reason when the read fails or [`stated_over`] refuses.
    fn launched_over(&mut self, unit: &str, state: (u64, u64), limit_us: u64)
    -> Result<(), String>;

    /// Whether the unit's own setting for the final kill reads as [`cased_words`] launches it, `SendSIGKILL=no`.
    /// `false` says that the setting reads otherwise or was not read.
    fn unkilled(&mut self, _unit: &str, _limit_us: u64) -> bool {
        false
    }
}

/// `Runner` submits the cycle owner's transient service and supplies the deadline for its open record.
pub(crate) trait Runner: Units {
    fn run(&mut self, words: &[String]) -> Result<(), Unlaunched>;

    /// `deadline` returns an absolute time in microseconds on the caller's clock for the open-record wait.
    fn deadline(&self) -> Result<u64, String>;

    /// `shows` returns whether the unit's environment is the one a start of `state`, `ordinal` and `launch`
    /// submitted, as [`own_unit`] reads it.
    fn shows(
        &mut self,
        unit: &str,
        state: &Path,
        ordinal: u64,
        launch: Option<&Launch>,
    ) -> Result<bool, String>;
}

pub(crate) fn prefix(base: &Base) -> String {
    format!("{}-{}-", base.run, base.cycle)
}

pub(crate) fn unit_name(base: &Base, ordinal: u64) -> String {
    format!("{}{ordinal}", prefix(base))
}

pub(crate) fn ready_name(ordinal: u64) -> String {
    record_name("ready", ordinal)
}

pub(crate) fn ready_record(base: &Base, ordinal: u64, workload_sha256: &str) -> String {
    let launch = base.launch.as_ref().map(|launch| launch.id.as_str());
    format!("{}\n", ready_value(base, ordinal, workload_sha256, launch))
}

pub(crate) fn pending_ready_record(base: &Base, ordinal: u64, workload_sha256: &str) -> String {
    let launch = base.launch.as_ref().map(|launch| launch.id.as_str());
    super::exercise::pending(ready_value(base, ordinal, workload_sha256, launch))
}

/// The ready record's value. It holds the member `launch` where the writer belongs to a launch.
fn ready_value(
    base: &Base,
    ordinal: u64,
    workload_sha256: &str,
    launch: Option<&str>,
) -> serde_json::Value {
    let mut value = serde_json::json!({
        "form": FORM,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": ordinal,
        "workload_sha256": workload_sha256,
    });
    if let Some(launch) = launch {
        value["launch"] = launch.into();
    }
    value
}

/// `ready_digest` returns the workload digest of the confirmed ready record for `ordinal`, and `Ok(None)` where the
/// record is missing or holds the pending text of this run, cycle and ordinal.
pub(crate) fn ready_digest(
    dir: &Path,
    ordinal: u64,
    base: &Base,
) -> Result<Option<String>, String> {
    let read = ready_state(dir, ordinal, base)?;
    Ok(read.and_then(|(digest, confirmed)| confirmed.then_some(digest)))
}

pub(crate) fn loaded_another(ordinal: u64) -> String {
    let name = Reader::name("WORKLOAD");
    format!("{name}: the owner of start {ordinal} loaded another workload")
}

/// `digest_formed` reports whether `text` spells a SHA-256 as the cell's records and launch data do: 64 lowercase
/// hexadecimal digits.
pub(crate) fn digest_formed(text: &str) -> bool {
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    text.len() == 64 && text.bytes().all(hex)
}

pub(crate) fn ready_state(
    dir: &Path,
    ordinal: u64,
    base: &Base,
) -> Result<Option<(String, bool)>, String> {
    let name = ready_name(ordinal);
    let unread = |error: std::io::Error| format!("{name}: {:?}", error.kind());
    let Some(text) = state::read(dir, &name).map_err(unread)? else {
        return Ok(None);
    };
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|_| format!("{name} is no record"))?;
    let digest = value["workload_sha256"].as_str().unwrap_or("");
    let formed = digest_formed(digest);
    // A record's launch is the well-formed identifier it states, or none where it has no such member.
    let launch = match value.get("launch") {
        None => Some(None),
        Some(stated) => (stated.as_str()).filter(|id| Launch::formed(id)).map(Some),
    };
    let stated = launch.filter(|_| formed).map(|launch| {
        let ready = ready_value(base, ordinal, digest, launch);
        (
            format!("{ready}\n"),
            super::exercise::pending(ready),
            launch,
        )
    });
    let (confirmed, launch) = match stated {
        Some((line, _, launch)) if line == text => (true, launch),
        Some((_, pending, launch)) if pending == text => (false, launch),
        _ => {
            return Err(format!(
                "{name} is no ready record of this run, cycle and ordinal"
            ));
        }
    };
    match &base.launch {
        Some(own) if launch != Some(own.id.as_str()) => {
            Err(format!("{name} is no ready record of this launch"))
        }
        _ => Ok(Some((digest.to_owned(), confirmed))),
    }
}

fn cycle_unit<'n>(name: &'n str, prefix: &str) -> Option<&'n str> {
    let unit = name.strip_suffix(".service")?;
    let ordinal = unit.strip_prefix(prefix)?;
    let canonical = ordinal
        .parse::<u64>()
        .is_ok_and(|number| number > 0 && number.to_string() == ordinal);
    canonical.then_some(unit)
}

fn kinded(column: &str) -> bool {
    let named = column.rsplit_once('.');
    named.is_some_and(|(name, kind)| !name.is_empty() && KINDS.contains(&kind))
}

fn unnamed(columns: &[&str]) -> Live {
    Live {
        unit: columns.join(" "),
        state: None,
        named: false,
    }
}

pub(crate) fn live_units(listing: &str, prefix: &str) -> Vec<Live> {
    let live = |line: &str| {
        let columns: Vec<&str> = line.split_whitespace().collect();
        let first = columns.first()?;
        if !kinded(first) {
            return Some(unnamed(&columns));
        }
        let unit = cycle_unit(first, prefix)?;
        (!row_ended(&columns)).then(|| Live {
            unit: unit.to_owned(),
            state: columns.get(2).map(|state| (*state).to_owned()),
            named: true,
        })
    };
    listing.lines().filter_map(live).collect()
}

fn row_ended(columns: &[&str]) -> bool {
    let (load, state, sub) = (columns.get(1), columns.get(2), columns.get(3));
    load.is_some_and(|load| LOADS.contains(load))
        && (state.zip(sub)).is_some_and(|(state, sub)| ENDED.contains(&(*state, *sub)))
}

/// Each unit of the cycle that `listing` shows in a state of `ENDED`, which [`live_units`] leaves out.
pub(crate) fn ended_units(listing: &str, prefix: &str) -> Vec<String> {
    let ended = |line: &str| {
        let columns: Vec<&str> = line.split_whitespace().collect();
        let unit = cycle_unit(columns.first()?, prefix)?;
        row_ended(&columns).then(|| unit.to_owned())
    };
    listing.lines().filter_map(ended).collect()
}

/// A unit with a queued job counts as live whatever its state, since a queued start job can still launch the
/// owner; `stop` on that unit cancels the job. A nonblank row in which neither of the first two columns has the
/// form `name.kind` with a kind of `KINDS` becomes a `Live` whose `named` is false.
pub(crate) fn queued_units(jobs: &str, prefix: &str) -> Vec<Live> {
    let queued = |line: &str| {
        let columns: Vec<&str> = line.split_whitespace().collect();
        columns.first()?;
        if !columns.iter().take(2).any(|column| kinded(column)) {
            return Some(unnamed(&columns));
        }
        let (at, unit) = (0..2).find_map(|at| Some((at, cycle_unit(columns.get(at)?, prefix)?)))?;
        Some(Live {
            unit: unit.to_owned(),
            state: Some(format!("{} job", columns[at + 1..].join(" "))),
            named: true,
        })
    };
    jobs.lines().filter_map(queued).collect()
}

/// `census` reads the cycle's jobs ahead of its units: a unit whose queued start job completes between the two
/// readings shows in the unit listing if it remains live.
pub(crate) fn census(
    prefix: &str,
    listed: impl FnMut(&str, &[String]) -> Result<String, String>,
) -> Result<Vec<Live>, String> {
    census_with(prefix, listed, |_| Ok(false))
}

/// [`census`], and beside its units each unit that the units' listing shows in an ended state and `grouped`
/// reports as still holding a control group, as [`Live::given_up`]. Without this read a unit whose stop the
/// manager gave up, with a process left, reads as ended.
///
/// # Errors
///
/// `census_with` returns the first error of `listed` or of `grouped`.
pub(crate) fn census_with(
    prefix: &str,
    mut listed: impl FnMut(&str, &[String]) -> Result<String, String>,
    mut grouped: impl FnMut(&str) -> Result<bool, String>,
) -> Result<Vec<Live>, String> {
    let jobs = listed("systemctl list-jobs", &jobs_words(prefix))?;
    let units = listed("systemctl list-units", &list_words(prefix))?;
    let mut live = live_units(&units, prefix);
    for unit in ended_units(&units, prefix) {
        if grouped(&unit)? {
            live.push(Live::given_up(unit));
        }
    }
    for job in queued_units(&jobs, prefix) {
        let merged = job.named && live.iter().any(|unit| unit.named && unit.unit == job.unit);
        if !live.contains(&job) && !merged {
            live.push(job);
        }
    }
    Ok(live)
}

pub(crate) fn list_words(prefix: &str) -> Vec<String> {
    let words = [
        "list-units",
        "--all",
        "--plain",
        "--no-legend",
        "--full",
        "--type=service",
        "--",
    ];
    let mut words: Vec<String> = words.map(str::to_owned).to_vec();
    words.push(format!("{prefix}*"));
    words
}

pub(crate) fn jobs_words(prefix: &str) -> Vec<String> {
    let words = ["list-jobs", "--plain", "--no-legend", "--full", "--"];
    let mut words: Vec<String> = words.map(str::to_owned).to_vec();
    words.push(format!("{prefix}*"));
    words
}

pub(crate) fn show_words(unit: &str) -> Vec<String> {
    shown_words(unit, "Environment")
}

pub(crate) fn shown_words(unit: &str, property: &str) -> Vec<String> {
    let words = ["show", &format!("--property={property}"), "--value", "--"];
    let mut words: Vec<String> = words.map(str::to_owned).to_vec();
    words.push(format!("{unit}.service"));
    words
}

/// `own_unit` requires exactly one `KESTRIKE_CELL_STATE=` entry and one `KESTRIKE_CELL_ORDINAL=` entry. Their
/// values must match the UTF-8 path `state` and the decimal string for `ordinal`, respectively. For a start with a
/// launch it also requires exactly one entry of each of the launch's two variables, [`Launch::passed`], with the
/// launch's values, so a unit that another launch submitted under the same path and ordinal is no unit of this
/// start. For a start with no launch it requires that the environment holds neither variable.
pub(crate) fn own_unit(
    environment: &str,
    state: &Path,
    ordinal: u64,
    launch: Option<&Launch>,
) -> bool {
    let Some(entries) = entries(environment) else {
        return false;
    };
    let held = |name: &str| -> Vec<&[u8]> {
        let values = (entries.iter()).filter_map(|entry| entry.strip_prefix(name.as_bytes()));
        values.collect()
    };
    let one = |name: &str, value: &str| held(name) == [value.as_bytes()];
    let stated = (state.to_str()).is_some_and(|state| one("KESTRIKE_CELL_STATE=", state));
    let launched = match launch {
        Some(launch) => {
            (launch.passed().iter()).all(|(name, value)| one(&format!("{name}="), value))
        }
        None => ["LAUNCH", "STATE_ID"]
            .iter()
            .all(|name| held(&format!("{}=", Reader::name(name))).is_empty()),
    };
    stated && one("KESTRIKE_CELL_ORDINAL=", &ordinal.to_string()) && launched
}

/// `stated_over` returns `Ok(())` when `environment` holds exactly one `KESTRIKE_CELL_STATE_ID` entry whose value
/// is `<device>:<inode>`.
///
/// # Errors
///
/// `stated_over` returns the reason: an unclosed quote, no entry, more than one entry, or another value.
pub(crate) fn stated_over(environment: &str, (device, inode): (u64, u64)) -> Result<(), String> {
    let name = Reader::name("STATE_ID");
    let unread =
        "its environment holds a quote that never closes or an escape systemctl does not write";
    let entries = entries(environment).ok_or(unread)?;
    let assigned = format!("{name}=");
    let stated: Vec<&[u8]> = (entries.iter())
        .filter_map(|entry| entry.strip_prefix(assigned.as_bytes()))
        .collect();
    match stated.as_slice() {
        [] => Err(format!("it states no {name}")),
        [one] if *one == format!("{device}:{inode}").as_bytes() => Ok(()),
        [one] => {
            let one = String::from_utf8_lossy(one);
            Err(format!("its {name} names another state directory, {one:?}"))
        }
        several => Err(format!("it states {name} {} times", several.len())),
    }
}

fn entries(environment: &str) -> Option<Vec<Vec<u8>>> {
    let (mut entries, mut entry, mut begun, mut quoted) = (Vec::new(), Vec::new(), false, false);
    let mut bytes = environment.bytes();
    while let Some(next) = bytes.next() {
        match next {
            b'"' => (quoted, begun) = (!quoted, true),
            b'\\' if quoted => entry.push(escaped(&mut bytes)?),
            b' ' | b'\t' | b'\n' | b'\r' if !quoted => {
                if std::mem::take(&mut begun) {
                    entries.push(std::mem::take(&mut entry));
                }
            }
            other => {
                entry.push(other);
                begun = true;
            }
        }
    }
    if begun {
        entries.push(entry);
    }
    (!quoted).then_some(entries)
}

/// `escaped` decodes the bytes after a backslash inside double quotes as `systemctl show` writes them: `\\`, `\"`,
/// `` \` `` and `\$` for those bytes; `a`, `b`, `t`, `n`, `v`, `f` and `r` for bytes 7 through 13 respectively; and
/// three octal digits for a byte below 7, from 14 through 31, or at or above 127. It returns `None` for each other
/// input.
fn escaped(bytes: &mut std::str::Bytes<'_>) -> Option<u8> {
    let first = bytes.next()?;
    let lettered = [7, 8, b'\t', b'\n', 11, 12, b'\r'];
    match first {
        b'\\' | b'"' | b'`' | b'$' => Some(first),
        b'a' | b'b' | b't' | b'n' | b'v' | b'f' | b'r' => {
            let at = b"abtnvfr".iter().position(|letter| *letter == first)?;
            Some(lettered[at])
        }
        b'0'..=b'3' => {
            let mut digit = || bytes.next().filter(|digit| (b'0'..=b'7').contains(digit));
            let (second, third) = (digit()?, digit()?);
            let byte = (first - b'0') << 6 | (second - b'0') << 3 | (third - b'0');
            let shown = (byte < b' ' && !lettered.contains(&byte)) || byte >= 127;
            shown.then_some(byte)
        }
        _ => None,
    }
}

pub(crate) fn stop_words(unit: &str) -> Vec<String> {
    vec![
        "stop".to_owned(),
        "--".to_owned(),
        format!("{unit}.service"),
    ]
}

pub(crate) fn stop_timeout_ms(limit_s: u64) -> u64 {
    limit_s.saturating_mul(500)
}

#[cfg(test)]
pub(crate) fn run_words(
    unit: &str,
    limit_s: u64,
    env: &[(String, String)],
    executable: &str,
) -> Vec<String> {
    cased_words(
        unit,
        limit_s,
        (env, &[]),
        executable,
        (OWNER_CASE, Started::Case),
    )
    .expect("a case's process launches every case")
}

/// `TimeoutStopSec` is how long the service manager waits for the unit's processes to end behind the stop signal,
/// and `NotifyAccess=main` makes it accept the owner's requests to extend that wait. `SendSIGKILL=no` is the
/// unit's word against a kill where that wait runs out, so that an owner that the stop signal did not end is left
/// running. A drop-in of the host can set it otherwise, and a stop reads it back ([`Units::unkilled`]).
pub(crate) fn cased_words(
    unit: &str,
    limit_s: u64,
    (env, unset): (&[(String, String)], &[String]),
    executable: &str,
    (case, started): (&str, Started),
) -> Result<Vec<String>, String> {
    let lane = lane(case, started)?;
    let mut words = vec![
        format!("--unit={unit}"),
        "--collect".to_owned(),
        "--quiet".to_owned(),
        "--property=LimitMEMLOCK=infinity".to_owned(),
        format!("--property=TimeoutStopSec={}ms", stop_timeout_ms(limit_s)),
        "--property=NotifyAccess=main".to_owned(),
        "--property=SendSIGKILL=no".to_owned(),
    ];
    words.extend(
        env.iter()
            .map(|(name, value)| format!("--setenv={name}={value}")),
    );
    let unset = unset.iter();
    words.extend(unset.map(|name| format!("--property=UnsetEnvironment={name}")));
    words.push(executable.to_owned());
    words.extend(lane);
    Ok(words)
}

/// Pass these arguments after the test executable to run only the ignored test named exactly `case`.
pub(crate) fn libtest_lane(case: &str) -> Vec<String> {
    let lane = [
        "--exact",
        case,
        "--test-threads=1",
        "--ignored",
        "--nocapture",
    ];
    lane.map(str::to_owned).to_vec()
}

/// `system_tool` searches only `TOOL_PATH` for `program`.
pub(crate) fn system_tool(program: &str) -> Result<Command, String> {
    let path = (TOOL_PATH.split(':'))
        .map(|directory| Path::new(directory).join(program))
        .find(|path| {
            std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.mode() & 0o111 != 0)
        })
        .ok_or_else(|| format!("{program}: no executable along {TOOL_PATH}"))?;
    let mut command = Command::new(path);
    command.env_clear().env("PATH", TOOL_PATH);
    command.stderr(super::said::child_error());
    Ok(command)
}

/// `ran` tracks the pipe's end apart from the child's exit, because a descendant can hold the pipe open after the child exits.
pub(crate) struct Listing {
    chunks: Receiver<std::io::Result<Vec<u8>>>,
    pub(crate) text: Vec<u8>,
    over: bool,
    pub(crate) ended: bool,
}

impl Listing {
    pub(crate) fn over(mut pipe: impl Read + Send + 'static) -> std::io::Result<Self> {
        let (handed, chunks) = mpsc::sync_channel(4);
        threaded(Box::new(move || {
            loop {
                let mut block = vec![0u8; 65536];
                let chunk = match pipe.read(&mut block) {
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    read => read.map(|read| {
                        block.truncate(read);
                        block
                    }),
                };
                let last = chunk.as_ref().map_or(true, Vec::is_empty);
                if handed.send(chunk).is_err() || last {
                    break;
                }
            }
        }))?;
        Ok(Self {
            chunks,
            text: Vec::new(),
            over: false,
            ended: false,
        })
    }

    pub(crate) fn read(&mut self, most: Duration) -> std::io::Result<()> {
        if self.ended {
            return Ok(());
        }
        let mut handed = self.chunks.recv_timeout(most);
        loop {
            match handed {
                Ok(Ok(chunk)) if chunk.is_empty() => self.ended = true,
                Ok(Ok(chunk)) if self.text.len() + chunk.len() > LISTING_BYTES => {
                    (self.over, self.ended) = (true, true);
                    return Err(std::io::ErrorKind::FileTooLarge.into());
                }
                Ok(Ok(chunk)) => self.text.extend_from_slice(&chunk),
                Ok(Err(error)) => {
                    self.ended = true;
                    return Err(error);
                }
                Err(RecvTimeoutError::Timeout) => return Ok(()),
                Err(RecvTimeoutError::Disconnected) => {
                    self.ended = true;
                    return Err(std::io::ErrorKind::BrokenPipe.into());
                }
            }
            if self.ended {
                return Ok(());
            }
            handed = self.chunks.try_recv().map_err(|empty| match empty {
                TryRecvError::Empty => RecvTimeoutError::Timeout,
                TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
            });
        }
    }
}

/// One reading of a child's wait against its limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Waited {
    Running,
    Exited(ExitStatus),
    /// The child had exited when observed at or after the limit.
    Late,
    /// The child was still running when observed at or after the limit.
    Unfinished,
    /// The wait failed, so the child's PID may name another process.
    Failed(std::io::ErrorKind),
}

pub(crate) fn waited(observed: std::io::Result<Option<ExitStatus>>, timely: bool) -> Waited {
    match (observed, timely) {
        (Err(error), _) => Waited::Failed(error.kind()),
        (Ok(Some(status)), true) => Waited::Exited(status),
        (Ok(Some(_)), false) => Waited::Late,
        (Ok(None), true) => Waited::Running,
        (Ok(None), false) => Waited::Unfinished,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ran {
    Unstarted(String),
    Unknown(String),
}

impl From<Ran> for String {
    fn from(ran: Ran) -> Self {
        match ran {
            Ran::Unstarted(why) | Ran::Unknown(why) => why,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unlaunched {
    Unstarted(String),
    Refused(ExitStatus),
    Unknown(String),
}

impl std::fmt::Display for Unlaunched {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unstarted(why) | Self::Unknown(why) => f.write_str(why),
            Self::Refused(status) => write!(f, "systemd-run: {status}"),
        }
    }
}

pub(crate) fn launched(ran: Result<(ExitStatus, String), Ran>) -> Result<(), Unlaunched> {
    match ran {
        Ok((status, _)) if status.success() => Ok(()),
        Ok((status, _)) => Err(Unlaunched::Refused(status)),
        Err(Ran::Unstarted(why)) => Err(Unlaunched::Unstarted(why)),
        Err(Ran::Unknown(why)) => Err(Unlaunched::Unknown(why)),
    }
}

pub(crate) fn reaped(
    child: &mut dyn Watched,
    name: &str,
    (clock, limit_us): Clock<'_>,
    between: &mut dyn FnMut() -> std::io::Result<()>,
) -> Result<ExitStatus, Ran> {
    loop {
        if let Err(error) = between() {
            let unread = format!("{name}: {:?}", error.kind());
            return Err(Ran::Unknown(stopped(unread, child)));
        }
        let observed = child.try_wait();
        match waited(observed, inside(clock(), limit_us)) {
            Waited::Running => std::thread::sleep(CHILD_POLL),
            Waited::Exited(status) => return Ok(status),
            Waited::Late => {
                return Err(Ran::Unknown(format!("{name}: ended at or past the limit")));
            }
            Waited::Unfinished => {
                let late = format!("{name}: unfinished at the limit");
                return Err(Ran::Unknown(stopped(late, child)));
            }
            Waited::Failed(kind) => {
                return Err(Ran::Unknown(format!("{name}: its wait: {kind:?}")));
            }
        }
    }
}

pub(crate) fn closed(
    listing: &mut Listing,
    name: &str,
    (clock, limit_us): Clock<'_>,
) -> Result<(), Ran> {
    while !listing.ended {
        let most = CHILD_POLL.min(until(clock(), limit_us));
        let read = listing.read(most);
        if !inside(clock(), limit_us) {
            let late = match listing.ended && read.is_ok() {
                true => "its output ended at or past the limit",
                false => "its output stayed open at the limit",
            };
            return Err(Ran::Unknown(format!("{name}: {late}")));
        }
        read.map_err(|error| Ran::Unknown(format!("{name}: {:?}", error.kind())))?;
    }
    Ok(())
}

pub(crate) fn over_budget(name: &str, ran: Ran) -> Ran {
    let budget = format!("{name}: past {LISTING_BYTES} bytes of output");
    let ending = String::from(ran);
    Ran::Unknown(match ending.split_once("; ") {
        Some((_, left)) => format!("{budget}; {left}"),
        None => budget,
    })
}

#[cfg(test)]
thread_local! {
    /// `ran` takes and calls the calling thread's hook under the `spawn_quiet` guard, before its second `clock()` call.
    pub(crate) static SPAWN_GUARDED: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
}

/// Acquiring the `spawn_quiet` guard can take `ran` past `limit_us`, so `ran` rechecks `clock()` before `spawn`.
/// `ran` holds the `spawn_quiet` guard during the second `clock()` call, so `clock` must complete while `ran` holds
/// the guard.
pub(crate) fn ran(
    name: &str,
    mut command: Command,
    listing: bool,
    (clock, limit_us): Clock<'_>,
) -> Result<(ExitStatus, String), Ran> {
    let unstarted = || Ran::Unstarted(format!("{name}: the limit passed ahead of its start"));
    if !inside(clock(), limit_us) {
        return Err(unstarted());
    }
    let failed = |error: std::io::Error| format!("{name}: {:?}", error.kind());
    let unknown = Ran::Unknown;
    let out = if listing {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    let mut quiet = super::binding::spawn_quiet();
    #[cfg(test)]
    if let Some(guarded) = SPAWN_GUARDED.take() {
        guarded();
    }
    if !inside(clock(), limit_us) {
        return Err(unstarted());
    }
    let spawned = super::binding::spawned(&mut quiet, command.stdin(Stdio::null()).stdout(out));
    drop(quiet);
    let mut child = spawned.map_err(|error| Ran::Unstarted(failed(error)))?;
    let mut listing = match child.stdout.take().map(Listing::over).transpose() {
        Ok(listing) => listing,
        Err(error) => return Err(unknown(stopped(failed(error), &mut child))),
    };
    let mut between = || {
        let read = |listing: &mut Listing| listing.read(Duration::ZERO);
        listing.as_mut().map_or(Ok(()), read)
    };
    let reaped = reaped(&mut child, name, (clock, limit_us), &mut between);
    let Some(mut listing) = listing else {
        return Ok((reaped?, String::new()));
    };
    let over = |over: bool, ran: Ran| if over { over_budget(name, ran) } else { ran };
    let status = reaped.map_err(|ran| over(listing.over, ran))?;
    let closed = closed(&mut listing, name, (clock, limit_us));
    closed.map_err(|ran| over(listing.over, ran))?;
    let text = listing.text;
    let text = String::from_utf8(text).map_err(|_| unknown(format!("{name}: output not UTF-8")))?;
    Ok((status, text))
}

/// `systemctl stop` exits 5 for a unit systemd reports not loaded, which `stop_status` reads as `Absent`.
pub(crate) fn stop_status(unit: &str, status: ExitStatus) -> Result<Stopped, String> {
    match status {
        status if status.success() => Ok(Stopped::Ended),
        status if status.code() == Some(NOT_LOADED) => Ok(Stopped::Absent),
        status => Err(format!("systemctl stop {unit}: {status}")),
    }
}

/// `Systemd` runs `systemctl` and `systemd-run`.
pub(crate) struct Systemd {
    limit_s: u64,
}

impl Systemd {
    pub(crate) fn new(limit_s: u64) -> Self {
        Self { limit_s }
    }

    pub(crate) fn ran(
        &self,
        program: &str,
        words: &[String],
        stated: (bool, u64),
    ) -> Result<(ExitStatus, String), String> {
        self.ran_by(program, words, stated, &mut clock_us)
    }

    /// The first `clock` reading starts the `self.limit_s` window.
    pub(crate) fn ran_by(
        &self,
        program: &str,
        words: &[String],
        (listing, enclosing_us): (bool, u64),
        clock: &mut dyn FnMut() -> Option<u64>,
    ) -> Result<(ExitStatus, String), String> {
        let limit_us = self.deadline_at(clock())?.min(enclosing_us);
        if !inside(clock(), limit_us) {
            return Err(format!("{program}: the limit passed ahead of its start"));
        }
        let mut command = system_tool(program)?;
        command.args(words);
        ran(program, command, listing, (clock, limit_us)).map_err(String::from)
    }

    fn deadline_at(&self, now: Option<u64>) -> Result<u64, String> {
        (now.zip(self.limit_s.checked_mul(1_000_000)))
            .and_then(|(now, window)| now.checked_add(window))
            .ok_or_else(|| "the clock".to_owned())
    }
}

impl Runner for Systemd {
    fn deadline(&self) -> Result<u64, String> {
        self.deadline_at(clock_us())
    }

    fn run(&mut self, words: &[String]) -> Result<(), Unlaunched> {
        let limit_us = self.deadline().map_err(Unlaunched::Unstarted)?;
        let mut command = system_tool("systemd-run").map_err(Unlaunched::Unstarted)?;
        command.args(words);
        launched(ran(
            "systemd-run",
            command,
            false,
            (&mut clock_us, limit_us),
        ))
    }

    fn shows(
        &mut self,
        unit: &str,
        state: &Path,
        ordinal: u64,
        launch: Option<&Launch>,
    ) -> Result<bool, String> {
        match self.ran("systemctl", &show_words(unit), (true, u64::MAX))? {
            (status, text) if status.success() => Ok(own_unit(&text, state, ordinal, launch)),
            (status, _) => Err(format!("systemctl show {unit}: {status}")),
        }
    }
}

impl Units for Systemd {
    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        let listed =
            |name: &str, words: &[String]| match self.ran("systemctl", words, (true, limit_us))? {
                (status, text) if status.success() => Ok(text),
                (status, _) => Err(format!("{name}: {status}")),
            };
        // The manager lets go of an ended unit's control group once the group holds no process.
        let grouped = |unit: &str| {
            let words = shown_words(unit, "ControlGroup");
            match self.ran("systemctl", &words, (true, limit_us))? {
                (status, text) if status.success() => Ok(!text.trim().is_empty()),
                (status, _) => Err(format!("systemctl show {unit}: {status}")),
            }
        };
        census_with(prefix, listed, grouped)
    }

    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, String> {
        let ran = self.ran("systemctl", &stop_words(unit), (false, limit_us));
        let (status, _) = ran.map_err(|error| format!("systemctl stop {unit}: {error}"))?;
        stop_status(unit, status)
    }

    fn launched_over(
        &mut self,
        unit: &str,
        state: (u64, u64),
        limit_us: u64,
    ) -> Result<(), String> {
        match self.ran("systemctl", &show_words(unit), (true, limit_us))? {
            (status, text) if status.success() => stated_over(&text, state),
            (status, _) => Err(format!("systemctl show {unit}: {status}")),
        }
    }

    fn unkilled(&mut self, unit: &str, limit_us: u64) -> bool {
        let words = shown_words(unit, "SendSIGKILL");
        let shown = self.ran("systemctl", &words, (true, limit_us));
        shown.is_ok_and(|(status, text)| status.success() && text.trim() == "no")
    }
}

/// `awaited` polls for start `ordinal`'s open record while its unit may run. Each poll reads the records or the
/// units' listing and then the clock. Between polls it sleeps for the smaller of `POLL` and the time left to
/// `limit_us`, and it starts the next poll only if the post-sleep clock reading is below `limit_us`.
///
/// # Errors
///
/// `awaited` returns a record or listing error before it reads the clock. It returns "the open record did not
/// stand inside the limit" where a reading is at or past `limit_us` or the clock cannot be read.
pub(crate) fn awaited(
    at: (&Path, &Base, u64),
    workload_sha256: &str,
    units: &mut dyn Units,
    clock: Clock<'_>,
) -> Result<Option<(Opening, String)>, String> {
    awaited_by(at, workload_sha256, units, clock, &mut std::thread::sleep)
}

pub(crate) fn awaited_by(
    (dir, base, ordinal): (&Path, &Base, u64),
    workload_sha256: &str,
    units: &mut dyn Units,
    (clock, limit_us): Clock<'_>,
    pause: &mut dyn FnMut(Duration),
) -> Result<Option<(Opening, String)>, String> {
    let unit = unit_name(base, ordinal);
    let ready = || match ready_digest(dir, ordinal, base)? {
        Some(loaded) if loaded != workload_sha256 => Err(loaded_another(ordinal)),
        loaded => Ok(loaded.is_some()),
    };
    let late = || "the open record did not stand inside the limit".to_owned();
    loop {
        let found = if ready()? {
            Some(opening(dir, ordinal, base)?)
        } else if (units.active(&prefix(base), limit_us)?.iter()).any(|live| live.may_be(&unit)) {
            None
        } else {
            let ended = opening(dir, ordinal, base)?;
            let confirmed = ready()?;
            if let Some((open, _)) = &ended
                && open.open != Opened::Refused
                && !confirmed
            {
                return Err(format!(
                    "the owner of start {ordinal} ended and left no ready record behind its open"
                ));
            }
            Some(ended)
        };
        let Some(now) = clock().filter(|&now| now < limit_us) else {
            return Err(late());
        };
        if let Some(found) = found {
            return Ok(found);
        }
        pause(POLL.min(Duration::from_micros(limit_us - now)));
        if !clock().is_some_and(|now| now < limit_us) {
            return Err(late());
        }
    }
}

/// `ended` sends a stop request to each listed unit that [`Units::launched_over`] accepts for `state`, the device
/// and inode of the state directory whose lifecycle lock the caller holds. It polls until the listing holds none
/// of those units, and between two listings it sleeps for the smaller of `POLL` and the time left to `limit_us`.
/// `limit_us` bounds this wait alone, not the command that calls it. `ended` records the unit name and reason
/// when [`Units::launched_over`] returns `Err`.
///
/// After each listing, `ended` keeps a recorded unit and its reason if a row of that listing names the unit or
/// names no unit ([`Live::may_be`]). `ended` applies the same rule to each name whose stop request returned
/// [`Stopped::Ended`].
///
/// `ended` returns `Ok(true)` when a stop request of the call returned [`Stopped::Ended`] and `Ok(false)` when none
/// did.
///
/// # Errors
///
/// `ended` returns an error if [`Units::active`] or [`Units::stop`] fails, or if a row names no unit of the cycle.
/// `ended` also returns an error if the clock reading after a listing is missing or at least `limit_us`.
/// Each error names each recorded unit that the last listing may still show, with its reason.
///
/// A unit that the listing shows as [`Live::given_up`] gets no stop request, which the manager would answer at once
/// with no signal: `ended` records it with the words of `GAVE_UP`, so the call ends in an error that names it.
/// Units whose stop is a kill ([`Units::kills`]) take such a unit as any other listed unit.
///
/// An error names, in the words of [`outlasted`], a unit whose owner `ended` asked to stop where three readings
/// stand together: the unit's own setting keeps the manager from the final kill ([`Units::unkilled`]), the
/// clock reads at or past `limit_us`, and a listing that `ended` takes behind that reading, within `WITNESS` of
/// it, names the unit in a state in which it runs ([`Live::runs`]). Behind a stop request that returned its error
/// that listing has to name the unit as one whose stop is under way ([`Live::stopping`]), since an error does not
/// say whether its request was sent. An unread clock, a listing that fails and a row of a queued job show none of
/// this, and the error then says nothing of the owner's end or of signals. Units whose stop is a kill
/// ([`Units::kills`]) get no such words, and `ended` takes no such listing for them.
///
/// An error names, in the words of [`unobserved`], each unit whose stop request `ended` saw accepted and whose
/// end no listing has shown, where a listing of the loop fails or another unit's stop request fails. Where the
/// listing behind the limit fails, the error names so each unit that `ended` took that listing for.
///
/// `ended` asks a unit whose stop request returned [`Stopped::Ended`] once for as long as the listing names it;
/// a unit whose request returned [`Stopped::Absent`] and that a later listing names is asked again. `ended`
/// itself signals no process of a unit. A stop request is [`Units::stop`]'s: under [`Systemd`] it is a
/// `systemctl` client, which is ended where it outlasts its limit.
pub(crate) fn ended(
    base: &Base,
    state: (u64, u64),
    units: &mut dyn Units,
    clock: Clock<'_>,
) -> Result<bool, String> {
    ended_by(base, state, units, clock, &mut std::thread::sleep)
}

/// The words of a stop whose limit passed while the owner of `unit` still ran behind the stop request, where the
/// unit's own setting keeps the service manager from the final kill and the stop's units send none
/// ([`Units::kills`]).
pub(crate) fn outlasted(unit: &str) -> String {
    format!("the owner of the unit {unit} did not end inside the limit and was sent no kill")
}

/// The words for a unit whose stop request a stop saw accepted and whose end no listing showed it.
pub(crate) fn unobserved(unit: &str) -> String {
    format!("the unit {unit} was asked to stop and its end was not observed")
}

/// Why a stop leaves a unit that is [`Live::given_up`].
pub(crate) const GAVE_UP: &str =
    "the service manager gave its stop up and a process of the unit still runs";

/// The listing of the cycle's units behind a stop's limit. `behind` reads the clock, and where it reads at or past
/// `limit_us` it takes one listing, which has `WITNESS` from that reading. A listing whose own limit is the stop's
/// ends inside that limit or fails, so it shows no unit behind the limit.
///
/// `behind` returns `None` where the clock is unread or reads inside `limit_us`, and the listing's error where
/// the listing fails.
fn behind(
    units: &mut dyn Units,
    base: &Base,
    (clock, limit_us): Clock<'_>,
) -> Option<Result<Vec<Live>, String>> {
    let now = clock().filter(|&now| now >= limit_us)?;
    let witness = u64::try_from(WITNESS.as_micros()).unwrap_or(u64::MAX);
    let limit_us = now.saturating_add(witness);
    Some(units.active(&prefix(base), limit_us))
}

/// What `listed`, a listing of [`behind`], shows of `unit`, which a stop asked to stop. `taken` is whether the
/// manager took the stop request; a request that returned its error is not taken. `witnessed` returns the words of
/// [`outlasted`] where `unkilled` holds and the row is of a unit that runs ([`Live::runs`]) behind a request that
/// was taken, or of a unit whose stop is under way ([`Live::stopping`]) behind one that was not. It returns the
/// words of `GAVE_UP` where the manager gave the unit up, and nothing where no such row names the unit. A request
/// that was never sent leaves its unit in no stop, and a queued job is no unit's row.
fn witnessed(listed: &[Live], unit: &str, (taken, unkilled): (bool, bool)) -> Option<String> {
    let row = listed.iter().find(|live| live.named && live.unit == unit)?;
    let outlasting = match taken {
        true => row.runs(),
        false => row.stopping(),
    };
    match (row.gave_up(), outlasting && unkilled) {
        (true, _) => Some(format!("the unit {unit}: {GAVE_UP}")),
        (false, true) => Some(outlasted(unit)),
        (false, false) => None,
    }
}

pub(crate) fn ended_by(
    base: &Base,
    state: (u64, u64),
    units: &mut dyn Units,
    (clock, limit_us): Clock<'_>,
    pause: &mut dyn FnMut(Duration),
) -> Result<bool, String> {
    let (mut ended_now, mut asked) = (false, Vec::new());
    let mut left: Vec<(String, String)> = Vec::new();
    // The units whose own setting, as this call read it, keeps the manager from the final kill.
    let mut unkilled: Vec<String> = Vec::new();
    let spared = !units.kills();
    let named = |left: &[(String, String)]| {
        let kept = left
            .iter()
            .map(|(unit, why)| format!("stop left the unit {unit} running: {why}"));
        kept.collect::<Vec<String>>()
    };
    let beside = |why: String, left: &[(String, String)]| {
        let all: Vec<String> = std::iter::once(why).chain(named(left)).collect();
        all.join("; ")
    };
    let unseen = |why: Vec<String>, asked: &[String]| {
        let asked = asked.iter().map(|unit| unobserved(unit));
        why.into_iter()
            .chain(asked)
            .collect::<Vec<String>>()
            .join("; ")
    };
    loop {
        let listed = units
            .active(&prefix(base), limit_us)
            .map_err(|error| beside(unseen(vec![error], &asked), &left))?;
        let shown = |unit: &String| listed.iter().any(|live| live.may_be(unit));
        left.retain(|(unit, _)| shown(unit));
        asked.retain(shown);
        for live in listed.iter().filter(|live| spared && live.gave_up()) {
            if !left.iter().any(|(unit, _)| *unit == live.unit) {
                left.push((live.unit.clone(), GAVE_UP.to_owned()));
            }
        }
        let kept = |live: &Live| live.named && left.iter().any(|(unit, _)| *unit == live.unit);
        let live: Vec<Live> = listed.into_iter().filter(|live| !kept(live)).collect();
        let Some(now) = clock().filter(|&now| now < limit_us) else {
            let late = match live.is_empty() {
                true => "the cycle's units were listed at or past the limit",
                false => "a unit of the cycle stayed active past the limit",
            };
            // The listing above was taken ahead of this reading, so it shows no unit behind the limit.
            let pending =
                |live: &&Live| asked.contains(&live.unit) && unkilled.contains(&live.unit);
            let pending: Vec<&Live> = live.iter().filter(pending).collect();
            let listed = match pending.is_empty() {
                true => None,
                false => behind(units, base, (&mut *clock, limit_us)),
            };
            let seen: Vec<String> = match listed {
                None => Vec::new(),
                Some(Ok(listed)) => pending
                    .iter()
                    .filter_map(|live| witnessed(&listed, &live.unit, (true, true)))
                    .collect(),
                Some(Err(_)) => pending.iter().map(|live| unobserved(&live.unit)).collect(),
            };
            let late: Vec<String> = std::iter::once(late.to_owned()).chain(seen).collect();
            return Err(beside(late.join("; "), &left));
        };
        if live.is_empty() {
            return match left.is_empty() {
                true => Ok(ended_now),
                false => Err(named(&left).join("; ")),
            };
        }
        let mut refused = Vec::new();
        for live in live {
            if !live.named {
                refused.push(format!(
                    "the units' listing holds a row that names no unit of the cycle: {}",
                    live.unit
                ));
                continue;
            }
            if asked.contains(&live.unit) {
                continue;
            }
            if let Err(why) = units.launched_over(&live.unit, state, limit_us) {
                left.push((live.unit, why));
                continue;
            }
            let final_kill_off = spared && units.unkilled(&live.unit, limit_us);
            if final_kill_off && !unkilled.contains(&live.unit) {
                unkilled.push(live.unit.clone());
            }
            match units.stop(&live.unit, limit_us) {
                Ok(Stopped::Ended) => {
                    ended_now = true;
                    asked.push(live.unit);
                }
                Ok(Stopped::Absent) => {}
                Err(error) => {
                    let listed = match spared {
                        true => behind(units, base, (&mut *clock, limit_us)),
                        false => None,
                    };
                    let of = (false, final_kill_off);
                    let seen = listed
                        .and_then(Result::ok)
                        .and_then(|listed| witnessed(&listed, &live.unit, of));
                    refused.push(match seen {
                        Some(seen) => format!("{error}; {seen}"),
                        None => error,
                    });
                }
            }
        }
        if !refused.is_empty() {
            return Err(beside(unseen(refused, &asked), &left));
        }
        pause(POLL.min(Duration::from_micros(limit_us - now)));
    }
}

fn unread(error: std::io::Error) -> String {
    format!("the state directory: {:?}", error.kind())
}

/// `none_above` refuses an entry above the last start `last` at the name of a record that only an owner of a
/// start writes: the open, end, tenure, took and ready records, a gated owner's endings, instant, loaded, successor,
/// returned and gated records and its record of its last status, the pending, fence, overwrite, readback and
/// late records of its recording disk, and the fixture owner's hold record. Such an entry is of a tenure that
/// this history holds no start of.
///
/// # Errors
///
/// `none_above` names the first such entry it finds, and returns the failure of a kind's listing.
pub(crate) fn none_above(dir: &Path, last: u64) -> Result<(), String> {
    for kind in ["tenure"].into_iter().chain(OWNED) {
        let found = ordinals(dir, kind).map_err(unread)?;
        if let Some(&above) = found.iter().find(|&&ordinal| ordinal > last) {
            let name = record_name(kind, above);
            return Err(format!("{name} stands above the last start {last}"));
        }
    }
    Ok(())
}

pub(crate) fn beside_refused(last: u64) -> String {
    let (end, open) = (record_name("end", last), record_name("open", last));
    format!("a clean end record, {end}, stands beside a refused open, {open}")
}

/// A gated command's rule over the status that [`stop_exit`] read off the start history, and over whether the stop itself
/// ended a unit.
#[cfg(test)]
pub(crate) type StopRule = fn(&Base, i32, bool) -> Result<i32, String>;

#[cfg(test)]
thread_local! {
    /// It holds nothing unless a gated command gave its own rule to the stop that it runs on this thread.
    pub(crate) static STOP_RULE: std::cell::Cell<Option<StopRule>> =
        const { std::cell::Cell::new(None) };
}

pub(crate) fn stop_exit(dir: &Path, base: &Base, ended_now: bool) -> Result<i32, String> {
    let exit = stop_exit_by(dir, base, ended_now, &mut opening)?;
    #[cfg(test)]
    if let Some(rule) = STOP_RULE.get() {
        return rule(base, exit, ended_now);
    }
    Ok(exit)
}

pub(crate) type Opens<'o> =
    &'o mut dyn FnMut(&Path, u64, &Base) -> Result<Option<(Opening, String)>, String>;

pub(crate) type Tenures<'t> = &'t mut dyn FnMut(&Path, u64, &Base) -> Result<bool, String>;

pub(crate) fn stop_exit_by(
    dir: &Path,
    base: &Base,
    ended_now: bool,
    opening: Opens<'_>,
) -> Result<i32, String> {
    stop_exit_with(dir, base, ended_now, (opening, &mut entered))
}

pub(crate) fn stop_exit_with(
    dir: &Path,
    base: &Base,
    ended_now: bool,
    (opening, tenure): (Opens<'_>, Tenures<'_>),
) -> Result<i32, String> {
    let (source, mut read, opens) = (opening, Vec::new(), ordinals(dir, "open").map_err(unread)?);
    let mut opening = |dir: &Path, ordinal: u64, base: &Base| {
        if let Some((_, open)) = read.iter().find(|(seen, _)| *seen == ordinal) {
            return Ok::<Option<(Opening, String)>, String>(Clone::clone(open));
        }
        let open = source(dir, ordinal, base)?;
        read.push((ordinal, open.clone()));
        Ok(open)
    };
    let last = last_start(dir).map_err(unread)?;
    none_above(dir, last)?;
    for ordinal in ordinals(dir, "tenure").map_err(unread)? {
        started(dir, ordinal, base)?;
        if !tenure(dir, ordinal, base)? {
            let name = record_name("tenure", ordinal);
            return Err(name + " was listed and its read found no record");
        }
    }
    let mut opened = false;
    for kind in ["ready", "hold"].into_iter().chain(DISK) {
        for ordinal in ordinals(dir, kind).map_err(unread)? {
            if opening(dir, ordinal, base)?.is_none() {
                let name = record_name(kind, ordinal);
                return Err(format!("{name} stands with no open record of its start"));
            }
            opened = true;
        }
    }
    if last > 0 {
        started(dir, last, base)?;
        if let Some((status, true)) = ending(dir, last, base)? {
            let (open, _) = opening(dir, last, base)?.ok_or_else(|| {
                let (end, open) = (record_name("end", last), record_name("open", last));
                format!("a clean end record, {end}, stands with no open record {open}")
            })?;
            if open.open == Opened::Refused {
                return Err(beside_refused(last));
            }
            return Ok(i32::from(status != 0));
        }
    }
    if ended_now {
        return Ok(1);
    }
    for ordinal in opens {
        if opening(dir, ordinal, base)?.is_none() {
            return Err(record_name("open", ordinal) + " was listed and its read found no record");
        }
        opened = true;
    }
    Ok(i32::from(opened))
}
