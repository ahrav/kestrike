use std::collections::BTreeMap;

use serde::Deserialize;

use super::ring::{Held, Stated};

const LOOK_TO_SIGNAL_NS: u64 = 1_000_000;
const SHUT_TO_ACK_NS: u64 = 5_000_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    e: String,
    #[serde(default)]
    seq: u64,
    #[serde(default)]
    op: String,
    #[serde(default)]
    key: u64,
    #[serde(default)]
    version: u64,
    #[serde(default)]
    out: String,
    #[serde(default)]
    word: String,
    at_ns: u64,
}

fn lines(log: &str) -> Result<Vec<Line>, String> {
    let parsed = |(at, line): (usize, &str)| {
        serde_json::from_str(line).map_err(|error| format!("log line {}: {error}", at + 1))
    };
    log.lines().enumerate().map(parsed).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Cut {
    Kill {
        signal: Option<i32>,
    },
    Takeover {
        went_by: Option<String>,
        accepted: bool,
    },
}

pub(crate) struct Evidence<'e> {
    pub(crate) load: &'e str,
    pub(crate) verify: &'e str,
    pub(crate) ring: Result<Stated, String>,
    pub(crate) cut: Cut,
    pub(crate) open: &'e str,
    pub(crate) puts: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    Pass,
    Void(String),
    Fail(u8, String),
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Judged {
    pub(crate) open: Option<Held>,
    pub(crate) look_to_signal_ns: Option<u64>,
    pub(crate) told_to_shut_ns: Option<u64>,
    pub(crate) acked_fills: u64,
    pub(crate) acked_invalidations: u64,
    pub(crate) hits_ahead: u64,
    pub(crate) lost: Vec<(u64, u64, u64)>,
}

fn counted(ring: &Stated, cut: &Cut, judged: &mut Judged) -> Result<(), String> {
    let short = |held: &Held| held.reads < ring.full.reads || held.writes < ring.full.writes;
    let held = match cut {
        Cut::Kill { .. } => {
            let (look, held, signal) = ring.end.ok_or("the ring states no end of the owner")?;
            let took = signal.saturating_sub(look);
            judged.look_to_signal_ns = Some(took);
            if took > LOOK_TO_SIGNAL_NS {
                return Err(format!("{took} ns lie between the look and the signal"));
            }
            held
        }
        Cut::Takeover { went_by, .. } => {
            if went_by.as_deref() != Some("signal") {
                return Err(format!("the successor left its hold by {went_by:?}"));
            }
            let (at, ..) = ring.shut.ok_or("the ring states no shut-out")?;
            let entry = |at: u64| {
                let kept = at.checked_sub(ring.first)?;
                ring.entries.get(usize::try_from(kept).ok()?).copied()
            };
            let told = ring.told.and_then(entry);
            judged.told_to_shut_ns = (told.zip(entry(at)))
                .map(|((told_ns, _), (shut_ns, _))| shut_ns.saturating_sub(told_ns));
            let ahead = at.checked_sub(1).and_then(entry);
            ahead
                .ok_or("the ring holds no entry ahead of the shut-out")?
                .1
        }
    };
    judged.open = Some(held);
    match short(&held) {
        true => Err(format!(
            "{held:?} open stand below the full load {:?}",
            ring.full
        )),
        false => Ok(()),
    }
}

#[derive(Default)]
struct Told {
    fills: Vec<(u64, Option<(usize, u64)>)>,
    invalidated: u64,
    asked: u64,
}

pub(crate) fn judge(evidence: &Evidence<'_>) -> (Verdict, Judged) {
    let mut judged = Judged::default();
    let verdict = judged_of(evidence, &mut judged);
    (verdict.err().unwrap_or(Verdict::Pass), judged)
}

fn judged_of(evidence: &Evidence<'_>, judged: &mut Judged) -> Result<(), Verdict> {
    let ring = (evidence.ring.as_ref()).map_err(|why| Verdict::Void(why.clone()))?;
    counted(ring, &evidence.cut, judged).map_err(Verdict::Void)?;
    let load = lines(evidence.load).map_err(Verdict::Void)?;
    let verify = lines(evidence.verify).map_err(Verdict::Void)?;
    let mut told: BTreeMap<u64, Told> = BTreeMap::new();
    let (mut acks, mut last_reply) = (0, 0);
    for line in load
        .iter()
        .filter(|line| line.e == "sent" || line.e == "ended")
    {
        let key = told.entry(line.key).or_default();
        match (line.e.as_str(), line.op.as_str(), line.out.as_str()) {
            ("sent", "fill", _) => key.fills.push((line.version, None)),
            ("sent", "invalidate", _) => key.asked = key.asked.max(line.version),
            ("ended", "fill", "acked") => {
                acks += 1;
                let sent = key.fills.iter_mut().find(|fill| fill.0 == line.version);
                let fill = sent.ok_or_else(|| {
                    Verdict::Void(format!(
                        "log: fill {} was acknowledged and not sent",
                        line.seq
                    ))
                })?;
                fill.1 = Some((acks, line.at_ns));
                judged.acked_fills += 1;
            }
            ("ended", "invalidate", "acked") => {
                key.invalidated = key.invalidated.max(line.version);
                judged.acked_invalidations += 1;
            }
            ("ended", "get", "hit") => judged.hits_ahead += 1,
            _ => {}
        }
        if line.e == "ended" && matches!(line.out.as_str(), "acked" | "hit" | "miss") {
            last_reply = last_reply.max(line.at_ns);
        }
    }
    if judged.acked_fills == 0 || judged.acked_invalidations == 0 || judged.hits_ahead == 0 {
        let why = "the load holds no acknowledged fill, no hit or no acknowledged invalidation";
        return Err(Verdict::Void(why.to_owned()));
    }
    match &evidence.cut {
        Cut::Kill { signal } if *signal != Some(9) => {
            return Err(Verdict::Fail(
                2,
                format!("the owner's unit ended by {signal:?}"),
            ));
        }
        Cut::Takeover {
            accepted: false, ..
        } => {
            return Err(Verdict::Fail(
                2,
                "the successor's start was refused".to_owned(),
            ));
        }
        Cut::Kill { .. } | Cut::Takeover { .. } => {}
    }
    let behind = |line: &&Line| {
        let shut = ring
            .shut
            .map(|(_, _, unix_ns)| unix_ns.saturating_add(SHUT_TO_ACK_NS));
        line.e == "ended" && line.out == "acked" && shut.is_some_and(|shut| line.at_ns > shut)
    };
    if let Some(line) = load.iter().find(behind) {
        let (op, key) = (&line.op, line.key);
        let why =
            format!("the former owner acknowledged the {op} of key {key} behind its shut-out");
        return Err(Verdict::Fail(5, why));
    }
    let answered = verify
        .iter()
        .filter(|line| line.e == "ended" && line.op == "get");
    let answers: BTreeMap<u64, (&str, u64)> = answered
        .map(|line| (line.key, (line.out.as_str(), line.version)))
        .collect();
    let (mut kept, mut lost) = (0, Vec::new());
    for (key, told) in &told {
        let (out, found) = answers
            .get(key)
            .copied()
            .ok_or_else(|| Verdict::Void(format!("key {key} has no answer of the next owner")))?;
        let top = told.fills.iter().map(|fill| fill.0).max().unwrap_or(0);
        let found = match out {
            "miss" => 0,
            "hit" if found <= told.invalidated => {
                let why = format!(
                    "key {key} answers version {found} at or below its acknowledged invalidation of {}",
                    told.invalidated
                );
                return Err(Verdict::Fail(4, why));
            }
            "hit" if found > top => {
                let why = format!("key {key} answers version {found}, which no fill sent");
                return Err(Verdict::Fail(5, why));
            }
            "hit" => found,
            "mismatched" => {
                let why = format!("key {key} answers bytes of no whole version");
                return Err(Verdict::Fail(5, why));
            }
            other => {
                let why = format!("key {key}: the next owner's answer reads {other:?}");
                return Err(Verdict::Void(why));
            }
        };
        // Sending an invalidation permits loss of that key's versions at or below the invalidation version.
        let excused = told.invalidated.max(told.asked);
        for (version, acked) in &told.fills {
            match acked {
                Some((order, _)) if found >= *version => kept = kept.max(*order),
                Some((order, at_ns)) if *version > excused => {
                    lost.push((*order, *key, *version, *at_ns));
                }
                Some(_) | None => {}
            }
        }
    }
    let first = lost.iter().map(|(order, ..)| *order).min();
    if first.is_some_and(|first| kept > first.saturating_add(evidence.puts)) {
        let why = "an acknowledged fill is missing and a fill acknowledged behind it is kept";
        return Err(Verdict::Fail(4, why.to_owned()));
    }
    let since = |(_, key, version, at_ns): &(usize, u64, u64, u64)| {
        (*key, *version, last_reply.saturating_sub(*at_ns))
    };
    judged.lost = lost.iter().map(since).collect();
    match evidence.open {
        "warm" => Ok(()),
        open => Err(Verdict::Fail(
            4,
            format!("the next owner's open reads {open}"),
        )),
    }
}
