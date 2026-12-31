//! The form `joined` over two simulated rigs and one medium: the first host's owner is killed at a held instant with a
//! device write outstanding, the caller lays its store and its records into the second host's directory, and that host
//! takes the volume over from there. Ahead of the second host's tenure each record of the first is removed from its own
//! directory, so nothing that a case reads can come from it.
//!
//! The listings are the case's constants and no provider's.

use std::collections::BTreeSet;
use std::path::Path;
use std::rc::Rc;

use serde_json::{Value, json};

use super::super::super::cell::channel::{Call, Replied, Reply};
use super::super::super::cell::commands::{self, PATTERN, Seen, own_euid};
use super::super::super::cell::exercise::{Ended, Exercise, end_record, opening, record_name};
use super::super::super::cell::ledger::{Book, LEDGER, Ledger};
use super::super::super::cell::measure::{Stopped, clock_us};
use super::super::super::cell::ops::{Op, Request};
use super::super::super::cell::owner::Opened;
use super::super::super::cell::pattern::Pattern;
use super::super::super::cell::rules::{Arm, CLOCK_MARK, Clock, Event, OPENED_COLD, Opening};
use super::super::super::cell::state;
use super::super::super::cell::tools::hex;

use super::super::clock::{self, Provider};
use super::super::crash::{Reused, checking, reusing};
use super::super::crash_tests::{
    Cycle, Hosting, driven, held_record, tagged, tenure_as, tenure_over, untouched,
};
use super::super::instants::{Armed, Given, Instant, Record, line, recorded};
use super::super::owner::Tenured;
use super::super::owner_tests::{Doubled, shape};
use super::super::successor;
use super::super::successor_tests::{
    copied, laid, outcomes, played, successor_record, taking, words,
};
use super::commands::{issuing, successor as shown};
use super::disk_tests::{SESSION, roomy};
use super::fence::Fence;
use super::fence_tests::{Checked, Run, checked, ran, standing, without};
use super::form::Form;
use super::form_tests::{accepted, enters};
use super::marked::mark;
use super::records::ASK;
use super::verdict::Taking;
use crate::failover::fresh::tests::own as issued;
use crate::storage::gate_fixture::encode_report;
use crate::storage::owner_fixture::TestPlatform;

const FORM: Form = Form::Joined;
const HELD: [Instant; 2] = [Instant::PayloadWrite, Instant::SuffixWrite];

fn given(instant: Option<Instant>) -> Given {
    Given {
        instant,
        takeover: Some(FORM),
        ..Given::default()
    }
}

/// The names in `dir` of the records that start 1 left, with its ledger and its pattern record.
fn records(dir: &Path) -> BTreeSet<String> {
    let entries = std::fs::read_dir(dir).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let of_the_start = |name: &str| name.starts_with("cell-") && name.ends_with(".1");
    names
        .filter(|name| of_the_start(name) || [LEDGER, PATTERN].contains(&name.as_str()))
        .collect()
}

/// The names that the guide's act of the copy lists, for start 1. The sentences behind the list are not read.
fn listed() -> BTreeSet<String> {
    let guide = include_str!("../guide.md");
    let (_, act) = guide
        .split_once("That is each entry `cell-<kind>.<start>`: ")
        .unwrap();
    let (act, _) = act.split_once(". ").unwrap();
    let named = act.split('`').skip(1).step_by(2);
    let named = named.filter(|name| name.starts_with("cell-") || *name == LEDGER);
    named.map(|name| name.replace("<start>", "1")).collect()
}

/// `carried` lays the former's store and records from `from` into `to` by the guide's list, and removes the records from
/// `from`. A record that the list forgets would stay there, and the case fails.
fn carried(from: &Path, to: &Path) {
    copied(from, to);
    for name in listed().intersection(&records(from)) {
        std::fs::copy(from.join(name), to.join(name)).unwrap();
        std::fs::remove_file(from.join(name)).unwrap();
    }
    assert_eq!(records(from), BTreeSet::new(), "the guide's list");
}

struct Step {
    hosts: [Cycle; 2],
    tenures: [Tenured; 2],
    held: Record,
}

fn joined<T: Send>(instant: Instant, commands: impl FnOnce(&Exercise) -> T + Send) -> (Step, T) {
    joined_behind(instant, |_| {}, commands)
}

