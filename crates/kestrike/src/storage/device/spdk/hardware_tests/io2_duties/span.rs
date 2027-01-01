//! A timed span of the measure: the rows of the tape that it plays, and what it leaves for the run's output.
//!
//! Invariants:
//!
//! - HITS-ALONE: the hit span plays the steady rows of the tape that name a loaded key, each at its own intended time, so
//!   it asks for no key that the load did not fill.
//! - SHOWN-OR-NO-LINE: a span prints its row only where it ran to its end, each request that it counts succeeded, its reads
//!   hold one line of named passes, and the storage showed a pass in flight for the share of it or more. Under any other
//!   end it prints no line, and `RECORD` states the word of why with the span's counts. The row is a percentile over
//!   every hit of such a span. The share is the span's: a hit can start and end between two passes, and no hit is shown
//!   by itself to have met one.
//! - OWN-PATH: each of a span's times holds the owner's datagram path both ways. So its row is judged against its own
//!   baseline and ceiling, and no line sets it beside a row of a direct call into the storage.

use serde_json::{Value, json};

use super::super::cell::owner::Cut;
use super::super::cell::timed::Row;
use super::super::cell::tools::sha256_of;
use super::super::io2::relay::{clipped, renamed};
use super::super::io2::tenure::Counted;
use super::passes::{Flight, GAP_US};
use super::rows::{SUFFIX, id};

/// The phase of a span's samples file that holds the span, from which the judge reads its percentiles.
pub(super) const PHASE: &str = "steady";

/// The members of the owner's report that a span's row rests on.
const GATED: [&str; 3] = ["lends", "refused_class", "reserve_refused_bootstrapping"];

/// The steady rows of a tape: the first of its open section, `open`, that a rate of `rate` requests a second takes over
/// `steady_s` seconds. `None` where the section holds fewer.
pub(super) fn steady(open: &[Row], (rate, steady_s): (u64, u64)) -> Option<&[Row]> {
    let rows = rate.checked_mul(steady_s)?;
    open.get(..usize::try_from(rows).ok()?)
}

/// The rows of `steady` that name one of the `population` loaded keys, the first ones of the workload's key range.
///
/// # Errors
///
/// The cut says that the rows find no memory.
pub(super) fn hits(steady: &[Row], population: u64) -> Result<Vec<Row>, Cut> {
    let loaded = || steady.iter().filter(|row| row.request.key < population);
    let mut rows = Vec::new();
    rows.try_reserve_exact(loaded().count())
        .map_err(|_| Cut::new("the span's rows: no memory"))?;
    rows.extend(loaded().copied());
    Ok(rows)
}

/// What the load ahead of a tenure's spans left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Load {
    /// The serving turn that first read the duties' capture policy, counted from the watch's first, and none where no turn
    /// read one.
    pub(super) policy_turn: Option<u64>,
    /// The passes that started ahead of the load's end. One or more void each span of the tenure.
    pub(super) passes_ahead: u32,
    /// The fills of the load that the owner refused, each time that it was sent.
    pub(super) fills_refused: u64,
    /// The time between the two marks of the load's phase in the samples file, through the serving owner: from the first
    /// turn's reading, ahead of the client's session, to the reading at which the watch closed the load, behind the
    /// duties' turn and once the storage counted its passes. It holds the whole load, and ends behind the end of the last
    /// fill by a turn or more.
    pub(super) phase_us: u64,
    /// The time from the load's begin mark to the first reading behind the step in which the client took the last fill's
    /// acknowledgement: the end of the last fill, as read once it was known.
    pub(super) fills_ended_us: u64,
}

