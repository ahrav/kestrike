//! A cycle's owner runs as a transient systemd service.

use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use super::exercise::{end_status, last_start, opening, record_name, started};
use super::inputs::Base;
use super::measure::{clock_us, inside};
use super::rules::Opening;
use super::tools::Clock;

pub(crate) const POLL: Duration = Duration::from_millis(50);
pub(crate) const OWNER_CASE: &str = "storage::device::spdk::hardware_tests::cell::commands::owner";
/// `system_tool` searches only this path for the systemd tools.
pub(crate) const TOOL_PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin";
const ENDED: [(&str, &str); 2] = [("inactive", "dead"), ("failed", "failed")];
const LOADS: [&str; 7] = [
    "loaded",
    "not-found",
    "bad-setting",
    "error",
    "masked",
    "merged",
    "stub",
];
const CHILD_POLL: Duration = Duration::from_millis(5);
pub(crate) const LISTING_BYTES: usize = 1 << 20;
/// `systemctl stop` returns 5 when systemd reports the unit as not loaded.
const NOT_LOADED: i32 = 5;

/// `Live` preserves the systemd state column for each unit that `live_units` classifies as live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Live {
    pub(crate) unit: String,
    pub(crate) state: Option<String>,
}

impl std::fmt::Display for Live {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.state {
            Some(state) => write!(f, "{} in state {state}", self.unit),
            None => write!(f, "{} with no state column", self.unit),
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
    fn active(&mut self, prefix: &str) -> Result<Vec<Live>, String>;

    fn stop(&mut self, unit: &str) -> Result<Stopped, String>;
}

pub(crate) fn prefix(base: &Base) -> String {
    format!("{}-{}-", base.run, base.cycle)
}

pub(crate) fn unit_name(base: &Base, ordinal: u64) -> String {
    format!("{}{ordinal}", prefix(base))
}

fn cycle_unit<'n>(name: &'n str, prefix: &str) -> Option<&'n str> {
    let unit = name.strip_suffix(".service")?;
    let ordinal = unit.strip_prefix(prefix)?;
    let canonical = ordinal
        .parse::<u64>()
        .is_ok_and(|number| number > 0 && number.to_string() == ordinal);
    canonical.then_some(unit)
}

pub(crate) fn live_units(listing: &str, prefix: &str) -> Vec<Live> {
    let live = |line: &str| {
        let columns: Vec<&str> = line.split_whitespace().collect();
        let unit = cycle_unit(columns.first()?, prefix)?;
        let (load, state, sub) = (columns.get(1), columns.get(2), columns.get(3));
        let ended = load.is_some_and(|load| LOADS.contains(load))
            && (state.zip(sub)).is_some_and(|(state, sub)| ENDED.contains(&(*state, *sub)));
        (!ended).then(|| Live {
            unit: unit.to_owned(),
            state: state.map(|state| (*state).to_owned()),
        })
    };
    listing.lines().filter_map(live).collect()
}

/// A unit with a queued job counts as live whatever its state, since a queued start job can still launch the
/// owner; `stop` on that unit cancels the job.
pub(crate) fn queued_units(jobs: &str, prefix: &str) -> Vec<Live> {
    let queued = |line: &str| {
        let columns: Vec<&str> = line.split_whitespace().collect();
        let (at, unit) = (0..2).find_map(|at| Some((at, cycle_unit(columns.get(at)?, prefix)?)))?;
        Some(Live {
            unit: unit.to_owned(),
            state: Some(format!("{} job", columns[at + 1..].join(" "))),
        })
    };
    jobs.lines().filter_map(queued).collect()
}

