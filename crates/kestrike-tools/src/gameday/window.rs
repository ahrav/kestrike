//! The GD-2 rules of the game-day judge that read a window of the cut evidence: the provider's created
//! volumes, the re-enrollment drain, the origin load from the stop on, the witness keys' first hits, the
//! origin requests before them and the replacement receipts. Each rule takes the cut evidence and the
//! facts of one reading, both drawn from the rows of one evidence by [`reading`](super::reading), and
//! gives what [`found_or_held`] gives: the result, its detail and whether the condition meets the rule's
//! guardrail. A rule reads the end of observation and `restored` as [`Observed`] holds them and cuts no
//! row itself.
//!
//! Four of the rules read a file for a row that is not there, and keep a finding over a file that starts
//! late or ends early only where no row that the file can lack undoes it: each asks [`Observed::lacks`]
//! for the stamps of such a row. [`no_volume_created`] and [`no_replacement_receipt`] find a collected
//! row, which no completion takes away.
//!
//! Every time compares as the exact decimal value its digits state, and every rate compares exactly. A
//! detail writes a row's own time and a budget as Python's `str` writes the decoded JSON number, a
//! computed time or span through [`shown`], and a count of requests as a whole number in decimal digits.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use super::exact::shown;
use super::facts::{
    Facts, Observed, RuleResult, Word, found_or_held, in_run, inside, records, records_rel, role,
    roles,
};
use super::order::{later, later_exact, time};
use super::package::number;
use super::refusal::said;
use super::schema::{checked_field, checked_list, checked_member, checked_object, checked_text};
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
/// observation, makes the shard an unknown, and so does a blocker possibly inside the drain that
/// `blockers.jsonl` can lack, or a version that the shard's own file can lack and that closes the drain.
/// Any other shard is a finding. A finding meets the guardrail.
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
        // A version that the shard's file lacks closes the drain as an enrollment, or as an earlier
        // takeover write that names one.
        let lacks = |rel: &Text, low: &Decimal, high: Decimal| {
            let low = Bound::Included(low - error);
            observed.lacks(rel, (low, observed.until(Bound::Included(high))))
        };
        let last_version = (&(&stop + &limit) + error).max(drain_end.clone());
        let undone = lacks(&Text::from("blockers.jsonl"), &start, &drain_end + error)
            || lacks(&records_rel(shard), &stop, last_version);
        if marked(false) || open || undone {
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
/// span with no undecided request of its own can be an unknown.
/// A finding is withheld, and meets no guardrail, where `origin.jsonl` can lack a request of the baseline
/// window: the detail then names the part of the window that the collection covers.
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
    let p = observed.package();
    let (base, run) = (checked_member(p, "baseline"), checked_member(p, "run"));
    let (word, detail, met) = origin_rates(
        base,
        run,
        checked_member(p, "interval"),
        rows(observed, "origin.jsonl"),
        bound,
        facts.stop(),
        facts.error(),
    );
    // A request that the baseline window lacks raises the rate that each interval is compared with.
    let origin = Text::from("origin.jsonl");
    let (start, end) = (time_at(base, "start"), time_at(base, "end"));
    let window = (
        Bound::Included(start.clone()),
        observed.until(Bound::Excluded(end.clone())),
    );
    if word != Word::Disproven || !observed.lacks(&origin, window) {
        return (word, detail, met);
    }
    let (from, to) = observed.span(&origin);
    let (low, high) = (from.max(start.clone()), to.min(end.clone()));
    let part = if low < high {
        said!("[", shown(&low), ", ", shown(&high), ")")
    } else {
        said!("no part")
    };
    let unverified = said!(
        "the collection of origin.jsonl covers ",
        part,
        " of the baseline window [",
        shown(&start),
        ", ",
        shown(&end),
        "), so an excess above the baseline's rate is unverified"
    );
    (Word::Withheld, vec![unverified], false)
}