/// `joined_behind` runs the first host to its kill at `instant`, has `between` change what the device keeps, and runs
/// `commands` beside the second host's tenure.
fn joined_behind<T: Send>(
    instant: Instant,
    between: impl FnOnce(&Doubled),
    commands: impl FnOnce(&Exercise) -> T + Send,
) -> (Step, T) {
    let (former, mut second) = (Cycle::new(), Cycle::new());
    let record = laid(&mut second.setup, successor::pair());
    let arenas = [0, 1].map(|_| shape().arena(TestPlatform::heap(4096)));
    let (mut rig, mut doubled) = (roomy(&arenas[0]), Doubled::new());
    let armed = given(Some(instant));
    let rigs = (&mut rig, &mut doubled);
    let fills = |kill: &_| driven(&former.exercise, &armed, kill);
    let (killed, ((exit, out), live), parks) =
        tenure_over(&former, rigs, (1, &armed), untouched(), fills);
    assert_eq!((exit, live, parks), (0, true, 1), "{out}");
    let held = former.record(1).expect("the record of the hold");

    carried(former.dir(), second.dir());

    let (open, _) = opening(second.dir(), 1, second.base()).unwrap().unwrap();
    let taking = taking(Some(words(open.session.unwrap()))).armed(Some(FORM));
    let hosting = Hosting {
        taking: Some((&taking, &record)),
        ..Hosting::OWN
    };
    let mut other = roomy(&arenas[1]);
    other.media = Rc::clone(&rig.media);
    between(&doubled);
    let rigs = (&mut other, &mut doubled);
    let start = (2, &given(None));
    let asks = |_: &_| commands(&second.exercise);
    let (took, done, _) = tenure_as(&second, rigs, start, untouched(), &hosting, asks);
    let step = Step {
        hosts: [former, second],
        tenures: [killed, took],
        held,
    };
    (step, done)
}

fn ledger(exercise: &Exercise) -> Ledger {
    let held = Book::open(&exercise.base.state, &exercise.header()).unwrap();
    held.expect("the carried ledger").0
}

fn asked(exercise: &Exercise) -> Run {
    let by = (own_euid(), FORM);
    ran(|timing, out| shown(exercise, by, issuing(FORM), timing, out))
}

/// A connection that answers a miss to each read of one of `keys`.
struct Losing<C> {
    call: C,
    keys: BTreeSet<u64>,
}

impl<C: Call> Call for Losing<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut reply = self.call.call(request)?;
        if request.op == Op::Get && self.keys.contains(&request.key) {
            reply.replied = Replied::Miss;
        }
        Ok(reply)
    }
}

fn losing(
    keys: &BTreeSet<u64>,
    (exercise, pattern, opening): (&Exercise, &Pattern, &Opening),
) -> Result<impl Call + use<>, String> {
    let (call, keys) = (commands::remote(exercise, pattern, opening)?, keys.clone());
    Ok(Losing { call, keys })
}

/// A `reuse` whose connection is never made.
fn cut(exercise: &Exercise) -> i32 {
    enum Unmade {}
    impl Call for Unmade {
        fn call(&mut self, _: Request) -> Result<Reply, String> {
            match *self {}
        }
    }
    let refused =
        |_: &Exercise, _: &Pattern, _: &Opening| Err::<Unmade, _>("no connection".to_owned());
    reusing(exercise, own_euid(), refused, &mut clock_us)
}

fn reused(exercise: &Exercise) -> i32 {
    reusing(exercise, own_euid(), commands::remote, &mut clock_us)
}

fn judged(exercise: &Exercise) -> Checked {
    checked(exercise, Arm::Event, Some(FORM), 2)
}

fn passes(judged: &Checked) -> bool {
    let (exit, result, _) = judged;
    *exit == 0 && result.as_ref().is_some_and(|result| result["ok"] == true)
}

