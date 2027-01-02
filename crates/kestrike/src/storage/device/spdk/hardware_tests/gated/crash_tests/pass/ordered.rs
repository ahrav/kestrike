//! The cases of `capture`, `mutate` and `settle` beside an owner over the store and device doubles. Each cycle ends its
//! first tenure as a kill does and judges it with `check` in the recovery.

use super::super::super::super::cell::exercise::preceding;
use super::super::super::super::cell::pattern::Pattern;
use super::super::super::late_completion;
use super::super::super::ordered::{self, Form, Passed, capturing, landing, mutating, settling};
use super::*;

/// The acts of the pattern of `KEYS` keys under `SEED` behind its first fills. Its fates, drawn apart from the code, are
/// `Twice` for the keys 1, 3, 4 and 5, `Invalidated` for key 7 and `Once` for the others.
const FATES: [(Op, u64, u64); 9] = [
    (Op::Invalidate, 1, 1),
    (Op::Fill, 1, 2),
    (Op::Invalidate, 3, 1),
    (Op::Fill, 3, 2),
    (Op::Invalidate, 4, 1),
    (Op::Fill, 4, 2),
    (Op::Invalidate, 5, 1),
    (Op::Fill, 5, 2),
    (Op::Invalidate, 7, 1),
];

/// A `start`'s words, with the pattern's end left to `mutate`.
pub(super) fn leaving(stage: Stage) -> Given {
    Given {
        leaves: true,
        ..given(stage)
    }
}

fn mutate(exercise: &Exercise) -> i32 {
    let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
    mutating(exercise, own_euid(), commands::remote, timing)
}

fn settle(exercise: &Exercise) -> i32 {
    let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
    settling(exercise, own_euid(), commands::remote, timing)
}