/// `origin_rates` compares each interval's origin request rate, less the baseline window's, with
/// `bound` requests a second, from `since`: the later of the run window's start and `stop`. Interval `i`
/// spans `[start + i * interval, start + (i + 1) * interval)` from the run window's `start`, and a row at
/// or after `since` falls in the interval of the floor quotient of its offset by `interval`. The part of
/// the stop's interval after the stop joins the next interval unless the stop's interval is the last; a
/// stop on an interval's edge cuts no interval. A row within a nonzero clock error `error` of the stop
/// counts apart, as undecided, in the first graded interval at the earliest; at a zero `error` a row at
/// the stop is surely at or after it. An interval over the bound on its sure count is a finding, which meets the
/// guardrail; otherwise, the interval is unknown if `n + more` exceeds the budget against the baseline
/// rate computed from `base_n - blur`, even when `more` is zero. Each sentence states the baseline's
/// whole count and, where some rows of the baseline window are undecided, their count.
fn origin_rates(
    base: &Value,
    run: &Value,
    interval: &Value,
    rows: &[Value],
    bound: &Value,
    stop: Option<&Value>,
    error: &Decimal,
) -> RuleResult {
    let step = number(interval);
    let (start, end) = (time_at(run, "start"), time_at(run, "end"));
    let since = stop.map_or_else(|| start.clone(), |stop| start.clone().max(number(stop)));
    let one = whole(1);
    let cut = (&since - &start).floor_quotient(&step);
    let next = &cut + &one;
    let fold = since > &start + &cut.product(&step) && &start + &next.product(&step) < end;
    let first = if fold { next.clone() } else { cut.clone() };
    let base_len = &time_at(base, "end") - &time_at(base, "start");
    let limit = number(bound);
    let (mut base_n, mut blur) = (0_usize, 0_usize);
    let (mut counts, mut unsure) = (BTreeMap::new(), BTreeMap::new());
    for row in rows {
        let at = checked_field(row, "time");
        let side = stop.map_or(Some(true), |stop| later(at, stop, error));
        if inside(at, base) {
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
    for i in indices {
        let lo = if fold && *i == next {
            since.clone()
        } else {
            (&start + &i.product(&step)).max(since.clone())
        };
        let hi = &start + &(i + &one).product(&step);
        let n = counts.get(i).copied().unwrap_or(0);
        let more = unsure.get(i).copied().unwrap_or(0);
        let undecided = if more > 0 {
            said!(", ", more, " more within the clock error of the stop,")
        } else {
            Text::new()
        };
        let text = said!(
            "[",
            shown(&lo),
            ", ",
            shown(&hi),
            ") holds ",
            n,
            " origin requests in ",
            shown(&(&hi - &lo)),
            " s",
            undecided,
            " against the baseline's ",
            base_n,
            " in ",
            shown(&base_len),
            " s",
            of_them
        );
        // `k / (hi - lo) - base_k / base_len > limit`, with both sides multiplied by the two lengths,
        // which are positive here: the package check makes the baseline window nonempty, and `hi > lo`.
        let exceeds = |k: usize, base_k: usize| {
            if hi > lo {
                let span = &hi - &lo;
                &whole(k).product(&base_len) - &whole(base_k).product(&span)
                    > limit.product(&span).product(&base_len)
            } else {
                k > 0
            }
        };
        if exceeds(n, base_n) {
            over.push(text);
        } else if exceeds(n + more, base_n - blur) {
            maybe.push(text);
        }
    }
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
        of_them
    );
    found_or_held(over, held, true, maybe)
}

fn time_at(span: &Value, key: &str) -> Decimal {
    number(checked_field(span, key))
}

/// The requested witness keys with no first hit, as unknowns, where observation ends before the run
/// window's end or the witness log can lack a hit of them; none otherwise.
fn unhit(observed: &Observed<'_>, facts: &Facts) -> Vec<Text> {
    let end = Bound::Excluded(observed.end().clone());
    if !observed.restored() && !lacks_hit(observed, facts, end) {
        return Vec::new();
    }
    witness_keys(observed)
        .filter(|(key, _)| {
            facts.requested().contains(*key) && facts.first_hit().get_text(key).is_none()
        })
        .map(|(key, _)| never_hit(key))
        .collect()
}

/// Whether the witness log can lack a hit that comes first for a key among the GETs up to `high`: one
/// behind the stop, or one within the clock error of it, which leaves the key undecided.
fn lacks_hit(observed: &Observed<'_>, facts: &Facts, high: Bound<Decimal>) -> bool {
    let low = facts.stop().map_or(Bound::Unbounded, |stop| {
        Bound::Included(&number(stop) - facts.error())
    });
    observed.lacks(&Text::from("witness.jsonl"), (low, observed.until(high)))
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
/// included, is an unknown. A key never hit is a finding, and under `restored` an unknown. Each of these
/// findings is an unknown where `witness.jsonl` can lack a hit that comes first for the key, and a hit
/// before the takeover write where the shard's file can lack an earlier write as well. An answer of the
/// stopped host behind its stop is a finding of its own over every gap. The facts' `never` sentences lead the
/// unknowns. The rule meets no guardrail.
///
/// The rule reads the takeover write of each requested key's shard, which the facts hold for each shard
/// the target owned; [`reading`](super::reading) refuses a key of another shard under a met reach, and a
/// key of another shard that the facts hold requested panics here.
pub fn witness_first_hit(observed: &Observed<'_>, facts: &Facts) -> RuleResult {
    let (mut wrong, mut unsure) = (Vec::new(), Vec::new());
    let unhit = unhit(observed, facts);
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
            if unhit.is_empty() {
                wrong.push(never_hit(key));
            }
            continue;
        };
        let (at, by, digest) = (
            checked_field(hit, "time"),
            checked_field(hit, "host"),
            checked_field(hit, "sha256"),
        );
        let pinned = checked_field(w, "sha256");
        let hit_at = number(at);
        let lacks_earlier = lacks_hit(observed, facts, Bound::Included(hit_at.clone()));
        if !(equal(by, host) && equal(digest, pinned)) {
            let detail = said!(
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
            );
            if lacks_earlier {
                &mut unsure
            } else {
                &mut wrong
            }
            .push(detail);
            continue;
        }
        let side = match &write {
            None => Some(false),
            Some(write) => later_exact(&hit_at, write, facts.error()),
        };
        // A takeover write that the shard's file lacks, at most the clock error after the hit, leaves
        // the hit at or after the write or within the clock error of it.
        let lacks_write = || {
            let low = Bound::Excluded(time(roles(observed.evidence())));
            let high = observed.until(Bound::Included(&hit_at + facts.error()));
            observed.lacks(&records_rel(shard), (low, high))
        };
        match side {
            Some(false) => {
                let detail = said!(
                    key,
                    " is first hit at ",
                    str_of(at),
                    ", before its shard's takeover write"
                );
                if lacks_earlier || lacks_write() {
                    &mut unsure
                } else {
                    &mut wrong
                }
                .push(detail);
            }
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
    unknown.extend(unhit);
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

/// `no_origin_before_hit` reads each row of `origin.jsonl` for a key the facts hold requested against the
/// stop and the key's first hit, or the end of observation under `restored` when the key has none, as
/// [`later_exact`] compares. A row at or after the stop and before that mark is a finding: at a zero
/// clock error a row at the stop is a finding and a row at the mark is not. A row within a nonzero clock
/// error of either, that bound included, and on neither wrong side, is an unknown. A requested key with
/// neither mark reads every row at or after the stop as before it. A finding is an unknown where
/// `witness.jsonl` can lack a hit of the key up to the clock error after the row; a gap of `origin.jsonl`
/// takes no row away. Under `restored` each requested key never hit is an unknown, whether or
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
        if after == Some(true) && before == Some(true) {
            let detail = said!(
                key,
                " is requested from the origin at ",
                stamp,
                ", before its first hit"
            );
            if lacks_hit(observed, facts, Bound::Included(&at + error)) {
                &mut unsure
            } else {
                &mut early
            }
            .push(detail);
        } else if after != Some(false) && before != Some(false) {
            unsure.push(said!(
                key,
                " is requested from the origin at ",
                stamp,
                ", within the clock error of the stop or its first hit"
            ));
        }
    }
    let mut unknown = facts.never().to_vec();
    unknown.extend(unhit(observed, facts));
    unknown.extend(unsure);
    let held =
        said!("no witness key is requested from the origin between the stop and its first hit");
    found_or_held(early, held, false, unknown)
}

#[cfg(test)]
#[path = "window_tests.rs"]
mod tests;
