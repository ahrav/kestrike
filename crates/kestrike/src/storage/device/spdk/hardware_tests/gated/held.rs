//! A held-Report history: one gated owner serves a load while a [`Late`](super::late::Late) holds its Reports'
//! completions, and [`judged`] reads the load's requests beside the wrapper's lines.
//!
//! - COMPUTED-END: the judge computes the serving window's end from the submission reading of the last Report
//!   delivered in time before the first late one. The requests and the wrapper's lines are its only inputs.
//! - ONE-FLIGHT: the load is one caller on the owner's socket, which asks its next request when the last is
//!   answered. The gated owner's wire client keeps a request through a closed window for its wait of 5 s, so
//!   the caller reads a closed window as a span with no answer, and the judge reads that span.
//! - EACH-300-MS: a run holds each Report for the plan's length from its own submission, which frees the two
//!   reservation commands during the run. The owner therefore submits a Report near the computed end, and that
//!   Report's reply arrives late after the end: the reply an owner renewing on late replies would admit there.
//!   Two Reports held for a whole run of 13 s are a window old at their replies and renew nothing under either
//!   owner.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::super::cell::channel::{Call, Remote, Replied};
use super::super::cell::measure::clock_us;
use super::super::cell::ops::{Op, Request};
use super::late::Line;
use super::owner::boot_ticks;

/// The three histories, by where the run of late Reports ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum History {
    /// One late Report, and a Report in time ahead of the computed end.
    One,
    /// A run of late Reports that a Report in time follows ahead of the computed end.
    Short,
    /// A run of late Reports that lasts past the computed end.
    Past,
}

/// One request of the load. Both readings are in microseconds of the clock the wrapper's lines carry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Asked {
    pub(crate) op: &'static str,
    pub(crate) key: u64,
    pub(crate) submitted_us: u64,
    pub(crate) answered_us: u64,
    /// The answer's word: `hit`, `miss` and `acked` are admissions, every other word a refusal.
    pub(crate) answer: String,
    /// The status the owner stated beside a refusal, where the channel carries one.
    pub(crate) status: Option<String>,
}

impl Asked {
    pub(crate) fn admitted(&self) -> bool {
        matches!(self.answer.as_str(), "hit" | "miss" | "acked")
    }
}

/// The admissions and refusals answered in one span of [`BIN_US`], counted from the base.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Bin {
    pub(crate) admitted: u64,
    pub(crate) refused: u64,
}

pub(crate) const BIN_US: u64 = 100_000;
/// The judge's allowance for an answer's road from the owner's reading to the caller's: a request submitted
/// before the computed end may be answered this many microseconds after it.
pub(crate) const ROAD_US: u64 = 20_000;
/// The bins a history states: ten minutes. A later request counts in the last one.
const BINS: u64 = 6_000;
/// The findings on single requests a history states one by one; it counts the others.
const FINDINGS: usize = 40;

/// A history's answer. Each reading is in microseconds; `findings` is empty for a history that holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Judged {
    /// The submission reading of the last Report in time ahead of the first late one.
    pub(crate) base_us: u64,
    /// The computed end of the serving window: the base plus the window.
    pub(crate) end_us: u64,
    /// The numbers of the late Reports.
    pub(crate) late: Vec<u64>,
    /// The first Report in time behind the first late one: its number, submission and delivery readings.
    pub(crate) returned: Option<(u64, u64, u64)>,
    /// The submission and answer readings of the first refused request.
    pub(crate) first_refusal: Option<(u64, u64)>,
    /// The submission and answer readings of the last admission answered ahead of the return.
    pub(crate) last_admission: Option<(u64, u64)>,
    /// The submission and answer readings of the first admission answered behind the return.
    pub(crate) first_behind: Option<(u64, u64)>,
    /// The bins of the requests answered at or after the base, by answer reading.
    pub(crate) bins: Vec<Bin>,
    /// The longest request: its submission and answer readings.
    pub(crate) longest: Option<(u64, u64)>,
    pub(crate) findings: Vec<String>,
}

