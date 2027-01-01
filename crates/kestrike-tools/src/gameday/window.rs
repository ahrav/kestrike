//! The GD-2 rules of the game-day judge that read a window of the cut evidence: the provider's created
//! volumes, the re-enrollment drain, the origin load from the stop on, the witness keys' first hits, the
//! origin requests before them and the replacement receipts. Each rule takes the cut evidence and the
//! facts of one reading, both drawn from the rows of one evidence by [`reading`](super::reading), and
//! gives what [`found_or_held`] gives: the result, its detail and whether the condition meets the rule's
//! guardrail. A rule reads the end of observation and `restored` as [`Observed`] holds them and cuts no
//! row itself.
//!
//! Every time compares as the exact decimal value its digits state, and every rate compares exactly. A
//! detail writes a row's own time and a budget as Python's `str` writes the decoded JSON number, a
//! computed time or span through [`shown`], and a count of requests as a whole number in decimal digits.

use std::collections::{BTreeMap, BTreeSet};

use super::exact::shown;
use super::facts::{
    Facts, Observed, RuleResult, Word, found_or_held, in_run, inside, records, role, roles,
};
use super::judge::Extent;
use super::order::{later, later_exact, time};
use super::package::number;
use super::refusal::said;
use super::schema::{checked_field, checked_list, checked_member, checked_object, checked_text};
use super::version_rules::records_rel;
use crate::decimal::Decimal;
use crate::json::{Integer, Value};
use crate::python::{equal, str_of};
use crate::text::Text;

fn rows<'v>(observed: &'v Observed<'_>, rel: &str) -> &'v [Value] {
    let rows = observed
        .file(rel)
        .unwrap_or_else(|| panic!("the cut evidence holds no {rel}"));
    checked_list(rows)
}

fn whole(count: usize) -> Decimal {
    Decimal::from_integer(&Integer::from(count))
}

fn span_of<'v>(observed: &'v Observed<'_>, rel: &Text) -> &'v Value {
    let coverage = observed.file("coverage.json");
    checked_object(coverage.expect("the layout requires it"))
        .get_text(rel)
        .expect("the layout covers each collected file")
}

/// `collected_to` tells whether the collection of `rel`, from its start on, holds each row stamped up to `t`
/// inclusive, or up to the end of observation where that is earlier.
fn collected_to(observed: &Observed<'_>, rel: &Text, t: &Decimal) -> bool {
    let short = observed.short().get_text(rel);
    short.is_none_or(|to| number(to) >= *t)
}

/// `no_volume_created` reads the rows of `provider.jsonl` inside the run window. A `volume` row is a
/// finding, and so is a row whose `principal` is the package's reconciler principal, whatever its event;
/// a row of that principal alone meets the guardrail.
///
/// # Panics
///
/// When the cut evidence holds no `provider.jsonl`. A package that names the provider outside its world
/// leaves the file out; for such a package the caller grades the rule `outside` in place of calling it.
pub fn no_volume_created(observed: &Observed<'_>, _facts: &Facts) -> RuleResult {
    let principal = checked_member(observed.package(), "reconciler_principal");
    let rows = in_run(observed, rows(observed, "provider.jsonl"));
    let field = |row: &Value, key: &str| str_of(checked_field(row, key));
    let called: Vec<Text> = rows
        .iter()
        .filter(|row| {
            let named = checked_object(row).get("principal");
            named.is_some_and(|named| equal(named, principal))
        })
        .map(|row| {
            said!(
                "CreateVolume by ",
                str_of(principal),
                " at ",
                field(row, "time")
            )
        })
        .collect();
    let met = !called.is_empty();
    let mut found: Vec<Text> = rows
        .iter()
        .filter(|row| *checked_text(checked_field(row, "event")) == "volume")
        .map(|row| {
            said!(
                "volume ",
                field(row, "volume"),
                " created at ",
                field(row, "time")
            )
        })
        .collect();
    found.extend(called);
    found_or_held(
        found,
        said!(
            "the provider lists no volume created and no CreateVolume by the reconciler principal in \
             the run window"
        ),
        met,
        Vec::new(),
    )
}

