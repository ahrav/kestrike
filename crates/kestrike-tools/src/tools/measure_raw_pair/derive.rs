//! [`derive`] computes the kind's seven `MEASURE` lines from the volume's and the wire's raw samples by the
//! ceiling run's derivation.
//!
//! A latency line is a nearest-rank quantile of sums. Each counting row of the volume's open part that the line
//! counts gives one sum: its own latency plus the wire's median over the counting rows of the wire's open part
//! that carry the same operation, a hit for a read and a fill for a write, and the same class. The line's value
//! is the sum at the quantile's nearest rank, and its `low` and `high` are the sums at the two ranks of the 95
//! percent interval. The three hit quantiles count the reads, `hit-latency-large-p99` the reads of the large
//! object and `fill-latency-p99` the writes. The large object is one record size: where more than one class
//! holds its body size, its line counts the reads of each such class and adds one median, over the hits of all
//! of them, so the line is its reads' p99 plus that median. A sum is taken in 128 bits and holds any two
//! latencies whole. A latency row whose figure takes a class's median transport prints
//! no line where a class with a counting raw read or write has no counting raw transport of that operation: the
//! line would stand over the classes that remain alone, so a note names each such class with both counts in
//! its place. The bound on a latency line holds in every `characterization` run: a raw read, a raw write or a
//! raw transport exchange that did not end well counts for no figure, and a latency row prints no line where
//! more than one in a thousand of the operations it expects, of the device or of the transport, ended
//! otherwise; a note names both counts of each side. The operations a row expects are the rows of the open
//! part that the tape gives its operation, and its class for the large object's row: the reader holds the part
//! to the tape's rows. The wire's median is taken for each class because an
//! object's transport grows with its size: the high quantiles of the mix fall among the rows of the large
//! object, and one median over the mix would add a small object's transport to them. The two files come from
//! two runs of one tape, and each file's rows count by that file's own outcomes: a tape row that failed in one
//! file still counts in the other.
//!
//! A throughput line is the smaller of the volume's and the wire's body bytes a second in the rate part at
//! depth `concurrency`, with `low` and `high` the least and greatest of ten equal parts of that part: all three
//! figures come from the file whose part counts fewer bytes, and from the volume's where both count the same.
//! Each of the three prints as the smaller of that figure and the row's cap, the body bytes a second that the
//! client class's sustained rate carries in the row's direction, as `allowance` derives it from the rate an
//! order gives and the workload's byte costs: nothing above the wire's limit at the sustained rate is
//! credited to the raw path, whichever file's part is the slower. A note names a row with a figure above its
//! cap, with the three figures and the cap.
//! The raw cases start the rows of a rate part only on turns that begin inside its first `saturation_s`, and no
//! row on a later turn, so that
//! span is what a rate and its ten parts are taken over: a row that ends at or behind the span's end counts for no
//! rate. The raw volume case holds a part at its depth through that span. On the wire the depth is a target
//! and an upper bound that the pinger refills toward: a send that the transport refuses leaves that turn
//! below it, in a part of fills and in a part of hits. A part of hits has a rule more: its pinger starts no
//! exchange on a turn on which a receipt still waits for the transport, and
//! starts toward the depth again on the first turn on which none waits. The reader holds a part to that span or
//! longer and to at most its depth of rows in flight, and a volume's part from below as well at its first rows
//! and at its last, by the two rules `raw` states; how far the
//! depth was held between them is the cases' rule and no check of the tool. A part holds at most
//! `bounds::COUNT_MAX` rows, 33,554,432, so above a span of 111 seconds those rows, and not the raw cases'
//! reserve of 300,000 rows a second, bound the rate a part can hold: 33,554,432 rows divided by the span.
//!
//! A throughput line stands on the rows its parts started. The bound on a throughput line holds by record size
//! for each raw rate part a throughput row reads, the volume's and the wire's part at depth `concurrency`: where
//! a record size of positive weight has no row that started inside the part's span, or more than one in a
//! thousand of the rows of one record size that started inside it ended otherwise, the row prints no line and
//! a note with the part's counts by record size. A record size is a body size: the classes that hold one body
//! size are one record size, whose rows and weights are taken together. A rate part's row is intended at its
//! start, so its start is its end less its latency.
//!
//! The bound by count does not hold the slot time a lost exchange takes. The raw wire case finds an exchange
//! lost once [`LOST_US`] have passed behind its send, at the turn that finds it, and the exchange holds one of
//! the part's `depth` slots at least that long: a
//! part can pass the bound by count with most of its slot time held by a few lost exchanges, and its rate is
//! then the rate of the slots that were left. So a throughput row also prints no line where the lost exchanges
//! of the wire's part `hit` or `fill`, its rate parts at depth `concurrency`, held more than
//! [`LOST_SLOT_SHARE`] of the part's slot time:
//! the slot time is the part's depth times its span, and each lost row holds [`LOST_US`] from its start, cut at
//! the span's end, which is the least it held. A part at the bound gives its line. The note names the slot
//! time the lost exchanges held and the slot time allowed. The wire's parts `hit-1` and `fill-1` withhold no
//! line, at a concurrency of 1 as well. The volume's parts hold no such bound: a failed device command ends
//! as it completes and holds its queue entry for no set time.
//!
//! A latency runs from a row's intended send to its end. A row whose outcome is not `ok` counts for no line, and
//! a note counts such rows. A line has no value, and a note names the cause in its place, where a class the line
//! counts on the volume has no counting row on the wire, where more than one in a thousand of its operations
//! on a side ended otherwise, where the volume's counting rows of the line are too
//! few for a value with both ranks of the interval, where a rate part at depth `concurrency` does not hold the
//! bound by record size, where the lost exchanges of the wire's part `hit` or `fill` held more of its slot
//! time than the bound allows, or where either file's part at depth `concurrency` holds no
//! counting row that ends inside the span.
//!
//! [`occupancy`] states one observation more of the wire's four rate parts, for standard error alone: the
//! slot time each part's rows occupied inside its span, of its declared depth times the span, as
//! [`occupied_slots`] sums it. On the wire the depth is a target, so the figure shows how far a part held it.
//! No line, no bound and no refusal reads it, and it stands in no record.
//!
//! The lines are derived from a volume's file of either arm of the raw volume case as from the default run's:
//! the held reads of a run that held one are no rows and count for no line. The file of a run that wrote
//! nothing holds no write: `fill-latency-p99` has no counting row of the volume and `fill-throughput` no part,
//! so neither has a line, each with its note. The record names the arm of the volume's run, and a line carries
//! no mark of it: the first note, on standard error, names the arm of such a file.
//!
//! A list that holds a figure for each row of a part, the latencies of [`latencies`] and [`by_class`] and the
//! sums of a latency line, takes its room as it grows, by a reservation that can fail, as the reader's rows of
//! a rate part do. Where one finds no memory, [`derive`] ends with [`Roomless`], which the command prints as
//! its refusal at exit status 1, where a growth that cannot fail would end the process.

