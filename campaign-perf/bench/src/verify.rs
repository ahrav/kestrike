//! [`ran`] starts one `check verify` process per run file.

use std::ffi::OsString;
use std::io::{self, BufRead as _, Read, Write};
use std::path::Path;
use std::process::{ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use crate::inputs::Kind;
use crate::json::{self, Value};

pub(crate) const CHECK: &str = "target/campaign-perf/check";

pub(crate) const JUDGE_NAMES: [&str; 3] = ["CAMPAIGN_SEED", "CAMPAIGN_RUN", "CAMPAIGN_SLOW"];

pub(crate) const LINE_LIMIT: usize = 1 << 20;

pub(crate) const LINES_LIMIT: usize = 1 << 16;

pub(crate) const KEPT_LIMIT: usize = 1 << 24;

pub(crate) const GRACE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) inputs: String,
    pub(crate) bytes: u64,
    pub(crate) limit_s: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Said {
    pub(crate) run: String,
    pub(crate) gets: u64,
    pub(crate) hits: u64,
    pub(crate) busy_ns: u64,
    pub(crate) busy_hits: u64,
    pub(crate) span_us: u64,
    pub(crate) cpu_ns: Option<u64>,
    pub(crate) fills: u64,
    /// `fill_ns` is the load's `busy_ns` less its `made_ns`.
    pub(crate) fill_ns: u64,
    pub(crate) made_ns: u64,
    pub(crate) fill_span_us: u64,
    pub(crate) hit_throughput: u64,
    pub(crate) fill_throughput: u64,
}

pub(crate) type Reading = mpsc::Receiver<Result<Vec<String>, String>>;

pub(crate) fn reading(stdout: ChildStdout) -> io::Result<Reading> {
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new().spawn(move || {
        let _ = sender.send(collected(stdout, io::stderr()));
    })?;
    Ok(receiver)
}

pub(crate) fn ran(
    top: &Path,
    options: &Options,
    seed: u64,
    vars: &[(OsString, OsString)],
    grace: Duration,
    reading: impl FnOnce(ChildStdout) -> io::Result<Reading>,
) -> Result<(ExitStatus, Result<Vec<String>, String>), String> {
    let check = top.join(CHECK);
    let shown = check.display().to_string();
    let passed = vars
        .iter()
        .filter(|(name, _)| !JUDGE_NAMES.iter().any(|judge| name == judge));
    let mut child = Command::new(&check)
        .arg("verify")
        .args(["--inputs", &options.inputs])
        .args(["--bytes", &options.bytes.to_string()])
        .args(["--seed", &seed.to_string()])
        .args(["--limit-s", &options.limit_s.to_string()])
        .current_dir(top)
        .env_clear()
        .envs(passed.map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| format!("{shown} cannot start: {error}"))?;
    let reader = child.stdout.take().map(reading);
    let status = child
        .wait()
        .map_err(|error| format!("{shown} cannot be waited on: {error}"))?;
    let receiver = match reader {
        Some(Ok(receiver)) => receiver,
        Some(Err(error)) => {
            return Err(format!(
                "the reader of {shown} cannot start: {error}, and the check ended with {status}"
            ));
        }
        None => return Err(format!("{shown}: no output pipe")),
    };
    let lines = match receiver.recv_timeout(grace) {
        Ok(lines) => lines.map_err(|fault| format!("{shown}: {fault}")),
        Err(_) => Err(format!(
            "{shown} ended with {status}, and its standard output stayed open {} seconds behind it",
            grace.as_secs()
        )),
    };
    Ok((status, lines))
}

