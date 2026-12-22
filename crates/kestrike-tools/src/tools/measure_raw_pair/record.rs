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
//! among them, the same words in every member. A volume's file whose failed page lines hold no `state`, the
//! form the case wrote ahead of that member, is taken for its rows: each of its page members states one fixed
//! reason in the failed form, the reader's `STATELESS`, no part of it holds `page_look`, and no page value
//! and no look of the file stands in the record. The volume's member of such a file, and of no other, holds
//! `page_lines` with the word `first-unit-form`, between its `header` and its `parts`. A part also holds
//! `page_look` where the samples file holds a look ahead of that part's open reading, and nowhere else: the
//! member is copied from the file's line, `at_us`, the case's clock behind the look, and `command`, `ended`
//! or `not ended`, and the record derives nothing of it. The case's rule stands apart from the member: behind
//! a reading that did not return or came out of sequence the case asks no page and looks, ahead of each later
//! part's open reading, at whether the unanswered page command had ended by then. A part that
//! began while that command stood unanswered may hold one command beside its rows that no row shows: the part
//! whose open reading did not return or came out of sequence, and each part whose look reads `not ended`. The
//! record holds the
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
//! large object's body size together. No line's `low` and `high` stand in the record: the sums at the two ranks
//! of the 95 percent interval and the least and the greatest of a part's ten tenth rates stand on the printed
//! lines alone, and the ten rates themselves are written nowhere.
//!
//! The record's last member, `reference`, holds the `commit` and the `patches` of the run's reference: the
//! commit and the digest of its patch set that both files met.

use std::fmt::Write;

use super::derive::{by_class, large, latencies, lost_slots, placed, ranked, rate};
use super::raw::{Page, Pages, Part, Raw, Sample, Which, saturation_us};
use crate::measure::bounds::{P50, P90, P99, Quantile};
use crate::measure::tape::quoted;
use crate::measure::workload::Workload;

/// The value of `sorted` at the nearest rank of `q` as JSON, `null` where `sorted` is empty.
fn point(sorted: &[u64], q: Quantile) -> String {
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
fn classes(part: &Part, above: bool, which: Which, workload: &Workload) -> String {
    let sorted = by_class(part, above, workload.object_bytes().len());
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
    format!("[{}]", members.collect::<Vec<String>>().join(","))
}

/// One operation's figures in `part` of a file of `which`. The latencies of the operation's rows are dropped
/// ahead of those of the large object and of the classes, so one such list stands at a time.
fn figures(part: &Part, above: bool, which: Which, workload: &Workload) -> String {
    let mut text = {
        let sorted = latencies(part, above, |_| true);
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
            let sorted = latencies(part, above, large(workload));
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
        let classes = classes(part, above, which, workload);
        write!(text, ",\"classes\":{classes}").expect("a string takes every write");
    }
    text.push('}');
    text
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
fn file(raw: &Raw, workload: &Workload) -> String {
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
        let ops: Vec<String> = held
            .iter()
            .map(|&above| {
                let op = quoted(which.ops()[usize::from(above)]);
                format!("{op}:{}", figures(part, above, which, workload))
            })
            .collect();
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
            write!(text, ",\"lost_share\":{share}").expect("a string takes every write");
        }
        if which == Which::Volume {
            text.push_str(&pages(part.pages()));
        }
        write!(text, ",\"ops\":{{{}}}}}", ops.join(",")).expect("a string takes every write");
        parts.push(text);
    }
    // A volume's file whose failed page lines hold no state names its form: its parts state no reading.
    let form = match raw.stateless() {
        true => ",\"page_lines\":\"first-unit-form\"",
        false => "",
    };
    format!(
        "{{\"header\":{}{form},\"parts\":[{}]}}",
        raw.header(),
        parts.join(",")
    )
}

/// The record of `workload`'s ceiling run from the volume's file and the wire's, in that order: one line that
/// holds one JSON object with the members `kind`, `volume`, `wire` and `reference`, the last an object of
/// `commit` and `patches`, the commit and the patch-set digest of the run's reference as `reference` gives
/// them. The two files are a pair the reader
/// accepted against `workload`.
///
/// # Panics
///
/// If the files stand out of their places, as [`placed`] states, or hold a class the workload has no size for,
/// which no file accepted against `workload` does.
pub fn text(workload: &Workload, volume: &Raw, wire: &Raw, reference: (&str, &str)) -> String {
    placed(volume, wire);
    let (commit, patches) = reference;
    format!(
        "{{\"kind\":{},\"volume\":{},\"wire\":{},\"reference\":{{\"commit\":{},\"patches\":{}}}}}\n",
        quoted(workload.kind()),
        file(volume, workload),
        file(wire, workload),
        quoted(commit),
        quoted(patches)
    )
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
