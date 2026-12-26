//! [`held`] holds a driver's samples file to the schedule its workload file and seed give: the
//! key and the sizes of each row, the intended send of each steady GET, the pairing of fills
//! with misses, the order of the steady GETs' first attempts, each steady GET's first attempt
//! against the ends of the turns ahead of it, the order of each closed loop's
//! starts, the instant behind which the saturation
//! phase starts no row, the requests in flight and the closing line's counts. It does not
//! authenticate the file. When a request ended, how it ended and how many requests the
//! saturation phase made are the file's word alone: a program between the driver and this
//! command that changes them inside those points, and the closing counts with them, gives a
//! file `held` takes and other figures.
//!
//! The header's `kind` and `workload_sha256` are the workload file's and its `seed` one of the
//! workload's. The workload file's `restart_span_s` is at or under its `steady_s`, as the kind
//! keeps it, so the tape holds no open row that the steady phase does not read. The `load` rows are the load section of the tape of that workload and seed, in
//! order. The `steady` GET rows are the first `requests_per_second * steady_s` rows of the open
//! section, each intended at the phase's `begin_us` plus its offset; a fill stands directly
//! behind a miss of its key and intended time, is first tried at or behind that miss's end and
//! holds a greater `order` than it,
//! and each miss holds a fill row directly behind it, acknowledged or not. Each steady GET is
//! first tried at or behind the steady GET before it: the driver's open loop offers the calls
//! whose time has come in the tape's order, reads its one monotonic clock at each offer and
//! keeps a call's first offer through every `busy` answer. A fill is first offered once its
//! miss is read, whatever GETs were offered meanwhile, and a `busy` answer can admit a later
//! GET ahead of an earlier one, so that order holds no fill's first attempt and no steady
//! row's start. No steady GET behind a fill is first tried behind the end of the fill's miss
//! and ahead of the fill's first attempt: the turn that reads a miss queues its fill ahead
//! of every later GET in the tape's order, and each turn behind it offers the waiting calls
//! in that order, so a later GET is first offered ahead of the reading of the miss or behind
//! the first offer of the fill; the fills' first attempts are held to no order among
//! themselves. No steady GET that was due at the first attempt of an earlier steady row
//! started behind that attempt is first tried behind that row's end, or behind another steady
//! row's end that stands behind that row's start: such a row, a GET or a fill, was answered
//! `busy` and admitted in a later turn of the loop; that turn read its clock at or behind the
//! row's first attempt and offered every GET whose time had come ahead of its client turn,
//! behind which the row ends; and an end that stands behind the row's start, the reading of
//! its admission, was read behind that admission, so it is the end of that client turn or of
//! a later one. No two earlier steady rows end at different instants at or behind a steady
//! GET's intended send and ahead of its first attempt: each turn of the open loop gives its
//! one end to every request it decides, a GET or a fill, and stands behind the offer of every
//! call whose time has come, so the later of two ends that differ stands behind the first
//! offer of each GET that was due at the earlier. The `saturation` rows
//! follow the saturation section in order, from its start again where it ends. Every row's
//! `bytes` is the body size of its key's class, and every hit's `compared` the metadata and body
//! size of that class. Each row of a closed-loop phase starts at or behind the row before it: a
//! closed loop starts the tape's rows in their order, each behind the admission of the one
//! before it, on one monotonic clock. The stamps and the order of the rows of neither closed-loop phase force
//! more than `concurrency` requests in flight, the saturation phase spans `saturation_s` seconds
//! or more and starts each of its rows ahead of its `begin_us` plus `saturation_s` in microseconds, and the closing line holds
//! the counts the rows give: the hit rows, the sum of their `compared`, the acknowledged fill
//! rows and, as `read_back`, the acknowledged fills of the steady phase.
//!
//! A row's `order` and `in_flight` are the driver's word on its admissions, and the file's
//! stamps hold them. No two rows of the file hold one `order`: a client admits the calls of a
//! run one behind another. The rows' orders are the run's count of its admissions: the driver
//! gives the call a client admits the count of the calls of the run admitted ahead of it, from
//! 0, and writes a row for each admitted call of the three phases and none for a read-back. So
//! the load rows hold the orders from 0 on, the steady rows the next ones, and the saturation
//! rows the ones behind those and behind one order for each read-back, which the closing line
//! counts. Within a phase no row that started behind another holds a smaller
//! `order`: a row's start is read on the driver's one monotonic clock ahead of the call the
//! client admits, so a later admission never reads an earlier start. Each row's `in_flight`
//! stands at or above one more than the count of the rows of its phase admitted ahead of it
//! that end behind its start, the requests its stamps force in flight at its admission, and at
//! or under one more than the count of those that end at or behind its start, the requests
//! they admit: a loop reads a request's end behind the turn that took it from the requests in
//! flight and a start ahead of its admission, so an end behind a later start was read with
//! the earlier request in flight at that admission, an end ahead of it with that request
//! gone, and an end stamp that equals the later start stamp leaves open which, and the
//! driver's own count states it. A steady fill counts the miss it answers for nothing, at
//! equal stamps too: the turn that reads a miss takes it from the requests in flight ahead of
//! the fill's first offer, so the miss is gone at the fill's admission, whatever its end stamp
//! reads beside the fill's start. The greatest of the forced counts of a phase's rows is
//! `run::in_flight`'s and the greatest of the admitted counts `run::in_flight_most`'s, so a
//! phase's greatest `in_flight` stands between those two. The record states the greatest such
//! count
//! for the steady phase. In a closed-loop phase the rows stand in the order of their admission,
//! so no row of one holds a smaller `order` than the row before it, and neither the count its
//! stamps force nor the greatest `in_flight` its rows state stands above `concurrency`.
//!
//! The rules on a samples file's stamps are witnesses: each names a turn or a pass that the
//! file's own stamps show and holds one line to it. They do not decide whether a run could
//! have written the file, and a file that passes them is read as its stamps state. The checks
//! of a line's offsets against the tape and of the concurrency stand beside these rules and
//! are not among them.

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap};