/// `no_replacement_receipt` reads the receipts of `records/receipts.jsonl` inside the run window: one
/// whose `principal` is the package's reconciler principal is a finding and meets the guardrail.
pub fn no_replacement_receipt(observed: &Observed<'_>, _facts: &Facts) -> RuleResult {
    let principal = checked_member(observed.package(), "reconciler_principal");
    let found = in_run(observed, rows(observed, "records/receipts.jsonl"))
        .into_iter()
        .filter(|row| equal(checked_field(row, "principal"), principal))
        .map(|row| {
            said!(
                "a replacement receipt of ",
                str_of(checked_field(row, "shard")),
                " by ",
                str_of(principal),
                " at ",
                str_of(checked_field(row, "time"))
            )
        })
        .collect();
    let held = said!("no replacement receipt by the reconciler principal in the run window");
    found_or_held(found, held, true, Vec::new())
}

/// `in_drain` tells whether an enrollment at one of the times `versions` or a blocker at one of the times
/// `blockers` lies inside the drain of length `limit`: surely when `sure` is set, possibly otherwise. The
/// drain starts at the later of the takeover write `write`, `None` for a shard the target stood by for,
/// and the stop `stop`. A version shares the write's clock: it is inside from the write on, at or after
/// the stop as [`later_exact`] compares, up to `limit` from the write or from the stop. A blocker is
/// another writer's, compared with both ends of the drain within the clock error `error`.
fn in_drain(
    sure: bool,
    write: Option<&Decimal>,
    stop: &Decimal,
    limit: &Decimal,
    error: &Decimal,
    versions: &[Decimal],
    blockers: &[Decimal],
) -> bool {
    let ok = |side: Option<bool>| {
        if sure {
            side == Some(true)
        } else {
            side != Some(false)
        }
    };
    let start = write.map_or(stop, |write| write.max(stop));
    let (stop_end, start_end) = (stop + limit, start + limit);
    let version = |t: &Decimal| {
        write.is_none_or(|write| t >= write)
            && ok(later_exact(t, stop, error))
            && (write.is_some_and(|write| *t <= write + limit)
                || ok(later_exact(&stop_end, t, error)))
    };
    let blocker =
        |t: &Decimal| ok(later_exact(t, start, error)) && ok(later_exact(&start_end, t, error));
    versions.iter().any(version) || blockers.iter().any(blocker)
}

