use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::state;
use super::acts::{BOOTS, SPAN_US};
use super::director::Act;
use super::verdict::{FORM, Line, Open, lines};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Got {
    pub(crate) end_us: u64,
    pub(crate) latency_us: u64,
    pub(crate) wrong: bool,
}

type Row<'l> = (u64, u64, u64, &'l str, u64, u64, &'l str);

pub(crate) fn gets(text: &str) -> Result<Vec<Got>, String> {
    let mut gets = Vec::new();
    for (at, line) in text.lines().enumerate() {
        if line.starts_with('{') {
            continue;
        }
        let malformed = || format!("samples: line {} is no row", at + 1);
        let (intended_us, _, end_us, op, _, _, outcome): Row<'_> =
            serde_json::from_str(line).map_err(|_| malformed())?;
        let latency_us = end_us.checked_sub(intended_us).ok_or_else(malformed)?;
        let wrong = match (op, outcome) {
            ("get", "hit") => false,
            ("get", "mismatched") => true,
            ("get", "miss" | "refused" | "error") | ("fill", "acked" | "refused" | "error") => {
                continue;
            }
            _ => return Err(malformed()),
        };
        gets.push(Got {
            end_us,
            latency_us,
            wrong,
        });
    }
    Ok(gets)
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Tenure<'g> {
    pub(crate) number: u64,
    pub(crate) open: Open,
    pub(crate) records: u64,
    pub(crate) window_end_us: Option<u64>,
    pub(crate) gets: &'g [Got],
}

fn span(gets: &[Got], from_us: u64, span_us: u64) -> Value {
    let within = |got: &&Got| got.end_us >= from_us && got.end_us - from_us < span_us;
    let compared = gets.iter().filter(within).count();
    let hits = gets.iter().filter(within).filter(|got| !got.wrong);
    let mut hits: Vec<u64> = hits.map(|got| got.latency_us).collect();
    hits.sort_unstable();
    let rank = (hits.len() * 99).div_ceil(100);
    let wrong = compared - hits.len();
    let mut span =
        json!({ "span_us": span_us, "hits": hits.len(), "compared": compared, "wrong": wrong });
    if let Some(p99) = rank.checked_sub(1).and_then(|at| hits.get(at)) {
        span["p99_us"] = json!(p99);
    }
    span
}

fn opened(tenure: &Tenure<'_>) -> Value {
    let open = match tenure.open {
        Open::First => "first",
        Open::Warm => "warm",
        Open::Cold => "cold",
    };
    let hits = tenure.gets.iter().filter(|got| !got.wrong);
    let wrong = tenure.gets.iter().filter(|got| got.wrong).count();
    let mut opened = json!({
        "tenure": tenure.number,
        "open": open,
        "records": tenure.records,
        "compared": tenure.gets.len(),
        "wrong": wrong,
    });
    if let Some(first) = hits.map(|got| got.end_us).min() {
        opened["first_hit_us"] = json!(first);
    }
    opened
}

pub(crate) fn act_line(
    (boot, process): (&str, u64),
    (act, at_us): (Act, u64),
    stopped: &Tenure<'_>,
    (beside, served): (usize, &[Got]),
    again: Option<&Tenure<'_>>,
) -> Value {
    let hits = stopped.gets.iter().filter(|got| !got.wrong);
    let mut halted = json!({ "tenure": stopped.number, "hits": hits.clone().count() });
    if let Some(last) = hits.map(|got| got.end_us).max() {
        halted["last_hit_us"] = json!(last);
    }
    if let Some(end) = stopped.window_end_us {
        halted["window_end_us"] = json!(end);
    }
    let from = at_us.saturating_sub(SPAN_US);
    let mut line = json!({
        "line": "act",
        "boot": boot,
        "process": process,
        "kind": act.kind.word(),
        "owner": act.owner,
        "at_us": at_us,
        "stopped": halted,
        "serving": {
            "owner": beside,
            "ahead": span(served, from, at_us - from),
            "behind": span(served, at_us, SPAN_US),
        },
    });
    if let Some(cut) = act.cut {
        line["cut"] = json!(cut);
    }
    if let Some(again) = again {
        line["again"] = opened(again);
    }
    line
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stated {
    pub(crate) run: String,
    pub(crate) boot: String,
    pub(crate) process: u64,
    pub(crate) commit: String,
    pub(crate) binary_sha256: String,
    pub(crate) serial: String,
    pub(crate) by_unit: bool,
    pub(crate) pace: u64,
    pub(crate) of_rate: u64,
    pub(crate) pages_total: u64,
    pub(crate) pages_free: u64,
    pub(crate) an_end_keeps: u64,
}

impl Stated {
    pub(crate) fn carried(&self) -> u64 {
        self.pages_free.checked_div(self.an_end_keeps).unwrap_or(0)
    }
}

pub(crate) fn start_line(stated: &Stated, owners: &[Tenure<'_>]) -> Value {
    let by = match stated.by_unit {
        true => "unit",
        false => "hand",
    };
    json!({
        "line": "start",
        "form": FORM,
        "run": stated.run,
        "boot": stated.boot,
        "process": stated.process,
        "commit": stated.commit,
        "binary_sha256": stated.binary_sha256,
        "serial": stated.serial,
        "started_by": by,
        "owners": owners.len(),
        "pace": { "an_owner": stated.pace, "of_rate": stated.of_rate },
        "hugepages": {
            "total": stated.pages_total,
            "free": stated.pages_free,
            "an_end_keeps": stated.an_end_keeps,
            "ends_carried": stated.carried(),
        },
        "opened": owners.iter().map(opened).collect::<Vec<Value>>(),
    })
}

pub(crate) fn kill_line((boot, process): (&str, u64), at_us: u64) -> Value {
    json!({ "line": "kill", "boot": boot, "process": process, "at_us": at_us })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Resume {
    Play { process: u64, acts: usize },
    Over { process: u64 },
    Killed,
}

pub(crate) fn resume(record: &[u8], boot: &str) -> Result<Resume, String> {
    let (mut process, mut acts, mut killed) = (0, 0, false);
    let (mut played, mut within) = (Vec::<&str>::new(), "");
    let lines = lines(record)?;
    for line in &lines {
        match line {
            Line::Start(start) => (process, within) = (start.process, start.boot.as_str()),
            Line::Act(_) | Line::Kill => {
                if !played.contains(&within) {
                    played.push(within);
                }
                let kill = matches!(line, Line::Kill);
                acts += usize::from(within == boot && !kill);
                killed |= within == boot && kill;
            }
        }
    }
    let process = process + 1;
    let others = played.iter().filter(|other| **other != boot).count();
    Ok(match (killed, others >= BOOTS) {
        (true, _) => Resume::Killed,
        (false, true) => Resume::Over { process },
        (false, false) => Resume::Play { process, acts },
    })
}

pub(crate) struct Record(File);

impl Record {
    pub(crate) fn open(dir: &Path, name: &str) -> io::Result<Self> {
        if Path::new(name).file_name() != Some(name.as_ref()) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let file = OpenOptions::new()
            .append(true)
            .create(true)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o600)
            .open(dir.join(name))?;
        if !file.metadata()?.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        state::sync_directory(dir)?;
        Ok(Self(file))
    }

    pub(crate) fn append(&mut self, line: &Value) -> io::Result<()> {
        self.0.write_all(format!("{line}\n").as_bytes())?;
        self.0.sync_data()
    }
}
