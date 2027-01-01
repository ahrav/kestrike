//! This module checks one load's request history against the wrapper's records when the wrapper delays `Report` completions.
//!
//! In the 13 s run, the wrapper's 300 ms delay frees both reservation commands in time for the owner to submit a `Report` near the serving window's end. Its reply arrives after the window closes. The judge flags admissions between closure and the next timely `Report`.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::super::cell::channel::{Call, Remote, Replied};
use super::super::cell::measure::clock_us;
use super::super::cell::ops::{Op, Request};
use super::late::Line;
use super::owner::boot_ticks;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum History {
    One,
    Short,
    Past,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Asked {
    pub(crate) op: &'static str,
    pub(crate) key: u64,
    pub(crate) submitted_us: u64,
    pub(crate) answered_us: u64,
    /// Microseconds the caller's thread spent waiting for a processor during the request.
    pub(crate) unplaced_us: u64,
    pub(crate) answer: String,
    pub(crate) status: Option<String>,
}

impl Asked {
    /// A get is admitted by a hit or a miss, and a mutation by its acknowledgment. Another pair of an act and its answer is none that the owner gives.
    pub(crate) fn admitted(&self) -> bool {
        let answer = self.answer.as_str();
        match self.op == Op::Get.word() {
            true => matches!(answer, "hit" | "miss"),
            false => answer == "acked",
        }
    }

    /// The gated owner answers an act that it refuses with `refused` or `error`. Every word beside these and the admissions is an answer that no state of the window explains: bytes that fail their check, an owner of another run, or no reply.
    ///
    /// Limit: an `error` shows that the owner gave no acknowledgment, and no more.
    fn refused(&self) -> bool {
        matches!(self.answer.as_str(), "refused" | "error")
    }

    fn ready_us(&self) -> u64 {
        self.answered_us.saturating_sub(self.unplaced_us)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Bin {
    pub(crate) admitted: u64,
    pub(crate) refused: u64,
}

pub(crate) const BIN_US: u64 = 100_000;
/// Time allowed for an answer to travel from the owner to the caller.
pub(crate) const ROAD_US: u64 = 20_000;
const BINS: u64 = 6_000;
const FINDINGS: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Judged {
    pub(crate) last_timely_before_us: u64,
    pub(crate) end_us: u64,
    pub(crate) late: Vec<u64>,
    pub(crate) first_timely_behind: Option<(u64, u64, u64)>,
    pub(crate) first_refusal: Option<(u64, u64)>,
    pub(crate) last_admission: Option<(u64, u64)>,
    pub(crate) first_behind: Option<(u64, u64)>,
    pub(crate) bins: Vec<Bin>,
    pub(crate) longest: Option<(u64, u64)>,
    pub(crate) findings: Vec<String>,
}

/// What the readings of a Report's line show of its delivery. A release that the plan gave it is no delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Delivery {
    /// Two readings no more than the deadline apart.
    InTime,
    /// Two readings more than the deadline apart.
    Late,
    /// The owner received it, and one of its two times is unread: it can have been in time or late.
    Unread,
    /// The owner never received it, so it gave the owner no window.
    Outstanding,
}

fn delivery(line: &Line, deadline_us: u64) -> Delivery {
    match (line.handed, line.submitted_us, line.handed_us) {
        (false, ..) => Delivery::Outstanding,
        (true, Some(submitted), Some(handed))
            if handed.saturating_sub(submitted) <= deadline_us =>
        {
            Delivery::InTime
        }
        (true, Some(_), Some(_)) => Delivery::Late,
        (true, ..) => Delivery::Unread,
    }
}

/// The earliest push and the latest submission that the readings leave each Report, in the order of submission. An unread push stands behind the line's pickup, or else behind its submission, or else behind the last submission read ahead of it. An earlier Report's push is no bound, since a later Report can end first. An unread submission stands ahead of each reading of its own line and of each line behind it, also where those lines are themselves unread. A Report whose earliest push lies more than the deadline behind its latest submission was late.
fn bounds(lines: &[Line]) -> Vec<(u64, u64)> {
    let mut ahead = 0;
    let pushed = lines.iter().map(|line| {
        ahead = line.submitted_us.unwrap_or(ahead);
        (line.handed_us.or(line.ended_us)).unwrap_or(ahead)
    });
    let mut bounds: Vec<(u64, u64)> = pushed.map(|push| (push, 0)).collect();
    let mut behind = u64::MAX;
    for (line, (_, latest)) in lines.iter().zip(&mut bounds).rev() {
        let read = [line.submitted_us, line.ended_us, line.handed_us];
        behind = read.into_iter().flatten().fold(behind, u64::min);
        *latest = line.submitted_us.unwrap_or(behind);
    }
    bounds
}

/// The microseconds of `from..to` that lie in the stretches `away`.
fn away_in(away: &[(u64, u64)], from: u64, to: u64) -> u64 {
    (away.iter())
        .map(|&(left, back)| back.min(to).saturating_sub(left.max(from)))
        .sum()
}

/// An admission needs a Report that can cover it, wherever it stands in the history: one that the owner received, whose [`bounds`] leave it in time, from its earliest push to the window's length behind its latest submission. The computed end counts from the submission of the last Report that two readings show in time ahead of the first late one. The return is the first push of a Report in time that was submitted behind that late one. These give a finding each: a Report at an unread time, with what its bounds show of it; one that the plan held and that never came; and in [`History::One`] a late one that the plan did not choose.
///
/// `away` holds the gaps between two dated picks with no dated pick between them. An owner that waits for a `Report` picks completions in every turn, so a request's time in such a stretch is no wait for a `Report`, and neither the deadline nor [`ROAD_US`] counts it.
///
/// Limits: a Report's submission is dated behind the driver's take of it, so a window reads longer by that time. A Report that the plan chose and whose submission is unread has no release, so one that never came is not named. A refusal is held against the stretch from the computed end to the return alone, so one in another gap gives a finding, also where no Report covered it. The return can come ahead of the last late push, so an admission behind it shows no service behind that push. Two readings that are equal at the return count as ahead of it, so an admission that ends in the microsecond of the return is no recovery. An answer in the microsecond in which the window closes counts as ahead of the close, so a refusal there gives a finding where it can have been right. A caller that runs again for want of the history's shape throws the findings of that run away.
pub(crate) fn judged(
    history: History,
    (requests, away): (&[Asked], &[(u64, u64)]),
    lines: &[Line],
    (window_us, deadline_us): (u64, u64),
) -> Result<Judged, String> {
    let of = |line: &Line| delivery(line, deadline_us);
    let first_late = (lines.iter())
        .position(|line| of(line) == Delivery::Late)
        .ok_or("the record holds no late Report")?;
    let anchor = (lines[..first_late].iter())
        .rposition(|line| of(line) == Delivery::InTime)
        .ok_or("no Report in time stands ahead of the first late one")?;
    let base = (lines[anchor].submitted_us).ok_or("the last Report in time has no submission")?;
    let end = base.saturating_add(window_us);
    let late: Vec<u64> = (lines.iter())
        .filter(|line| of(line) == Delivery::Late)
        .map(|line| line.number)
        .collect();
    let returned = (lines[first_late..].iter())
        .filter(|line| of(line) == Delivery::InTime)
        .filter_map(|line| Some((line.number, line.submitted_us?, line.handed_us?)))
        .min_by_key(|&(.., handed)| handed);
    let back = returned.map_or(u64::MAX, |(.., handed)| handed);
    let mut findings = Vec::new();
    let bounds = bounds(lines);
    let can_be_in_time = |&(push, latest): &(u64, u64)| push.saturating_sub(latest) <= deadline_us;
    let bounded = || lines.iter().zip(&bounds);
    for (line, bounds) in bounded().filter(|(line, _)| of(line) == Delivery::Unread) {
        let number = line.number;
        findings.push(match can_be_in_time(bounds) {
            true => format!(
                "Report {number} reached the owner at an unread time, and its bounds do not exclude a delivery in time"
            ),
            false => format!(
                "Report {number} reached the owner, its time is unread, and it cannot have come in time"
            ),
        });
    }
    let held = |line: &&Line| line.release_us.is_some() && of(line) == Delivery::Outstanding;
    for line in lines.iter().filter(held) {
        findings.push(format!(
            "Report {} was held for its plan and never reached the owner",
            line.number
        ));
    }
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
    if history == History::One && lines[first_late].release_us.is_none() {
        findings.push(format!(
            "Report {} is late, and the plan did not choose it",
            lines[first_late].number
        ));
    }
    let closed = history == History::Past && end < back;
    let reaches: Vec<(u64, u64)> = bounded()
        .filter(|(line, bounds)| line.handed && can_be_in_time(bounds))
        .map(|(_, &(push, latest))| (push, latest.saturating_add(window_us)))
        .collect();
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
            ..
        } = asked;
        findings.push(format!(
            "{what}: {op} of key {key}, submitted {submitted_us}, answered {answered_us} as {answer} {status:?}"
        ));
    };
    for asked in requests {
        let (submitted, answered) = (asked.submitted_us, asked.answered_us);
        let ready = asked.ready_us();
        let covers = |&(from, to): &(u64, u64)| {
            let road = (ready.saturating_sub(to)).saturating_sub(away_in(away, to, ready));
            from <= answered && submitted < to && road <= ROAD_US
        };
        if asked.admitted() && !reaches.iter().any(covers) {
            let what = "admitted where no Report can have given a window";
            found(&mut findings, what, asked);
        }
        if !asked.admitted() && !asked.refused() {
            let what = "answered as neither an admission nor a refusal";
            found(&mut findings, what, asked);
        }
        let across = closed && answered > end && submitted <= back;
        if asked.refused() && !across {
            found(&mut findings, "refused while the window stood", asked);
        }
        let kept =
            (ready.saturating_sub(submitted)).saturating_sub(away_in(away, submitted, ready));
        if kept > deadline_us && !across {
            let what = "kept longer than the Report deadline while the window stood";
            found(&mut findings, what, asked);
        }
    }
    if more > 0 {
        findings.push(format!("{more} findings more"));
    }
    let ends = |asked: &Asked| (asked.submitted_us, asked.answered_us);
    let first_refusal = (requests.iter()).find(|asked| asked.refused()).map(ends);
    let last_admission = (requests.iter().rev())
        .find(|asked| asked.admitted() && asked.answered_us <= back)
        .map(ends);
    let first_behind = (requests.iter()).find(|asked| asked.admitted() && asked.answered_us > back);
    match first_behind {
        None if history == History::Past && returned.is_some() => {
            findings.push("no request is admitted behind the return".to_owned());
        }
        Some(asked)
            if closed
                && (asked.ready_us().saturating_sub(back)).saturating_sub(away_in(
                    away,
                    back,
                    asked.ready_us(),
                )) > deadline_us =>
        {
            let answered = asked.answered_us;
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
        bins[at].admitted += u64::from(asked.admitted());
        bins[at].refused += u64::from(asked.refused());
    }
    Ok(Judged {
        last_timely_before_us: base,
        end_us: end,
        late,
        first_timely_behind: returned,
        first_refusal,
        last_admission,
        first_behind: first_behind.map(ends),
        bins,
        longest,
        findings,
    })
}

pub(crate) fn stated(judged: &Judged, lines: &[Line], deadline_us: u64) -> String {
    use std::fmt::Write as _;
    let ms = |at: u64| {
        let behind = i128::from(at) - i128::from(judged.last_timely_before_us);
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
        judged.last_timely_before_us,
        ms(judged.end_us)
    );
    let returned =
        judged
            .first_timely_behind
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
        let verdict = match delivery(line, deadline_us) {
            Delivery::InTime => "in time",
            Delivery::Late => "late",
            Delivery::Unread => "unread",
            Delivery::Outstanding => "outstanding",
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

pub(crate) const DEADLINE_US: u64 = super::owner::DEADLINE_FLOOR_US;
const LOAD_KEYS: u64 = 12;

/// Returns microseconds since boot, or `None` if the clock read fails.
pub(crate) fn boot_us() -> Option<u64> {
    boot_ticks().map(|ticks| ticks / 1_000)
}

/// Returns the calling thread's cumulative processor wait in microseconds, or 0 if reading `schedstat` or parsing its wait field fails.
fn unplaced_us() -> u64 {
    let stated = std::fs::read_to_string("/proc/thread-self/schedstat");
    let waited = stated
        .ok()
        .and_then(|text| text.split(' ').nth(1)?.parse::<u64>().ok());
    waited.unwrap_or(0) / 1_000
}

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

pub(crate) struct Load<'l> {
    pub(crate) dir: &'l Path,
    pub(crate) run: &'l str,
    pub(crate) cycle: u64,
    pub(crate) largest: usize,
    pub(crate) keys: u64,
    pub(crate) limit: Duration,
}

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
        let unplaced = unplaced_us();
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
            unplaced_us: unplaced_us().saturating_sub(unplaced),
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