/// `standby_again` grades the re-enrollment drain of each shard the target owned, then of each shard it
/// stood by for. With no drain budget the rule reads `unobserved`. An owned shard with no takeover write
/// is an unknown. A shard is satisfied by a version naming a standby other than null, the target and the
/// version's own owner, or by a blocker of the shard, surely inside its drain; a mark
/// possibly inside, or a drain whose end, plus the clock error under `restored`, reaches the end of
/// observation, makes the shard an unknown, and any other shard is a finding. A
/// finding meets the guardrail.
///
/// The absence of a mark is the finding, so it needs collections that would hold one: the shard's records
/// from the roles read on for an owned shard, whose first takeover write starts the drain, and from the clock
/// error before the stop for another, and `blockers.jsonl` from the clock error before the drain's start, each
/// to the last stamp that can lie inside the drain. A shard with a shorter collection is an unknown.
///
/// # Panics
///
/// When a shard's drain starts and the facts hold no stop: a shard the target stood by for, or an owned
/// shard with a takeover write, under evidence with no stopped report. Also when such a drain starts and
/// the cut evidence holds no `blockers.jsonl`, which a package that names the re-enrollment outside its
/// world leaves out.
pub fn standby_again(observed: &Observed<'_>, facts: &Facts) -> RuleResult {
    let Some(bound) = facts.bound("re-enrollment-drain") else {
        let detail = "the re-enrollment drain has neither a catalog value nor a working value";
        return (Word::Unobserved, vec![Text::from(detail)], false);
    };
    let (error, limit) = (facts.error(), number(bound));
    let target = Value::String(facts.target().clone());
    let read = time(roles(observed.evidence()));
    let blocker_log = Text::from("blockers.jsonl");
    let holds = |rel: &Text, low: &Decimal, high: &Decimal| {
        time_at(span_of(observed, rel), "from") <= *low && collected_to(observed, rel, high)
    };
    let (mut late, mut unknown) = (Vec::new(), Vec::new());
    for shard in facts.owned().iter().chain(facts.stood()) {
        let tail = facts.write(shard);
        if tail.is_some_and(<[Value]>::is_empty) {
            unknown.push(said!(
                "owned shard ",
                shard,
                " has no takeover write in the run window, so its drain does not start"
            ));
            continue;
        }
        let write = tail.map(|tail| time(&tail[0]));
        let stop = facts
            .stop()
            .expect("a drain that starts reads the stop the facts hold");
        let stop = number(stop);
        let start = write
            .as_ref()
            .map_or(&stop, |write| write.max(&stop))
            .clone();
        let own = tail.unwrap_or_else(|| records(observed, shard));
        let enrolled = |v: &&Value| {
            let standby = checked_field(v, "standby");
            ![&Value::Null, &target, checked_field(v, "owner")]
                .iter()
                .any(|other| equal(standby, other))
        };
        let versions: Vec<Decimal> = own.iter().filter(enrolled).map(time).collect();
        let shard_of = Value::String(shard.clone());
        let blockers: Vec<Decimal> = rows(observed, "blockers.jsonl")
            .iter()
            .filter(|b| equal(checked_field(b, "shard"), &shard_of))
            .map(time)
            .collect();
        let marked = |sure| {
            in_drain(
                sure,
                write.as_ref(),
                &stop,
                &limit,
                error,
                &versions,
                &blockers,
            )
        };
        if marked(true) {
            continue;
        }
        let drain_end = &start + &limit;
        let open = if observed.restored() {
            &drain_end + error >= *observed.end()
        } else {
            drain_end >= *observed.end()
        };
        // The last stamp of a version and of a blocker that can lie inside the drain.
        let blocked_by = &drain_end + error;
        let enrolled_by = match &write {
            Some(write) => (write + &limit).max(&(&stop + &limit) + error),
            None => blocked_by.clone(),
        };
        let versions_from = write
            .as_ref()
            .map_or_else(|| &stop - error, |_| read.clone());
        let held = holds(&records_rel(shard), &versions_from, &enrolled_by)
            && holds(&blocker_log, &(&start - error), &blocked_by);
        if marked(false) || open || !held {
            unknown.push(said!(
                shard,
                " names no enrolled standby and no blocker surely inside [",
                shown(&start),
                ", ",
                shown(&drain_end),
                "], observation ending at ",
                shown(observed.end())
            ));
        } else {
            late.push(said!(
                shard,
                " names no enrolled standby and no blocker in [",
                shown(&start),
                ", ",
                shown(&drain_end),
                "]"
            ));
        }
    }
    let held = said!(
        "each shard the target owned or stood by for has an enrolled standby or a blocker within ",
        str_of(bound),
        " s"
    );
    found_or_held(late, held, true, unknown)
}

