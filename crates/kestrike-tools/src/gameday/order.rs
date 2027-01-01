//! The evidence checks validate row and mark order and stop timing. Each time compares as the exact
//! decimal value its digits state.

use std::collections::{BTreeMap, BTreeSet};

use super::layout::VERSION_FIELDS;
use super::package::{number, shards};
use super::refusal::{Refusal, need, said};
use super::schema::{checked_field, checked_list, checked_member, checked_object, checked_text};
use crate::decimal::Decimal;
use crate::json::{Integer, Object, Value};
use crate::python::repr;
use crate::text::Text;

/// The exact time of `row`'s `time` member.
pub(super) fn time(row: &Value) -> Decimal {
    number(checked_field(row, "time"))
}

/// # Panics
///
/// `ordered` panics if an examined pair contains a row that lacks a numeric `time` field.
pub fn ordered(rows: &[Value]) -> bool {
    rows.windows(2).all(|pair| time(&pair[0]) <= time(&pair[1]))
}

/// `later` tells whether the stamp `t` is at or after the stamp `mark` of another writer. With a nonzero
/// clock error `error`, a gap of at most `error` either way gives `None`.
///
/// # Panics
///
/// `later` panics if `t` or `mark` is no finite JSON number.
pub fn later(t: &Value, mark: &Value, error: &Decimal) -> Option<bool> {
    later_exact(&number(t), &number(mark), error)
}

/// `later_exact` is [`later`] over two exact values, such as a stamp and a sum of a stamp and a span:
/// whether `t` is at or after `mark`, or `None` for a gap of at most a nonzero `error` either way.
pub(super) fn later_exact(t: &Decimal, mark: &Decimal, error: &Decimal) -> Option<bool> {
    if error.is_zero() {
        return Some(t >= mark);
    }
    let (ahead, behind) = (t - mark, mark - t);
    (ahead > *error || behind > *error).then(|| ahead > behind)
}

/// `ends_observation` holds for a restoration of package `p` stamped `time` at or after the run
/// window's start and strictly before the run window's end plus `clock_error_seconds`, so a row of
/// another writer stamped before the end may follow the return. `None` gives false.
///
/// # Panics
///
/// When `time` is `Some(t)`, `ends_observation` panics if `t` is not a finite JSON number, if `p`
/// lacks `run` or `clock_error_seconds`, if `run` is not an object with a `start` field, or if
/// `run.start` or `clock_error_seconds` is not a finite JSON number. When `run.start <= t`,
/// `ends_observation` also panics if `run.end` is missing or is not a finite JSON number.
pub fn ends_observation(p: &Object, time: Option<&Value>) -> bool {
    let Some(time) = time else {
        return false;
    };
    let time = number(time);
    let run = checked_member(p, "run");
    let error = number(checked_member(p, "clock_error_seconds"));
    number(checked_field(run, "start")) <= time
        && &time - &error < number(checked_field(run, "end"))
}

/// `must_be_sealed` holds for a restoration of package `p` stamped `time` where `time` less
/// `clock_error_seconds` is before the run window's end. The seal is dated at or after that end, so
/// such a restoration may have stood when the seal was written, and the seal check refuses evidence
/// whose seal leaves it out.
///
/// # Panics
///
/// `must_be_sealed` panics if `time` is not a finite JSON number, if `p` lacks `run` or
/// `clock_error_seconds`, if `run` is not an object that holds `end`, or if `run.end` or
/// `clock_error_seconds` is not a finite JSON number.
pub fn must_be_sealed(p: &Object, time: &Value) -> bool {
    let end = number(checked_field(checked_member(p, "run"), "end"));
    &number(time) - &number(checked_member(p, "clock_error_seconds")) < end
}