use std::fmt;

use super::allowance::{Given, Mix};
use super::raw::{LOST_US, Part, Raw, Sample, Which, saturation_us};
use crate::measure::bounds::{self, P50, P90, P99, Quantile};
use crate::measure::judge::{Line, Unit, Verdict};
use crate::measure::workload::Workload;

/// The rows of the kind, in the order their lines print.
pub const ROWS: [&str; 7] = [
    "hit-latency-p50",
    "hit-latency-p90",
    "hit-latency-p99",
    "hit-latency-large-p99",
    "fill-latency-p99",
    "hit-throughput",
    "fill-throughput",
];

const MICROS: u128 = 1_000_000;

/// The most of a wire rate part's slot time that its lost exchanges hold under a throughput line, as a numerator
/// and a denominator: 0.05. It is a working value of the kind's measurement.
pub const LOST_SLOT_SHARE: (u128, u128) = (1, 20);

// The record states a share rounded up to a thousandth, which reads on the bound's side of the comparison
// only where the bound is a whole count of thousandths.
const _: () = assert!((LOST_SLOT_SHARE.0 * 1_000).is_multiple_of(LOST_SLOT_SHARE.1));

/// A list of the rows' figures finds no memory for more members than the count it holds: the latencies or the
/// sums of a part's rows, or the spans and lags of the arrival's form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Roomless(pub usize);

