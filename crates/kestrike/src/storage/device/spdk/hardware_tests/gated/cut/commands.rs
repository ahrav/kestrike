use std::path::{Path, PathBuf};
use std::str::FromStr;

use super::super::super::cell::commands::{Var, told};
use super::super::super::cell::inputs::Reader;
use super::super::super::cell::measure::tagged;
use super::super::super::cell::ops::Class;
use super::super::super::cell::tools::Printed;
use super::judge::{Cut, Evidence, Verdict, judge, most_lost};
use super::load::{Given, run};
use super::ring::{Held, Named, Stated};

const READ_LIMIT: u64 = 1 << 28;
const KEYS_MOST: u64 = 1 << 16;

fn stated<T: FromStr>(var: Var<'_>, name: &str) -> Result<Option<T>, String> {
    let short = format!("CUT_{name}");
    let parsed = |word: String| {
        (word.parse()).map_err(|_| Reader::refused(&short, &word, "a value of its kind"))
    };
    Reader(var).set(&short)?.map(parsed).transpose()
}

fn required<T: FromStr>(var: Var<'_>, name: &str) -> Result<T, String> {
    let unset = || format!("{} is not set", Reader::name(&format!("CUT_{name}")));
    stated(var, name)?.ok_or_else(unset)
}

fn given(var: Var<'_>) -> Result<Given, String> {
    let class: String = required(var, "CLASS")?;
    let lengths = class.split_once(':').and_then(|(metadata, body)| {
        Some(Class {
            metadata: usize::try_from(metadata.parse::<u32>().ok()?).ok()?,
            body: usize::try_from(body.parse::<u32>().ok()?).ok()?,
        })
    });
    let keys = required(var, "KEYS")?;
    if !(1..=KEYS_MOST).contains(&keys) {
        let rule = format!("1 to {KEYS_MOST}");
        return Err(Reader::refused("CUT_KEYS", &keys.to_string(), &rule));
    }
    Ok(Given {
        named: (required(var, "RUN")?, required(var, "CYCLE")?),
        bind: required(var, "BIND")?,
        owner: required(var, "OWNER")?,
        log: required(var, "LOG")?,
        seed: required(var, "SEED")?,
        keys,
        class: lengths
            .ok_or_else(|| Reader::refused("CUT_CLASS", &class, "<metadata bytes>:<body bytes>"))?,
        gets: required(var, "GETS")?,
        puts: required(var, "PUTS")?,
        fills: stated(var, "FILLS")?.unwrap_or(0),
        control: stated(var, "CONTROL")?,
        steady_ms: stated(var, "STEADY_MS")?.unwrap_or(0),
        limit_s: required(var, "LIMIT_S")?,
        verify: stated(var, "VERIFY")?,
    })
}

fn refused(why: &str, status: i32) -> i32 {
    told(format_args!("cut: {why}"));
    status
}

fn printed(tag: &str, line: &serde_json::Value, status: i32) -> i32 {
    match tagged(&mut Printed, tag, &line.to_string()) {
        Ok(()) => status,
        Err(error) => refused(&format!("standard output: {:?}", error.kind()), 1),
    }
}

pub(crate) fn client_command(var: Var<'_>) -> i32 {
    let given = match given(var) {
        Ok(given) => given,
        Err(why) => return refused(&why, 2),
    };
    match run(&given) {
        Ok(tally) => {
            let line = serde_json::json!({
                "acked_fills": tally.acked_fills, "hits": tally.hits,
                "acked_invalidations": tally.acked_invalidations, "ended": tally.ended,
            });
            printed("CUT-CLIENT", &line, 0)
        }
        Err(why) => refused(&why, 1),
    }
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    let refused = |error: std::io::Error| format!("{}: {:?}", path.display(), error.kind());
    let length = std::fs::metadata(path).map_err(refused)?.len();
    if length > READ_LIMIT {
        return Err(format!(
            "{}: {length} bytes pass {READ_LIMIT}",
            path.display()
        ));
    }
    std::fs::read(path).map_err(refused)
}