/// At each held instant of a device write: the former's owner was killed as it held, with a write out, and drained
/// nothing. The second host opens warm behind it, and `successor` prints that host's fence, whose first Report shows the
/// dead owner's kept registration alone holding and whose last shows the second host's alone. The takeover's record states
/// the played mark's two sentences and no member `detach`. `reuse` covers the ranges of the hold, and the check passes with
/// no pending record and no readback.
#[test]
fn the_second_host_takes_over_behind_a_kill_of_the_former_at_each_held_instant() {
    for instant in HELD {
        let word = instant.word();
        let (step, (line, reuse, check)) = joined(instant, |exercise| {
            (asked(exercise), reused(exercise), judged(exercise))
        });
        let [killed, took] = &step.tenures;
        let second = &step.hosts[1];
        assert!(matches!(killed.stopped, Stopped::Unproven(_)), "{killed:?}");
        let out = &step.held.outstanding;
        let writes = match instant {
            Instant::PayloadWrite => out.payload_writes,
            _ => out.metadata_commands,
        };
        assert!(writes > 0 && step.held.ask.is_none(), "{:?}", step.held);
        assert_eq!(
            (took.open, &took.stopped, took.ended.as_deref()),
            (Opened::Warm, &Stopped::Clean, None),
            "{word}: {took:?}"
        );

        assert_eq!((line.0, reuse), (0, 0), "{word}: {line:?}");
        let fence = tagged(&line.1, "SUCCESSOR").unwrap();
        assert_eq!(Some(&fence), standing(second.dir(), "fence", 2).as_ref());
        let told = fence["commands"].as_array().unwrap().iter().map(|command| {
            let rows = command["report"]["rows"].as_array();
            let holds = |row: &&Value| row["holder"] == true;
            let holder = rows.and_then(|rows| rows.iter().find(holds));
            let holder = holder.map(|row| row["key"].clone());
            json!([command["kind"], command["next"], holder])
        });
        let [own, theirs] = [successor::pair(), issued()].map(|pair| pair.key.encode());
        assert_eq!(
            told.collect::<Vec<_>>(),
            [
                json!(["report", null, theirs]),
                json!(["register", own, null]),
                json!(["preempt-and-abort", theirs, null]),
                json!(["report", null, own]),
            ],
            "{fence}"
        );
        let last = &fence["commands"][3]["report"]["rows"];
        assert_eq!(last.as_array().unwrap().len(), 1, "{last}");

        let (value, record) = successor_record(&second.setup, 2);
        let (open, _) = opening(second.dir(), 2, second.base()).unwrap().unwrap();
        record.held_to(&open).unwrap();
        assert_eq!(
            (record.made, record.former, outcomes(&record)),
            (false, Some(step.held.session), played(6)),
            "{value}"
        );
        let sentences = (value["zone_loop"].as_str(), value["writers"].as_str());
        let landed = (Some(successor::PLAYED), Some(successor::WRITERS));
        assert_eq!((sentences, value.get("detach")), (landed, None));

        let tally: Reused = recorded(second.dir(), "reuse", 2, second.base())
            .unwrap()
            .unwrap();
        let ranges = step.held.ranges.len() as u64;
        assert_eq!(
            (tally.earlier, tally.ranges, tally.covered),
            (Some(1), ranges, ranges),
            "{word}: {tally:?}"
        );
        assert!(passes(&check), "{word}: {check:?}");
        let report = &check.2;
        let judged = ["interrupted", "instant", "ranges", "covered"].map(|name| &report[name]);
        let expected = [json!(1), json!(word), json!(ranges), json!(ranges)];
        assert_eq!(judged, expected.each_ref(), "{report}");
        let takeover = &report["takeover"];
        assert_eq!(
            (&takeover["form"], &takeover["fence"]),
            (&json!("joined"), &fence)
        );
        for kind in ["pending", "overwrite", "readback"] {
            assert_eq!(takeover[kind], json!([]), "{kind}");
        }
    }
}

/// The control of the case above. The successor of this form is the second host's: a restart of the former's own host
/// behind the same kill serves, and its fence is an own preempt, but `successor` exits 2 there with no line and no ask,
/// whichever pair the command is given, and the check gives no result, under the arm `control` too.
#[test]
fn a_restart_of_the_former_s_own_host_is_no_successor_of_the_form_joined() {
    let former = Cycle::new();
    let arenas = [0, 1].map(|_| shape().arena(TestPlatform::heap(4096)));
    let (mut rig, mut doubled) = (roomy(&arenas[0]), Doubled::new());
    let armed = given(Some(Instant::PayloadWrite));
    let rigs = (&mut rig, &mut doubled);
    let fills = |kill: &_| driven(&former.exercise, &armed, kill);
    let (_, ((exit, out), _), _) = tenure_over(&former, rigs, (1, &armed), untouched(), fills);
    assert_eq!(exit, 0, "{out}");
    assert_eq!(
        asked(&former.exercise),
        (2, String::new()),
        "no start behind"
    );

    let mut other = roomy(&arenas[1]);
    other.media = Rc::clone(&rig.media);
    let rigs = (&mut other, &mut doubled);
    let (exercise, dir) = (&former.exercise, former.dir());
    let (took, lines, _) = tenure_over(&former, rigs, (2, &given(None)), untouched(), |_| {
        let by = (own_euid(), FORM);
        let lines = [issuing(FORM), issued()]
            .map(|own| ran(|timing, out| shown(exercise, by, own, timing, out)));
        let asks = ["fence", ASK].map(|kind| standing(dir, kind, 2));
        assert_eq!(asks, [None, None]);
        assert_eq!(reused(exercise), 0);
        let arms = [Arm::Event, Arm::Control].map(|arm| checked(exercise, arm, Some(FORM), 2));
        (lines, arms)
    });
    assert_eq!(took.open, Opened::Warm, "{took:?}");
    let (lines, checks) = lines;
    assert_eq!(lines, [(2, String::new()), (2, String::new())]);
    for check in checks {
        assert_eq!((check.0, &check.1), (1, &None), "{check:?}");
    }
}

