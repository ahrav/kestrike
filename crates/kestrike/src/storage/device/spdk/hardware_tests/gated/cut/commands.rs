use std::io::Write;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use super::super::super::cell::commands::{Var, told};
use super::super::super::cell::ops::Class;
use super::super::super::cell::tools::Printed;
use super::judge::{Cut, Evidence, Verdict, judge};
use super::load::{Given, run};
use super::ring::Stated;

const READ_LIMIT: u64 = 1 << 28;

fn word(var: Var<'_>, name: &str) -> Result<Option<String>, String> {
    let name = format!("KESTRIKE_CELL_CUT_{name}");
    match var(&name).map(std::ffi::OsString::into_string) {
        None => Ok(None),
        Some(Ok(word)) => Ok(Some(word)),
        Some(Err(_)) => Err(format!("{name}: a value in UTF-8")),
    }
}

fn stated<T: FromStr>(var: Var<'_>, name: &str) -> Result<Option<T>, String> {
    let parsed = |word: String| {
        (word.parse().map(Some)).map_err(|_| format!("KESTRIKE_CELL_CUT_{name}: {word:?}"))
    };
    word(var, name)?.map_or(Ok(None), parsed)
}

fn required<T: FromStr>(var: Var<'_>, name: &str) -> Result<T, String> {
    stated(var, name)?.ok_or_else(|| format!("KESTRIKE_CELL_CUT_{name} is not set"))
}

fn given(var: Var<'_>) -> Result<Given, String> {
    let class: String = required(var, "CLASS")?;
    let lengths = class.split_once(':').and_then(|(metadata, body)| {
        Some(Class {
            metadata: metadata.parse().ok()?,
            body: body.parse().ok()?,
        })
    });
    Ok(Given {
        bind: required(var, "BIND")?,
        owner: required(var, "OWNER")?,
        log: required(var, "LOG")?,
        seed: required(var, "SEED")?,
        keys: required(var, "KEYS")?,
        class: lengths.ok_or("KESTRIKE_CELL_CUT_CLASS: <metadata bytes>:<body bytes>")?,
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
            match writeln!(Printed, "CUT-CLIENT {line}") {
                Ok(()) => 0,
                Err(error) => refused(&format!("standard output: {:?}", error.kind()), 1),
            }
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

fn member(record: &str, name: &str) -> Result<String, String> {
    let value: serde_json::Value =
        serde_json::from_str(record).map_err(|error| format!("the record of {name}: {error}"))?;
    let word = value.get(name).and_then(serde_json::Value::as_str);
    word.map(str::to_owned)
        .ok_or_else(|| format!("the record states no {name}"))
}

type Read = (String, String, Result<Stated, String>, Cut, String, usize);

fn evidence(var: Var<'_>) -> Result<Read, String> {
    let kind: String = required(var, "KIND")?;
    let cut = match kind.as_str() {
        "kill" => Cut::Kill {
            signal: stated(var, "SIGNAL")?,
        },
        "takeover" => Cut::Takeover {
            went_by: match word(var, "WENT")? {
                Some(_) => Some(member(&text(var, "WENT")?, "by")?),
                None => None,
            },
            accepted: required::<u8>(var, "ACCEPTED")? == 1,
        },
        other => {
            return Err(format!(
                "KESTRIKE_CELL_CUT_KIND: {other:?}: kill or takeover"
            ));
        }
    };
    let ring: PathBuf = required(var, "RING")?;
    let ring = read(&ring).and_then(|bytes| Stated::read(&bytes));
    let open = member(&text(var, "OPEN")?, "open")?;
    let (load, verify) = (text(var, "LOG")?, text(var, "VERIFIED")?);
    Ok((load, verify, ring, cut, open, required(var, "PUTS")?))
}

pub(crate) fn check_command(var: Var<'_>) -> i32 {
    let (load, verify, ring, cut, open, puts) = match evidence(var) {
        Ok(evidence) => evidence,
        Err(why) => return refused(&why, 2),
    };
    let (verdict, judged) = judge(&Evidence {
        load: &load,
        verify: &verify,
        ring,
        cut,
        open: &open,
        puts,
    });
    let (word, point, reason, status) = match &verdict {
        Verdict::Pass => ("pass", None, None, 0),
        Verdict::Fail(point, why) => ("fail", Some(*point), Some(why.as_str()), 1),
        Verdict::Void(why) => ("void", None, Some(why.as_str()), 3),
    };
    let open = judged.open.map(|held| {
        serde_json::json!({
            "reads": held.reads, "writes": held.writes, "metadata": held.metadata,
            "reservations": held.reservations,
        })
    });
    let line = serde_json::json!({
        "verdict": word, "point": point, "reason": reason, "open": open,
        "look_to_signal_ns": judged.look_to_signal_ns,
        "told_to_shut_ns": judged.told_to_shut_ns, "acked_fills": judged.acked_fills,
        "acked_invalidations": judged.acked_invalidations, "hits": judged.hits_ahead,
        "lost": judged.lost,
    });
    match writeln!(Printed, "CUT {line}") {
        Ok(()) => status,
        Err(error) => refused(&format!("standard output: {:?}", error.kind()), 1),
    }
}