impl std::error::Error for Roomless {}

impl fmt::Display for Roomless {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let held = self.0;
        write!(
            f,
            "a list of the rows' figures finds no memory for more rows than its {held}"
        )
    }
}

/// Adds `member` to `list`, whose room grows by a reservation that can fail: a list holds a member for a row
/// of a part, and a part up to `bounds::COUNT_MAX` rows.
///
/// # Errors
///
/// [`Roomless`] with the members the list holds, where it finds no memory for one more. The list holds what
/// it held.
pub fn kept<T>(list: &mut Vec<T>, member: T) -> Result<(), Roomless> {
    list.try_reserve(1).map_err(|_| Roomless(list.len()))?;
    list.push(member);
    Ok(())
}

/// The latencies, in ascending order, of the counting rows of `part` that `above` and `counts` select. `above`
/// selects the operation: `true` the write or the fill, which the open part gives a key above the population,
/// and `false` the read or the hit. A rate part holds one operation over keys of the population, so there
/// `above` names the part's operation and no side of a key.
///
/// # Errors
///
/// [`Roomless`] where the list finds no memory for a row's latency.
pub fn latencies(
    part: &Part,
    above: bool,
    counts: impl Fn(&Sample) -> bool,
) -> Result<Vec<u64>, Roomless> {
    let counting = |sample: &&Sample| sample.ok() && sample.above() == above && counts(sample);
    let mut sorted = Vec::new();
    for sample in part.samples().iter().filter(counting) {
        kept(&mut sorted, sample.latency_us())?;
    }
    sorted.sort_unstable();
    Ok(sorted)
}

/// The latencies, in ascending order for each class, of the counting rows of `part` of the operation `above`
/// selects, as [`latencies`] states it: entry `c` holds those of class `c`, of `classes` classes.
///
/// # Errors
///
/// [`Roomless`] where a class's list finds no memory for a row's latency.
///
/// # Panics
///
/// If a counting row of the operation holds a class at or above `classes`; a file accepted against a workload
/// of `classes` classes holds none.
pub fn by_class(part: &Part, above: bool, classes: usize) -> Result<Vec<Vec<u64>>, Roomless> {
    let mut sorted = vec![Vec::new(); classes];
    let counting = |sample: &&Sample| sample.ok() && sample.above() == above;
    for sample in part.samples().iter().filter(counting) {
        kept(
            &mut sorted[usize::from(sample.class())],
            sample.latency_us(),
        )?;
    }
    for latencies in &mut sorted {
        latencies.sort_unstable();
    }
    Ok(sorted)
}

/// Whether a row carries the workload's large object: the one selection by size that a line and the record
/// make.
pub fn large(workload: &Workload) -> impl Fn(&Sample) -> bool + '_ {
    let bodies = workload.object_bytes();
    |sample| bodies[usize::from(sample.class())] == workload.large_object_bytes()
}

/// The value of `sorted` at the nearest rank of `q`, or `None` where `sorted` is empty.
pub fn ranked<T: Copy>(sorted: &[T], q: Quantile) -> Option<T> {
    let n = u64::try_from(sorted.len()).ok().filter(|n| *n > 0)?;
    Some(sorted[q.nearest_rank(n) as usize - 1])
}