/// `opened_cold` runs `act` while the open and the takeover's record of start 2 agree that it opened cold.
fn opened_cold<T>(dir: &Path, act: impl FnOnce() -> T) -> T {
    let cold = |text: &str| {
        let mut record: Value = serde_json::from_str(text).unwrap();
        (record["open"], record["reason_code"]) = ("cold".into(), OPENED_COLD.into());
        if let Some(peak) = record.get_mut("warm_reads_peak") {
            *peak = Value::Null;
        }
        Some(format!("{record}\n"))
    };
    let beside = || without(dir, ("successor", 2), &cold, act);
    without(dir, ("open", 2), &cold, beside)
}

/// `lacking` runs `act` while the entry `name` of `dir` is gone, and puts it back behind it.
fn lacking<T>(dir: &Path, name: &str, act: impl FnOnce() -> T) -> T {
    let stood = std::fs::read(dir.join(name)).unwrap();
    std::fs::remove_file(dir.join(name)).unwrap();
    let done = act();
    state::publish(dir, name, &stood).unwrap();
    done
}

/// The cycle is judged by the former's records in the second host's directory. The former's own directory holds none of
/// them by then, so a judge that read there would find nothing. A carry that dropped any one of them gives no verdict: the
/// check prints no line. Behind a lost ledger it ends ahead of the standing check, so none is made in its place. With each
/// back in its place the same tenure passes, and under an event's word the check of the form judges nothing.
#[test]
fn the_judged_cycle_reads_the_interrupted_start_from_the_carried_records() {
    let (_, (dropped, events, whole)) = joined(Instant::PayloadWrite, |exercise| {
        let dir = exercise.base.state.as_path();
        assert_eq!((asked(exercise).0, reused(exercise)), (0, 0));
        let kinds = ["start", "tenure", "open", "armed", "takeover", "instant"];
        let names = kinds.map(|kind| record_name(kind, 1));
        let names = names.iter().map(String::as_str).chain([LEDGER, PATTERN]);
        let check = |name: &str| {
            let judge = || (judged(exercise), dir.join(name).exists());
            (name.to_owned(), lacking(dir, name, judge))
        };
        let dropped = names.map(check).collect::<Vec<_>>();
        let events = [Event::Replace, Event::Return, Event::Successor, Event::Cut].map(|event| {
            let exercise = Exercise {
                event,
                ..exercise.clone()
            };
            judged(&exercise)
        });
        (dropped, events, judged(exercise))
    });
    for (name, ((exit, result, report), made)) in dropped {
        assert_eq!((result, made), (None, false), "{name}: {exit} {report}");
    }
    for (exit, result, _) in events {
        assert_eq!((exit, result), (2, None));
    }
    assert!(passes(&whole), "{whole:?}");
}

/// `missing` is the check in `arm` over a connection that answers a miss to each read of one of `keys`.
fn missing(exercise: &Exercise, arm: Arm, keys: &BTreeSet<u64>) -> (Option<Value>, Value) {
    let exercise = Exercise {
        arm,
        ..exercise.clone()
    };
    let dir = exercise.base.state.clone();
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let connect = |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        losing(keys, (exercise, pattern, opening))
    };
    let taking = Taking {
        form: FORM,
        bound: shape().bytes,
        own: issued(),
    };
    let by = (own_euid(), Some(taking));
    let seams = (commands::answering, connect);
    let mut out = Vec::new();
    checking(exercise, by, &seen, seams, &mut clock_us, &mut out);
    let result = tagged(&String::from_utf8(out).unwrap(), "RESULT");
    (result, standing(&dir, "check", 2).unwrap())
}