/// Whether the caller received `line`'s completion within `deadline_us` of the Report's submission.
fn timely(line: &Line, deadline_us: u64) -> bool {
    match (line.handed, line.submitted_us, line.handed_us) {
        (true, Some(submitted), Some(handed)) => handed.saturating_sub(submitted) <= deadline_us,
        _ => false,
    }
}

/// Whether `line` is of a late Report: one the caller received past the deadline, or one the plan held whose
/// completion the caller never received. A Report that the plan passed and the stop found outstanding is neither
/// late nor in time.
fn late(line: &Line, deadline_us: u64) -> bool {
    !timely(line, deadline_us) && (line.handed || line.release_us.is_some())
}

/// Judges `history` over the load's `requests` and the wrapper's `lines`, under a serving window of `window_us`
/// and a Report deadline of `deadline_us`.
///
/// A finding is: a Report in time that reaches the owner on the other side of the computed end than the history
/// states; another count of late Reports than one in [`History::One`]; a refused request, or one answered more
/// than the deadline after its submission, outside the span from the computed end to the return's delivery; in
/// [`History::Past`], an admission answered inside that span, where the request was submitted at or after the
/// end or answered more than [`ROAD_US`] after it; and no admission within the deadline after the return.
///
/// # Errors
///
/// Returns why the record holds no history to judge: no late Report, or no Report in time ahead of the first
/// late one.
pub(crate) fn judged(
    history: History,
    requests: &[Asked],
    lines: &[Line],
    (window_us, deadline_us): (u64, u64),
) -> Result<Judged, String> {
    let first_late = (lines.iter())
        .position(|line| late(line, deadline_us))
        .ok_or("the record holds no late Report")?;
    let base = (lines[..first_late].iter().rev())
        .find_map(|line| line.submitted_us)
        .ok_or("no Report in time stands ahead of the first late one")?;
    let end = base.saturating_add(window_us);
    let late: Vec<u64> = (lines.iter())
        .filter(|line| late(line, deadline_us))
        .map(|line| line.number)
        .collect();
    let returned = (lines[first_late..].iter())
        .find(|line| timely(line, deadline_us))
        .and_then(|line| Some((line.number, line.submitted_us?, line.handed_us?)));
    let back = returned.map_or(u64::MAX, |(.., handed)| handed);
    let mut findings = Vec::new();
    match (history, returned) {
        (_, None) => findings.push("no Report in time follows the late ones".to_owned()),
        (History::One | History::Short, Some((number, _, handed))) if handed >= end => {
            findings.push(format!(
                "Report {number} in time reached the owner at {handed}, at or behind the computed end {end}"
            ));
        }
        (History::Past, Some((number, _, handed))) if handed < end => findings.push(format!(
            "Report {number} in time reached the owner at {handed}, ahead of the computed end {end}"
        )),
        _ => {}
    }
    if history == History::One && late.len() != 1 {
        findings.push(format!(
            "{} Reports are late, where the history holds one",
            late.len()
        ));
    }
    // The span in which the owner serves nothing: from the computed end to the return's delivery.
    let closed = history == History::Past && end < back;
    let mut more = 0_u64;
    let mut found = |findings: &mut Vec<String>, what: &str, asked: &Asked| {
        if findings.len() >= FINDINGS {
            more += 1;
            return;
        }
        let Asked {
            op,
            key,
            submitted_us,
            answered_us,
            answer,
            status,
        } = asked;
        findings.push(format!(
            "{what}: {op} of key {key}, submitted {submitted_us}, answered {answered_us} as {answer} {status:?}"
        ));
    };
    for asked in requests {
        let (submitted, answered) = (asked.submitted_us, asked.answered_us);
        let behind = submitted >= end || answered > end.saturating_add(ROAD_US);
        if asked.admitted() && closed && answered <= back && behind {
            found(&mut findings, "admitted behind the computed end", asked);
        }
        // A request the closed span covers waits for the return.
        let across = closed && answered > end && submitted <= back;
        if !asked.admitted() && !across {
            found(&mut findings, "refused while the window stood", asked);
        }
        if answered.saturating_sub(submitted) > deadline_us && !across {
            let what = "kept longer than the Report deadline while the window stood";
            found(&mut findings, what, asked);
        }
    }
    if more > 0 {
        findings.push(format!("{more} findings more"));
    }
    let ends = |asked: &Asked| (asked.submitted_us, asked.answered_us);
    let first_refusal = (requests.iter()).find(|asked| !asked.admitted()).map(ends);
    let last_admission = (requests.iter().rev())
        .find(|asked| asked.admitted() && asked.answered_us <= back)
        .map(ends);
    let first_behind = (requests.iter())
        .find(|asked| asked.admitted() && asked.answered_us > back)
        .map(ends);
    match first_behind {
        None if history == History::Past && returned.is_some() => {
            findings.push("no request is admitted behind the return".to_owned());
        }
        Some((_, answered)) if closed && answered.saturating_sub(back) > deadline_us => {
            findings.push(format!(
                "the first admission behind the return at {back} is answered at {answered}, more than \
                 the Report deadline behind it"
            ));
        }
        _ => {}
    }
    let longest = (requests.iter())
        .max_by_key(|asked| asked.answered_us.saturating_sub(asked.submitted_us))
        .map(ends);
    let mut bins: Vec<Bin> = Vec::new();
    for asked in requests.iter().filter(|asked| asked.answered_us >= base) {
        let at = ((asked.answered_us - base) / BIN_US).min(BINS - 1) as usize;
        if bins.len() <= at {
            bins.resize(at + 1, Bin::default());
        }
        match asked.admitted() {
            true => bins[at].admitted += 1,
            false => bins[at].refused += 1,
        }
    }
    Ok(Judged {
        base_us: base,
        end_us: end,
        late,
        returned,
        first_refusal,
        last_admission,
        first_behind,
        bins,
        longest,
        findings,
    })
}

