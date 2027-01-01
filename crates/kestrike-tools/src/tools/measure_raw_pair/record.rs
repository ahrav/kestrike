//! [`text`] writes the raw figures of a ceiling run as one JSON object: for each file its header as written
//! and, for each part and each operation of the part, the counts by outcome, the nearest-rank median, p90
//! and p99 of the counting rows' latencies in microseconds, and for a rate part its body bytes a second over
//! the part's first `saturation_s`, the span in which the turns begin on which the raw cases start its rows: the
//! volume's case holds it at its depth there. On the wire the depth is a target and an upper bound that the
//! pinger refills toward: a send that the transport refuses leaves that turn below it, for either operation,
//! and a part of hits starts toward the depth again on the first turn on which no receipt waits. The open
//! part holds
//! both operations and a rate part its one, whether or not the part holds a row of it: an operation with no
//! counting row holds `null` for each quantile and for the rate. The open part's reads and hits also hold,
//! under `large`, the counts by outcome, the median and the p99 of the large object's rows. Each operation of
//! the open part of either file holds, under `classes`, the counts by outcome and the median, p90 and p99 of
//! each class's rows in the classes' order, of the device and of the transport: the wire's medians there are
//! the ones a latency line adds to the volume's rows of that class. The open part of either file also holds,
//! under `lag_us`, the largest start of a row behind its intended send in microseconds, over its rows of either
//! outcome: the device's and the transport's stand apart, each beside its own
//! part. A row's latency counts from its intended send, so it holds that wait, and the member shows how much of
//! a latency can be a wait ahead of the row's start: the raw case's own lateness and, where the device's queue
//! or the transport's slots had no room for the row, the time until they had. The form holds no stamp that
//! tells the two apart. A part's `begin_us` and `end_us` are the file's own: each file's stamps count
//! microseconds on its own case's clock and compare with stamps of the same file alone. Each rate part of the
//! wire holds, under `lost_share`, the share of its slot time that its lost exchanges held inside its first
//! `saturation_s`, as `derive::lost_slots` takes the two: the part's depth times that span, and for each lost
//! row the wire case's loss time from its start, cut at the span's end. The share is a number of three
//! decimals, rounded up to a thousandth, so a share above the twentieth a throughput line allows never reads
//! at it. The two parts at depth 1 hold the member as the two at depth `concurrency` do, though no line reads
//! theirs, and no part of the volume holds it.
//!
//! Each part of the volume holds two members more, `page_open` and `page_close`: the raw volume case's reading
//! of the volume's statistics page ahead of the part's begin and behind its last completion, as the file's
//! page lines state them. A reading that returned a page holds `asked_us` and `returned_us`, the case's clock
//! at the request and at the return, `sequence`, the driver's number of the reading, `read` and `write`, each
//! with `ops`, `bytes` and `time_us`, `exceeded` with the four times an allowance was exceeded,
//! `volume_iops_us`, `volume_throughput_us`, `instance_iops_us` and `instance_throughput_us`, and
//! `read_latency` and `write_latency`, each histogram's bins as `[lower_us,upper_us,count]`. A reading that
//! gave no page holds `failed` alone, the reason in words: the case's for a reading that failed, did not
//! return or was not asked, and for a file that holds no page line, one written ahead of these readings
//! among them, the same words in every member. A volume's file of the first unit's form, the form the case
//! wrote ahead of the member `state` of a failed page line, is taken for its rows: each of its page members
//! states one fixed reason in the failed form, no part of it holds `page_look`, and no page value
//! and no look of the file stands in the record. The reader knows the form from a failed page line that
//! holds no `state`, and states its `STATELESS` for each reading of such a file, or from the call, which
//! names a file whose every reading returned a page, and states its `NAMED` there. The volume's member of
//! such a file, and of no other, holds
//! `page_lines` with the word `first-unit-form`, between its `header` and its `parts`. A part also holds
//! `page_look` where the samples file holds a look ahead of that part's open reading, and nowhere else: the
//! member is copied from the file's line, `at_us`, the case's clock behind the look, and `command`, `ended`
//! or `not ended`, and the record derives nothing of it. The case's rule stands apart from the member: behind
//! a reading that did not return or came out of sequence the case asks no page and looks, ahead of each later
//! part's open reading, at whether the unanswered page command had ended by then. A part that
//! began while that command stood unanswered may hold one command beside its rows that no row shows: the part
//! whose open reading did not return or came out of sequence, and each part whose look reads `not ended`. The
//! record holds the page's
//! readings as the case took them and no difference of two: a pair stands around its part with the part's
//! drain and not around a span of `saturation_s`, the page's queue length stands in no member, and a return's
//! stamp is no age of the page. No part of the wire holds these members.
//!
//! The record names the arm of the volume's run. Each header stands as written, so the volume's `facts` hold
//! `held_read_offset_bytes` where the run held a read and `reads_only` where it wrote nothing. The open part
//! of a volume whose run held a read also holds, under `held_read`, the held reads by outcome, which are no
//! rows and count for no figure. A volume whose run wrote nothing holds its three parts, and its open part's
//! write holds no row. The default run's record holds neither member and five parts a file.
//!
//! The record holds the terms of the lines and not the lines. A throughput line's value is the smaller of the
//! two files' rates at depth `concurrency`; the counts by record size that the bound on a throughput line reads,
//! of the rows a rate part started inside its span, stand in no member, and a line that a bound withholds is
//! named with its counts, or with the lost and the allowed slot time, on standard error alone. A latency
//! line is a quantile of sums, which the volume's quantiles
//! and the wire's medians give only where the line counts one record size: the large object's line is its reads'
//! p99 plus the median of its hits, the two figures under `large`, which take the rows of every class of the
//! large object's body size together. No line's `low` and `high` stand in the record as such: the sums at the
//! two ranks of the 95 percent interval stand on the printed lines alone. The printed `low` and `high` of a
//! throughput line are the least and the greatest tenth rate of the slower file's part, each held to the
//! row's cap: where a figure is capped, the figures ahead of the cap stand in the note on standard error
//! alone, a volume's part's among them. The record
//! holds the rate of each part as the rows give it, uncapped.
//!
//! The record states what an order passed `lines` for the kind's value rules and what the tool computed from
//! it, under `allowance`: the rule's name under `rule`, the client class's sustained and peak rates in bits a
//! second under `sustained_bits_per_s` and `peak_bits_per_s` and the share under `share` as its two whole
//! numbers, each as given, and under `hit` and under `fill` the cap as `cap_bytes_per_s`, the peak's term as
//! `peak_bytes_per_s` and the threshold as `threshold_bytes_per_s`, in body bytes a second, each rounded
//! down, as `allowance::Mix` derives them from the two
//! rates and the workload's sizes and weights: `peak_bytes_per_s` is the body bytes a second that the peak
//! rate carries, and not that rate over 8. The rounded figures are for reading: the tests of the regime
//! take the unrounded terms.
//!
//! Each rate part of the wire also holds the readings the regime's rule reads, the two controls as the two
//! throughput parts. `counters` holds the snapshots of both ports' allowance counters as the file holds them,
//! `begin` from the part's opening line and `end` from its closing line, each port's five counts in the order
//! of `raw::COUNTER_NAMES` or `null`, and under `differences` each count's rise between the two, `null` for a
//! count where either snapshot holds none of the port or the count stands lower at the end than at the begin:
//! the rise of a count that is missing or was reset is written as missing and never as zero, and each snapshot
//! states its counts as the file holds them. `tenths_bytes_per_s` holds
//! the ten tenth rates of the part's first `saturation_s` in the window's order, as `derive::tenths` gives
//! them, or `null` where no counting row ends in that span; their least and greatest are the line's `low` and
//! `high` ahead of the cap where the wire's part gives the line. `cap_bytes_per_s` is the cap of the part's
//! direction. `regime` is the part's word, `baseline` or `peak`, or `null`, and `reasons` gives in words each
//! reason for which the part names none, as `allowance::named` names it for a throughput part and
//! `allowance::control` for a control, and is empty beside a word.
//!
//! Ahead of its last member the record states, under `paired`, one figure over both files for each of the
//! five latency rows, which no `MEASURE` line and no bound reads. The two files come from two runs of one
//! tape, and a tape position is one row of the open section's steady span, with one operation and one class.
//! The wire's open part holds a row for each position, in the tape's order, and so does the volume's, but
//! for the file of a run that wrote nothing, whose open part holds the reads alone: its row `i` stands at
//! the tape's read `i`. A row of the kind counts the positions of its operation, and the large object's row
//! those of the large object's body size, as its line counts the volume's rows. A position is paired where
//! both files hold a row of it and both rows ended `ok`, and it gives one sum, of the two rows' latencies.
//! Every other position that the row counts is left out: one whose row ended otherwise in either file, and
//! one that the volume's file does not hold. Under `rows` and its name each row states `us`, the sum at the
//! nearest rank of the row's quantile in microseconds, or `null` where no position is paired, `paired`, the
//! count of the positions paired, and `left_out`, the count of those left out. The held reads of a run that
//! held one are no rows, stand at no position and enter neither count. `by` holds the word `tape-position`,
//! the pairing's rule, so that two records are read as paired by one rule. The map from the volume's rows to
//! their positions is checked and not assumed: where the volume's open part holds another count of rows than
//! the positions its run holds, `unpaired` is an object of `reason`, the word `row-count`, `volume_rows`,
//! the count of those rows, and `positions`, the count of those positions; no row is paired, each row
//! leaves out every position it counts and each figure is `null`, since a pairing moved by one row would
//! read as a figure. For every other pair `unpaired` is `null`. The reader refuses a volume's file of
//! another count ahead of the record, so a record that the command writes states `null` there. A sum is
//! taken whole, in 128 bits, and a row's sums stand in one list while the row is ranked, the three hit
//! quantiles sharing theirs: 16 bytes for each paired position, by a reservation that can fail. The reads
//! of a run that wrote nothing ran with no write beside them, so a pair of such a run states figures of
//! another run than a pair whose volume's file holds every row, also in the hits' rows; the volume's header
//! names the arm under `reads_only`, and the figures of the two are never pooled.
//!
//! The record's last member, `reference`, holds the `commit` and the `patches` of the run's reference: the
//! commit and the digest of its patch set that both files met.