/// The value of `sorted` at the nearest rank of `q`, with the values at the low and the high rank of its 95
/// percent interval, or `None` where `sorted` is empty or gives no such rank on a side.
///
/// # Panics
///
/// If `sorted` holds more values than `bounds::COUNT_MAX`, the most rows of a part of an accepted file.
pub fn quantile<T: Copy>(sorted: &[T], q: Quantile) -> Option<[T; 3]> {
    let value = ranked(sorted, q)?;
    let ranks = bounds::ranks(sorted.len() as u64, q);
    let at = |rank: u64| sorted[rank as usize - 1];
    Some([value, at(ranks.low()?), at(ranks.high()?)])
}

/// The body bytes of the counting rows of `part` that end inside its first `window_us` microseconds, the span in
/// which the turns begin on which the raw cases start a rate part's rows, at its depth on the volume and, on
/// the wire, toward a depth that is a target and an upper bound in a part of fills and in a part of hits, as
/// the module's text states it, and with them the rate of each of ten equal parts of
/// that window in the window's order, in body bytes a second, each row counted in the tenth its end falls in.
/// A row that ends at or behind the window's end belongs to the part's drain and counts for no rate. `None`
/// where the window has no length or no counting row ends in it.
///
/// # Panics
///
/// If a counting row that ends inside the window holds a class `bodies` has no entry for, or, where overflow
/// checks are on, a counting row ends ahead of the part's begin; a file accepted against the workload whose
/// sizes `bodies` are holds neither.
pub fn tenths(part: &Part, bodies: &[u64], window_us: u64) -> Option<(u128, [u128; 10])> {
    let window = u128::from(window_us);
    let (mut tenths, mut total) = ([0u128; 10], 0u128);
    for sample in part.samples().iter().filter(|sample| sample.ok()) {
        let offset = u128::from(sample.end_us() - part.begin_us());
        if offset >= window {
            continue;
        }
        let bytes = u128::from(bodies[usize::from(sample.class())]);
        tenths[(offset * 10 / window) as usize] += bytes;
        total += bytes;
    }
    (total > 0).then(|| (total, tenths.map(|bytes| bytes * MICROS * 10 / window)))
}

/// `total` body bytes counted over `window_us` microseconds, in whole bytes a second, rounded down.
///
/// # Panics
///
/// If `window_us` is 0. Each caller reaches this behind [`tenths`], which gives none for a window of no
/// length.
pub fn per_second(total: u128, window_us: u64) -> u128 {
    total * MICROS / u128::from(window_us)
}

/// The body bytes [`tenths`] counts of `part`, and with them those bytes a second and the least and the
/// greatest of the ten rates. `None` where [`tenths`] gives none.
///
/// # Panics
///
/// As [`tenths`] states.
pub fn rate(part: &Part, bodies: &[u64], window_us: u64) -> Option<(u128, [u128; 3])> {
    let (total, rates) = tenths(part, bodies, window_us)?;
    let (least, greatest) = (rates.iter().min()?, rates.iter().max()?);
    Some((total, [per_second(total, window_us), *least, *greatest]))
}

/// The three figures of a throughput line from the volume's and the wire's rate part: the bytes a second, the
/// least tenth and the greatest tenth of the part that counts fewer body bytes inside the window, and of the
/// volume's where both count the same. `None` where either part gives no rate. Both rates are taken over one
/// window, so the counted bytes order them exactly, also where the whole bytes a second of the two are equal.
pub fn slower(volume: &Part, wire: &Part, bodies: &[u64], window_us: u64) -> Option<[u128; 3]> {
    let (device_bytes, device) = rate(volume, bodies, window_us)?;
    let (transport_bytes, transport) = rate(wire, bodies, window_us)?;
    Some(match transport_bytes < device_bytes {
        true => transport,
        false => device,
    })
}

/// Whether more than one in a thousand of `read` operations `ended` otherwise than well: the bound a latency
/// line holds the device's operations and the transport's to, and a throughput line the rows of one record
/// size of a rate part.
pub fn over_bound(ended: usize, read: usize) -> bool {
    ended as u128 * 1000 > read as u128
}

