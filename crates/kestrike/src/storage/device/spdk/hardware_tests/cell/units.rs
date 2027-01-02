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
/// The words behind the state of a unit that one `show` reads as ended with a control group and with no job.
const HELD: &str = " with a control group and no job";
/// The time that the one listing behind a stop's limit has from the clock reading that showed the limit passed.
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

    /// A unit that one `show` read in the ended state `active`, with a control group and with no job
    /// ([`ended_as`]). Every reader of a listing takes it for a unit that may run.
    pub(crate) fn given_up(unit: String, active: &str) -> Self {
        Self {
            unit,
            state: Some(format!("{active}{HELD}")),
            named: true,
        }
    }

    pub(crate) fn gave_up(&self) -> bool {
        let held = |state: &str| state.ends_with(HELD);
        self.named && self.state.as_deref().is_some_and(held)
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

    /// One request that the unit ends: a stop request to the service manager, or the units' own act where
    /// [`Units::kills`].
    ///
    /// # Errors
    ///
    /// `stop` returns [`Ran::Unstarted`] where it sent no request and [`Ran::Unknown`] where the request
    /// returned an error, which does not say whether the service manager took it.
    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, Ran>;

    /// Whether [`Units::stop`] ends a unit by a kill, as the units of an ordered kill do. Every other `stop` asks
    /// the service manager to stop the unit.
    fn kills(&self) -> bool {
        false
    }

    /// `launched_over` reads the unit's environment and its `SendSIGKILL` in one query within `limit_us`. It
    /// returns `Ok` when [`stated_over`] accepts the environment for `state`, with the word of the setting as
    /// read, or `None` where the setting did not read.
    ///
    /// # Errors
    ///
    /// It returns the reason when the read fails or [`stated_over`] refuses.
    fn launched_over(
        &mut self,
        unit: &str,
        state: (u64, u64),
        limit_us: u64,
    ) -> Result<Option<String>, String>;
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

    /// The service manager's version in the manager's own words, which [`kept`] reads.
    fn version(&mut self) -> Result<String, String>;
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
/// readings shows in the unit listing if it remains live. Of each unit that the units' listing shows in an
/// ended state it then reads one `show` ([`state_words`]) and lists the unit as [`ended_as`] reads that `show`.
/// `listed` runs one `systemctl` with the given words, which the first value names, and returns its output.
///
/// # Errors
///
/// `census` returns the first error of `listed` or of [`ended_as`].
pub(crate) fn census(
    prefix: &str,
    mut listed: impl FnMut(&str, &[String]) -> Result<String, String>,
) -> Result<Vec<Live>, String> {
    let jobs = listed("systemctl list-jobs", &jobs_words(prefix))?;
    let units = listed("systemctl list-units", &list_words(prefix))?;
    let mut live = live_units(&units, prefix);
    for unit in ended_units(&units, prefix) {
        let shown = listed(&format!("systemctl show {unit}"), &state_words(&unit))?;
        live.extend(ended_as(&unit, &shown)?);
    }
    for job in queued_units(&jobs, prefix) {
        let merged = job.named && live.iter().any(|unit| unit.named && unit.unit == job.unit);
        if !live.contains(&job) && !merged {
            live.push(job);
        }
    }
    Ok(live)
}

/// The value of the one line `name=` among `shown`, the lines of a `systemctl show` without `--value`.
fn property<'s>(shown: &'s str, name: &str) -> Option<&'s str> {
    let value = |line: &'s str| line.strip_prefix(name)?.strip_prefix('=');
    let mut values = shown.lines().filter_map(value);
    let first = values.next()?;
    values.next().is_none().then_some(first)
}

