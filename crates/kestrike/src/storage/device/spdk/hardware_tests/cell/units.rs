use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use super::exercise::{end_status, last_start, opening};
use super::inputs::Base;
use super::rules::Opening;

pub(crate) const POLL: Duration = Duration::from_millis(50);
pub(crate) const OWNER_CASE: &str = "storage::device::spdk::hardware_tests::cell::commands::owner";
const LIVE: [&str; 4] = ["active", "activating", "deactivating", "reloading"];
const ENDED: [&str; 2] = ["inactive", "failed"];

pub(crate) trait Units {
    fn active(&mut self, prefix: &str) -> Result<Vec<String>, String>;

    fn run(&mut self, words: &[String]) -> Result<(), String>;

    fn stop(&mut self, unit: &str) -> Result<(), String>;
}

pub(crate) fn prefix(base: &Base) -> String {
    format!("{}-{}-", base.run, base.cycle)
}

pub(crate) fn unit_name(base: &Base, ordinal: u64) -> String {
    format!("{}{ordinal}", prefix(base))
}

pub(crate) fn live_units(listing: &str, prefix: &str) -> Result<Vec<String>, String> {
    let mut live = Vec::new();
    for line in listing.lines() {
        let mut columns = line.split_whitespace();
        let Some(unit) = columns
            .next()
            .and_then(|name| name.strip_suffix(".service"))
        else {
            continue;
        };
        let canonical = unit.strip_prefix(prefix).is_some_and(|ordinal| {
            ordinal
                .parse::<u64>()
                .is_ok_and(|number| number > 0 && number.to_string() == ordinal)
        });
        if !canonical {
            continue;
        }
        match columns.nth(1) {
            Some(state) if LIVE.contains(&state) => live.push(unit.to_owned()),
            Some(state) if ENDED.contains(&state) => {}
            state => return Err(format!("the unit {unit} reads the state {state:?}")),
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

pub(crate) fn stop_words(unit: &str) -> Vec<String> {
    vec![
        "stop".to_owned(),
        "--".to_owned(),
        format!("{unit}.service"),
    ]
}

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
        format!("--property=TimeoutStopSec={limit_s}"),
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

pub(crate) struct Systemd<C: FnMut() -> Option<u64>> {
    pub(crate) clock: C,
    pub(crate) limit_us: u64,
}

impl<C: FnMut() -> Option<u64>> Systemd<C> {
    fn ran(&mut self, program: &str, words: &[String]) -> Result<(bool, String), String> {
        let failed = |error: std::io::Error| format!("{program}: {:?}", error.kind());
        let mut child = Command::new(program)
            .args(words)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(failed)?;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if (self.clock)().is_some_and(|now| now < self.limit_us) => {
                    std::thread::sleep(POLL)
                }
                waited => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{program}: unfinished at the limit ({waited:?})"));
                }
            }
        };
        let mut text = String::new();
        if let Some(mut out) = child.stdout.take() {
            out.read_to_string(&mut text).map_err(failed)?;
        }
        Ok((status.success(), text))
    }
}

impl<C: FnMut() -> Option<u64>> Units for Systemd<C> {
    fn active(&mut self, prefix: &str) -> Result<Vec<String>, String> {
        let words = list_words(prefix);
        match self.ran("systemctl", &words)? {
            (true, listing) => live_units(&listing, prefix),
            (false, _) => Err("systemctl list-units failed".to_owned()),
        }
    }

    fn run(&mut self, words: &[String]) -> Result<(), String> {
        match self.ran("systemd-run", words)? {
            (true, _) => Ok(()),
            (false, _) => Err("systemd-run failed".to_owned()),
        }
    }

    fn stop(&mut self, unit: &str) -> Result<(), String> {
        self.ran("systemctl", &stop_words(unit)).map(drop)
    }
}

pub(crate) fn awaited(
    (dir, base, ordinal): (&Path, &Base, u64),
    units: &mut dyn Units,
    (clock, limit_us): (&mut dyn FnMut() -> Option<u64>, u64),
) -> Result<Option<(Opening, String)>, String> {
    let unit = unit_name(base, ordinal);
    loop {
        if let Some(open) = opening(dir, ordinal, base)? {
            return Ok(Some(open));
        }
        if !units.active(&prefix(base))?.contains(&unit) {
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
    (clock, limit_us): (&mut dyn FnMut() -> Option<u64>, u64),
) -> Result<bool, String> {
    let live = units.active(&prefix(base))?;
    for unit in &live {
        units.stop(unit)?;
    }
    while !units.active(&prefix(base))?.is_empty() {
        if !clock().is_some_and(|now| now < limit_us) {
            return Err("a unit of the cycle stayed active past the limit".to_owned());
        }
        std::thread::sleep(POLL);
    }
    Ok(!live.is_empty())
}

pub(crate) fn stop_exit(dir: &Path, base: &Base, ended_now: bool) -> Result<i32, String> {
    let last =
        last_start(dir).map_err(|error| format!("the state directory: {:?}", error.kind()))?;
    let mut opened = false;
    for ordinal in 1..=last {
        opened |= opening(dir, ordinal, base)?.is_some();
    }
    let clean = last > 0 && end_status(dir, last)? == Some(0);
    let none_opened = !opened && !ended_now;
    Ok(if clean || none_opened { 0 } else { 1 })
}