/// One verdict holds the two hosts' halves. The second host's half: with no fence record, with a fence that names no
/// preempt, whose first Report does not show the former's pair holding, also where a later one ahead of the preempt does, or
/// that agrees with the takeover's record on another pair than the first host's, and with no reuse record behind the hold's
/// range the cycle has none, whatever the former's records show. It has none with no reuse record behind a hold that names
/// no range, none behind a second host that opened cold, and none under the arm `control`. The first host's half: a fill
/// that the former acknowledged and owed at its kill, and that the second host misses, fails the same verdict behind a good
/// fence, also where the arm withholds a pass.
#[test]
fn one_verdict_holds_the_killed_former_and_the_second_host() {
    let (step, (halves, whole, misses)) = joined(Instant::PayloadWrite, |exercise| {
        let dir = exercise.base.state.as_path();
        let key = BTreeSet::from([ledger(exercise).lines[0].key]);
        assert_eq!((asked(exercise).0, reused(exercise)), (0, 0));
        let judges = || judged(exercise);
        let fenced = |change: fn(&mut Fence)| {
            move |text: &str| {
                let mut fence: Fence = serde_json::from_str(text).unwrap();
                change(&mut fence);
                Some(line(&fence))
            }
        };
        let unfenced = fenced(|fence| drop(fence.commands.remove(2)));
        let unheld = fenced(|fence| {
            let report = fence.commands[0].report.as_mut().unwrap();
            report.rows.iter_mut().for_each(|row| row.holder = false);
        });
        let returned = fenced(|fence| {
            let shown = fence.commands[0].clone();
            let report = fence.commands[0].report.as_mut().unwrap();
            report.rows.clear();
            fence.commands.insert(1, shown);
        });
        let third = |text: &str| {
            let theirs = hex(&issued().exhid.bytes());
            let other = hex(&[0x5a; 16]);
            assert_eq!(theirs.len(), other.len());
            assert!(text.contains(&theirs));
            Some(text.replace(&theirs, &other))
        };
        let unranged = |text: &str| {
            let mut hold: Record = serde_json::from_str(text).unwrap();
            hold.ranges.clear();
            Some(line(&hold))
        };
        let unread = || without(dir, ("reuse", 2), &|_| None, judges);
        let halves = [
            without(dir, ("fence", 2), &|_| None, judges),
            without(dir, ("fence", 2), &unfenced, judges),
            without(dir, ("fence", 2), &unheld, judges),
            without(dir, ("fence", 2), &returned, judges),
            without(dir, ("fence", 2), &third, || {
                without(dir, ("successor", 2), &third, judges)
            }),
            unread(),
            without(dir, ("instant", 1), &unranged, unread),
            checked(exercise, Arm::Control, Some(FORM), 2),
            opened_cold(dir, judges),
        ];
        let misses = [Arm::Event, Arm::Control].map(|arm| missing(exercise, arm, &key));
        (halves, judged(exercise), misses)
    });
    let reasons = [
        "cell-fence.2 does not stand",
        "no Preempt-and-Abort that names the former's key and succeeded",
        "no Report ahead of its Preempt-and-Abort that shows the former's pair alone holding",
        "opens with no Report that shows the former's pair alone holding",
        "took over from another pair than the first host's",
        "the reuse covers 0 of the 1 ranges",
        "cell-reuse.2 does not stand",
        "KESTRIKE_CELL_ARM is control",
        "the open record says cold: a successor's start opens warm",
    ];
    for ((exit, result, report), reason) in halves.iter().zip(reasons) {
        assert_eq!((*exit, result), (1, &None), "{reason}: {report}");
        let why = report["no_result"].as_str().unwrap();
        assert!(why.contains(reason), "{reason}: {why}");
    }
    assert!(passes(&whole), "{whole:?}");
    assert!(step.held.owed > 0, "{:?}", step.held);
    let [event, control] = misses;
    for (result, report) in [&event, &control] {
        let result = result.as_ref().expect("a verdict");
        assert_eq!(
            (&result["ok"], &result["reason_code"]),
            (&json!(false), &json!("check:missed-fill")),
            "{report}"
        );
    }
    let refused = control.1["refused"].as_str().unwrap();
    assert!(refused.contains(reasons[7]), "{refused}");
}