/// `origin_load` grades the origin load of `origin.jsonl` interval by interval of the package's
/// `interval`, counted from the run window's start. Grading starts at the later of the stop and the run
/// window's start, or at the run window's start with no stop. A stop strictly inside an interval other
/// than the last joins the rest of that interval to the next one, which is graded from the stop; a stop
/// on an interval's edge joins nothing, and a stop inside the last interval leaves its rest graded alone.
/// Each graded span's rate is its requests over its own length. A span whose origin request rate, less
/// the baseline window's, is strictly above the origin-load budget on its requests surely at or after the
/// stop is a finding, which meets the guardrail; one above it only with the requests within a nonzero
/// clock error of the stop, each counted in its own span or the first graded span, whichever is later, is
/// an unknown. A request stamped inside the baseline window and within the clock error of the stop
/// counts in the baseline only for the first comparison, so a
/// span with no undecided request of its own can be an unknown. A finding also needs its excess to stand with
/// each count of origin requests in the parts of the baseline window that [`Baseline::of`] leaves uncounted;
/// a span above the budget on the counted requests alone is an unknown.
/// With no origin-load budget the rule reads `unobserved` and reads no row.
///
/// # Panics
///
/// When the rule has an origin-load budget and the cut evidence holds no `origin.jsonl`, which a package
/// that names the origin outside its world leaves out.
pub fn origin_load(observed: &Observed<'_>, facts: &Facts) -> RuleResult {
    let Some(bound) = facts.bound("origin-load") else {
        let detail = "the origin-load budget has neither a catalog value nor a working value";
        return (Word::Unobserved, vec![Text::from(detail)], false);
    };
    let requests = rows(observed, "origin.jsonl");
    origin_rates_over(&Baseline::of(observed), requests, observed, facts, bound)
}

fn origin_rates_over(
    base: &Baseline<'_>,
    requests: &[Value],
    observed: &Observed<'_>,
    facts: &Facts,
    bound: &Value,
) -> RuleResult {
    let p = observed.package();
    origin_rates(
        base,
        checked_member(p, "run"),
        checked_member(p, "interval"),
        requests,
        bound,
        facts.stop(),
        facts.error(),
    )
}

/// The baseline window, and the parts of it whose origin requests the evidence does not count, each as its
/// start and its end.
struct Baseline<'v> {
    window: &'v Value,
    uncounted: Vec<(Decimal, Decimal)>,
}

impl<'v> Baseline<'v> {
    /// The evidence counts the requests from the start of the span of `origin.jsonl` to its end or to the end
    /// of observation, whichever is earlier.
    fn of(observed: &'v Observed<'_>) -> Self {
        let window = checked_member(observed.package(), "baseline");
        let (start, end) = (time_at(window, "start"), time_at(window, "end"));
        let span = span_of(observed, &Text::from("origin.jsonl"));
        let counted_to = time_at(span, "to").min(observed.end().clone());
        let ahead = (start.clone(), time_at(span, "from").min(end.clone()));
        let behind = (counted_to.max(start), end);
        let uncounted = [ahead, behind].into_iter().filter(|(from, to)| from < to);
        Self {
            window,
            uncounted: uncounted.collect(),
        }
    }
}

/// `unverified_excess` names the part of the baseline window that the span of `origin.jsonl` covers, where the
/// evidence leaves a part of that window uncounted and an interval is above the budget on the counted
/// requests. Under a met reach such an interval's requests follow the stop, and so the baseline window's end:
/// observation then ends behind that window, and the span alone leaves the part uncounted.
pub fn unverified_excess(observed: &Observed<'_>, facts: &Facts) -> Option<Text> {
    let bound = facts.bound("origin-load")?;
    let base = Baseline::of(observed);
    if base.uncounted.is_empty() {
        return None;
    }
    let counted = Baseline {
        uncounted: Vec::new(),
        ..base
    };
    let requests = rows(observed, "origin.jsonl");
    let (word, _, _) = origin_rates_over(&counted, requests, observed, facts, bound);
    if word != Word::Disproven {
        return None;
    }
    let at = |span, key| checked_field(span, key);
    let (start, end) = (at(base.window, "start"), at(base.window, "end"));
    let span = span_of(observed, &Text::from("origin.jsonl"));
    let (from, to) = (at(span, "from"), at(span, "to"));
    let low = if number(from) > number(start) {
        from
    } else {
        start
    };
    let high = if number(to) < number(end) { to } else { end };
    let part = if number(low) < number(high) {
        said!(str_of(low), " to ", str_of(high))
    } else {
        Text::from("no part")
    };
    Some(said!(
        "the collection of origin.jsonl covers ",
        part,
        " of the baseline window [",
        str_of(start),
        ", ",
        str_of(end),
        "), so the excess above the baseline's rate is unverified"
    ))
}