use std::fmt::Write;

use super::allowance::{self, Given, Mix, risen};
use super::derive::{
    ROWS, Roomless, by_class, kept, large, latencies, lost_slots, per_second, placed, ranked, rate,
    tenths,
};
use super::raw::{Counts, Page, Pages, Part, Raw, Sample, Which, saturation_us};
use crate::measure::bounds::{P50, P90, P99, Quantile};
use crate::measure::tape::quoted;
use crate::measure::workload::Workload;

/// The value of `sorted` at the nearest rank of `q` as JSON, `null` where `sorted` is empty.
fn point<T: Copy + ToString>(sorted: &[T], q: Quantile) -> String {
    ranked(sorted, q).map_or("null".to_owned(), |value| value.to_string())
}

/// The counts by outcome, as two JSON members, of the rows of `part` that `above` and `counts` select: `ok` and
/// the file's word for a row that counts for no measure.
fn outcomes(part: &Part, above: bool, counts: impl Fn(&Sample) -> bool, which: Which) -> String {
    let selected = |sample: &&Sample| sample.above() == above && counts(sample);
    let rows = part.samples().iter().filter(selected);
    let (all, ok) = (
        rows.clone().count(),
        rows.filter(|sample| sample.ok()).count(),
    );
    format!("\"ok\":{ok},{}:{}", quoted(which.failed()), all - ok)
}