/// The second host lost every fill: each read of the `reuse` misses, so it refills no key and covers no range of the hold.
/// Behind a good fence the check tells the misses as the lost fills, with the range uncovered in its report. The controls:
/// behind a `reuse` that read nothing the same uncovered range withholds the verdict, and so does a fence that was not asked
/// for beside the misses.
#[test]
fn a_loss_of_every_fill_is_told_ahead_of_the_range_that_no_refill_covered() {
    let (_, (unread, exit, unfenced, lost)) = joined(Instant::PayloadWrite, |exercise| {
        let dir = exercise.base.state.as_path();
        let keys = ledger(exercise).lines.iter().map(|line| line.key).collect();
        assert_eq!(asked(exercise).0, 0);
        assert_eq!(cut(exercise), 1);
        let unread = judged(exercise);
        let connect = |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
            losing(&keys, (exercise, pattern, opening))
        };
        let exit = reusing(exercise, own_euid(), connect, &mut clock_us);
        let lost = || missing(exercise, Arm::Event, &keys);
        let unfenced = without(dir, ("fence", 2), &|_| None, lost);
        (unread, exit, unfenced, lost())
    });
    let (code, result, report) = unread;
    assert_eq!((code, result), (1, None), "{report}");
    let why = report["no_result"].as_str().unwrap();
    assert!(why.contains("the reuse covers 0 of the 1 ranges"), "{why}");
    assert_eq!(exit, 1, "the range stays uncovered");
    assert_eq!(unfenced.0, None, "{}", unfenced.1);
    let (result, report) = lost;
    let result = result.expect("a verdict");
    assert_eq!(
        (&result["ok"], &result["reason_code"]),
        (&json!(false), &json!("check:missed-fill")),
        "{report}"
    );
    assert_eq!(
        (&report["ranges"], &report["covered"]),
        (&json!(1), &json!(0))
    );
}

/// A `reuse` that never reached the owner leaves a tally that counts nothing. Behind a hold that names no range no rule asks
/// a covered one, and the tally's presence gives no pass: it states that its pass was cut. The next `reuse` ends whole and
/// the same cycle passes. A hit with other bytes in a part of a tally fails the cycle as in a whole one.
#[test]
fn a_reuse_that_ended_on_an_error_gives_no_pass_and_keeps_its_finding() {
    let (_, (first, whole, other)) = joined(Instant::PayloadWrite, |exercise| {
        let dir = exercise.base.state.as_path();
        let key = ledger(exercise).lines[0].key;
        assert_eq!(asked(exercise).0, 0);
        let unranged = |text: &str| {
            let mut hold: Record = serde_json::from_str(text).unwrap();
            hold.ranges.clear();
            Some(line(&hold))
        };
        without(dir, ("instant", 1), &unranged, || {
            let first = (cut(exercise), judged(exercise));
            let whole = (reused(exercise), judged(exercise));
            let met = |text: &str| {
                let mut tally: Reused = serde_json::from_str(text).unwrap();
                (tally.read, tally.exact, tally.cut) = (1, 0, true);
                (tally.keys, tally.other) = (vec![key], vec![key]);
                Some(line(&tally))
            };
            let other = without(dir, ("reuse", 2), &met, || judged(exercise));
            (first, whole, other)
        })
    });
    let (exit, (code, result, report)) = first;
    assert_eq!((exit, code, result), (1, 1, None), "{report}");
    let why = report["no_result"].as_str().unwrap();
    assert!(
        why.contains("cell-reuse.2 states a pass that ended on an error"),
        "{why}"
    );
    assert_eq!(whole.0, 0);
    assert!(passes(&whole.1), "{whole:?}");
    let result = other.1.expect("a verdict");
    assert_eq!(
        (&result["ok"], &result["reason_code"]),
        (&json!(false), &json!("check:1")),
        "{}",
        other.2
    );
}