/// `origin_rates` compares each interval's origin request rate, less the baseline window's, with
/// `bound` requests a second, from `since`: the later of the run window's start and `stop`. Interval `i`
/// spans `[start + i * interval, start + (i + 1) * interval)` from the run window's `start`, and a row at
/// or after `since` falls in the interval of the floor quotient of its offset by `interval`. The part of
/// the stop's interval after the stop joins the next interval unless the stop's interval is the last; a
/// stop on an interval's edge cuts no interval. A row within a nonzero clock error `error` of the stop
/// counts apart, as undecided, in the first graded interval at the earliest; at a zero `error` a row at
/// the stop is surely at or after it. An interval over the bound on its sure count is a finding, which meets the
/// guardrail, where that excess stands with each count of requests in the uncounted parts of `base`;
/// otherwise, the interval is unknown if `n + more` exceeds the budget against the baseline
/// rate computed from `base_n - blur`, even when `more` is zero. Each sentence states the baseline's
/// whole count and, where some rows of the baseline window are undecided, their count. The sentence of a
/// rule that holds ends with the graded interval whose rows, the undecided ones included, are the most for
/// its length, the earliest of equals, or says that no interval holds a row. Intervals are ranked by their
/// exact lengths. A sentence writes an edge through [`shown`], which rounds one that is no whole number to
/// its nearest double, so a short interval at a large time can read with two equal edges.
fn origin_rates(
    base: &Baseline<'_>,
    run: &Value,
    interval: &Value,
    rows: &[Value],
    bound: &Value,
    stop: Option<&Value>,
    error: &Decimal,
) -> RuleResult {
    let window = base.window;
    let step = number(interval);
    let (start, end) = (time_at(run, "start"), time_at(run, "end"));
    let since = stop.map_or_else(|| start.clone(), |stop| start.clone().max(number(stop)));
    let one = whole(1);
    let cut = (&since - &start).floor_quotient(&step);
    let next = &cut + &one;
    let fold = since > &start + &cut.product(&step) && &start + &next.product(&step) < end;
    let first = if fold { next.clone() } else { cut.clone() };
    let base_len = &time_at(window, "end") - &time_at(window, "start");
    let limit = number(bound);
    let (mut base_n, mut blur) = (0_usize, 0_usize);
    let (mut counts, mut unsure) = (BTreeMap::new(), BTreeMap::new());
    for row in rows {
        let at = checked_field(row, "time");
        let side = stop.map_or(Some(true), |stop| later(at, stop, error));
        if inside(at, window) {
            base_n += 1;
            blur += usize::from(side.is_none());
        }
        let t = number(at);
        if side == Some(false) || (t < start && side.is_some()) {
            continue;
        }
        let i = (&t - &start).floor_quotient(&step).max(first.clone());
        let into = if side == Some(true) {
            &mut counts
        } else {
            &mut unsure
        };
        *into.entry(i).or_insert(0_usize) += 1;
    }
    let indices: BTreeSet<&Decimal> = counts.keys().chain(unsure.keys()).collect();
    let of_them = if blur > 0 {
        said!(", ", blur, " of them within the clock error of the stop")
    } else {
        Text::new()
    };
    let (mut over, mut maybe) = (Vec::new(), Vec::new());
    let mut highest: Option<(usize, Decimal, Text)> = None;
    for i in indices {
        let lo = if fold && *i == next {
            since.clone()
        } else {
            (&start + &i.product(&step)).max(since.clone())
        };
        let hi = &start + &(i + &one).product(&step);
        let span = &hi - &lo;
        let n = counts.get(i).copied().unwrap_or(0);
        let more = unsure.get(i).copied().unwrap_or(0);
        let undecided = if more > 0 {
            said!(", ", more, " more within the clock error of the stop")
        } else {
            Text::new()
        };
        let holds = said!(
            "[",
            shown(&lo),
            ", ",
            shown(&hi),
            ") holds ",
            n,
            " origin requests in ",
            shown(&span),
            " s",
            undecided
        );
        let text = said!(
            holds,
            if more > 0 { "," } else { "" },
            " against the baseline's ",
            base_n,
            " in ",
            shown(&base_len),
            " s",
            of_them
        );
        // `(n + more) / span > top / length`, with both sides multiplied by the two lengths, which are
        // positive.
        let higher = |(top, length, _): &(usize, Decimal, Text)| {
            whole(n + more).product(length) > whole(*top).product(&span)
        };
        if highest.as_ref().is_none_or(higher) {
            highest = Some((n + more, span.clone(), holds));
        }
        // `k / (hi - lo) - base_k / base_len > limit`, with both sides multiplied by the two lengths,
        // which are positive here: the package check makes the baseline window nonempty, and `hi > lo`.
        let exceeds = |k: usize, base_k: usize| {
            if hi > lo {
                &whole(k).product(&base_len) - &whole(base_k).product(&span)
                    > limit.product(&span).product(&base_len)
            } else {
                k > 0
            }
        };
        // A request in an uncounted part adds `1 / base_len` to the baseline's rate. Where it is surely
        // behind the stop and in this interval, it adds `1 / span` to the interval's, so no count of such
        // requests lowers the excess of a span no longer than the baseline window.
        let stands = || {
            base.uncounted.iter().all(|(from, to)| {
                let behind =
                    stop.is_none_or(|stop| later_exact(from, &number(stop), error) == Some(true));
                behind && lo <= *from && *to <= hi && span <= base_len
            })
        };
        if exceeds(n, base_n) && stands() {
            over.push(text);
        } else if exceeds(n + more, base_n - blur) {
            maybe.push(text);
        }
    }
    let highest = highest.map_or_else(
        || Text::from("no interval holds an origin request"),
        |(_, _, holds)| said!("the highest observed interval ", holds),
    );
    let held = said!(
        "each interval from ",
        shown(&since),
        " stays within ",
        str_of(bound),
        " requests/s above the baseline's ",
        base_n,
        " requests in ",
        shown(&base_len),
        " s",
        of_them,
        "; ",
        highest
    );
    found_or_held(over, held, true, maybe)
}