use super::driven::{Closing, Driven, Entry, Span};
use super::run::{Stage, in_flight, turned};
use super::tape::{NO_SEED, Tape};
use crate::measure::samples::Outcome;
use crate::measure::workload::Workload;

/// The refusal of a steady GET row whose intended send is off its tape row's offset.
const OFF_TIME: &str = "is intended off its tape row's offset";

/// The refusal of a steady fill with no miss of its key and intended send directly ahead of it
/// that ended by the fill's first attempt and holds a smaller `order` than the fill. The steady
/// loop queues a fill behind the turn that read its miss, so the client admits the miss ahead
/// of the fill, whatever the two rows' stamps read.
const UNANSWERED: &str = "is a fill that answers no miss directly ahead of it";

/// The refusal of a steady miss with no fill row directly behind it. A driver answers each steady
/// miss with a fill and writes the fill's row whatever its outcome, so a file that leaves one out
/// holds other fills than the run made.
const UNFILLED: &str = "is a miss with no fill directly behind it";

/// The refusal of a steady phase with fewer GET rows than the tape gives it.
const SHORT: &str = "the steady phase ends ahead of the open rows the tape gives it";

/// The refusal of the first steady GET past the open rows the tape gives the phase.
const OVER: &str = "is a GET behind the last open row the tape gives the steady phase";

/// The refusal of a workload file whose tape would hold open rows that no steady phase reads.
/// The tape's open section holds `requests_per_second` rows for each second of the longer of
/// `steady_s` and `restart_span_s`, and a steady phase reads `steady_s` seconds of them, so the
/// kind keeps `restart_span_s` at or under `steady_s`. With that held, the tape holds one row
/// for each load row and each steady GET the file itself holds, and one saturation row for each
/// load row.
const SPARE: &str = "the workload file's restart_span_s is above its steady_s, so its tape \
                     would hold open rows that no steady phase reads";

/// The refusal of a saturation row started at or behind the phase's `begin_us` plus the
/// workload file's `saturation_s` in microseconds, `begin_us + saturation_s * 1,000,000`. The closed loop of the saturation phase starts its requests
/// for `saturation_s` seconds and lets those in flight end behind them, so a row may end past
/// that instant and none starts at it.
const LATE: &str = "is started at or behind the phase's begin_us plus the workload file's \
                    saturation_s in microseconds";