/// The counts by outcome and the median, p90 and p99 of each class's rows of the operation `above` selects, as
/// a JSON array in the classes' order. The rows are read once for the classes' counting rows and once for the
/// rows of each class that count for no measure.
///
/// # Errors
///
/// [`Roomless`] where a class's latencies find no memory.
fn classes(
    part: &Part,
    above: bool,
    which: Which,
    workload: &Workload,
) -> Result<String, Roomless> {
    let sorted = by_class(part, above, workload.object_bytes().len())?;
    let mut failed = vec![0usize; sorted.len()];
    let uncounted = |sample: &&Sample| sample.above() == above && !sample.ok();
    for sample in part.samples().iter().filter(uncounted) {
        failed[usize::from(sample.class())] += 1;
    }
    let members = sorted.iter().zip(failed).map(|(sorted, failed)| {
        let counts = format!(
            "\"ok\":{},{}:{failed}",
            sorted.len(),
            quoted(which.failed())
        );
        let [p50, p90, p99] = [P50, P90, P99].map(|q| point(sorted, q));
        format!("{{{counts},\"p50_us\":{p50},\"p90_us\":{p90},\"p99_us\":{p99}}}")
    });
    Ok(format!("[{}]", members.collect::<Vec<String>>().join(",")))
}

/// One operation's figures in `part` of a file of `which`. The latencies of the operation's rows are dropped
/// ahead of those of the large object and of the classes, so one such list stands at a time.
///
/// # Errors
///
/// [`Roomless`] where a list of the operation's latencies finds no memory.
fn figures(
    part: &Part,
    above: bool,
    which: Which,
    workload: &Workload,
) -> Result<String, Roomless> {
    let mut text = {
        let sorted = latencies(part, above, |_| true)?;
        format!(
            "{{{},\"p50_us\":{},\"p90_us\":{},\"p99_us\":{}",
            outcomes(part, above, |_| true, which),
            point(&sorted, P50),
            point(&sorted, P90),
            point(&sorted, P99),
        )
    };
    let written = match (part.depth(), above) {
        (0, false) => {
            let sorted = latencies(part, above, large(workload))?;
            write!(
                text,
                ",\"bytes_per_s\":null,\"large\":{{{},\"p50_us\":{},\"p99_us\":{}}}",
                outcomes(part, above, large(workload), which),
                point(&sorted, P50),
                point(&sorted, P99)
            )
        }
        (0, true) => write!(text, ",\"bytes_per_s\":null"),
        _ => {
            let bytes = rate(part, workload.object_bytes(), saturation_us(workload));
            let bytes = bytes.map_or("null".to_owned(), |(_, [rate, ..])| rate.to_string());
            write!(text, ",\"bytes_per_s\":{bytes}")
        }
    };
    written.expect("a string takes every write");
    if part.depth() == 0 {
        let classes = classes(part, above, which, workload)?;
        write!(text, ",\"classes\":{classes}").expect("a string takes every write");
    }
    text.push('}');
    Ok(text)
}