/// `census` reads the cycle's jobs ahead of its units: a unit whose queued start job completes between the two
/// readings shows in the unit listing if it remains live.
pub(crate) fn census(
    prefix: &str,
    mut listed: impl FnMut(&str, &[String]) -> Result<String, String>,
) -> Result<Vec<Live>, String> {
    let jobs = listed("systemctl list-jobs", &jobs_words(prefix))?;
    let units = listed("systemctl list-units", &list_words(prefix))?;
    let mut live = live_units(&units, prefix);
    for job in queued_units(&jobs, prefix) {
        if !live.iter().any(|unit| unit.unit == job.unit) {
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

/// `TimeoutStopSec` bounds how long systemd waits for a hung owner to exit before forcing termination.
pub(crate) fn run_words(
    unit: &str,
    limit_s: u64,
    env: &[(String, String)],
    executable: &Path,
) -> Vec<String> {
    let mut words = vec![
        format!("--unit={unit}"),
        "--collect".to_owned(),
        "--quiet".to_owned(),
        "--property=LimitMEMLOCK=infinity".to_owned(),
        format!("--property=TimeoutStopSec={}ms", stop_timeout_ms(limit_s)),
    ];
    words.extend(
        env.iter()
            .map(|(name, value)| format!("--setenv={name}={value}")),
    );
    words.push(executable.display().to_string());
    let lane = [
        "--exact",
        OWNER_CASE,
        "--test-threads=1",
        "--ignored",
        "--nocapture",
    ];
    words.extend(lane.map(str::to_owned));
    words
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
    Ok(command)
}

/// `ran` tracks the pipe's end apart from the child's exit, because a descendant can hold the pipe open after the child exits.
struct Listing {
    pipe: std::process::ChildStdout,
    text: Vec<u8>,
    over: bool,
    ended: bool,
}

impl Listing {
    fn ready(&self) -> std::io::Result<bool> {
        use std::os::fd::AsRawFd;
        let mut polled = libc::pollfd {
            fd: self.pipe.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            // SAFETY: `polled` is one valid, writable `pollfd` for the call, and `self.pipe` holds its descriptor open across it.
            let ready = unsafe { libc::poll(&mut polled, 1, 0) };
            match (ready, std::io::Error::last_os_error()) {
                (-1, error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                (-1, error) => return Err(error),
                (ready, _) => return Ok(ready > 0),
            }
        }
    }

    fn read(&mut self) -> std::io::Result<()> {
        let mut block = vec![0u8; 65536];
        while !self.ended && self.ready()? {
            match self.pipe.read(&mut block) {
                Ok(0) => self.ended = true,
                Ok(read) if self.over || self.text.len() + read > LISTING_BYTES => self.over = true,
                Ok(read) => self.text.extend_from_slice(&block[..read]),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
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

pub(crate) trait Watched {
    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>>;

    fn kill(&mut self) -> std::io::Result<()>;

    fn wait(&mut self) -> std::io::Result<ExitStatus>;
}

impl Watched for std::process::Child {
    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        std::process::Child::try_wait(self)
    }

    fn kill(&mut self) -> std::io::Result<()> {
        std::process::Child::kill(self)
    }

    fn wait(&mut self) -> std::io::Result<ExitStatus> {
        std::process::Child::wait(self)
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
            let _ = child.kill();
            let _ = child.wait();
            return Err(Ran::Unknown(format!("{name}: {:?}", error.kind())));
        }
        let observed = child.try_wait();
        match waited(observed, inside(clock(), limit_us)) {
            Waited::Running => std::thread::sleep(CHILD_POLL),
            Waited::Exited(status) => return Ok(status),
            Waited::Late => {
                return Err(Ran::Unknown(format!("{name}: ended at or past the limit")));
            }
            Waited::Unfinished => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Ran::Unknown(format!("{name}: unfinished at the limit")));
            }
            Waited::Failed(kind) => {
                return Err(Ran::Unknown(format!("{name}: its wait: {kind:?}")));
            }
        }
    }
}

/// `ran` kills and reaps the child on `Waited::Unfinished`.
pub(crate) fn ran(
    name: &str,
    mut command: Command,
    listing: bool,
    (clock, limit_us): Clock<'_>,
) -> Result<(ExitStatus, String), Ran> {
    if !inside(clock(), limit_us) {
        return Err(Ran::Unstarted(format!(
            "{name}: the limit passed ahead of its start"
        )));
    }
    let failed = |error: std::io::Error| format!("{name}: {:?}", error.kind());
    let unknown = Ran::Unknown;
    let out = if listing {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    let quiet = super::binding::spawn_quiet();
    let spawned = command.stdin(Stdio::null()).stdout(out).spawn();
    drop(quiet);
    let mut child = spawned.map_err(|error| Ran::Unstarted(failed(error)))?;
    let mut listing = (child.stdout.take()).map(|pipe| Listing {
        pipe,
        text: Vec::new(),
        over: false,
        ended: false,
    });
    let mut between = || listing.as_mut().map_or(Ok(()), Listing::read);
    let status = reaped(&mut child, name, (clock, limit_us), &mut between)?;
    let Some(mut listing) = listing else {
        return Ok((status, String::new()));
    };
    while !listing.ended {
        listing.read().map_err(|error| unknown(failed(error)))?;
        if listing.ended {
            break;
        }
        if !inside(clock(), limit_us) {
            return Err(unknown(format!(
                "{name}: its output stayed open at the limit"
            )));
        }
        std::thread::sleep(CHILD_POLL);
    }
    if listing.over {
        return Err(unknown(format!(
            "{name}: past {LISTING_BYTES} bytes of output"
        )));
    }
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

    pub(crate) fn deadline(&self) -> Result<u64, String> {
        (clock_us().zip(self.limit_s.checked_mul(1_000_000)))
            .and_then(|(now, window)| now.checked_add(window))
            .ok_or_else(|| "the clock".to_owned())
    }

    fn ran(
        &self,
        program: &str,
        words: &[String],
        listing: bool,
    ) -> Result<(ExitStatus, String), String> {
        let limit_us = self.deadline()?;
        let mut command = system_tool(program)?;
        command.args(words);
        ran(program, command, listing, (&mut clock_us, limit_us)).map_err(String::from)
    }

    pub(crate) fn run(&mut self, words: &[String]) -> Result<(), Unlaunched> {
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
}

impl Units for Systemd {
    fn active(&mut self, prefix: &str) -> Result<Vec<Live>, String> {
        census(prefix, |name: &str, words: &[String]| {
            match self.ran("systemctl", words, true)? {
                (status, text) if status.success() => Ok(text),
                (status, _) => Err(format!("{name}: {status}")),
            }
        })
    }

    fn stop(&mut self, unit: &str) -> Result<Stopped, String> {
        let (status, _) = self.ran("systemctl", &stop_words(unit), false)?;
        stop_status(unit, status)
    }
}

pub(crate) fn awaited(
    (dir, base, ordinal): (&Path, &Base, u64),
    units: &mut dyn Units,
    (clock, limit_us): Clock<'_>,
) -> Result<Option<(Opening, String)>, String> {
    let unit = unit_name(base, ordinal);
    loop {
        if let Some(open) = opening(dir, ordinal, base)? {
            return Ok(Some(open));
        }
        if !(units.active(&prefix(base))?.iter()).any(|live| live.unit == unit) {
            return opening(dir, ordinal, base);
        }
        if !clock().is_some_and(|now| now < limit_us) {
            return Err("the open record did not stand inside the limit".to_owned());
        }
        std::thread::sleep(POLL);
    }
}

pub(crate) fn ended(
    base: &Base,
    units: &mut dyn Units,
    (clock, limit_us): Clock<'_>,
) -> Result<bool, String> {
    let (mut ended_now, mut asked) = (false, Vec::new());
    loop {
        let live = units.active(&prefix(base))?;
        if live.is_empty() {
            return Ok(ended_now);
        }
        let mut refused = None;
        for live in live {
            if asked.contains(&live.unit) {
                continue;
            }
            match units.stop(&live.unit) {
                Ok(stopped) => ended_now |= stopped == Stopped::Ended,
                Err(error) => drop(refused.get_or_insert(error)),
            }
            asked.push(live.unit);
        }
        if let Some(error) = refused {
            return Err(error);
        }
        if !clock().is_some_and(|now| now < limit_us) {
            return Err("a unit of the cycle stayed active past the limit".to_owned());
        }
        std::thread::sleep(POLL);
    }
}

fn unread(error: std::io::Error) -> String {
    format!("the state directory: {:?}", error.kind())
}

fn records(dir: &Path, kind: &str) -> std::io::Result<Vec<u64>> {
    let prefix = format!("cell-{kind}.");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name();
        let ordinal = (name.to_str())
            .and_then(|name| name.strip_prefix(prefix.as_str()))
            .and_then(|digits| digits.parse::<u64>().ok())
            .filter(|&ordinal| ordinal > 0)
            .filter(|&ordinal| name.to_str() == Some(&record_name(kind, ordinal)));
        found.extend(ordinal);
    }
    found.sort_unstable();
    Ok(found)
}

/// `none_above` rejects open or end records with ordinals greater than `last`.
pub(crate) fn none_above(dir: &Path, last: u64) -> Result<(), String> {
    for kind in ["open", "end"] {
        let found = records(dir, kind).map_err(unread)?;
        if let Some(&above) = found.iter().find(|&&ordinal| ordinal > last) {
            let name = record_name(kind, above);
            return Err(format!("{name} stands above the last start {last}"));
        }
    }
    Ok(())
}

pub(crate) fn stop_exit(dir: &Path, base: &Base, ended_now: bool) -> Result<i32, String> {
    let last = last_start(dir).map_err(unread)?;
    none_above(dir, last)?;
    if last > 0 {
        started(dir, last, base)?;
        if end_status(dir, last)? == Some(0) {
            opening(dir, last, base)?.ok_or("a clean end record stands with no open record")?;
            return Ok(0);
        }
    }
    if ended_now {
        return Ok(1);
    }
    for ordinal in records(dir, "open").map_err(unread)? {
        if opening(dir, ordinal, base)?.is_some() {
            return Ok(1);
        }
    }
    Ok(0)
}