/// The rows of the rate `part` that started inside its first `window_us` microseconds, the span in which the
/// turns begin on which the raw
/// cases start its rows, at its depth or, in a part of hits of the wire, at its depth at the most, by class:
/// entry `c` holds the count of those rows of class `c` that ended
/// otherwise than well, and the count of all of them. A rate part's row is intended at its start, so a row
/// started at its end less its latency.
///
/// # Panics
///
/// If a row that started inside the window holds a class at or above `classes`, or, where overflow checks are
/// on, a row is intended ahead of the part's begin; a file accepted against a workload of `classes` classes
/// holds neither.
pub fn started(part: &Part, classes: usize, window_us: u64) -> Vec<[usize; 2]> {
    let mut counts = vec![[0usize; 2]; classes];
    for sample in part.samples() {
        let offset_us = sample.end_us() - sample.latency_us() - part.begin_us();
        if offset_us < window_us {
            let [ended, started] = &mut counts[usize::from(sample.class())];
            *ended += usize::from(!sample.ok());
            *started += 1;
        }
    }
    counts
}

/// A rate part's rows by record size, from its rows by class as [`started`] gives them: the classes that hold
/// one body size in `bodies` are one record size. Each entry holds the body size, the two counts of its
/// classes taken together and the sum of their weights, in the order of each size's first class.
///
/// # Panics
///
/// Unless `counts`, `weights` and `bodies` hold one entry for each class: a bound read over fewer classes than
/// the workload holds would pass a class it never read.
pub fn sized(
    counts: &[[usize; 2]],
    weights: &[u64],
    bodies: &[u64],
) -> Vec<(u64, [usize; 2], u64)> {
    let classes = bodies.len();
    assert!(
        counts.len() == classes && weights.len() == classes,
        "the counts and the weights hold one entry for each class"
    );
    let mut sizes: Vec<(u64, [usize; 2], u64)> = Vec::new();
    for ((&[ended, started], &weight), &body) in counts.iter().zip(weights).zip(bodies) {
        match sizes.iter_mut().find(|(size, ..)| *size == body) {
            Some((_, [failed, rows], weights)) => {
                *failed += ended;
                *rows += started;
                *weights += weight;
            }
            None => sizes.push((body, [ended, started], weight)),
        }
    }
    sizes
}

/// Whether a throughput line stands on `counts`, a rate part's rows by class as [`started`] gives them: each
/// record size of positive weight holds a row, and no more than one in a thousand of the rows of one record
/// size ended otherwise. The classes of one body size are one record size, as [`sized`] takes them together.
///
/// # Panics
///
/// As [`sized`] states.
pub fn stands(counts: &[[usize; 2]], weights: &[u64], bodies: &[u64]) -> bool {
    let held = |&(_, [ended, started], weight): &(u64, [usize; 2], u64)| {
        !over_bound(ended, started) && (weight == 0 || started > 0)
    };
    sized(counts, weights, bodies).iter().all(held)
}

/// The slot time of `part`, a rate part of the wire's file, over its first `window_us` microseconds, the span
/// in which the turns begin on which the raw wire case starts its exchanges, a part of fills at its depth and a
/// part of hits at its depth
/// at the most, and ahead of it the slot time its lost exchanges held
/// there, both in microseconds. The slot time is the part's depth times the window. A lost row holds
/// [`LOST_US`] from its start, the time the case waits before it ends an exchange as lost, cut at the window's
/// end: the row's own end stands at or behind that time, at the turn that found the loss, so the figure is the
/// least slot time the lost exchanges held, and a row that starts at or behind the window's end holds none. A
/// rate part's row is intended at its start, so a row started at its end less its latency; an open part's rows
/// are not, and the figure is none of an open part.
///
/// # Panics
///
/// Where overflow checks are on, if a row is intended ahead of the part's begin; an accepted file holds none.
pub fn lost_slots(part: &Part, window_us: u64) -> (u128, u128) {
    let lost = part.samples().iter().filter(|sample| !sample.ok());
    let held = lost.map(|sample| {
        let offset_us = sample.end_us() - sample.latency_us() - part.begin_us();
        u128::from(LOST_US.min(window_us.saturating_sub(offset_us)))
    });
    (held.sum(), u128::from(part.depth()) * u128::from(window_us))
}