/// The refusal of a load or a saturation row that starts ahead of the row before it. The
/// closed loop of either phase takes the tape's rows in their order and starts a row only
/// behind the admission of the one before it, each start read on the driver's one monotonic
/// clock, so a run's starts never run backwards in the rows' order. The count in flight reads
/// that order as the loop's order of admission, and a file whose starts part from it holds
/// other requests than a run made.
const BACKWARD: &str = "is started ahead of the row before it";

/// The refusal of a load or a saturation row that holds a smaller `order` than the row before
/// it. The closed loop of either phase admits the tape's rows in their order, so a run's
/// `order` never falls in the rows' order of those phases. The record's count in flight of a
/// closed loop reads the rows' order as the loop's order of admission, and a file whose
/// `order` parts from it states two orders of admission for one loop.
const OUT_OF_TURN: &str = "holds a smaller order than the row before it";

/// The refusal of a steady GET first tried ahead of the steady GET before it, a fill between
/// the two or none. The open loop of the steady phase offers the calls whose time has come in
/// the tape's order, each offer behind its own reading of the driver's one monotonic clock, and
/// a call keeps the reading of its first offer however often the client answers `busy`. So the
/// first attempts of a run's steady GETs never run backwards in the rows' order, and two of
/// them may hold one stamp. The record's `lag_us` reads a first attempt, and a file whose
/// first attempts part from that order holds other offers than a run made.
const REVERSED: &str = "is a GET first tried ahead of the steady GET before it";

/// The refusal of a steady GET first tried behind the end of a miss on an earlier row and
/// ahead of the first attempt of that miss's fill. The turn of the open loop that reads a
/// miss queues its fill at the place directly behind the miss, ahead of every later GET in
/// the tape's order. Each turn behind it offers its waiting calls in that order, the fill
/// ahead of those GETs, and a call keeps the reading of its first offer. So a GET on a later
/// row is first tried at or ahead of the miss's end, in a turn that did not hold the fill,
/// or at or behind the fill's first attempt. The record's `lag_us` reads a first attempt,
/// and a file with a GET first tried between the two holds an offer that passed over a
/// waiting fill, which no run made.
const PASSED_OVER: &str =
    "is a GET first tried behind the end of an earlier miss and ahead of its fill's first attempt";

/// The refusal of a steady GET that was due at the first attempt of an earlier steady row
/// started behind that attempt, and is first tried behind that row's end or behind another
/// steady row's end that stands behind that row's start. A row whose
/// `start_us` is behind its `attempted_us`, a GET or a fill, was answered `busy` at its
/// first offer and admitted in a later turn of the open loop. That turn reads the driver's
/// clock at or behind the row's first attempt and offers every GET whose time has come by
/// that reading, ahead of its client turn; the row ends behind that client turn or a later
/// one. The row's `start_us` is the reading of its admission, and every end of the phase is
/// read behind a client turn, so an end that stands behind that start is the end of the
/// admitting turn or of a later one. So every GET that was due at the row's first attempt
/// is first tried at or ahead of the row's end and of each such end. The record's `lag_us`
/// reads a first attempt, and a file with such a GET first tried behind one of those ends
/// holds an offer that a turn of the run left out.
const LEFT_OUT: &str = "is a GET due at the first attempt of an earlier row that started \
                        behind that attempt, and first tried behind that row's end or another \
                        steady row's end behind that row's start";

/// The refusal of a steady GET first tried behind two ends of earlier steady rows that differ
/// and stand at or behind its intended send. Each turn of the steady phase's open loop reads
/// the driver's clock, offers every call whose time has come, runs one client turn and gives
/// every request that turn decided, a GET or a fill, one end, read behind the turn. So two
/// ends that differ are the ends of two turns, and the later turn stands behind the first
/// offer of every GET that was due at the earlier end. The record's `lag_us` reads a first
/// attempt, and a file with a GET first tried behind both ends holds an offer no run made.
const TURNED: &str =
    "is a GET first tried behind two ends of earlier steady rows that differ, at which it was due";