/// The share of the slot time of the wire's rate `part` that its lost exchanges held, of the two figures
/// [`lost_slots`] gives over `window_us`, as a JSON number of three decimals rounded up to a thousandth.
///
/// # Panics
///
/// If the part has no slot time: a rate part of an accepted file has a depth of 1 or more, and a workload a
/// `saturation_s` of 1 or more.
fn lost_share(part: &Part, window_us: u64) -> String {
    let (lost, slots) = lost_slots(part, window_us);
    let share = (lost * 1000).div_ceil(slots);
    format!("{}.{:03}", share / 1000, share % 1000)
}

/// One port's counts as JSON: the array of them, or `null` for a port a snapshot holds none of.
fn counts(port: Counts) -> String {
    port.map_or("null".to_owned(), |counts| listed(&counts))
}

/// `numbers` as a JSON array.
fn listed<T: ToString>(numbers: &[T]) -> String {
    let numbers: Vec<String> = numbers.iter().map(T::to_string).collect();
    format!("[{}]", numbers.join(","))
}

/// The members that the wire's rate `part` holds for the regime's rule, as the module's text states them:
/// `counters`, `tenths_bytes_per_s`, `cap_bytes_per_s`, `regime` and `reasons`. `above` names the part's
/// operation, and `control` is set for the first rate part of that operation in the file's order, `hit-1` or
/// `fill-1`, whatever the workload's concurrency.
///
/// # Panics
///
/// If the part holds no snapshots, which each rate part of an accepted wire's file holds.
fn readings(
    part: &Part,
    (above, control): (bool, bool),
    workload: &Workload,
    given: &Given,
) -> String {
    let bounds = part
        .counters()
        .expect("a rate part of the wire's file holds its two snapshots");
    // A snapshot as the file holds it, and each count's rise between the two.
    let snapshot = |at: usize| {
        let (client, owner) = (counts(bounds[at].client), counts(bounds[at].owner));
        format!("{{\"client\":{client},\"owner\":{owner}}}")
    };
    let rises = |ahead: Counts, behind: Counts| {
        let rises =
            risen(ahead, behind).map(|rise| rise.map_or("null".to_owned(), |n| n.to_string()));
        listed(&rises)
    };
    let (begin, end) = (snapshot(0), snapshot(1));
    let client = rises(bounds[0].client, bounds[1].client);
    let owner = rises(bounds[0].owner, bounds[1].owner);
    let mix = Mix::of(workload, above);
    let cap = mix.carried(given.sustained_bits);
    let window_us = saturation_us(workload);
    let rates = tenths(part, workload.object_bytes(), window_us)
        .map(|(total, rates)| (per_second(total, window_us), rates));
    let tenths = rates.map_or("null".to_owned(), |(_, rates)| listed(&rates));
    let named = match control {
        true => Err(allowance::control(
            part.name(),
            rates.map(|(per_s, _)| per_s),
            cap,
        )),
        false => allowance::named(above, bounds, rates, given, &mix),
    };
    let (regime, reasons) = match named {
        Ok(regime) => (quoted(regime.word()), Vec::new()),
        Err(reasons) => ("null".to_owned(), reasons),
    };
    let reasons: Vec<String> = reasons.iter().map(|reason| quoted(reason)).collect();
    let reasons = reasons.join(",");
    format!(
        "\"counters\":{{\"begin\":{begin},\"end\":{end},\
         \"differences\":{{\"client\":{client},\"owner\":{owner}}}}},\
         \"tenths_bytes_per_s\":{tenths},\"cap_bytes_per_s\":{cap},\
         \"regime\":{regime},\"reasons\":[{reasons}]"
    )
}