pub(crate) fn collected(source: impl Read, mut echo: impl Write) -> Result<Vec<String>, String> {
    let mut reader = io::BufReader::new(source);
    let (mut lines, mut fault, mut bytes) = (Vec::new(), None::<String>, Vec::new());
    let mut kept = 0usize;
    let cap = u64::try_from(LINE_LIMIT + 1).unwrap_or(u64::MAX);
    loop {
        bytes.clear();
        let taken = match (&mut reader).take(cap).read_until(b'\n', &mut bytes) {
            Ok(0) => break,
            Ok(taken) => taken,
            Err(error) => return Err(format!("its standard output cannot be read: {error}")),
        };
        let _ = echo.write_all(&bytes);
        let ended = bytes.last() == Some(&b'\n');
        if fault.is_some() {
            continue;
        }
        if !ended && taken > LINE_LIMIT {
            fault = Some(format!(
                "a line of its standard output passes {LINE_LIMIT} bytes"
            ));
            continue;
        }
        bytes.truncate(bytes.len() - usize::from(ended));
        kept = kept.saturating_add(bytes.len());
        match std::str::from_utf8(&bytes) {
            Ok(_) if kept > KEPT_LIMIT => {
                lines = Vec::new();
                fault = Some(format!(
                    "its standard output passes {KEPT_LIMIT} bytes in its lines"
                ));
            }
            Ok(line) if lines.len() < LINES_LIMIT => lines.push(line.to_owned()),
            Ok(_) => fault = Some(format!("its standard output passes {LINES_LIMIT} lines")),
            Err(_) => fault = Some("a line of its standard output is not UTF-8".to_owned()),
        }
    }
    fault.map_or(Ok(lines), Err)
}

pub(crate) fn said(lines: &[String], kind: Kind) -> Result<Said, String> {
    let first = lines.first().and_then(|line| opening(line));
    let run = first.ok_or("the check's first line names no run and commit")?;
    let last = lines.last().and_then(|line| closing(line));
    let (closed, gets, hits) = last.ok_or("the check's last line states no saturation count")?;
    if closed != run {
        return Err(format!(
            "the check's lines name two runs, {run} and {closed}"
        ));
    }
    let own = lines.iter().filter(|line| line.starts_with("verify: "));
    let own = own.count();
    if own != 2 {
        return Err(format!(
            "the check printed {own} lines of its own, and a verified run has 2"
        ));
    }
    let (hit, busy_hits) =
        busy(only(lines, "BUSY")?).map_err(|fault| format!("the BUSY line: {fault}"))?;
    let (fill, made_ns, fills) = fill_busy(only(lines, "FILL-BUSY")?)
        .map_err(|fault| format!("the FILL-BUSY line: {fault}"))?;
    let mut measures: Vec<(String, Option<u64>)> = Vec::new();
    for line in lines
        .iter()
        .filter_map(|line| line.strip_prefix("MEASURE "))
    {
        let (target, value) = measure(line).map_err(|fault| format!("a MEASURE line: {fault}"))?;
        if measures.iter().any(|(known, _)| *known == target) {
            return Err(format!("the measure printed two MEASURE lines of {target}"));
        }
        measures.push((target, value));
    }
    let rate = |row: &str| {
        let target = format!("{}.{row}", kind.word());
        let found = measures.iter().find(|(known, _)| *known == target);
        found.and_then(|(_, value)| *value).ok_or_else(|| {
            format!(
                "the measure printed no MEASURE line of {target} with a whole number as its value"
            )
        })
    };
    Ok(Said {
        run: run.to_owned(),
        gets,
        hits,
        busy_ns: hit.busy_ns,
        busy_hits,
        span_us: hit.span_us,
        cpu_ns: hit.cpu_ns,
        fills,
        fill_ns: fill.busy_ns - made_ns,
        made_ns,
        fill_span_us: fill.span_us,
        hit_throughput: rate("hit-throughput")?,
        fill_throughput: rate("fill-throughput")?,
    })
}

fn named(run: &str) -> bool {
    let digits = |rest: &str| {
        rest.bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'-')
    };
    run.len() <= 64
        && (run.strip_prefix("check-")).is_some_and(|rest| !rest.is_empty() && digits(rest))
}

fn opening(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("verify: run ")?;
    let (run, rest) = rest.split_once(": KESTRIKE_CELL_COMMIT ")?;
    let (id, _) = rest.split_once(" is ")?;
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    (named(run) && id.len() == 40 && id.bytes().all(hex)).then_some(run)
}