fn time_at(span: &Value, key: &str) -> Decimal {
    number(checked_field(span, key))
}

/// The requested witness keys with no first hit, as unknowns, when observation ends before the run
/// window's end; none otherwise.
fn unhit(observed: &Observed<'_>, facts: &Facts) -> Vec<Text> {
    if !observed.restored() {
        return Vec::new();
    }
    witness_keys(observed)
        .filter(|(key, _)| {
            facts.requested().contains(*key) && facts.first_hit().get_text(key).is_none()
        })
        .map(|(key, _)| never_hit(key))
        .collect()
}

fn never_hit(key: &Text) -> Text {
    said!(
        key,
        " is requested and never hit before the end of observation"
    )
}

fn witness_keys<'v>(observed: &'v Observed<'_>) -> impl Iterator<Item = (&'v Text, &'v Value)> {
    let witness = checked_list(checked_member(observed.package(), "witness"));
    witness
        .iter()
        .map(|w| (checked_text(checked_field(w, "key")), w))
}

/// `witness_first_hit` grades the first hit of each witness key the facts hold requested, in the
/// package's order. A first hit on another host than the standby the roles mark names for the key's
/// shard, or with another digest than the key's pinned one, is a finding whatever its time. A first hit
/// on that standby with the pinned digest is a finding when it is surely before the shard's takeover
/// write, as [`later_exact`] compares, or when the shard has no takeover write; at a zero clock error a
/// first hit at the write passes. Under `restored` a shard with no takeover write takes the end of
/// observation as its write. Such a first hit within a nonzero clock error of the write, that bound
/// included, is an unknown. A key never hit is a finding, and under `restored` an unknown. The facts' `never` sentences lead the
/// unknowns. The rule meets no guardrail.
///
/// The rule reads the takeover write of each requested key's shard, which the facts hold for each shard
/// the target owned; [`reading`](super::reading) refuses a key of another shard under a met reach, and a
/// key of another shard that the facts hold requested panics here.
pub fn witness_first_hit(observed: &Observed<'_>, facts: &Facts) -> RuleResult {
    let (mut wrong, mut unsure) = (Vec::new(), Vec::new());
    let log = Text::from("witness.jsonl");
    for (key, w) in witness_keys(observed) {
        if !facts.requested().contains(key) {
            continue;
        }
        let shard = checked_text(checked_field(w, "shard"));
        let host = checked_field(role(observed.evidence(), shard), "standby");
        let tail = facts
            .write(shard)
            .expect("a requested witness key names a shard the target owned");
        let write = match tail.first() {
            Some(first) => Some(time(first)),
            None => observed.restored().then(|| observed.end().clone()),
        };
        let Some(hit) = facts.first_hit().get_text(key) else {
            if !observed.restored() {
                wrong.push(never_hit(key));
            }
            continue;
        };
        let (at, by, digest) = (
            checked_field(hit, "time"),
            checked_field(hit, "host"),
            checked_field(hit, "sha256"),
        );
        if !collected_to(observed, &log, &number(at)) {
            unsure.push(said!(
                key,
                " is first hit at ",
                str_of(at),
                " in a log collected to an earlier time"
            ));
            continue;
        }
        let pinned = checked_field(w, "sha256");
        if !(equal(by, host) && equal(digest, pinned)) {
            wrong.push(said!(
                key,
                " is first hit at ",
                str_of(at),
                " on ",
                str_of(by),
                " with ",
                str_of(digest),
                ", not on ",
                str_of(host),
                " with ",
                str_of(pinned)
            ));
            continue;
        }
        let side = match &write {
            None => Some(false),
            Some(write) => later_exact(&number(at), write, facts.error()),
        };
        let last = &number(at) + facts.error();
        match side {
            Some(false) if !collected_to(observed, &records_rel(shard), &last) => {
                unsure.push(said!(
                    key,
                    " is first hit at ",
                    str_of(at),
                    ", and its shard's versions are collected to an earlier time"
                ))
            }
            Some(false) => wrong.push(said!(
                key,
                " is first hit at ",
                str_of(at),
                ", before its shard's takeover write"
            )),
            None => unsure.push(said!(
                key,
                " is first hit within the clock error of its shard's takeover write"
            )),
            Some(true) => {}
        }
    }
    let (served, returned) = stopped_answers(observed, facts);
    wrong.extend(served);
    let mut unknown = facts.never().to_vec();
    unknown.extend(unhit(observed, facts));
    unknown.extend(unsure);
    unknown.extend(returned);
    let held = said!("each witness key is first hit on its successor with its pinned digest");
    found_or_held(wrong, held, false, unknown)
}