/// One reading of the volume's statistics page as a JSON object: the page's stamps, counters and bins, or
/// `failed` with the reason of a reading that gave none.
fn page(page: &Page) -> String {
    let read = match page {
        Ok(read) => read,
        Err(reason) => return format!("{{\"failed\":{}}}", quoted(reason)),
    };
    let three = |[ops, bytes, time]: [u64; 3]| {
        format!("{{\"ops\":{ops},\"bytes\":{bytes},\"time_us\":{time}}}")
    };
    let bins = |bins: &[[u64; 3]]| {
        let bins = bins
            .iter()
            .map(|[lower, upper, count]| format!("[{lower},{upper},{count}]"));
        format!("[{}]", bins.collect::<Vec<String>>().join(","))
    };
    let [
        volume_iops,
        volume_throughput,
        instance_iops,
        instance_throughput,
    ] = read.exceeded;
    format!(
        "{{\"asked_us\":{},\"returned_us\":{},\"sequence\":{},\"read\":{},\"write\":{},\"exceeded\":{{\"volume_iops_us\":{volume_iops},\"volume_throughput_us\":{volume_throughput},\"instance_iops_us\":{instance_iops},\"instance_throughput_us\":{instance_throughput}}},\"read_latency\":{},\"write_latency\":{}}}",
        read.asked_us,
        read.returned_us,
        read.sequence,
        three(read.read),
        three(read.write),
        bins(&read.read_latency),
        bins(&read.write_latency),
    )
}

/// The members of a volume's part that state the readings of the statistics page around it: `page_open` and
/// `page_close`, and `page_look` where the part holds a look. A part of a file that holds no page line states
/// both readings as failed, by that reason.
fn pages(pages: Option<&Pages>) -> String {
    let unheld: Page = Err("the file holds no page line".to_owned());
    let (open, close) = pages.map_or((&unheld, &unheld), |pages| (&pages.open, &pages.close));
    let mut text = format!(
        ",\"page_open\":{},\"page_close\":{}",
        page(open),
        page(close)
    );
    if let Some(look) = pages.and_then(|pages| pages.look) {
        let command = if look.ended { "ended" } else { "not ended" };
        write!(
            text,
            ",\"page_look\":{{\"at_us\":{},\"command\":\"{command}\"}}",
            look.at_us
        )
        .expect("a string takes every write");
    }
    text
}