/// The answer of a history as text, each reading in milliseconds behind the base: the computed end, the return,
/// the first refusal, the last admission ahead of the return, the first admission behind it, the requests
/// admitted and refused in each span of 100 ms, each Report with its verdict, and the findings.
pub(crate) fn stated(judged: &Judged, lines: &[Line], deadline_us: u64) -> String {
    use std::fmt::Write as _;
    let ms = |at: u64| {
        let behind = i128::from(at) - i128::from(judged.base_us);
        format!("{:.1}", behind as f64 / 1_000.0)
    };
    let pair = |ends: Option<(u64, u64)>| {
        ends.map_or("none".to_owned(), |(submitted, answered)| {
            format!("submitted {} answered {}", ms(submitted), ms(answered))
        })
    };
    let mut text = String::new();
    let _ = writeln!(
        text,
        "base {} us, computed end {} ms",
        judged.base_us,
        ms(judged.end_us)
    );
    let returned = judged
        .returned
        .map_or("none".to_owned(), |(number, submitted, handed)| {
            format!(
                "Report {number} submitted {} delivered {}",
                ms(submitted),
                ms(handed)
            )
        });
    let _ = writeln!(text, "return: {returned}");
    let _ = writeln!(text, "first refusal: {}", pair(judged.first_refusal));
    let _ = writeln!(
        text,
        "last admission ahead of the return: {}",
        pair(judged.last_admission)
    );
    let _ = writeln!(
        text,
        "first admission behind the return: {}",
        pair(judged.first_behind)
    );
    let _ = writeln!(text, "longest request: {}", pair(judged.longest));
    let _ = writeln!(
        text,
        "requests by 100 ms of their answer: span, admitted, refused"
    );
    for (at, bin) in judged.bins.iter().enumerate() {
        let _ = writeln!(
            text,
            "  {:>6.1} s {:>7} {:>7}",
            at as f64 / 10.0,
            bin.admitted,
            bin.refused
        );
    }
    let _ = writeln!(text, "Reports: number, submitted, delivered, verdict");
    for line in lines {
        let at = |reading: Option<u64>| reading.map_or("none".to_owned(), ms);
        let verdict = match (timely(line, deadline_us), late(line, deadline_us)) {
            (true, _) => "in time",
            (false, true) => "late",
            (false, false) => "outstanding",
        };
        let (submitted, handed) = (at(line.submitted_us), at(line.handed_us));
        let _ = writeln!(
            text,
            "  {:>5} {submitted:>10} {handed:>10} {verdict}",
            line.number
        );
    }
    let _ = writeln!(text, "findings: {}", judged.findings.len());
    for finding in &judged.findings {
        let _ = writeln!(text, "  {finding}");
    }
    text
}