/// `check_order` returns the anchors of [`check_roles`] for package `p` and its parsed `files`.
///
/// # Errors
///
/// `check_order` returns the first refusal, starting with [`check_roles`], then the stop against the
/// windows, [`check_restoration`], the witness rows, the seal's time, [`check_coverage`], [`check_watch`],
/// the hosts
/// of `activations.jsonl` and the abort mark's guardrail.
///
/// # Panics
///
/// `check_order` panics if a required package key or file is missing when accessed.
pub(super) fn check_order(
    p: &Object,
    files: &BTreeMap<Text, Value>,
) -> Result<BTreeMap<Text, Option<usize>>, Refusal> {
    let package = |key: &str| checked_member(p, key);
    let file = |rel: &str| files.get(&Text::from(rel));
    let required = |rel: &str| file(rel).expect("the layout requires the file");
    let error = number(package("clock_error_seconds"));
    let anchors = check_roles(p, files, &error)?;
    let (stop, abort) = (file("injection/stop.json"), file("injection/abort.json"));
    let run = package("run");
    let (start, end) = (
        number(checked_field(run, "start")),
        number(checked_field(run, "end")),
    );
    if let Some(stop) = stop {
        let baseline_end = number(checked_field(package("baseline"), "end"));
        need(baseline_end <= time(stop), || {
            said!("the baseline window ends after the stop")
        })?;
        need(start <= time(stop) && time(stop) < end, || {
            said!("the run window does not hold the stop")
        })?;
    }
    if let Some(restoration) = file("injection/restoration.json") {
        let stopped = file("injection/stopped.json");
        check_restoration(package("target"), restoration, stop, stopped, abort, &end)?;
    }
    check_witness(checked_list(required("witness.jsonl")), stop, &error)?;
    let sealed = checked_field(required("injection/collected.json"), "time");
    need(end <= number(sealed), || {
        said!(
            "injection/collected.json seals the collections at ",
            repr(sealed),
            ", before the run window's end ",
            repr(checked_field(run, "end")),
        )
    })?;
    check_coverage(files, sealed)?;
    if let Some(watch) = file("injection/watch.json") {
        let stopped = file("injection/stopped.json");
        check_watch(package("target"), watch, stopped, sealed)?;
    }
    let activations = checked_list(required("activations.jsonl"));
    let hosts: BTreeSet<&Text> = activations
        .iter()
        .map(|row| checked_text(checked_field(row, "host")))
        .collect();
    need(hosts.len() == activations.len(), || {
        said!("activations.jsonl repeats a host")
    })?;
    let consistent = |abort: &Value| {
        let is_guardrail = *checked_field(abort, "cause") == Value::String(Text::from("guardrail"));
        is_guardrail == (*checked_field(abort, "guardrail") != Value::Null)
    };
    need(abort.is_none_or(consistent), || {
        said!(
            "injection/abort.json guardrail is not a GD-2 guardrail text with cause guardrail and null \
             otherwise"
        )
    })?;
    Ok(anchors)
}

/// `names` tells whether the roles mark's entry `pin` reads as `version` on every field of
/// [`VERSION_FIELDS`].
pub(super) fn names(pin: &Value, version: &Value) -> bool {
    VERSION_FIELDS
        .iter()
        .all(|(key, _)| checked_field(version, key) == checked_field(pin, key))
}

/// `check_roles` anchors each shard at the first record in commit order that matches the role pin on
/// `VERSION_FIELDS` and qualifies under the read-time rule: the last commit definitely before the read,
/// or a commit whose order relative to the read is uncertain under nonzero `error`. A shard with such a
/// last commit requires an anchor when that commit's timestamp is at or after the `from` of the file's
/// coverage span; before `from`, the collection can lack a later version, which the read then names.
fn check_roles(
    p: &Object,
    files: &BTreeMap<Text, Value>,
    error: &Decimal,
) -> Result<BTreeMap<Text, Option<usize>>, Refusal> {
    let roles = files
        .get(&Text::from("injection/roles.json"))
        .expect("the layout requires the roles");
    let coverage = files
        .get(&Text::from("coverage.json"))
        .expect("the layout requires the coverage");
    let read_at = checked_field(roles, "time");
    let mut anchors = BTreeMap::new();
    for shard in shards(p) {
        let rel = said!("records/", shard, ".jsonl");
        let rows = checked_list(
            files
                .get(&rel)
                .expect("the layout requires each shard's records"),
        );
        let name = shard.to_str().expect("a shard's name is ASCII");
        let pin = checked_field(checked_field(roles, "shards"), name);
        need(ordered(rows), || said!(rel, " is not in commit order"))?;
        let before = rows
            .iter()
            .filter(|row| later(read_at, checked_field(row, "time"), error) == Some(true))
            .count();
        let last = before.checked_sub(1);
        let anchor = rows.iter().enumerate().position(|(at, row)| {
            let near = later(checked_field(row, "time"), read_at, error).is_none();
            (Some(at) == last || near) && names(pin, row)
        });
        let span = checked_object(coverage)
            .get_text(&rel)
            .expect("the layout covers each shard's records");
        let from = number(checked_field(span, "from"));
        let named = anchor.is_some() || last.is_none_or(|last| time(&rows[last]) < from);
        need(named, || {
            said!(
                "injection/roles.json reads shard ",
                shard,
                " other than its last version committed before the read or one within the clock \
                 error of it",
            )
        })?;
        anchors.insert(shard.clone(), anchor);
    }
    Ok(anchors)
}