fn text(var: Var<'_>, name: &str) -> Result<String, String> {
    let path: PathBuf = required(var, name)?;
    String::from_utf8(read(&path)?).map_err(|_| format!("{}: text in UTF-8", path.display()))
}

/// The run and the cycle that `record` states, beside its word `name`.
pub(super) fn stated_by(record: &str, name: &str) -> Result<(Named, String), String> {
    let value: serde_json::Value =
        serde_json::from_str(record).map_err(|error| format!("the record of {name}: {error}"))?;
    let word = |name| value.get(name).and_then(serde_json::Value::as_str);
    let cycle = value.get("cycle").and_then(serde_json::Value::as_u64);
    let stated = word("run").zip(cycle).zip(word(name));
    stated
        .map(|((run, cycle), word)| ((run.to_owned(), cycle), word.to_owned()))
        .ok_or_else(|| format!("the record states no run, no cycle or no {name}"))
}

struct Read {
    load: String,
    verify: String,
    ring: Result<Stated, String>,
    full: Held,
    cut: Cut,
    open: Option<(Named, String)>,
}

fn evidence(var: Var<'_>) -> Result<Read, String> {
    let kind: String = required(var, "KIND")?;
    let cut = match kind.as_str() {
        "kill" => Cut::Kill {
            signal: required(var, "SIGNAL")?,
        },
        "takeover" => Cut::Takeover {
            // A went record that does not read states no way out of the hold, which the judge voids.
            went: match stated::<PathBuf>(var, "WENT")? {
                Some(_) => stated_by(&text(var, "WENT")?, "by").ok(),
                None => None,
            },
            accepted: required::<u8>(var, "ACCEPTED")? == 1,
        },
        other => return Err(Reader::refused("CUT_KIND", other, "kill or takeover")),
    };
    let ring: PathBuf = required(var, "RING")?;
    let ring = read(&ring).and_then(|bytes| Stated::read(&bytes));
    let full = super::full_of(&text(var, "RECORD")?)?;
    let load = text(var, "LOG")?;
    // A successor whose start was refused leaves no open record and answers no verification.
    let (verify, open) = match cut {
        Cut::Takeover {
            accepted: false, ..
        } => (String::new(), None),
        Cut::Kill { .. } | Cut::Takeover { .. } => (
            text(var, "VERIFIED")?,
            Some(stated_by(&text(var, "OPEN")?, "open")?),
        ),
    };
    Ok(Read {
        load,
        verify,
        ring,
        full,
        cut,
        open,
    })
}

fn counts(held: Held) -> serde_json::Value {
    serde_json::json!({
        "reads": held.reads, "writes": held.writes, "metadata": held.metadata,
        "reservations": held.reservations,
    })
}

pub(crate) fn check_command(var: Var<'_>) -> i32 {
    let read = match evidence(var) {
        Ok(read) => read,
        Err(why) => return refused(&why, 2),
    };
    let full = read.full;
    let (verdict, judged) = judge(&Evidence {
        load: &read.load,
        verify: &read.verify,
        ring: read.ring,
        full,
        cut: read.cut,
        open: (read.open.as_ref()).map(|(named, open)| (named.clone(), open.as_str())),
    });
    let (word, point, reason, status) = match &verdict {
        Verdict::Pass => ("pass", None, None, 0),
        Verdict::Fail(point, why) => ("fail", Some(*point), Some(why.as_str()), 1),
        Verdict::Void(why) => ("void", None, Some(why.as_str()), 3),
    };
    let (acked, burst) = (judged.acked, judged.burst);
    let line = serde_json::json!({
        "verdict": word, "point": point, "reason": reason,
        "open": judged.open.map(counts), "full": counts(full),
        "look_to_signal_ns": judged.look_to_signal_ns,
        "ahead_to_shut_ns": judged.ahead_to_shut_ns, "told_to_shut_ns": judged.told_to_shut_ns,
        "acked_fills": acked.fills, "acked_invalidations": acked.invalidations, "hits": acked.hits,
        "burst": [burst.fills, burst.invalidations, burst.hits],
        "lost": judged.lost, "most_lost": most_lost(),
    });
    printed("CUT", &line, status)
}