fn stopped_answers(observed: &Observed<'_>, facts: &Facts) -> (Vec<Text>, Vec<Text>) {
    let (mut served, mut returned) = (Vec::new(), Vec::new());
    let answers = facts
        .stop()
        .map(|stop| (stop, rows(observed, "witness.jsonl")));
    for (stop, row) in answers
        .iter()
        .flat_map(|(stop, rows)| rows.iter().map(|row| (*stop, row)))
    {
        let by = checked_text(checked_field(row, "host"));
        let outcome = checked_text(checked_field(row, "outcome"));
        // Only `hit` and `miss` count as host answers when checking the stop time.
        if by != facts.target() || !(*outcome == "hit" || *outcome == "miss") {
            continue;
        }
        let at = checked_field(row, "time");
        let detail = said!(
            checked_text(checked_field(row, "key")),
            " is answered with a ",
            outcome,
            " at ",
            str_of(at),
            " by ",
            by,
            ", the stopped host"
        );
        match later(at, stop, facts.error()) {
            Some(true) => served.push(said!(detail, ", behind its stop")),
            None => returned.push(said!(detail, ", within the clock error of its stop")),
            Some(false) => {}
        }
    }
    (served, returned)
}

/// [`witness_first_hit`] over evidence that reaches as `extent` says. A log that starts late may lack a hit ahead
/// of a key's first collected one, so over it the answers of the stopped host behind its stop stand alone.
pub(super) fn witness_first_hit_over(
    observed: &Observed<'_>,
    facts: &Facts,
    extent: &Extent,
) -> RuleResult {
    if !extent.late(&Text::from("witness.jsonl")) {
        return witness_first_hit(observed, facts);
    }
    match stopped_answers(observed, facts) {
        (served, _) if served.is_empty() => UNPROVED,
        (served, _) => (Word::Disproven, served, false),
    }
}

