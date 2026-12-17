//! [`ran`] starts one `check verify` process per run file.

use std::ffi::OsString;
use std::io::{self, BufRead as _, Read, Write};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use crate::json::{self, Value};

pub(crate) const CHECK: &str = "target/campaign-perf/check";

pub(crate) const JUDGE_NAMES: [&str; 3] = ["CAMPAIGN_SEED", "CAMPAIGN_RUN", "CAMPAIGN_SLOW"];

pub(crate) const LINE_LIMIT: usize = 1 << 20;

pub(crate) const LINES_LIMIT: usize = 1 << 16;

pub(crate) const GRACE: Duration = Duration::from_secs(30);

const HIT_THROUGHPUT: &str = "ebs.hit-throughput";

const FILL_THROUGHPUT: &str = "ebs.fill-throughput";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Options {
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
    pub(crate) cpu_ns: Option<u64>,
    pub(crate) hit_throughput: u64,
    pub(crate) fill_throughput: u64,
}

pub(crate) fn ran(
    top: &Path,
    options: Options,
    seed: u64,
    vars: &[(OsString, OsString)],
    grace: Duration,
) -> Result<(ExitStatus, Vec<String>), String> {
    let check = top.join(CHECK);
    let shown = check.display().to_string();
    let passed = vars
        .iter()
        .filter(|(name, _)| !JUDGE_NAMES.iter().any(|judge| name == judge));
    let mut child = Command::new(&check)
        .arg("verify")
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
    let (sender, receiver) = mpsc::channel();
    let stdout = child.stdout.take();
    std::thread::spawn(move || {
        let read = stdout.map(|stdout| collected(stdout, io::stderr()));
        let _ = sender.send(read);
    });
    let status = child
        .wait()
        .map_err(|error| format!("{shown} cannot be waited on: {error}"))?;
    match receiver.recv_timeout(grace) {
        Ok(Some(Ok(lines))) => Ok((status, lines)),
        Ok(Some(Err(fault))) => Err(format!("{shown}: {fault}")),
        Ok(None) => Err(format!("{shown}: no output pipe")),
        Err(_) => Err(format!(
            "{shown} ended with {status}, and its standard output stayed open {} seconds behind it",
            grace.as_secs()
        )),
    }
}

pub(crate) fn collected(source: impl Read, mut echo: impl Write) -> Result<Vec<String>, String> {
    let mut reader = io::BufReader::new(source);
    let (mut lines, mut fault, mut bytes) = (Vec::new(), None::<String>, Vec::new());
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
        match std::str::from_utf8(&bytes) {
            Ok(line) if lines.len() < LINES_LIMIT => lines.push(line.to_owned()),
            Ok(_) => fault = Some(format!("its standard output passes {LINES_LIMIT} lines")),
            Err(_) => fault = Some("a line of its standard output is not UTF-8".to_owned()),
        }
    }
    fault.map_or(Ok(lines), Err)
}

pub(crate) fn said(lines: &[String]) -> Result<Said, String> {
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
    let busy: Vec<&str> = (lines.iter())
        .filter_map(|line| line.strip_prefix("BUSY "))
        .collect();
    let [busy] = busy.as_slice() else {
        return Err(format!(
            "the measure printed {} BUSY lines, and a run has 1",
            busy.len()
        ));
    };
    let (busy_ns, busy_hits, cpu_ns) =
        self::busy(busy).map_err(|fault| format!("the BUSY line: {fault}"))?;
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
    let whole = |target: &str| {
        let found = measures.iter().find(|(known, _)| known == target);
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
        busy_ns,
        busy_hits,
        cpu_ns,
        hit_throughput: whole(HIT_THROUGHPUT)?,
        fill_throughput: whole(FILL_THROUGHPUT)?,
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

fn busy(text: &str) -> Result<(u64, u64, Option<u64>), String> {
    let value = json::parse(text)?;
    let names = [
        "busy_ns",
        "busy_turns",
        "cpu_ns",
        "hits",
        "idle_turns",
        "owner_cpu_ns",
        "phase",
        "span_us",
    ];
    let [
        busy_ns,
        busy_turns,
        cpu_ns,
        hits,
        idle_turns,
        owner_cpu_ns,
        phase,
        span_us,
    ] = value.members(names)?;
    if phase.text() != Some("saturation") {
        return Err("a phase other than saturation".to_owned());
    }
    let whole = |name: &str, value: &Value| {
        (value.whole()).ok_or_else(|| format!("{name} is no whole number of 64 bits"))
    };
    let read = |name: &str, value: &Value| match value {
        Value::Null => Ok(None),
        value => whole(name, value).map(Some),
    };
    whole("busy_turns", busy_turns)?;
    whole("idle_turns", idle_turns)?;
    whole("span_us", span_us)?;
    read("owner_cpu_ns", owner_cpu_ns)?;
    Ok((
        whole("busy_ns", busy_ns)?,
        whole("hits", hits)?,
        read("cpu_ns", cpu_ns)?,
    ))
}

fn measure(text: &str) -> Result<(String, Option<u64>), String> {
    let value = json::parse(text)?;
    let [target, value, _, _, _] = value.members(["target", "value", "low", "high", "members"])?;
    let target = target.text().ok_or("a target that is no string")?;
    Ok((target.to_owned(), value.whole()))
}