/// What `shown` says of `unit`, which the units' listing showed in an ended state. `shown` is one `show` of the
/// unit's `ActiveState`, `SubState`, `ControlGroup` and `Job`, so the four are of one moment. A unit in a state
/// of `ENDED` with no job is ended where it has no control group and is [`Live::given_up`] where it has one.
/// With a job, or in another state, it is a unit that may run, listed with what was read.
///
/// # Errors
///
/// `ended_as` names the first of the four properties that `shown` does not state in one line.
fn ended_as(unit: &str, shown: &str) -> Result<Option<Live>, String> {
    let read = |name: &str| {
        let unread = || format!("systemctl show {unit}: no one line of {name}");
        property(shown, name).ok_or_else(unread)
    };
    let (active, sub) = (read("ActiveState")?, read("SubState")?);
    let (group, job) = (read("ControlGroup")?, read("Job")?);
    let listed = |state: String| Live {
        unit: unit.to_owned(),
        state: Some(state),
        named: true,
    };
    Ok(match (ENDED.contains(&(active, sub)), job, group) {
        (false, _, _) => Some(listed(active.to_owned())),
        (true, "", "") => None,
        (true, "", _) => Some(Live::given_up(unit.to_owned(), active)),
        (true, job, _) => Some(listed(format!("{active} with the job {job}"))),
    })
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

/// The words of a `show` that prints each of `properties` of the unit as one line `Name=value`.
fn read_words(unit: &str, properties: &[&str]) -> Vec<String> {
    let mut words = vec!["show".to_owned()];
    words.extend(properties.iter().map(|name| format!("--property={name}")));
    words.extend(["--".to_owned(), format!("{unit}.service")]);
    words
}

/// The words of the one `show` that reads a unit's state, its control group and its job at one moment.
fn state_words(unit: &str) -> Vec<String> {
    read_words(unit, &["ActiveState", "SubState", "ControlGroup", "Job"])
}

/// The words of the one `show` that proves a unit's launch and reads its setting for the final kill.
fn launch_words(unit: &str) -> Vec<String> {
    read_words(unit, &["Environment", "SendSIGKILL"])
}

/// What `shown`, one `show` of a unit's `Environment` and `SendSIGKILL`, says of the unit's launch: `Ok` where
/// [`stated_over`] accepts the environment for `state`, with the word of `SendSIGKILL`, or `None` where `shown`
/// states that setting in no one line. A setting that did not come refuses no unit.
///
/// # Errors
///
/// `launch_shown` returns the reason of [`stated_over`]. An environment that `shown` states in no one line
/// reads as an empty one.
pub(crate) fn launch_shown(shown: &str, state: (u64, u64)) -> Result<Option<String>, String> {
    stated_over(property(shown, "Environment").unwrap_or(""), state)?;
    Ok(property(shown, "SendSIGKILL").map(str::to_owned))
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
/// unit's word against a kill where that wait runs out. A drop-in of the host can set it otherwise, and a stop
/// reads it back ([`Units::launched_over`]).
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
        stated: (bool, u64),
        clock: &mut dyn FnMut() -> Option<u64>,
    ) -> Result<(ExitStatus, String), String> {
        self.tried_by(program, words, stated, clock)
            .map_err(String::from)
    }

    /// [`Systemd::ran_by`] with the two kinds of its errors apart: [`Ran::Unstarted`] where it started no
    /// `program`.
    fn tried_by(
        &self,
        program: &str,
        words: &[String],
        (listing, enclosing_us): (bool, u64),
        clock: &mut dyn FnMut() -> Option<u64>,
    ) -> Result<(ExitStatus, String), Ran> {
        let limit_us = self.deadline_at(clock()).map_err(Ran::Unstarted)?;
        let limit_us = limit_us.min(enclosing_us);
        if !inside(clock(), limit_us) {
            let late = format!("{program}: the limit passed ahead of its start");
            return Err(Ran::Unstarted(late));
        }
        let mut command = system_tool(program).map_err(Ran::Unstarted)?;
        command.args(words);
        ran(program, command, listing, (clock, limit_us))
    }

    /// One `systemctl` under `limit_us`, as [`Systemctl`] has it.
    fn systemctl(
        &self,
        limit_us: u64,
    ) -> impl FnMut(&[String], bool) -> Result<(ExitStatus, String), Ran> + '_ {
        move |words, listing| self.tried_by("systemctl", words, (listing, limit_us), &mut clock_us)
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

    fn version(&mut self) -> Result<String, String> {
        let words = ["show", "--property=Version", "--value"].map(str::to_owned);
        let mut systemctl = self.systemctl(u64::MAX);
        printed("systemctl show", systemctl(&words, true))
    }
}

/// The first systemd that keeps a unit whose stop it gave up listed, with its control group, for as long as a
/// process of the group is left. The cell reads a process that a stop left by that listing alone.
pub(crate) const KEEPS: u64 = 250;

/// Whether a start may launch a unit under the service manager whose `Version` `read` is.
///
/// # Errors
///
/// `kept` returns exit 2 with its reason for a version below `KEEPS`, and exit 1 for one that did not read or
/// that opens with no number. Each reason holds the version read, or why none was, and `KEEPS`.
pub(crate) fn kept(read: Result<String, String>) -> Result<(), (i32, String)> {
    let needs = format!(
        "a start needs systemd {KEEPS} or later, which keeps a unit listed whose stop it gave up"
    );
    let unread = |why: String| {
        let told = format!("the service manager's version did not read ({why}), and {needs}");
        (1, told)
    };
    let version = read.map_err(unread)?;
    let stated = version.trim();
    let digits = stated.strip_prefix('v').unwrap_or(stated);
    let digits: String = digits.chars().take_while(char::is_ascii_digit).collect();
    match digits.parse::<u64>() {
        Ok(major) if major >= KEEPS => Ok(()),
        Ok(major) => {
            let told = format!("the service manager reads version {major}, and {needs}");
            Err((2, told))
        }
        Err(_) => Err(unread(format!("{stated:?} opens with no number"))),
    }
}