/// The Report deadline of a held history, in microseconds: the least the gated tenure admits.
pub(crate) const DEADLINE_US: u64 = super::owner::DEADLINE_FLOOR_US;
/// The keys the load asks, at most, of the exercise's.
const LOAD_KEYS: u64 = 12;

/// The boot clock in microseconds, which the gated owner serves by.
pub(crate) fn boot_us() -> Option<u64> {
    boot_ticks().map(|ticks| ticks / 1_000)
}

/// The load's request of `turn` over `keys` keys of class 0: a fill of each key, then gets, and at each 32nd turn
/// an invalidation of a key's version with the fill of its next version after it.
pub(crate) fn request(turn: u64, keys: u64) -> Request {
    let keys = keys.clamp(1, LOAD_KEYS);
    let asked = |op, key, version| Request {
        op,
        key,
        version,
        class: 0,
    };
    if turn < keys {
        return asked(Op::Fill, turn, 1);
    }
    let turn = turn - keys;
    let (round, at) = (turn / 32, turn % 32);
    let (key, version) = (round % keys, 1 + round / keys);
    match at {
        30 => asked(Op::Invalidate, key, version),
        31 => asked(Op::Fill, key, version + 1),
        at => asked(Op::Get, (key + 1 + at) % keys, 0),
    }
}

fn word(replied: &Replied) -> &'static str {
    match replied {
        Replied::Acked => "acked",
        Replied::Hit {
            judged_error: false,
            ..
        } => "hit",
        Replied::Hit {
            judged_error: true, ..
        } => "hit-judged-error",
        Replied::Miss => "miss",
        Replied::Refused => "refused",
        Replied::Error => "error",
        Replied::Mismatched => "mismatched",
        Replied::Foreign => "foreign",
    }
}

/// Where a history's load runs and what it asks.
pub(crate) struct Load<'l> {
    pub(crate) dir: &'l Path,
    pub(crate) run: &'l str,
    pub(crate) cycle: u64,
    /// The bytes of the largest class's record, which bound a reply.
    pub(crate) largest: usize,
    pub(crate) keys: u64,
    /// The bound of the wait for the owner's socket and of each request's wait.
    pub(crate) limit: Duration,
}

/// One caller on the owner's socket asks [`request`] in turn for `load_us` microseconds of the boot clock and
/// stamps each request's submission and answer on that clock. The caller sets `started` at its first answer,
/// and stops at a request with no reply and once `ended` is set. Returns the requests and why the load stopped
/// short, `None` for a load that ran its length.
pub(crate) fn load(
    load: &Load<'_>,
    load_us: u64,
    (started, ended): (&AtomicBool, &AtomicBool),
) -> (Vec<Asked>, Option<String>) {
    let clock = || (!ended.load(Ordering::Acquire)).then(clock_us).flatten();
    let mut asked = Vec::new();
    let scope = (load.run, load.cycle);
    let mut remote = match Remote::adopt(load.dir, scope, load.largest, (clock, load.limit)) {
        Ok(remote) => remote,
        Err(why) => return (asked, Some(why)),
    };
    let unread = || Some("the boot clock gave no reading".to_owned());
    let Some(start) = boot_us() else {
        return (asked, unread());
    };
    for turn in 0.. {
        let Some(submitted_us) = boot_us() else {
            return (asked, unread());
        };
        if submitted_us.saturating_sub(start) >= load_us {
            break;
        }
        let request = request(turn, load.keys);
        let reply = remote.call(request);
        let Some(answered_us) = boot_us() else {
            return (asked, unread());
        };
        let answer = match &reply {
            Ok(reply) => word(&reply.replied).to_owned(),
            Err(why) => format!("no reply: {why}"),
        };
        asked.push(Asked {
            op: request.op.word(),
            key: request.key,
            submitted_us,
            answered_us,
            answer,
            status: remote.refused_as().map(str::to_owned),
        });
        if let Err(why) = reply {
            return (asked, Some(why));
        }
        started.store(true, Ordering::Release);
    }
    (asked, None)
}