/// `successor` prints no line and leaves neither an ask nor a fence record where the carried records show no hold of the
/// former: with no instant record, with one that answers an ask, with one of another session than the former's open or of
/// another instant than the former was armed with, beside no armed record and beside no record of the form, and beside an
/// end record that reads a clean stop. It exits 2 for each. A hold and an open that agree on another session than the
/// takeover's record names, a takeover's record of a made mark, one whose first Report shows no holder, and a second host
/// that opened cold, are exit 1. With the carried records whole it prints its line and the check passes, and the clean end
/// laid beside that cycle alone withholds the verdict.
#[test]
fn successor_refuses_a_carry_that_shows_no_hold_of_the_former() {
    let (step, (refused, others, whole, checks)) = joined(Instant::PayloadWrite, |exercise| {
        let dir = exercise.base.state.as_path();
        let changed = |member: &'static str, value: Value| {
            move |text: &str| {
                let mut record: Record = serde_json::from_str(text).unwrap();
                match member {
                    "ask" => record.ask = value.as_u64(),
                    _ => record.session = value.as_u64().unwrap(),
                }
                Some(line(&record))
            }
        };
        let session = ledger(exercise).lines[0].session;
        let ask = || {
            (
                asked(exercise),
                [ASK, "fence"].map(|kind| standing(dir, kind, 2)),
            )
        };
        let instant = ("instant", 1);
        let later = changed("session", json!(session + 2));
        let rearmed = |text: &str| {
            let mut armed: Armed = serde_json::from_str(text).unwrap();
            armed.instant = Instant::SuffixWrite;
            Some(line(&armed))
        };
        let mut refused = vec![
            without(dir, instant, &|_| None, ask),
            without(dir, instant, &changed("ask", json!(1)), ask),
            without(dir, instant, &later, ask),
            without(dir, ("armed", 1), &rearmed, ask),
            without(dir, ("armed", 1), &|_| None, ask),
            without(dir, ("takeover", 1), &|_| None, ask),
        ];
        let end = record_name("end", 1);
        let clean = end_record(&exercise.base, 1, Ended::Clean);
        let ended = || state::publish(dir, &end, clean.as_bytes()).unwrap();
        ended();
        refused.push(ask());
        std::fs::remove_file(dir.join(&end)).unwrap();

        let reopened = |text: &str| {
            let mut open: Value = serde_json::from_str(text).unwrap();
            open["session"] = json!(session + 2);
            Some(format!("{open}\n"))
        };
        let made = |text: &str| {
            let mut record: Value = serde_json::from_str(text).unwrap();
            record["zone_loop"] = successor::MADE.into();
            record["writers"] = successor::MADE_WRITERS.into();
            record["detach"] = "none".into();
            Some(format!("{record}\n"))
        };
        let unheld = |text: &str| {
            let mut record: Value = serde_json::from_str(text).unwrap();
            record["reports"][0]["bytes"] = hex(&encode_report(2, &[])).into();
            record["reports"][0]["rows"] = json!([]);
            Some(format!("{record}\n"))
        };
        let others = [
            without(dir, ("open", 1), &reopened, || {
                without(dir, instant, &later, ask)
            }),
            without(dir, ("successor", 2), &made, ask),
            without(dir, ("successor", 2), &unheld, ask),
            opened_cold(dir, ask),
        ];
        let whole = asked(exercise);
        assert_eq!(reused(exercise), 0);
        let control = judged(exercise);
        ended();
        (refused, others, whole, [control, judged(exercise)])
    });
    let silent = |exit: i32| ((exit, String::new()), [None, None]);
    for (row, refused) in refused.into_iter().enumerate() {
        assert_eq!(refused, silent(2), "row {row}");
    }
    assert_eq!(others, [1; 4].map(silent));
    let fence = standing(step.hosts[1].dir(), "fence", 2);
    assert_eq!((whole.0, tagged(&whole.1, "SUCCESSOR")), (0, fence));
    let [control, (exit, result, report)] = checks;
    assert!(passes(&control), "{control:?}");
    assert_eq!((exit, result), (1, None), "{report}");
    let why = report["no_result"].as_str().unwrap();
    assert!(why.contains("clean"), "{why}");
}

/// The device kept no registration of the detached former, so the second host's first Report does not show that pair
/// holding. The product refuses the takeover there: the second host opens nothing, `successor` prints no line and the check
/// gives no verdict. The control is the case above on each held instant, whose registration is kept.
#[test]
fn a_first_report_that_does_not_show_the_killed_former_holding_gives_no_verdict() {
    let forgets = |doubled: &Doubled| {
        let mut registry = doubled.registry().borrow_mut();
        registry.entries.clear();
        registry.rtype = 0;
    };
    let (step, (line, check)) = joined_behind(Instant::PayloadWrite, forgets, |exercise| {
        let line = asked(exercise);
        reused(exercise);
        (line, judged(exercise))
    });
    let took = &step.tenures[1];
    assert_eq!(took.open, Opened::Refused, "{took:?}");
    assert_eq!(line, (1, String::new()));
    let (exit, result, report) = check;
    assert_eq!((exit, result), (1, None), "{report}");
}