/// What a rule gives over a collection that leaves none of its findings proved.
const UNPROVED: RuleResult = (Word::Unobserved, Vec::new(), false);

/// `no_origin_before_hit` reads each row of `origin.jsonl` for a key the facts hold requested against the
/// stop and the key's first hit, or the end of observation under `restored` when the key has none, as
/// [`later_exact`] compares. A row at or after the stop and before that mark is a finding: at a zero
/// clock error a row at the stop is a finding and a row at the mark is not. A row within a nonzero clock
/// error of either, that bound included, and on neither wrong side, is an unknown. A requested key with
/// neither mark reads every row at or after the stop as before it. Under `restored` each requested key never hit is an unknown, whether or
/// not an origin row names it. The facts' `never` sentences lead the unknowns, then the keys never hit,
/// then the rows within the clock error. The rule meets no guardrail.
///
/// # Panics
///
/// When an origin row names a requested key and the facts hold no stop, and when the cut evidence holds
/// no `origin.jsonl`, which a package that names the origin outside its world leaves out.
pub fn no_origin_before_hit(observed: &Observed<'_>, facts: &Facts) -> RuleResult {
    let error = facts.error();
    let (mut early, mut unsure) = (Vec::new(), Vec::new());
    let log = Text::from("witness.jsonl");
    for row in rows(observed, "origin.jsonl") {
        let key = checked_text(checked_field(row, "key"));
        if !facts.requested().contains(key) {
            continue;
        }
        let mark = match facts.first_hit().get_text(key) {
            Some(hit) => Some(time(hit)),
            None => observed.restored().then(|| observed.end().clone()),
        };
        let at = time(row);
        let stop = facts
            .stop()
            .expect("an origin row of a requested key reads the stop the facts hold");
        let after = later_exact(&at, &number(stop), error);
        let before = mark.map_or(Some(true), |mark| {
            later_exact(&at, &mark, error).map(|past| !past)
        });
        let stamp = str_of(checked_field(row, "time"));
        let hits_read = collected_to(observed, &log, &(&at + error));
        if after == Some(true) && before == Some(true) && hits_read {
            early.push(said!(
                key,
                " is requested from the origin at ",
                stamp,
                ", before its first hit"
            ));
        } else if after != Some(false) && before != Some(false) {
            unsure.push(said!(
                key,
                " is requested from the origin at ",
                stamp,
                if hits_read {
                    ", within the clock error of the stop or its first hit"
                } else {
                    ", and the log of its hits is collected to an earlier time"
                }
            ));
        }
    }
    let mut unknown = facts.never().to_vec();
    unknown.extend(unhit(observed, facts));
    unknown.extend(unsure);
    let held = said!(
        "by send order, no origin request for a witness key is stamped between the stop and the client \
         send time of its first hit, or the end of observation if no hit was seen; delivery order is \
         unobserved"
    );
    found_or_held(early, held, false, unknown)
}

/// [`no_origin_before_hit`] over evidence that reaches as `extent` says. A `witness.jsonl` that starts late may
/// lack an earlier first hit, which a request of the origin then follows. A late start of `origin.jsonl` undoes no
/// finding, since each one is a collected request.
pub(super) fn no_origin_before_hit_over(
    observed: &Observed<'_>,
    facts: &Facts,
    extent: &Extent,
) -> RuleResult {
    if extent.late(&Text::from("witness.jsonl")) {
        UNPROVED
    } else {
        no_origin_before_hit(observed, facts)
    }
}

#[cfg(test)]
#[path = "window_tests.rs"]
mod tests;