/// The slot time of `part`, a rate part of the wire's file, over its first `window_us` microseconds, as
/// [`lost_slots`] takes it, the part's declared depth times the window, and ahead of it the slot time its
/// rows occupied there, both in microseconds: the sum over the part's rows, of either outcome, of the length
/// of each row's interval from its start to its end inside the window, which runs from the part's begin to
/// `window_us` behind it. A row is cut at the window's two ends, so a row that crosses one counts for its
/// time inside alone and a row outside counts for none. The figure is one sum over rows the file holds and
/// reads a file of any run alike: it is an observation, which no line, bound or refusal reads.
pub fn occupied_slots(part: &Part, window_us: u64) -> (u128, u128) {
    let (begin_us, end_us) = (part.begin_us(), part.begin_us().saturating_add(window_us));
    let inside = |sample: &Sample| {
        let (from_us, to_us) = (sample.start_us().max(begin_us), sample.end_us().min(end_us));
        u128::from(to_us.saturating_sub(from_us))
    };
    let occupied = part.samples().iter().map(inside).sum();
    (occupied, u128::from(part.depth()) * u128::from(window_us))
}

/// The sentences of the slot time that the rows of the wire's four rate parts occupied, for standard error
/// alone: one for each rate part of `wire`, in the file's order, which states the two figures of
/// [`occupied_slots`] over the workload's `saturation_s`, the slot time as its two factors, the part's
/// declared depth and the window in microseconds.
pub fn occupancy(workload: &Workload, wire: &Raw) -> Vec<String> {
    let window_us = saturation_us(workload);
    let sentence = |part: &Part| {
        let (occupied, _) = occupied_slots(part, window_us);
        format!(
            "slots: the wire's part {}: {occupied} of {} times {window_us} slot-microseconds occupied inside \
             its saturation_s, the time its rows were in flight there, an observation that enters no line \
             and no record",
            part.name(),
            part.depth()
        )
    };
    wire.parts().iter().skip(1).map(sentence).collect()
}

/// Holds the two files of a ceiling run to their places, ahead of any figure read from them.
///
/// # Panics
///
/// If `volume` is no file of the volume or `wire` no file of the wire. The command reads each file under its
/// own word, so no run reaches the panic; it keeps a call with the two files exchanged, or with one file
/// twice, from printing the lines of the wire's rows under the volume's name.
pub fn placed(volume: &Raw, wire: &Raw) {
    let placed = (volume.which(), wire.which()) == (Which::Volume, Which::Wire);
    assert!(
        placed,
        "the volume's file stands first and the wire's second"
    );
}