/// One file's member of the record.
///
/// # Errors
///
/// [`Roomless`] where a list of a part's latencies finds no memory.
fn file(raw: &Raw, workload: &Workload, given: &Given) -> Result<String, Roomless> {
    let which = raw.which();
    let mut parts = Vec::new();
    for (at, part) in raw.parts().iter().enumerate() {
        // The open part holds both operations, the two parts behind it the read or the hit and the last two the
        // write or the fill. A rate part runs over keys of the population, whatever its operation.
        let held: &[bool] = match at {
            0 => &[false, true],
            1 | 2 => &[false],
            _ => &[true],
        };
        let ops: Result<Vec<String>, Roomless> = held
            .iter()
            .map(|&above| {
                let op = quoted(which.ops()[usize::from(above)]);
                Ok(format!("{op}:{}", figures(part, above, which, workload)?))
            })
            .collect();
        let ops = ops?;
        let name = quoted(part.name());
        let mut text = format!("{{\"part\":{name},\"depth\":{}", part.depth());
        write!(
            text,
            ",\"begin_us\":{},\"end_us\":{}",
            part.begin_us(),
            part.end_us()
        )
        .expect("a string takes every write");
        if at == 0 {
            write!(text, ",\"lag_us\":{}", part.start_lag_us())
                .expect("a string takes every write");
            // The held read of a volume's run that held one, counted apart from the part's rows.
            if let Some(held) = raw.held_read() {
                let (ok, failed) = (held.ok, held.failed);
                write!(text, ",\"held_read\":{{\"ok\":{ok},\"error\":{failed}}}")
                    .expect("a string takes every write");
            }
        } else if which == Which::Wire {
            let share = lost_share(part, saturation_us(workload));
            // The parts behind the open part: the hit's control and the hits, then the fill's and the fills.
            let readings = readings(part, (held[0], at % 2 == 1), workload, given);
            write!(text, ",\"lost_share\":{share},{readings}").expect("a string takes every write");
        }
        if which == Which::Volume {
            text.push_str(&pages(part.pages()));
        }
        write!(text, ",\"ops\":{{{}}}}}", ops.join(",")).expect("a string takes every write");
        parts.push(text);
    }
    // A volume's file of the first unit's form names its form: its parts state no reading.
    let form = match raw.first_unit() {
        true => ",\"page_lines\":\"first-unit-form\"",
        false => "",
    };
    Ok(format!(
        "{{\"header\":{}{form},\"parts\":[{}]}}",
        raw.header(),
        parts.join(",")
    ))
}

/// What an order passed for the kind's value rules, as given, and the terms of each direction that the tool
/// computed from it and `workload`, each rounded down: the record's member `allowance`.
fn allowance(workload: &Workload, given: &Given) -> String {
    let terms = |above: bool| {
        let mix = Mix::of(workload, above);
        format!(
            "{{\"cap_bytes_per_s\":{},\"peak_bytes_per_s\":{},\"threshold_bytes_per_s\":{}}}",
            mix.carried(given.sustained_bits),
            mix.carried(given.peak_bits),
            mix.carried(given.peak_bits) / 2
        )
    };
    let (rule, sustained, peak) = (quoted(&given.rule), given.sustained_bits, given.peak_bits);
    let (share, of) = given.share;
    let (hit, fill) = (terms(false), terms(true));
    format!(
        "{{\"rule\":{rule},\"sustained_bits_per_s\":{sustained},\"peak_bits_per_s\":{peak},\
         \"share\":[{share},{of}],\"hit\":{hit},\"fill\":{fill}}}"
    )
}

/// The word the record states for the rule of its paired figures: a sum is of the two rows at one tape
/// position.
const BY_POSITION: &str = "tape-position";

/// The word the record states where the volume's open part holds another count of rows than the tape
/// positions its run holds, so that no row of it is shown to stand at a position.
const ROW_COUNT: &str = "row-count";