fn check_restoration(
    target: &Value,
    restoration: &Value,
    stop: Option<&Value>,
    stopped: Option<&Value>,
    abort: Option<&Value>,
    end: &Decimal,
) -> Result<(), Refusal> {
    let reviewed = *checked_field(restoration, "reviewed_sha256") != Value::Null;
    need(abort.is_some() == reviewed, || {
        said!(
            "injection/restoration.json names a reviewed record without an abort mark, or none after \
             one"
        )
    })?;
    let instance = checked_field(restoration, "instance");
    need(
        instance == checked_field(stop.unwrap_or(target), "instance"),
        || said!("injection/restoration.json names another instance than the stop request's"),
    )?;
    need(
        *checked_field(restoration, "state") == Value::String(Text::from("running")),
        || said!("injection/restoration.json reads a state other than running"),
    )?;
    let shown = stopped.filter(|stopped| time(stopped) < *end);
    let at = time(restoration);
    let follows = [stop, shown, abort].into_iter().flatten().all(|mark| {
        let other = checked_object(mark)
            .get("instance")
            .is_some_and(|named| named != instance);
        other || at >= time(mark)
    });
    need(follows, || {
        said!(
            "injection/restoration.json precedes the stop request, the stopped report or the abort \
             mark"
        )
    })
}

/// The stopped report for the watch mark's instance and the seal time bound the read interval
/// inclusively.
fn check_watch(
    target: &Value,
    watch: &Value,
    stopped: Option<&Value>,
    sealed: &Value,
) -> Result<(), Refusal> {
    let instance = checked_field(watch, "instance");
    need(instance == checked_field(target, "instance"), || {
        said!("injection/watch.json names another instance than the target's")
    })?;
    let is_stopped = |mark: &Value| *checked_text(checked_field(mark, "state")) == "stopped";
    need(is_stopped(watch), || {
        said!("injection/watch.json reads a state other than stopped")
    })?;
    let (from, to) = (checked_field(watch, "from"), checked_field(watch, "to"));
    let counted = *checked_field(watch, "reads") != Value::Integer(Integer::from(0_usize));
    need(counted && number(from) <= number(to), || {
        said!("injection/watch.json counts no read or spans its reads backwards")
    })?;
    let single = *checked_field(watch, "reads") == Value::Integer(Integer::from(1_usize));
    need(!single || number(from) == number(to), || {
        said!("injection/watch.json counts one read with two different times")
    })?;
    let follows = stopped.is_some_and(|stopped| {
        checked_field(stopped, "instance") == instance
            && is_stopped(stopped)
            && time(stopped) <= number(from)
    });
    need(follows, || {
        said!("injection/watch.json follows no stopped report of its instance")
    })?;
    let last_launch = checked_field(watch, "launch");
    let same = stopped
        .is_some_and(|stopped| number(checked_field(stopped, "launch")) == number(last_launch));
    need(same, || {
        said!(
            "injection/watch.json dates the target's last launch at ",
            repr(last_launch),
            ", another time than the launch injection/stopped.json holds, so its reads show no \
             stop that held since that report"
        )
    })?;
    need(number(to) <= number(sealed), || {
        said!(
            "injection/watch.json reads to ",
            repr(to),
            ", after the seal's time ",
            repr(sealed),
        )
    })
}

fn check_witness(witness: &[Value], stop: Option<&Value>, error: &Decimal) -> Result<(), Refusal> {
    need(ordered(witness), || {
        said!("witness.jsonl is not in send order")
    })?;
    for (at, row) in witness.iter().enumerate() {
        let line = || (at + 1).to_string();
        let hit = *checked_text(checked_field(row, "outcome")) == "hit";
        need(!hit || *checked_field(row, "sha256") != Value::Null, || {
            said!(
                "witness.jsonl line ",
                line(),
                " is a hit with no digest (a hit needs one; another outcome may read null)"
            )
        })?;
        let after = |stop: &Value| {
            later(
                checked_field(row, "time"),
                checked_field(stop, "time"),
                error,
            ) != Some(false)
        };
        need(stop.is_none_or(after), || {
            said!("witness.jsonl line ", line(), " precedes the stop")
        })?;
    }
    Ok(())
}

fn check_coverage(files: &BTreeMap<Text, Value>, sealed: &Value) -> Result<(), Refusal> {
    let coverage = files
        .get(&Text::from("coverage.json"))
        .expect("the layout requires the coverage");
    for (rel, span) in checked_object(coverage).iter() {
        let lines = checked_list(files.get(rel).expect("a span names a collected file")).len();
        let counted = checked_field(span, "lines");
        let (from, to) = (checked_field(span, "from"), checked_field(span, "to"));
        need(
            number(from) <= number(to) && *counted == Value::Integer(Integer::from(lines)),
            || {
                said!(
                    "coverage.json spans ",
                    rel,
                    " backwards or counts ",
                    repr(counted),
                    " lines, not its ",
                    lines.to_string(),
                )
            },
        )?;
        need(number(to) <= number(sealed), || {
            said!(
                "coverage.json spans ",
                rel,
                " to ",
                repr(to),
                ", after the seal's time ",
                repr(sealed),
            )
        })?;
    }
    Ok(())
}