fn closing(line: &str) -> Option<(&str, u64, u64)> {
    let rest = line.strip_prefix("verify: run ")?;
    let (run, rest) = rest.split_once(": the saturation's ")?;
    let (gets, rest) = rest.split_once(" get rows hold ")?;
    let hits = rest.strip_suffix(" hits and no error row")?;
    Some((run, json::whole(gets)?, json::whole(hits)?))
}

fn only<'a>(lines: &'a [String], word: &str) -> Result<&'a str, String> {
    let behind = |line: &'a String| line.strip_prefix(word)?.strip_prefix(' ');
    let found: Vec<&str> = lines.iter().filter_map(behind).collect();
    match found.as_slice() {
        [text] => Ok(text),
        _ => Err(format!(
            "the measure printed {} {word} lines, and a run has 1",
            found.len()
        )),
    }
}

fn whole(name: &str, value: &Value) -> Result<u64, String> {
    (value.whole()).ok_or_else(|| format!("{name} is no whole number of 64 bits"))
}

fn micros(name: &str, value: &Value) -> Result<u64, String> {
    match whole(name, value)? {
        ns if ns % 1000 != 0 => Err(format!(
            "{name} is {ns}, which is no whole count of microseconds"
        )),
        ns => Ok(ns),
    }
}

/// The members that the two lines share.
struct Turned {
    busy_ns: u64,
    span_us: u64,
    cpu_ns: Option<u64>,
}

/// `busy` returns the turns and the `hits` of a BUSY line.
fn busy(text: &str) -> Result<(Turned, u64), String> {
    let value = json::parse(text)?;
    let [hits, ..] = value.members([
        "hits",
        "busy_ns",
        "busy_turns",
        "idle_turns",
        "span_us",
        "cpu_ns",
        "owner_cpu_ns",
        "phase",
    ])?;
    Ok((turned("saturation", &value)?, whole("hits", hits)?))
}

/// `fill_busy` returns the turns, the `made_ns` and the `fills` of a FILL-BUSY line, with `made_ns` at most `busy_ns`.
fn fill_busy(text: &str) -> Result<(Turned, u64, u64), String> {
    let value = json::parse(text)?;
    let [fills, made_ns, ..] = value.members([
        "fills",
        "made_ns",
        "busy_ns",
        "busy_turns",
        "idle_turns",
        "span_us",
        "cpu_ns",
        "owner_cpu_ns",
        "phase",
    ])?;
    let turned = turned("load", &value)?;
    let (made_ns, busy_ns) = (micros("made_ns", made_ns)?, turned.busy_ns);
    if made_ns > busy_ns {
        return Err(format!(
            "{made_ns} ns of making in {busy_ns} ns of busy turns"
        ));
    }
    Ok((turned, made_ns, whole("fills", fills)?))
}

fn turned(phase: &str, line: &Value) -> Result<Turned, String> {
    let of = |name: &str| line.member(name).ok_or_else(|| format!("no {name}"));
    if of("phase")?.text() != Some(phase) {
        return Err(format!("a phase other than {phase}"));
    }
    let count = |name: &str| whole(name, of(name)?);
    let read = |name: &str| match of(name)? {
        Value::Null => Ok(None),
        value => whole(name, value).map(Some),
    };
    let busy_turns = count("busy_turns")?;
    count("idle_turns")?;
    let span_us = count("span_us")?;
    let busy_ns = micros("busy_ns", of("busy_ns")?)?;
    if busy_ns > 0 && busy_turns == 0 {
        return Err(format!("{busy_ns} ns of busy turns in no busy turn"));
    }
    let inside = span_us.checked_mul(1000);
    if inside.is_none_or(|span_ns| busy_ns > span_ns) {
        return Err(format!(
            "{busy_ns} ns of busy turns in a span of {span_us} microseconds"
        ));
    }
    read("owner_cpu_ns")?;
    Ok(Turned {
        busy_ns,
        span_us,
        cpu_ns: read("cpu_ns")?,
    })
}

fn measure(text: &str) -> Result<(String, Option<u64>), String> {
    let value = json::parse(text)?;
    let [target, value, _, _, _] = value.members(["target", "value", "low", "high", "members"])?;
    let target = target.text().ok_or("a target that is no string")?;
    Ok((target.to_owned(), value.whole()))
}