/// The record's member `paired`, as the module's text states it: for each of the five latency rows the sum
/// at the nearest rank of the row's quantile over the positions paired, with the count of those positions
/// and of the positions left out.
///
/// The wire's open part is the tape's steady span, row for row: the reader held each of its rows to the tape
/// row's operation and class, so the positions and what a row of the kind counts are read from it. The
/// volume's rows are walked beside the positions its run holds, each position, or each read where the run
/// wrote nothing. That walk is the map from a row of the volume to its position, and it is taken only where
/// the count of the volume's rows is the count of those positions. The count is what this function checks
/// of the map: that the two files were read against one schedule, so that a row and its position hold one
/// operation and class, is the reader's rule and the caller's.
///
/// # Errors
///
/// [`Roomless`] where a row's sums find no memory.
fn paired(workload: &Workload, volume: &Raw, wire: &Raw) -> Result<String, Roomless> {
    let positions = wire.open().samples();
    let in_run = |position: &Sample| !(volume.reads_only() && position.above());
    let rows = volume.open().samples();
    let places = positions.iter().filter(|position| in_run(position)).count();
    let mapped = rows.len() == places;
    let unpaired = if mapped {
        "null".to_owned()
    } else {
        format!(
            "{{\"reason\":{},\"volume_rows\":{},\"positions\":{places}}}",
            quoted(ROW_COUNT),
            rows.len()
        )
    };
    // Where the map is not shown the volume gives no row, so every position is left out.
    let shown = if mapped { rows } else { &[] };
    let large = large(workload);
    let every = |_: &Sample| true;
    let [p50, p90, p99, large_p99, fill_p99, ..] = ROWS;
    type Counted<'a> = (&'a [(&'a str, Quantile)], bool, &'a dyn Fn(&Sample) -> bool);
    let counted: [Counted; 3] = [
        (&[(p50, P50), (p90, P90), (p99, P99)], false, &every),
        (&[(large_p99, P99)], false, &large),
        (&[(fill_p99, P99)], true, &every),
    ];
    let mut members = Vec::new();
    for (named, above, counts) in counted {
        let (mut sums, mut left_out, mut next) = (Vec::new(), 0usize, shown.iter());
        for position in positions {
            let row = if in_run(position) { next.next() } else { None };
            if position.above() != above || !counts(position) {
                continue;
            }
            match row.filter(|row| row.ok() && position.ok()) {
                Some(row) => {
                    let sum = u128::from(row.latency_us()) + u128::from(position.latency_us());
                    kept(&mut sums, sum)?;
                }
                None => left_out += 1,
            }
        }
        sums.sort_unstable();
        for &(name, q) in named {
            members.push(format!(
                "{}:{{\"us\":{},\"paired\":{},\"left_out\":{left_out}}}",
                quoted(name),
                point(&sums, q),
                sums.len()
            ));
        }
    }
    Ok(format!(
        "{{\"by\":{},\"unpaired\":{unpaired},\"rows\":{{{}}}}}",
        quoted(BY_POSITION),
        members.join(",")
    ))
}

/// The record of `workload`'s ceiling run from the volume's file and the wire's, in that order: one line that
/// holds one JSON object with the members `kind`, `volume`, `wire`, `allowance`, `paired` and `reference`, the
/// fourth from what an order passed as `given`, the fifth the paired figures of the five latency rows and
/// the last the run's `reference`, its commit and the digest of its patch set in that order. The two files
/// are a pair the reader accepted against `workload` and one schedule of it.
///
/// # Errors
///
/// [`Roomless`] where a list of a part's latencies or of a row's paired sums finds no memory: each takes its
/// room as it grows, by a reservation that can fail.
///
/// # Panics
///
/// If the files stand out of their places, as [`placed`] states, or hold a class the workload has no size for,
/// which no file accepted against `workload` does.
pub fn text(
    workload: &Workload,
    volume: &Raw,
    wire: &Raw,
    given: &Given,
    reference: (&str, &str),
) -> Result<String, Roomless> {
    placed(volume, wire);
    let (commit, patches) = reference;
    Ok(format!(
        "{{\"kind\":{},\"volume\":{},\"wire\":{},\"allowance\":{},\"paired\":{},\
         \"reference\":{{\"commit\":{},\"patches\":{}}}}}\n",
        quoted(workload.kind()),
        file(volume, workload, given)?,
        file(wire, workload, given)?,
        allowance(workload, given),
        paired(workload, volume, wire)?,
        quoted(commit),
        quoted(patches)
    ))
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