/// One span as it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Spanned {
    /// The judge's name of the row that the span hands over.
    pub(super) row: &'static str,
    /// The span's share, or why its reads bound none.
    pub(super) flight: Result<Flight, String>,
    /// What the reads show of the span, for the record of one that has no bound. None where no span opened.
    pub(super) part: Option<Flight>,
    /// The span's requests by their ends, as the front counted them when each ended. They are ends of requests and no
    /// count of the samples: the front counts an end ahead of its row.
    pub(super) counts: Counted,
    /// The rows that the span's samples file took. A miss is written nowhere and a full file refuses a row, so a span that
    /// was cut there holds fewer rows than ends.
    pub(super) rows: u64,
    /// What ended the span ahead of its last request's end.
    pub(super) cut: Option<Cut>,
    /// The figures of the owner's report that this tree's form names, ahead of the span's opening and in the call that
    /// ended the span, each counted from the tenure's start. The first is null where the span ended ahead of its opening,
    /// and the second where the tenure ended ahead of the span. Both reads stand outside the time of every sample.
    pub(super) reported: [Value; 2],
    /// The load ahead of the span, and none where the span ended ahead of the load's end.
    pub(super) load: Option<Load>,
}

impl Spanned {
    /// The word of why the span prints no line whatever the judge says: it was cut, a pass started inside the load ahead of
    /// it, the owner's two reports lack or contradict a reading that the row rests on, that report reads `lends` false at
    /// one of its ends, one of its requests was refused or failed, that report
    /// counts a fill refused for its class between the ends, its reads bound no share, or the time that the storage showed
    /// in flight falls under the share. The bound keeps no line of a hit span back. A span of fills, for which no time is
    /// shown and no premise is proven, prints no line.
    pub(super) fn withheld(&self) -> Option<&'static str> {
        let counts = &self.counts;
        let ends = [
            counts.refused,
            counts.failed,
            counts.fills_refused,
            counts.fills_failed,
        ];
        let reported = self.reported_word();
        match &self.flight {
            _ if self.cut.is_some() => Some("cut"),
            _ if self.load.is_none_or(|load| load.passes_ahead > 0) => Some("load"),
            _ if reported.is_some() => reported,
            _ if ends.iter().any(|&ended| ended > 0) => Some("requests"),
            Err(_) => Some("passes"),
            Ok(flight) => match flight.gaps_kept() {
                None => Some("fills"),
                Some(false) if flight.shown.is_none() => Some("premise"),
                Some(_) => (!flight.witnessed()).then_some("witness"),
            },
        }
    }

    /// The word by which the owner's two reports keep the row back, and none where they void nothing. The row rests on three
    /// of the report's members, [`GATED`]: `lends` must read true at both ends, and each of the two counts of refused fills
    /// must read the same at both, since one more fill refused at the span's end than ahead of its opening, for its class
    /// or since the owner still started, voids the span. A tree whose form of the report states none of the three gives
    /// each as null at both ends, and voids nothing by them. Every other reading is missing or contradicts, and keeps the
    /// row back under `report`: a report that is no object, a member that a report lacks, a member of another type than
    /// its reading has, two ends of which one states a member and the other does not, and a report that states some of
    /// the three and not the others.
    fn reported_word(&self) -> Option<&'static str> {
        let [opening, end] = &self.reported;
        let mut stated = 0;
        for name in GATED {
            let (Some(opening), Some(end)) = (opening.get(name), end.get(name)) else {
                return Some("report");
            };
            match (opening, end) {
                (Value::Null, Value::Null) => continue,
                (Value::Bool(opening), Value::Bool(end)) if name == "lends" => {
                    if !(*opening && *end) {
                        return Some("lends");
                    }
                }
                (Value::Number(opening), Value::Number(end))
                    if name != "lends" && opening.is_u64() && end.is_u64() =>
                {
                    if opening != end {
                        return Some("requests");
                    }
                }
                _ => return Some("report"),
            }
            stated += 1;
        }
        (stated != 0 && stated != GATED.len()).then_some("report")
    }

    /// The lines that the span prints of `judged`, the lines of the judge's run over its samples file in a run of `kind`:
    /// the judge's line under the row's own id, and behind it one line with what the row was measured under.
    ///
    /// # Errors
    ///
    /// The word of [`withheld`](Self::withheld), or `judge` where the judge printed no line of the row or more than one.
    pub(super) fn lines(&self, kind: &str, judged: &[String]) -> Result<[String; 2], &'static str> {
        let flight = match (self.withheld(), &self.flight) {
            (None, Ok(flight)) => flight,
            (word, _) => return Err(word.unwrap_or("passes")),
        };
        let mut lines = renamed(judged, kind, (&[self.row], SUFFIX));
        let (Some(line), true) = (lines.pop(), lines.is_empty()) else {
            return Err("judge");
        };
        let null = || "null".to_owned();
        let (bound, seen) = flight.percents();
        let kept = flight.gaps_kept().map(|kept| kept.to_string());
        let beside = format!(
            "SPAN {{\"target\": \"{}\", \"in_flight_percent\": {}, \"seen_percent\": {}, \"gaps_kept\": {}, \"adopted\": {}, \"captures_refused\": {}, \"captures_abandoned\": {}, \"requests_refused\": {}, \"requests_failed\": {}}}",
            id(kind, self.row),
            bound.unwrap_or_else(null),
            seen.unwrap_or_else(null),
            kept.unwrap_or_else(null),
            flight.adopted,
            flight.refused.map_or_else(null, |count| count.to_string()),
            flight
                .abandoned
                .map_or_else(null, |count| count.to_string()),
            self.counts.refused + self.counts.fills_refused,
            self.counts.failed + self.counts.fills_failed,
        );
        Ok([line, beside])
    }

    /// The two lines that stand ahead of the judge's where the row is printed. `LOAD` states the time between the two marks
    /// of the load's phase, and beside it the end of the load's last fill from the first of them, a reading of its own.
    /// `SHOWN` states the longest time between the first and the last answer of the storage that showed
    /// one capture: the distance between two answers of the witness, and the length of no pass, whose start and whose
    /// end no answer is. Each is null where it was not read.
    pub(super) fn lengths(&self, kind: &str) -> [String; 2] {
        let id = id(kind, self.row);
        let number = |length: Option<u64>| {
            length.map_or_else(|| "null".to_owned(), |length| length.to_string())
        };
        let phase_us = number(self.load.map(|load| load.phase_us));
        let fills_us = number(self.load.map(|load| load.fills_ended_us));
        let shown = self.flight.as_ref().ok().and_then(|flight| flight.shown);
        let shown_us = number(shown.and_then(|shown| shown.shown_us));
        [
            format!(
                "LOAD {{\"target\": \"{id}\", \"load_phase_us\": {phase_us}, \"fills_ended_us\": {fills_us}}}"
            ),
            format!("SHOWN {{\"target\": \"{id}\", \"capture_shown_us\": {shown_us}}}"),
        ]
    }

    /// The span's member of `RECORD`: its row's id with whether the row was selected for print and the word of why not,
    /// the digest of
    /// its samples file with the phase that holds the span, the digest of the judge's whole output, the judge's name of the
    /// measure whose line the run took from the judge's output, with that line, its share with what bounds it, its requests
    /// by their ends, the load
    /// ahead of it, and the owner's report at both of its ends. A span with no bound states what its reads show: no share
    /// by the bound, and the share that the storage's answers showed where it asked.
    /// It holds no line under the judge's own id, which is a sealed row's. `judged` is what the judge's run gave,
    /// its lines or the text of its refusal, and none where no judge ran. The counts stand here whatever kept the row
    /// back. `selected` says that the span stands and the judge gave its row's line, so that the run chose to print it. The
    /// record is written ahead of its own seal and of every line's delivery, and says nothing of either.
    ///
    /// `samples_sha256` is stated as the caller hands it. The caller takes it from the copy that the judge read, and nothing
    /// here compares the two.
    pub(super) fn json(
        &self,
        kind: &str,
        samples_sha256: Option<&str>,
        judged: Option<&Result<Vec<String>, String>>,
    ) -> Value {
        self.json_by(kind, samples_sha256, judged.ok_or("no judge ran"))
    }

    /// [`json`](Self::json) with the cause for which no judge ran in the place of its run. A span that stands and that no
    /// judge read is kept back under the word `unjudged`, with that cause: no word of it blames a judge.
    pub(super) fn json_by(
        &self,
        kind: &str,
        samples_sha256: Option<&str>,
        judged: Result<&Result<Vec<String>, String>, &str>,
    ) -> Value {
        let (lines, refusal, unrun) = match judged {
            Ok(Ok(lines)) => (lines.as_slice(), None, None),
            Ok(Err(refusal)) => (&[][..], Some(refusal.as_str()), None),
            Err(cause) => (&[][..], None, Some(cause)),
        };
        let printed = match (self.lines(kind, lines), unrun) {
            (Err("judge"), Some(_)) => Err("unjudged"),
            (printed, _) => printed,
        };
        let output = judged
            .ok()
            .and_then(|judged| judged.as_ref().ok())
            .map(|lines| {
                let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
                sha256_of(text.as_bytes())
            });
        let why = (self.cut.as_ref().map(|cut| cut.what.as_str()))
            .or(self.flight.as_ref().err().map(String::as_str))
            .or(refusal)
            .or(unrun.filter(|_| printed == Err("unjudged")));
        let bound = self.flight.as_ref().ok();
        let flight = bound.or(self.part.as_ref());
        // A witness that was never asked showed nothing, so its figures stand only where the span asked a question, and
        // a span of no length has no share. The gaps are counted only over a chain of namings that closed.
        let shown = (flight.and_then(|flight| flight.shown)).filter(|shown| shown.asked > 0);
        let lasted = |flight: &&Flight| flight.length_us > 0;
        // A text of two decimals reads as the double whose shortest form it is.
        let number = |percent: &str| percent.parse::<f64>().ok();
        json!({
            "target": id(kind, self.row),
            "selected": printed.is_ok(),
            "withheld": printed.as_ref().err(),
            "why": why.map(|why| clipped(why)),
            "samples_sha256": samples_sha256,
            "phase": PHASE,
            "judge_output_sha256": output,
            "judge_measure": printed.is_ok().then_some(self.row),
            "relayed": printed.as_ref().ok().map(|[line, _]| line),
            "flight": flight.map(|flight| json!({
                "length_us": flight.length_us,
                "in_flight_us": bound.and_then(Flight::in_flight_us),
                "in_flight_percent": bound.filter(lasted).and_then(|bound| bound.percents().0).as_deref().and_then(number),
                "premise": bound.and_then(Flight::gaps_kept).map(|kept| if kept { "kept" } else { "broke" }),
                "gaps": bound.map(Flight::gaps),
                "gap_us": GAP_US,
                "late_us": flight.late_us,
                "longest_turn_us": flight.longest_us,
                "adopted": flight.adopted,
                "captures_refused": flight.refused,
                "captures_abandoned": flight.abandoned,
                "seen_us": shown.map(|shown| shown.flown_us),
                "seen_percent": shown.and(Some(flight).filter(lasted)).and_then(|flight| flight.percents().1).as_deref().and_then(number),
                "longest_unseen_us": shown.map(|shown| shown.unseen_us),
                "capture_shown_us": shown.and_then(|shown| shown.shown_us),
                "asked": flight.shown.map(|shown| shown.asked),
                "asked_held": flight.shown.map(|shown| shown.held),
            })),
            "requests_ended": self.counts.completed,
            "hits_ended": self.counts.hits,
            "rows_written": self.rows,
            "refused": self.counts.refused,
            "failed": self.counts.failed,
            "fills_refused": self.counts.fills_refused,
            "fills_failed": self.counts.fills_failed,
            "load": self.load.map(|load| json!({
                "policy_turn": load.policy_turn,
                "passes_ahead": load.passes_ahead,
                "fills_refused": load.fills_refused,
                "phase_us": load.phase_us,
                "fills_ended_us": load.fills_ended_us,
            })),
            "reported": {"opening": self.reported[0], "end": self.reported[1]},
        })
    }
}