/// One `systemctl` with these words. The second value asks for its standard output.
pub(crate) type Systemctl<'s> =
    &'s mut dyn FnMut(&[String], bool) -> Result<(ExitStatus, String), Ran>;

/// The standard output of one `systemctl` that exited 0. The error of every other names it as `name`.
fn printed(name: &str, ran: Result<(ExitStatus, String), Ran>) -> Result<String, String> {
    match ran {
        Ok((status, text)) if status.success() => Ok(text),
        Ok((status, _)) => Err(format!("{name}: {status}")),
        Err(ran) => Err(format!("{name}: {}", String::from(ran))),
    }
}

/// [`Units::active`] of [`Systemd`], over `systemctl`.
pub(crate) fn active_by(prefix: &str, systemctl: Systemctl<'_>) -> Result<Vec<Live>, String> {
    census(prefix, |name, words| printed(name, systemctl(words, true)))
}

/// [`Units::stop`] of [`Systemd`], over `systemctl`. A `systemctl` that was not started sent no request. One
/// that started and did not return its status, or returned another than 0 and 5, returned an error.
pub(crate) fn stopped_by(unit: &str, systemctl: Systemctl<'_>) -> Result<Stopped, Ran> {
    let named = |why: String| format!("systemctl stop {unit}: {why}");
    match systemctl(&stop_words(unit), false) {
        Ok((status, _)) => stop_status(unit, status).map_err(Ran::Unknown),
        Err(Ran::Unstarted(why)) => Err(Ran::Unstarted(named(why))),
        Err(Ran::Unknown(why)) => Err(Ran::Unknown(named(why))),
    }
}

/// [`Units::launched_over`] of [`Systemd`], over `systemctl`: one `show` for the proof and for the setting.
pub(crate) fn launched_by(
    unit: &str,
    state: (u64, u64),
    systemctl: Systemctl<'_>,
) -> Result<Option<String>, String> {
    let shown = systemctl(&launch_words(unit), true);
    launch_shown(&printed(&format!("systemctl show {unit}"), shown)?, state)
}