/// `mark` bounds the acknowledgments of a former that serves. It refuses the word `joined` with 2 ahead of every other word
/// and of its look for an owner.
#[test]
fn mark_bounds_no_former_that_was_killed() {
    let cycle = Cycle::new();
    let var = |name: &str| -> Option<std::ffi::OsString> { panic!("mark reads {name}") };
    let listening = |_: &Path| -> Result<bool, String> { panic!("mark looks for an owner") };
    let of = ((own_euid(), FORM), (issued(), shape().bytes));
    let marked = ran(|timing, out| mark(&var, &cycle.exercise, of, (&listening, timing), out));
    assert_eq!(marked, (2, String::new()));
}

/// The second host's start asks for the same hold ahead of its launch, in this form alone. Over a directory with no start,
/// and over the records of a start that was killed at no hold of a device write, it launches nothing and names the record;
/// a hold at an instant of the capture pass is none, since a check behind one gives no result. Over a carried hold it goes
/// on behind start 1 where the word for the former's session names the hold's, and so does each other word of a second host
/// over a directory with no start.
#[test]
fn the_second_host_s_start_goes_on_behind_a_carried_hold_alone() {
    let laid = |instant: Option<Instant>, held: Option<Record>, session: u64| {
        let cycle = Cycle::new();
        let (dir, base) = (cycle.dir(), cycle.base());
        enters(base, 1, Some(FORM));
        state::publish(dir, &record_name("open", 1), accepted(base).as_bytes()).unwrap();
        Armed::lodged(dir, base, 1, &given(instant)).unwrap();
        if let Some(held) = held {
            let line = line(&held);
            state::publish(dir, &record_name("instant", 1), line.as_bytes()).unwrap();
        }
        successor::behind(base, Some(FORM), Some(session))
    };
    for instant in HELD {
        let held = held_record(instant.word(), (1, 1), &[]);
        assert_eq!(laid(Some(instant), Some(held.clone()), SESSION), Ok(1));
        let another = laid(Some(instant), Some(held.clone()), SESSION + 2).unwrap_err();
        let named = "KESTRIKE_CELL_FORMER_SESSION names another session than the carried hold";
        assert!(another.starts_with(named), "{another}");
        for (armed, held) in [(Some(instant), None), (None, None), (None, Some(held))] {
            let refused = laid(armed, held, SESSION).unwrap_err();
            assert!(refused.starts_with("cell-instant.1 "), "{refused}");
        }
    }
    let mut pass = held_record("walk-done", (1, 1), &[]);
    let ahead = json!({"slot": 0, "session": SESSION, "capture": 1, "units": 1});
    let stands = json!({
        "stage": "walk-done", "unit": null, "ahead": ahead, "published": null, "removal": null,
    });
    pass.pass = serde_json::from_value(stands).unwrap();
    let refused = laid(Instant::parse("walk-done"), Some(pass), SESSION).unwrap_err();
    let none = "cell-instant.1 states no hold with a device write outstanding";
    assert!(refused.starts_with(none), "{refused}");

    let empty = Cycle::new();
    let refused = successor::behind(empty.base(), Some(FORM), Some(SESSION)).unwrap_err();
    assert!(
        refused.contains("none ahead of it has an accepted open"),
        "{refused}"
    );
    for word in [None, Some(Form::Foreign), Some(Form::Refused)] {
        assert_eq!(successor::behind(empty.base(), word, Some(SESSION)), Ok(0));
    }
}

/// Where the first host ran under the shipped clock, its mark is one of the names that the carry lists, and the second
/// host's start under that clock goes on behind the copied store. Without the mark it refuses that store.
#[test]
fn the_carry_of_a_cell_under_the_shipped_clock_holds_its_mark() {
    let (former, second) = (Cycle::new(), Cycle::new());
    std::fs::create_dir(former.dir().join(crate::soak::STORE_DIR)).unwrap();
    state::publish(former.dir(), CLOCK_MARK, Clock::mark().as_bytes()).unwrap();
    copied(former.dir(), second.dir());
    let start = || clock::held(Provider::Segment, second.dir(), second.base(), 2);
    assert!(start().is_err());
    for name in listed() {
        if let Ok(bytes) = std::fs::read(former.dir().join(&name)) {
            state::publish(second.dir(), &name, &bytes).unwrap();
        }
    }
    assert_eq!(start(), Ok(()));
}