/// Every point that reads no tape row is held ahead of the tape's build, the points that ask
/// the allocator for nothing first: the header's kind, digest and seed; the workload file's
/// `restart_span_s` against its `steady_s`; the count of the load rows; the count of the steady
/// GET rows; the saturation phase's span and the start of each of its rows; the closing line's counts; each steady fill against
/// the miss directly ahead of it and each steady miss against the row directly behind it; the
/// first attempts of the steady GETs in the rows' order; each steady fill's first attempt
/// against the first attempts of the GETs behind it; the
/// starts of the two closed loops' rows in the rows' order, and their `order` in it;
/// the requests in flight of the two closed loops, by their stamps and by their rows' own
/// count; and, behind the sweeps, since each asks
/// the allocator for the ends it keeps in order, each steady row started behind its first
/// attempt against the GETs first tried behind its end or behind another steady row's end
/// behind its start, and each steady GET's first attempt against the ends of the steady rows
/// ahead of it; and last of them the rows' `order` and `in_flight`, as [`admitted`] holds
/// them, which asks the allocator for two numbers for each row of the file and then, phase by
/// phase, for one place for each row and for one end for each request that the phase's stamps
/// admit in flight at one instant. The workload
/// file and the file's own rows fix
/// each of them, so a file that differs in one is refused with no tape row made. The rows are
/// held to the tape last, phase by phase, and that tape holds no more rows than twice the
/// file's load rows and its steady GETs.
///
/// # Errors
///
/// The first point in which `driven` differs from the schedule, in this order: the header; the
/// workload file's `restart_span_s`; the count of the load rows; a steady phase short of its GET
/// rows, then the first GET past them; the saturation phase's span, then its first row started
/// at or behind its begin plus `saturation_s`; the closing line's counts;
/// the steady rows in the file's order, a fill that answers no miss or a miss with no fill; the
/// first steady GET first tried ahead of the steady GET before it; the first steady fill,
/// in the file's order, with a GET behind it that is first tried behind the end of the
/// fill's miss and ahead of the fill's first attempt, at that GET's line; the
/// first load row started ahead of the row before it, then the first that holds a smaller
/// `order` than the row before it, then the first such saturation rows; the
/// requests in flight of the load phase, by its stamps or by its rows' own count, then of
/// the saturation phase; the first steady
/// row started behind its first attempt, in the file's order, with a GET that was due at
/// that attempt and is first tried behind the row's end or behind another steady row's end
/// that stands behind the row's start, at that GET's line; the first steady GET
/// first tried behind two ends of earlier steady rows that differ and stand at or behind its
/// intended send; the refusals of [`admitted`]; each phase's rows in
/// the file's order, a row's place on the tape ahead of its sizes. A row's point holds the
/// row's line number.
pub(super) fn held(workload: &Workload, driven: &Driven) -> Result<(), String> {
    if driven.kind != workload.kind() {
        return Err("the header names another kind than the workload file".to_owned());
    }
    if driven.workload_sha256 != workload.sha256() {
        return Err(format!(
            "the header names another workload file's digest: it names {}, and the workload \
             file's is {}",
            driven.workload_sha256,
            workload.sha256()
        ));
    }
    if !workload.seeds().contains(&driven.seed) {
        return Err(NO_SEED.to_owned());
    }
    if workload.restart_span_s() > workload.steady_s() {
        return Err(SPARE.to_owned());
    }
    let [load, steady, saturation] = &driven.spans[..] else {
        unreachable!("the reader takes a closing line behind three closed phases alone");
    };
    let (found, population) = (load.entries.len(), workload.population_objects());
    if found as u64 != population {
        return Err(format!(
            "the load phase holds {found} rows, the tape's load section {population}"
        ));
    }
    let planned = workload.requests_per_second() * workload.steady_s();
    let planned = usize::try_from(planned).ok();
    let mut gets = (0..).zip(&steady.entries).filter(|(_, row)| !row.fill);
    if planned.is_none_or(|planned| gets.by_ref().take(planned).count() < planned) {
        return Err(SHORT.to_owned());
    }
    if let Some((at, _)) = gets.next() {
        return Err(refuse(steady, at, OVER));
    }

    let spanned = u128::from(saturation.end_us - saturation.begin_us);
    let asked = u128::from(workload.saturation_s()) * 1_000_000;
    if spanned < asked {
        return Err(
            "the saturation phase spans less than the workload file's saturation_s".to_owned(),
        );
    }
    let closes = u128::from(saturation.begin_us) + asked;
    let late = |row: &Entry| u128::from(row.start_us) >= closes;
    if let Some(at) = saturation.entries.iter().position(late) {
        return Err(refuse(saturation, at, LATE));
    }

    let rows = || driven.spans.iter().flat_map(|span| &span.entries);
    let count = |outcome| rows().filter(|row| row.outcome == outcome).count() as u64;
    let mut compared = rows().filter_map(|row| row.compared);
    let compared = compared.try_fold(0u64, u64::checked_add);
    let acked = |row: &&Entry| row.outcome == Outcome::Acked;
    let given = compared.map(|compared_bytes| Closing {
        hits: count(Outcome::Hit),
        compared_bytes,
        fills: count(Outcome::Acked),
        read_back: steady.entries.iter().filter(acked).count() as u64,
    });
    if given != Some(driven.closing) {
        return Err("the closing line holds other counts than the rows give".to_owned());
    }

    let mut missed: Option<&Entry> = None;
    for (at, row) in steady.entries.iter().enumerate() {
        if row.fill {
            let answers = |miss: &&Entry| {
                miss.key == row.key
                    && miss.intended_us == row.intended_us
                    && miss.end_us <= row.attempted_us
                    && miss.order < row.order
            };
            if missed.take().filter(answers).is_none() {
                return Err(refuse(steady, at, UNANSWERED));
            }
        } else if missed.is_some() {
            return Err(refuse(steady, at - 1, UNFILLED));
        } else {
            missed = (row.outcome == Outcome::Miss).then_some(row);
        }
    }
    if missed.is_some() {
        return Err(refuse(steady, steady.entries.len() - 1, UNFILLED));
    }
    let mut tried = 0;
    for (at, row) in (0..).zip(&steady.entries).filter(|(_, row)| !row.fill) {
        if row.attempted_us < tried {
            return Err(refuse(steady, at, REVERSED));
        }
        tried = row.attempted_us;
    }
    for (at, fill) in (0..).zip(&steady.entries).filter(|(_, row)| row.fill) {
        // The pairing above leaves each fill directly behind its miss.
        let read_us = steady.entries[at - 1].end_us;
        if let Some((get, row)) = tried_behind(&steady.entries, at, read_us)
            && row.attempted_us < fill.attempted_us
        {
            return Err(refuse(steady, get, PASSED_OVER));
        }
    }

    let concurrency = workload.concurrency();
    for span in [load, saturation] {
        let backward = |pair: &[Entry]| pair[1].start_us < pair[0].start_us;
        if let Some(at) = span.entries.windows(2).position(backward) {
            return Err(refuse(span, at + 1, BACKWARD));
        }
        let out_of_turn = |pair: &[Entry]| pair[1].order < pair[0].order;
        if let Some(at) = span.entries.windows(2).position(out_of_turn) {
            return Err(refuse(span, at + 1, OUT_OF_TURN));
        }
    }
    for (word, span) in [("load", load), ("saturation", saturation)] {
        // The loop holds the greater of what its stamps force and what its rows state.
        let flights = span.entries.iter().map(|row| (row.start_us, row.end_us));
        let most = in_flight(flights).max(span.in_flight());
        if most > concurrency {
            return Err(format!(
                "the {word} phase holds {most} requests in flight, above the workload file's \
                 concurrency of {concurrency}"
            ));
        }
    }
    // The ends of the steady rows in order, kept where a row of the phase started behind its
    // first attempt. The least of them behind such a row's start was read behind the row's
    // admission, and the row is held to that end or to its own, whichever is the earlier.
    let retried = |row: &Entry| row.attempted_us < row.start_us;
    let mut ended: Vec<u64> = Vec::new();
    if steady.entries.iter().any(retried) {
        ended.extend(steady.entries.iter().map(|row| row.end_us));
        ended.sort_unstable();
    }
    for (at, row) in (0..).zip(&steady.entries).filter(|(_, row)| retried(row)) {
        let behind = ended.partition_point(|end| *end <= row.start_us);
        let turn_us = ended
            .get(behind)
            .map_or(row.end_us, |end| row.end_us.min(*end));
        if let Some((get, due)) = tried_behind(&steady.entries, at, turn_us)
            && due.intended_us <= row.attempted_us
        {
            return Err(refuse(steady, get, LEFT_OUT));
        }
    }
    // The ends of the steady rows ahead of a GET that stand at or behind its intended send,
    // the requests the phase had not ended as that send came.
    let mut ends = BTreeSet::new();
    for (at, row) in steady.entries.iter().enumerate() {
        if !row.fill && turned(&mut ends, &(row.intended_us..row.attempted_us)) {
            return Err(refuse(steady, at, TURNED));
        }
        ends.insert(row.end_us);
    }
    admitted(&driven.spans, driven.closing.read_back)?;

    let tape = Tape::of(workload, driven.seed)?;
    let sized = |row: &Entry, class: usize| {
        let (body, metadata) = (
            workload.object_bytes()[class],
            workload.metadata_bytes()[class],
        );
        if row.bytes != body {
            return Err("holds other bytes than the body size of its key's class");
        }
        if row.outcome == Outcome::Hit && row.compared != body.checked_add(metadata) {
            return Err("is a hit whose compared is not the metadata and body size of its class");
        }
        Ok(())
    };

    for (at, (row, step)) in load.entries.iter().zip(&tape.load).enumerate() {
        if row.key != step.key {
            return Err(refuse(load, at, "is not the tape's load row"));
        }
        sized(row, step.class).map_err(|what| refuse(load, at, what))?;
    }

    // Each steady GET takes the tape's next open row, and a fill the class of the GET directly
    // ahead of it, the miss it answers: the pairing above leaves no fill without one.
    let mut steps = tape.open.iter();
    let mut class = 0;
    for (at, row) in steady.entries.iter().enumerate() {
        if !row.fill {
            let step = steps
                .next()
                .ok_or("the tape's open section is shorter than the steady phase")?;
            if row.key != step.key {
                return Err(refuse(steady, at, "is not the tape's open row"));
            }
            if steady.begin_us.checked_add(step.offset_us) != Some(row.intended_us) {
                return Err(refuse(steady, at, OFF_TIME));
            }
            class = step.class;
        }
        sized(row, class).map_err(|what| refuse(steady, at, what))?;
    }

    let cycled = tape.saturation.iter().cycle();
    for (at, (row, step)) in saturation.entries.iter().zip(cycled).enumerate() {
        if row.key != step.key {
            return Err(refuse(saturation, at, "is not the tape's saturation row"));
        }
        sized(row, step.class).map_err(|what| refuse(saturation, at, what))?;
    }
    Ok(())
}