impl Units for Systemd {
    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        active_by(prefix, &mut self.systemctl(limit_us))
    }

    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, Ran> {
        stopped_by(unit, &mut self.systemctl(limit_us))
    }

    fn launched_over(
        &mut self,
        unit: &str,
        state: (u64, u64),
        limit_us: u64,
    ) -> Result<Option<String>, String> {
        launched_by(unit, state, &mut self.systemctl(limit_us))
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

/// `ended` sends one request to each listed unit that [`Units::launched_over`] accepts for `state`, the device
/// and inode of the state directory whose lifecycle lock the caller holds: a stop request, or the units' own act
/// where [`Units::kills`]. It polls until the listing holds no unit that it waits for, and between two listings
/// it sleeps for the smaller of `POLL` and the time left to `limit_us`. `limit_us` bounds this wait alone, not
/// the command that calls it. `ended` itself signals no process of a unit. A stop request is [`Units::stop`]'s:
/// under [`Systemd`] it is a `systemctl` client, which is ended where it outlasts its limit.
///
/// `ended` keeps one record, a [`Met`], of each unit it has met, from the unit's request until a listing no
/// longer shows the unit ([`Live::may_be`]), and no other note of a unit. A unit with a record gets no further
/// request. A request that [`Units::stop`] answers with [`Stopped::Absent`] leaves no record, so a later listing
/// that names the unit meets it anew: its launch is read again, and it is asked again where that read accepts
/// it.
///
/// A unit whose launch [`Units::launched_over`] does not accept gets no request, and neither does a unit that
/// the listing shows as [`Live::given_up`]. `ended` waits for neither, and a call whose last listing still
/// shows one ends in an error that names it. Units whose request is a kill ([`Units::kills`]) take a unit given
/// up as any other listed unit.
///
/// `ended` returns `Ok(true)` when a request of the call returned [`Stopped::Ended`] and `Ok(false)` when none
/// did.
///
/// # Errors
///
/// `ended` returns an error if [`Units::active`] fails, if a request returns an error or was not sent, if a row
/// names no unit of the cycle, if the clock reading after a listing is missing or at least `limit_us`, or if the
/// listing holds none but units that got no request or read given up. Each error is [`told`]'s: what ended the
/// call, and the sentence of each record that stands.
pub(crate) fn ended(
    base: &Base,
    state: (u64, u64),
    units: &mut dyn Units,
    clock: Clock<'_>,
) -> Result<bool, String> {
    ended_by(base, state, units, clock, &mut std::thread::sleep)
}

/// What the request that a stop made of a unit came to. The request is the units' action: a stop request, or a
/// kill where [`Units::kills`].
#[derive(Debug, Clone, PartialEq, Eq)]
enum Request {
    /// The stop sent none, and why: it did not accept the unit's launch, or the unit reads given up. The stop
    /// waits for such a unit no longer and goes on with the others.
    Withheld(String),
    /// [`Units::stop`] sent none, and why. It ends the stop.
    Unsent(String),
    /// The request returned this error, which does not say whether the service manager took it. It ends the
    /// stop.
    Failed(String),
    /// The service manager took the request.
    Taken,
}

/// What one stop read of one unit it met. Every sentence about a unit is [`Met::said`] of its record.
struct Met {
    unit: String,
    request: Request,
    /// The word of the unit's `SendSIGKILL` as [`Units::launched_over`] read it in the round of the request, or
    /// `None` where it did not read.
    setting: Option<String>,
    /// The state column of the last listing behind the request that showed the unit, and whether that listing
    /// was the one behind the limit; `None` where no listing came behind the request. Of a unit whose launch was
    /// not accepted, and of one that reads given up, it is the listing that met it.
    read: Option<(Option<String>, bool)>,
}

impl Met {
    /// The one sentence about the unit: its name, what its request came to, the state read and whether ahead of
    /// the limit or behind it, and the setting read. It says what the stop read, and nothing of what an owner or
    /// a process did.
    fn said(&self, kills: bool) -> String {
        let unit = &self.unit;
        let request = if kills { "kill" } else { "stop request" };
        let (asked, subject) = match (&self.request, kills) {
            (Request::Taken, false) => (format!("the unit {unit} was asked to stop"), ""),
            (Request::Taken, true) => (format!("the unit {unit} was sent a kill"), ""),
            (Request::Failed(error), _) => (
                format!("the {request} of the unit {unit} returned an error ({error})"),
                "the unit ",
            ),
            (Request::Withheld(why) | Request::Unsent(why), _) => (
                format!("the {request} of the unit {unit} was not sent ({why})"),
                "the unit ",
            ),
        };
        let read = match &self.read {
            None => "no later listing came".to_owned(),
            Some((state, behind)) => {
                let state = state.as_deref().unwrap_or("no state column");
                let when = if *behind { "behind" } else { "ahead of" };
                format!("{subject}reads {state} {when} the limit")
            }
        };
        let setting = match &self.setting {
            Some(word) => format!("reads {word}"),
            None => "was not read".to_owned(),
        };
        format!("{asked} and {read}; its SendSIGKILL {setting}")
    }
}

/// What a good listing says of the records: a record whose unit `listed` no longer shows goes, with everything
/// that was read of it, and each other takes the state column that `listed` shows of its unit. `shown` returns
/// the records that went.
fn shown(met: &mut Vec<Met>, listed: &[Live], behind: bool) -> Vec<Met> {
    let stays = |met: &Met| listed.iter().any(|live| live.may_be(&met.unit));
    let (stay, gone): (Vec<Met>, Vec<Met>) = std::mem::take(met).into_iter().partition(stays);
    *met = stay;
    for met in met {
        let row = |live: &&Live| live.named && live.unit == met.unit;
        if let Some(row) = listed.iter().find(row) {
            met.read = Some((row.state.clone(), behind));
        }
    }
    gone
}

/// What a stop that read no clock says in the place of a listing behind its limit.
const UNREAD: &str = "the clock did not read, and the stop took no listing behind its limit";
/// What a stop says where its clock read at or past the limit behind a listing that held a unit it waited for.
const LATE: &str = "the limit passed and the last listing ahead of it held a unit of the cycle";
/// Why a stop sends no request to a unit that is [`Live::given_up`].
const UNASKED: &str = "a unit that reads so is asked nothing";

/// The error of a stop that fails: `why`, what ended it, and the sentence of each record ([`Met::said`]). `now`
/// is the stop's last reading of its clock. Where it is at or past `limit_us` and a record stands, `told` takes
/// one listing for all records, which has `WITNESS` from that reading: a listing whose own limit is the stop's
/// ends inside that limit or fails, so it shows no unit behind the limit. `told` reads that listing as [`shown`]
/// reads one, and where it fails its error stands in the error. A request that ended the stop, and whose unit
/// that listing no longer shows, leaves its own error or the reason it was not sent, and no sentence. Where the
/// clock did not read, `told` says so and takes no listing.
fn told(
    mut why: Vec<String>,
    mut met: Vec<Met>,
    now: Option<u64>,
    (units, base, limit_us): (&mut dyn Units, &Base, u64),
) -> String {
    match now {
        None => why.push(UNREAD.to_owned()),
        Some(now) if now >= limit_us && !met.is_empty() => {
            let witness = u64::try_from(WITNESS.as_micros()).unwrap_or(u64::MAX);
            match units.active(&prefix(base), now.saturating_add(witness)) {
                Ok(listed) => {
                    let ended = |gone: Met| match gone.request {
                        Request::Unsent(text) | Request::Failed(text) => Some(text),
                        Request::Withheld(_) | Request::Taken => None,
                    };
                    let gone = shown(&mut met, &listed, true);
                    why.extend(gone.into_iter().filter_map(ended));
                }
                Err(error) => why.push(error),
            }
        }
        Some(_) => {}
    }
    let kills = units.kills();
    why.extend(met.iter().map(|met| met.said(kills)));
    why.join("; ")
}

pub(crate) fn ended_by(
    base: &Base,
    state: (u64, u64),
    units: &mut dyn Units,
    (clock, limit_us): Clock<'_>,
    pause: &mut dyn FnMut(Duration),
) -> Result<bool, String> {
    let kills = units.kills();
    let (mut ended_now, mut met) = (false, Vec::<Met>::new());
    loop {
        let listed = match units.active(&prefix(base), limit_us) {
            Ok(listed) => listed,
            Err(error) => return Err(told(vec![error], met, clock(), (units, base, limit_us))),
        };
        shown(&mut met, &listed, false);
        let read = |live: &Live| Some((live.state.clone(), false));
        for live in listed.iter().filter(|live| !kills && live.gave_up()) {
            if !met.iter().any(|met| met.unit == live.unit) {
                met.push(Met {
                    unit: live.unit.clone(),
                    request: Request::Withheld(UNASKED.to_owned()),
                    setting: None,
                    read: read(live),
                });
            }
        }
        // A unit whose request the stop withheld, and one that reads given up, is waited for no longer.
        let left = |live: &Live| {
            let withheld =
                |met: &Met| met.unit == live.unit && matches!(met.request, Request::Withheld(_));
            live.named && (!kills && live.gave_up() || met.iter().any(withheld))
        };
        let waited: Vec<&Live> = listed.iter().filter(|live| !left(live)).collect();
        let now = clock();
        let Some(now) = now.filter(|&now| now < limit_us) else {
            let late = match (now, waited.is_empty()) {
                (None, _) => Vec::new(),
                (Some(_), true) => {
                    vec!["the cycle's units were listed at or past the limit".to_owned()]
                }
                (Some(_), false) => vec![LATE.to_owned()],
            };
            return Err(told(late, met, now, (units, base, limit_us)));
        };
        if waited.is_empty() {
            return match met.is_empty() {
                true => Ok(ended_now),
                false => Err(told(Vec::new(), met, Some(now), (units, base, limit_us))),
            };
        }
        let (mut refused, mut failed) = (Vec::new(), false);
        for live in waited {
            if !live.named {
                refused.push(format!(
                    "the units' listing holds a row that names no unit of the cycle: {}",
                    live.unit
                ));
                continue;
            }
            if met.iter().any(|met| met.unit == live.unit) {
                continue;
            }
            let unit = live.unit.clone();
            let setting = match units.launched_over(&unit, state, limit_us) {
                Ok(setting) => setting,
                Err(why) => {
                    let (request, setting) = (Request::Withheld(why), None);
                    met.push(Met {
                        unit,
                        request,
                        setting,
                        read: read(live),
                    });
                    continue;
                }
            };
            let request = match units.stop(&unit, limit_us) {
                Ok(Stopped::Ended) => Request::Taken,
                Ok(Stopped::Absent) => continue,
                Err(Ran::Unstarted(why)) => Request::Unsent(why),
                Err(Ran::Unknown(error)) => Request::Failed(error),
            };
            ended_now |= request == Request::Taken;
            failed |= request != Request::Taken;
            met.push(Met {
                unit,
                request,
                setting,
                read: None,
            });
        }
        if failed || !refused.is_empty() {
            return Err(told(refused, met, clock(), (units, base, limit_us)));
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