/// The first tenure of `cycle` under `given` with `first` beside it, ended as a kill ends it, and then the recovery
/// with `second` beside it. Between what the two return stands the checkpoint that the store named at the kill.
pub(super) fn killed_behind<T: Send, U: Send>(
    cycle: &Cycle,
    (given, threaded): (&Given, bool),
    first: impl FnOnce(&Client<'_>) -> T + Send,
    second: impl FnOnce(&Client<'_>) -> U + Send,
) -> (T, Option<Named>, U) {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let armed = (1, given, threaded);
    let (tenured, done) = run(cycle, (&mut rig, &mut doubled), armed, |client| {
        let done = first(client);
        client.kill.store(true, Ordering::Release);
        done
    });
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    let left = stored(cycle);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let plain = (2, &Given::default(), false);
    let (tenured, judged) = run(cycle, (&mut rig, &mut doubled), plain, second);
    assert_eq!(tenured.open, Opened::Warm, "{tenured:?}");
    stops_clean(&tenured);
    (done, left, judged)
}

fn rows(client: &Client<'_>) -> Vec<(Op, u64, u64)> {
    (client.ledger().lines.iter())
        .map(|line| (line.op, line.key, line.version))
        .collect()
}

/// The first fills of the `KEYS` keys and the first `behind` acts of [`FATES`].
fn through(behind: usize) -> Vec<(Op, u64, u64)> {
    let fills = (0..KEYS).map(|key| (Op::Fill, key, 1));
    fills.chain(FATES[..behind].iter().copied()).collect()
}

/// The output of a `capture` that runs on a thread of its own, which another thread reads.
#[derive(Clone, Default)]
struct Output(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.lock().unwrap().push(b'|');
        Ok(())
    }
}

impl Output {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

/// Runs `capture` until its clock gives no reading, which `until` decides by the output so far.
fn capture(exercise: &Exercise, until: impl Fn(&str) -> bool) -> (i32, String) {
    let out = Output::default();
    let begun = Reading::now();
    let read = out.clone();
    let mut clock = move || {
        let waits = begun.elapsed() < SPAN && !until(&read.text());
        waits.then(clock_us).flatten()
    };
    let timing: Timing<'_> = (&mut clock, &mut |pace| std::thread::sleep(pace));
    let exit = capturing(exercise, own_euid(), timing, &mut out.clone());
    (exit, out.text())
}

/// Runs `capture` beside a pass that goes by its instant, and ends it once the owner states that pass's checkpoint. The
/// next ask waits for the order's answer, since an ask that replaces an order takes it away.
fn capture_gone_by(client: &Client<'_>) -> (i32, String) {
    let (stood, gone) = (client.ask(None).ask, AtomicBool::new(false));
    std::thread::scope(|threads| {
        let held = threads.spawn(|| capture(client.exercise, |_| gone.load(Ordering::Acquire)));
        client.until("the order's answer", |record| record.ask > stood);
        client.asks_until("the pass's end", |pass| pass.published.is_some());
        gone.store(true, Ordering::Release);
        held.join().unwrap()
    })
}

/// A command that printed its instant on the line of the record, or ahead of the hold, leaves a controller that kills
/// at that line with no cycle; one that returned at its lines would end a step that the cell holds.
#[test]
fn capture_holds_the_pass_at_each_instant_and_prints_the_record_and_then_the_instant_alone() {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::pass::ordered::capture_holds_the_pass_at_each_instant_and_prints_the_record_and_then_the_instant_alone";
    crate::exact_child::run(id, CHILD, || {
        for stage in Stage::HELD {
            let (cycle, given) = (Cycle::new(), given(stage));
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let armed = (1, &given, stage.on_lane());
            let (tenured, ()) = run(&cycle, (&mut rig, &mut Doubled::new()), armed, |client| {
                client.fill(&given);
                let (printed, released) = (AtomicBool::new(false), AtomicBool::new(false));
                let word = stage.word();
                let (exit, out, served) = std::thread::scope(|threads| {
                    let held = threads.spawn(|| {
                        capture(client.exercise, |out| {
                            printed.fetch_or(out.contains("\nINSTANT "), Ordering::Release);
                            released.load(Ordering::Acquire)
                        })
                    });
                    let record = client.until("the hold", |record| record.ask.is_none());
                    // An answer to an ask of this thread would replace the record that the command is to print.
                    while !printed.load(Ordering::Acquire) && !held.is_finished() {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    let served = client.reads_whole(&mut client.remote());
                    let still = passing(&client.ask(None));
                    assert_eq!(still, passing(&record), "{word}: the pass moved on");
                    assert!(
                        !held.is_finished(),
                        "{word}: capture waits behind its lines"
                    );
                    released.store(true, Ordering::Release);
                    let (exit, out) = held.join().unwrap();
                    let expected = format!("\nHELD {}|\nINSTANT {word}\n|", line(&record));
                    assert_eq!(out, expected, "{word}");
                    (exit, out, served)
                });
                assert_eq!(exit, 0, "{out}");
                assert!(served > 0, "{word}: a read is served beside the hold");
            });
            stops_clean(&tenured);
        }
    });
}

/// An inline lane holds no Publish, so the ordered pass passes the armed instant by, as a stage of one unit passes
/// `unit-written`. A `settle` that released there, or that left its record of the hold, would spend the tenure's one
/// order on a cycle that no record places.
#[test]
fn no_command_prints_a_hold_or_releases_one_where_none_stands_and_each_refuses_a_start_that_arms_none()
 {
    let (cycle, given) = (Cycle::new(), given(Stage::PublishSubmitted));
    let plain = Given::default();
    let ((), _, refused) = killed_behind(
        &cycle,
        (&given, false),
        |client| {
            client.fill(&given);
            assert_eq!(settle(client.exercise), 1, "no pass was ordered");
            let idle = passing(&client.ask(None));
            assert_eq!((idle.stage, idle.published), (Some(Stage::Idle), None));
            let (exit, out) = capture_gone_by(client);
            assert_eq!(
                (exit, out.as_str()),
                (1, ""),
                "the pass went by its instant"
            );
            assert_eq!(settle(client.exercise), 1, "no hold stands to release");
            let entry = (client.exercise.base.state).join(record_name(Passed::KIND, 1));
            assert!(!entry.exists(), "a record of a hold that never stood");
        },
        |client| {
            arm(
                client.exercise.base.state.as_path(),
                &client.exercise.base,
                2,
                Instant::Pass(Stage::WalkDone),
            );
            [
                capture(client.exercise, |_| false).0,
                mutate(client.exercise),
                settle(client.exercise),
            ]
        },
    );
    assert_eq!(
        refused, [2; 3],
        "a start behind an earlier one arms no hold"
    );
    let unarmed = Cycle::new();
    killed_behind(
        &unarmed,
        (&plain, false),
        |client| {
            client.fill(&plain);
            let refused = [
                capture(client.exercise, |_| false).0,
                mutate(client.exercise),
                settle(client.exercise),
            ];
            assert_eq!(refused, [2; 3], "a start that was given no instant");
        },
        |_| (),
    );
}

/// The row at `unit-written` lands nothing and is the cycle with no `mutate`.
#[test]
fn acts_that_land_at_a_hold_of_the_owner_s_thread_take_their_rows_and_the_recovery_serves_them() {
    let rows_of = [
        (Stage::WalkDone, Form::Published),
        (Stage::UnitsVerified, Form::Held),
        (Stage::UnitWritten, Form::Published),
    ];
    for (stage, form) in rows_of {
        let (cycle, given) = (Cycle::new(), leaving(stage));
        let lands = stage != Stage::UnitWritten;
        let (held, left, (checked, kept)) = killed_behind(
            &cycle,
            (&given, false),
            |client| {
                client.fill(&given);
                let held = client.hold();
                let sent = rows(client);
                assert_eq!(
                    mutate(client.exercise),
                    if lands { 0 } else { 2 },
                    "{stage:?}"
                );
                let expected = match lands {
                    true => through(FATES.len()),
                    false => sent,
                };
                assert_eq!(rows(client), expected, "{stage:?}");
                let record = client.until("the last answer", |_| true);
                assert_eq!(
                    passing(&record),
                    passing(&held),
                    "{stage:?}: the hold stands"
                );
                let whole = expected.len() as u64;
                assert_eq!((record.acked, record.owed), (whole, whole), "{stage:?}");
                assert_eq!(mutate(client.exercise), 2, "{stage:?}: a second mutate");
                if form == Form::Published {
                    assert_eq!(settle(client.exercise), 0, "{stage:?}");
                }
                passing(&client.until("the last answer", |_| true))
            },
            |client| {
                (
                    check(client.exercise),
                    client.reads_whole(&mut client.remote()),
                )
            },
        );
        let named = match form {
            Form::Held => held.ahead,
            Form::Published => held.published,
        };
        assert!(named.is_some() && kept > 0, "{stage:?}: {held:?}");
        assert_eq!(left, named, "{stage:?}: what the store named at the kill");
        assert_eq!(loaded(&cycle, 2), named, "{stage:?}: what loaded");
        assert_eq!(checked.0, 0, "{stage:?}: {}", cycle.report(2));
        let result = tagged(&checked.1, "RESULT").unwrap();
        assert_eq!(result["ok"], true, "{stage:?}: {result}");
        let form = if form == Form::Held {
            "held"
        } else {
            "published"
        };
        let expected = json!({
            "word": stage.word(), "form": form, "named": named, "loaded": named, "removal": null,
        });
        assert_eq!(cycle.report(2)["pass"], expected, "{stage:?}");
    }
}

/// At a held Publish the lane writes no coverage page, so the owner takes the invalidation and acknowledges none.
#[test]
fn an_invalidation_that_mutate_leaves_taken_takes_its_row_from_settle_behind_the_committed_publish()
{
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::pass::ordered::an_invalidation_that_mutate_leaves_taken_takes_its_row_from_settle_behind_the_committed_publish";
    crate::exact_child::run(id, CHILD, || {
        let (_, key, version) = FATES[0];
        for form in [Form::Held, Form::Published] {
            let (cycle, given) = (Cycle::new(), leaving(Stage::PublishSubmitted));
            let removal = Removal {
                key,
                version,
                persisted: true,
            };
            let ((held, last), left, checked) = killed_behind(
                &cycle,
                (&given, true),
                |client| {
                    client.fill(&given);
                    client.hold();
                    assert_eq!(mutate(client.exercise), 0);
                    assert_eq!(rows(client), through(0), "the one left taken has no row");
                    let held = client.until("the last answer", |_| true);
                    let stated = (passing(&held).stage, passing(&held).removal);
                    assert_eq!(stated, (Some(Stage::PublishSubmitted), Some(removal)));
                    if form == Form::Published {
                        assert_eq!(settle(client.exercise), 0);
                        assert_eq!(rows(client), through(1));
                    }
                    (held, client.until("the last answer", |_| true))
                },
                |client| check(client.exercise),
            );
            let (held, pass) = (passing(&held), passing(&last));
            let (named, stood) = match form {
                Form::Held => (held.ahead, Some(removal)),
                Form::Published => (pass.published, None),
            };
            assert!(named.is_some(), "{last:?}");
            assert_eq!(pass.removal, stood, "{last:?}");
            if form == Form::Published {
                let whole = KEYS + 1;
                assert_eq!((last.acked, last.owed), (whole, whole), "{last:?}");
                let passed: Passed = recorded(cycle.dir(), Passed::KIND, 1, cycle.base())
                    .unwrap()
                    .expect("the hold that the release ended");
                assert_eq!(passed.pass, held);
            }
            assert_eq!(
                left, named,
                "{form:?}: what the store named as the lane's thread died"
            );
            assert_eq!(loaded(&cycle, 2), named, "{form:?}: what loaded");
            assert_eq!(checked.0, 0, "{form:?}: {}", cycle.report(2));
            assert_eq!(tagged(&checked.1, "RESULT").unwrap()["ok"], true);
            let report = cycle.report(2);
            let stood = stood.map(|removal| {
                json!({
                    "key": removal.key, "version": removal.version, "persisted": true, "answer": "miss",
                })
            });
            assert_eq!(report["pass"]["removal"], json!(stood), "{report}");
        }
    });
}

/// A `mutate` that lands a part of the two fates leaves a cycle that shows no refill or no removal for good.
#[test]
fn mutate_names_the_acts_through_both_fates_and_refuses_a_ledger_or_a_pattern_that_gives_none() {
    let cycle = Cycle::new();
    let acts = &cycle.acts;
    let ledger = |count: usize, session: u64| Ledger {
        header: cycle.exercise.header(),
        lines: (acts.steps().take(count).zip(0..))
            .map(|(act, seq)| Line {
                seq,
                op: act.op,
                key: act.key,
                version: act.version,
                session,
            })
            .collect(),
    };
    let sent = KEYS as usize - 1;
    let of = |stage: Stage, count: usize| landing(acts, &ledger(count, SESSION), (stage, SESSION));
    let named = |acts: Vec<Act>| -> Vec<_> {
        let named = acts.iter().map(|act| (act.op, act.key, act.version));
        named.collect()
    };
    for stage in [Stage::WalkDone, Stage::UnitsVerified] {
        let expected = through(FATES.len()).split_off(sent);
        assert_eq!(of(stage, sent).map(named), Ok(expected), "{stage:?}");
    }
    let expected = through(1).split_off(sent);
    assert_eq!(of(Stage::PublishSubmitted, sent).map(named), Ok(expected));
    for stage in [Stage::UnitWritten, Stage::PublishCommitted] {
        assert!(of(stage, sent).is_err(), "{stage:?} lands no act");
    }
    for count in [0, sent - 1, sent + 1, acts.steps().count()] {
        assert!(of(Stage::WalkDone, count).is_err(), "{count} rows");
    }
    let other = ledger(sent, SESSION + 1);
    assert!(landing(acts, &other, (Stage::WalkDone, SESSION)).is_err());
    // Three keys with the fates that the comment of each row names, drawn apart from the code.
    let (fill, gone) = (Op::Fill, Op::Invalidate);
    let last = (fill, 2, 1);
    let rows = [
        // Invalidated, Twice, Twice: the refill comes later.
        (
            58,
            Some(vec![last, (gone, 0, 1), (gone, 1, 1), (fill, 1, 2)]),
        ),
        // Twice, Invalidated, Twice: the invalidation for good comes later.
        (
            37,
            Some(vec![last, (gone, 0, 1), (fill, 0, 2), (gone, 1, 1)]),
        ),
        // Twice, Twice, Once, and then Invalidated, Invalidated, Once.
        (25, None),
        (35, None),
    ];
    let weights = vec![1; acts.classes().len()];
    for (seed, expected) in rows {
        let three = Pattern::new(seed, 3, acts.classes().to_vec(), &weights).unwrap();
        let two = ledger(2, SESSION);
        let landed = |stage: Stage| landing(&three, &two, (stage, SESSION)).map(named);
        assert_eq!(landed(Stage::WalkDone).ok(), expected, "seed {seed}");
        let next = Some(vec![last, (gone, 0, 1)]);
        assert_eq!(landed(Stage::PublishSubmitted).ok(), next, "seed {seed}");
    }
}

/// The exercise with no kill: the three judgments stand behind an interrupted start alone, so the cell's own verdict
/// passes through, and a judged start that was given the word has none.
#[test]
fn a_cycle_with_no_kill_keeps_the_standing_verdict_and_the_armed_start_itself_has_no_result() {
    let (cycle, given) = (Cycle::new(), given(Stage::WalkDone));
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let armed = (1, &given, false);
    let (tenured, own) = run(&cycle, (&mut rig, &mut doubled), armed, |client| {
        client.fill(&given);
        client.hold();
        check(client.exercise)
    });
    stops_clean(&tenured);
    assert_eq!(own, (1, String::new()), "the armed start itself");
    cycle.ended(1);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let plain = (2, &Given::default(), false);
    let (_, (exit, out)) = run(&cycle, (&mut rig, &mut doubled), plain, |client| {
        check(client.exercise)
    });
    let result = tagged(&out, "RESULT").map(|result| result["ok"].clone());
    assert_eq!((exit, result), (0, Some(true.into())), "{out}");
    assert_eq!(cycle.report(2).get("pass"), None);
}

/// A command writes the record of the hold, so it shows no entered owner: a start that left it alone is passed over,
/// where a record that only an entered owner writes refuses the search for an earlier tenure.
#[test]
fn the_record_of_a_released_hold_shows_no_entered_owner() {
    for (kind, passes) in [(Passed::KIND, true), (Loaded::KIND, false)] {
        let cycle = Cycle::new();
        let (dir, base) = (cycle.dir(), cycle.base());
        let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
        state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
        std::fs::write(dir.join(record_name(kind, 1)), "cut").unwrap();
        let read = preceding(dir, 2, base);
        assert_eq!(read == Ok(None), passes, "{kind}: {read:?}");
        assert_eq!(read.is_err(), !passes, "{kind}: {read:?}");
    }
}

/// The word of one `settle` in the other's variable gives that other no form.
#[test]
fn settle_takes_its_form_from_a_variable_of_its_own() {
    let read = |name: &'static str, word: &'static str| {
        let var = move |asked: &str| (asked == name).then(|| word.into());
        (
            Form::read(&var).ok(),
            late_completion::Form::given(&var).ok().flatten(),
        )
    };
    let own = "KESTRIKE_CELL_PASS";
    assert_eq!(read(own, "held"), (Some(Form::Held), None));
    assert_eq!(read(own, "published"), (Some(Form::Published), None));
    for word in ["", "settled", "killed"] {
        assert_eq!(read(own, word), (None, None), "{word:?}");
    }
    let late = read("KESTRIKE_CELL_SETTLE", "settled");
    assert_eq!(late, (None, Some(late_completion::Form::Settled)));
    assert_eq!(ordered::PASS, "PASS");
}

/// The hook reads the pass's point ahead of the transition that leaves it, so on the turn behind a release it read the
/// armed instant of a pass that then moved on.
#[test]
fn an_answer_states_the_armed_instant_while_the_pass_is_held_there_and_on_no_turn_behind_the_release()
 {
    use super::super::super::pass::Pass;
    use crate::failover::records::NamedCheckpoint;
    use crate::host::lane::{PASS_HOOK, Point};
    let first = Some(NamedCheckpoint {
        slot: 1,
        session: SESSION,
        capture: 1,
        units: 2,
    });
    let mut pass = Pass::new(Stage::WalkDone);
    pass.plant();
    let turn = |point: Point| PASS_HOOK.get().expect("the armed seam")(Some(point), first);
    let stage = |pass: &Pass| pass.stated(0).stage;
    assert!(
        !turn(Point::WalkDone),
        "the tenure's first pass is held nowhere"
    );
    assert_eq!(stage(&pass), None, "no hold stands");
    assert!(turn(Point::Idle));
    assert!(pass.ordered(Order::Start, 1));
    pass.answered(true);
    assert!(turn(Point::WalkDone), "the hold");
    assert_eq!(stage(&pass), Some(Stage::WalkDone));
    pass.record(true, 1);
    assert!(pass.ordered(Order::Release, 2));
    pass.answered(true);
    assert!(!turn(Point::WalkDone), "the turn that leaves the instant");
    let stated = stage(&pass);
    Pass::uproot();
    assert_eq!(stated, None);
}