/// The refusal of the row `at` of `span`, at its line of the file.
fn refuse(span: &Span, at: usize, what: &str) -> String {
    format!("line {}: {what}", span.line + 1 + at)
}

/// Holds the driver's word on its admissions, each row's `order` and `in_flight`, to the stamps
/// of `spans`, the three phases of a file whose closing line counts `read_back` read-backs.
///
/// # Errors
///
/// The first two rows of the file, by their `order`, that hold one `order`, at the later
/// line; then phase by phase the first row, by its `order`, that holds another `order` than
/// the count of the run's admissions ahead of it, which is the count of the rows of the file
/// ahead of it by their `order` and, for a saturation row, `read_back` more; the first row, by
/// its `order`, that started behind the row of the
/// next greater `order`, and the first row, by its `order`, whose `in_flight` stands under one
/// more than the count of the phase's rows ahead of it, by their `order`, that end behind its
/// start, or above one more than the count of those that end at or behind its start, a steady
/// fill's own miss left out of that second count.
///
/// `spans` are the phases of a file in which each steady fill stands directly behind the miss
/// it answers and holds a greater `order` than it, as [`held`] refuses a file ahead of this
/// call unless it does.
///
/// The rows of a phase are taken once, in the order of their admission, over the ends of the
/// rows ahead that have not passed, least first: a phase whose starts do not fall in that
/// order never asks again for an end that stands ahead of a start, so each end is kept once
/// and dropped once.
fn admitted(spans: &[Span], read_back: u64) -> Result<(), String> {
    let lined = spans.iter();
    let lined = lined.flat_map(|span| (span.line + 1..).zip(&span.entries));
    let mut orders: Vec<(u64, usize)> = lined.map(|(line, row)| (row.order, line)).collect();
    orders.sort_unstable();
    if let Some(pair) = orders.windows(2).find(|pair| pair[0].0 == pair[1].0) {
        let ((order, first), (_, second)) = (pair[0], pair[1]);
        return Err(format!(
            "line {second}: holds the order {order}, which line {first} holds"
        ));
    }
    drop(orders);
    // The count of the run's admissions ahead of the next row: a closed run's read-backs stand
    // between its steady phase and its saturation, and each takes one order and writes no row.
    let mut count = 0;
    for (stage, span) in Stage::ALL.into_iter().zip(spans) {
        if stage == Stage::Saturation {
            count += read_back;
        }
        let entries = &span.entries;
        // The places of the phase's rows in the order of their admission.
        let mut places: Vec<usize> = (0..entries.len()).collect();
        places.sort_unstable_by_key(|&at| entries[at].order);
        for &at in &places {
            let order = entries[at].order;
            if order != count {
                let what = format!(
                    "holds the order {order}, and the run's count of its admissions gives {count}"
                );
                return Err(refuse(span, at, &what));
            }
            count += 1;
        }
        let behind = |pair: &&[usize]| entries[pair[0]].start_us > entries[pair[1]].start_us;
        if let Some(pair) = places.windows(2).find(behind) {
            let (later, earlier) = (&entries[pair[0]], &entries[pair[1]]);
            let what = format!(
                "holds the order {} and started at {}, behind the row of the order {} that \
                 started at {}",
                later.order, later.start_us, earlier.order, earlier.start_us
            );
            return Err(refuse(span, pair[0], &what));
        }
        // The ends of the rows admitted ahead of a row that stand behind its start, and `met`,
        // the count of those that stand at `stamp`, the start of the row taken last.
        let mut open: BinaryHeap<Reverse<u64>> = BinaryHeap::new();
        let (mut stamp, mut met) = (0, 0);
        for &at in &places {
            let row = &entries[at];
            if row.start_us != stamp {
                (stamp, met) = (row.start_us, 0);
            }
            while let Some(Reverse(end)) = open.peek().copied()
                && end <= stamp
            {
                open.pop();
                met += u64::from(end == stamp);
            }
            let least = open.len() as u64 + 1;
            // A steady fill's miss, on the row ahead of it, was admitted ahead of the fill, so
            // an end of it at the fill's start is among `met`; it was read ahead of the fill's
            // first offer, and the miss was in flight at no admission of the fill.
            let answered = stage == Stage::Steady && row.fill && entries[at - 1].end_us == stamp;
            let most = least + met - u64::from(answered);
            if row.in_flight < least || row.in_flight > most {
                let what = format!(
                    "states {} requests in flight, and its stamps force {least} and admit {most}",
                    row.in_flight
                );
                return Err(refuse(span, at, &what));
            }
            open.push(Reverse(row.end_us));
        }
    }
    Ok(())
}

/// The place and the row of the first steady GET behind the row `from` of `rows` that is
/// first tried strictly behind `stamp`, where the phase holds one.
///
/// `rows` are the steady rows of a file in which each fill stands directly behind its miss
/// and no GET is first tried ahead of the GET before it, and `stamp` is at or behind the
/// first attempt of the GET at or directly ahead of `from`. So the first attempt of the GET
/// at a row, or directly ahead of a fill's row, does not fall from `from` on, and the place
/// is found by halving that span, with no row copied.
fn tried_behind(rows: &[Entry], from: usize, stamp: u64) -> Option<(usize, &Entry)> {
    let (mut low, mut high) = (from + 1, rows.len());
    while low < high {
        let middle = low + (high - low) / 2;
        let get = &rows[middle - usize::from(rows[middle].fill)];
        if get.attempted_us <= stamp {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    rows.get(low).map(|row| (low, row))
}

#[cfg(test)]
#[path = "schedule_tests.rs"]
mod tests;