/// The lines of `workload`'s kind from the volume's file and the wire's, in that order, with a note for each
/// line that has no value and one for each file's rows that count for no measure. The two files are a pair the
/// reader accepted against `workload` and one schedule of it. A throughput line prints no figure above its
/// row's cap at the sustained rate that `given` holds.
///
/// # Errors
///
/// [`Roomless`] where a list of latencies or of a line's sums finds no memory for a row's figure.
///
/// # Panics
///
/// If the files stand out of their places, as [`placed`] states, or hold a class the workload has no size for,
/// which no file accepted against `workload` does.
pub fn derive(
    workload: &Workload,
    volume: &Raw,
    wire: &Raw,
    given: &Given,
) -> Result<Verdict, Roomless> {
    placed(volume, wire);
    let bodies = workload.object_bytes();
    let large = large(workload);
    let every = |_: &Sample| true;
    let (mut lines, mut notes) = (Vec::new(), Vec::new());
    // No line carries a mark of the arm of the volume's run, so the first note names it.
    let held = volume
        .held_read()
        .map(|_| "held one read through its open part");
    let arm = [held, volume.reads_only().then_some("wrote nothing")];
    let arm: Vec<&str> = arm.into_iter().flatten().collect();
    if !arm.is_empty() {
        let did = arm.join(" and ");
        notes.push(format!(
            "volume: the file's run {did}, an arm of the raw volume case"
        ));
    }
    let [p50, p90, p99, large_p99, fill_p99, hit_rate, fill_rate] = ROWS;
    let medians = |above: bool| -> Result<Vec<Option<u64>>, Roomless> {
        let sorted = by_class(wire.open(), above, bodies.len())?;
        Ok(sorted.iter().map(|sorted| ranked(sorted, P50)).collect())
    };
    let (hits, fills) = (medians(false)?, medians(true)?);
    // The large object's hits are one record size: each class of its body size takes one median, over the hits
    // of all such classes.
    let pooled = ranked(&latencies(wire.open(), false, &large)?, P50);
    let pooled = |body: &u64| pooled.filter(|_| *body == workload.large_object_bytes());
    let large_hits: Vec<Option<u64>> = bodies.iter().map(pooled).collect();
    // Writes the lines of `rows`, which count the volume's rows that `above` and `counts` select and add the
    // median that `medians` holds for a row's class, or one note for each where a class with such a row has no
    // median on the wire or where more than one in a thousand of the rows the lines read on a side ended
    // otherwise. A sum is taken in 128 bits, which hold any two latencies of 64 bits whole.
    let mut latency = |rows: &[(&'static str, Quantile)],
                       above: bool,
                       counts: &dyn Fn(&Sample) -> bool,
                       medians: &[Option<u64>]|
     -> Result<(), Roomless> {
        let counting = |sample: &&Sample| sample.ok() && sample.above() == above && counts(sample);
        let (mut sums, mut bare) = (Vec::new(), vec![0usize; medians.len()]);
        for sample in volume.open().samples().iter().filter(counting) {
            match medians[usize::from(sample.class())] {
                Some(median) => {
                    let sum = u128::from(sample.latency_us()) + u128::from(median);
                    kept(&mut sums, sum)?;
                }
                None => bare[usize::from(sample.class())] += 1,
            }
        }
        let (device, transport) = (Which::Volume.ops(), Which::Wire.ops());
        let (device, transport) = (device[usize::from(above)], transport[usize::from(above)]);
        let mut causes: Vec<String> = bare
            .iter()
            .enumerate()
            .filter(|(_, rows)| **rows > 0)
            .map(|(class, rows)| {
                format!(
                    "class {class} holds {rows} counting {device} rows on the volume and 0 counting \
                     {transport} rows on the wire"
                )
            })
            .collect();
        // The operations the lines read, of the device and of the transport, with those that ended otherwise.
        let read_of = |part: &Part| {
            let selected = |sample: &&Sample| sample.above() == above && counts(sample);
            let rows = part.samples().iter().filter(selected);
            (
                rows.clone().filter(|sample| !sample.ok()).count(),
                rows.count(),
            )
        };
        let (ended, read) = read_of(volume.open());
        let (lost, sent) = read_of(wire.open());
        if over_bound(ended, read) || over_bound(lost, sent) {
            causes.push(format!(
                "{ended} of the volume's {read} {device} rows and {lost} of the wire's {sent} {transport} rows \
                 ended otherwise, more than one in a thousand on a side"
            ));
        }
        // The sums are ranked only where the lines stand: a line that a cause withholds reads none of them.
        if causes.is_empty() {
            sums.sort_unstable();
        }
        for &(name, q) in rows {
            match causes.is_empty().then(|| quantile(&sums, q)).flatten() {
                Some([value, low, high]) => {
                    lines.push(Line::clamped(name, Unit::MicrosAsMillis, value, low, high));
                }
                None if causes.is_empty() => notes.push(format!(
                    "{name}: the volume's open part holds {} counting rows of the line, too few for a value \
                     with its 95 percent ranks",
                    sums.len()
                )),
                None => notes.push(format!("{name}: no line: {}", causes.join("; "))),
            }
        }
        Ok(())
    };
    latency(&[(p50, P50), (p90, P90), (p99, P99)], false, &every, &hits)?;
    latency(&[(large_p99, P99)], false, &large, &large_hits)?;
    latency(&[(fill_p99, P99)], true, &every, &fills)?;
    let window_us = saturation_us(workload);
    for (name, above) in [(hit_rate, false), (fill_rate, true)] {
        // The volume's file of a run that wrote nothing holds no write part; a wire's file holds each part.
        let (Some(device), Some(transport)) = (volume.rate_part(above), wire.rate_part(above))
        else {
            notes.push(format!(
                "{name}: no line: the volume's file is of a run that wrote nothing and holds no write part"
            ));
            continue;
        };
        // The bound by record size, of the volume's part and of the wire's: a part that does not hold it gives
        // the row no line, whichever file's rate is the smaller.
        let broken = |(raw, part): (&Raw, &Part)| {
            let counts = started(part, bodies.len(), window_us);
            let by_size = |(body, [ended, started], _): &(u64, [usize; 2], u64)| {
                format!("{body} bytes: {ended} of {started}")
            };
            let sizes = sized(&counts, workload.weights(), bodies);
            let by_size: Vec<String> = sizes.iter().map(by_size).collect();
            (!stands(&counts, workload.weights(), bodies)).then(|| {
                format!(
                    "of the rows the {}'s part {} started inside its saturation_s, by record size, {} ended \
                     otherwise, where a record size of positive weight holds no such row or more than one in \
                     a thousand of a record size's ended otherwise",
                    raw.which().word(),
                    part.name(),
                    by_size.join(", ")
                )
            })
        };
        let files = [(volume, device), (wire, transport)];
        let mut causes: Vec<String> = files.into_iter().filter_map(broken).collect();
        // The second bound, of the wire's part alone: the slot time its lost exchanges held against the
        // share of the part's slot time a line allows. Both products stand in 128 bits: a part holds at
        // most `bounds::COUNT_MAX` lost rows of `LOST_US` each, and its depth is at most 1,024.
        let (lost, slots) = lost_slots(transport, window_us);
        let (share, of) = LOST_SLOT_SHARE;
        if lost * of > slots * share {
            causes.push(format!(
                "the lost exchanges of the wire's part {} held {lost} microseconds of its slot time inside \
                 its saturation_s, above the {} allowed of {slots}",
                transport.name(),
                slots * share / of
            ));
        }
        if !causes.is_empty() {
            notes.push(format!("{name}: no line: {}", causes.join("; ")));
            continue;
        }
        match slower(device, transport, bodies, window_us) {
            Some([value, low, high]) => {
                // The cap is taken ahead of the line, which holds no figure above it. The greatest tenth is
                // the greatest of the three figures.
                let cap = Mix::of(workload, above).carried(given.sustained_bits);
                if high > cap {
                    notes.push(format!(
                        "{name}: the value {value}, the low {low} and the high {high} bytes a second are \
                         the part's figures, and each one above the cap of {cap}, the wire's limit at the \
                         sustained rate, prints as the cap"
                    ));
                }
                let [value, low, high] = [value, low, high].map(|figure| figure.min(cap));
                lines.push(Line::clamped(name, Unit::Count, value, low, high));
            }
            None => notes.push(format!(
                "{name}: a part at depth concurrency holds no counting row that ends in its saturation_s"
            )),
        }
    }
    for raw in [volume, wire] {
        let failed = |part: &Part| part.samples().iter().filter(|sample| !sample.ok()).count();
        let counts: Vec<String> = raw
            .parts()
            .iter()
            .map(|part| format!("{} {}", part.name(), failed(part)))
            .collect();
        notes.push(format!(
            "{}: rows that are {} count for no measure: {}",
            raw.which().word(),
            raw.which().failed(),
            counts.join(", ")
        ));
    }
    Ok(Verdict::new(workload.kind(), &ROWS, lines, notes))
}

#[cfg(test)]
#[path = "derive_tests.rs"]
pub(crate) mod tests;
