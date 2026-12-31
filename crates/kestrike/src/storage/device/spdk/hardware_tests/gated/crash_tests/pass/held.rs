//! The cases of `capture`, `mutate` and `settle` and of the rules of `check` behind a kill at a held pass.

use super::super::super::super::cell::inputs::Launch;
use super::super::super::super::cell::rules::{OPENED_COLD, OPENED_WARM};
use super::super::super::crash::{ASK_AGAIN, WATCH, in_flight};
use super::super::super::instants::LISTED;
use super::super::super::late_completion::SETTLE;
use super::super::super::pass_commands::{Form, mutating, mutation, settle_command, settling};
use super::super::super::pass_rules::unanswered;
use super::*;

/// A connection that keeps the owner's device from the send of an act whose reply its caller hooks: the invalidation
/// that `mutate` leaves taken. Beside [`Stall::Acked`] it hands on an acknowledgment in the place of that act's reply.
struct Stalling<'s, C>(C, Option<(&'s AtomicBool, Stall)>);

impl<C: Call> Call for Stalling<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.0.call(request)
    }

    fn called(&mut self, request: Request, sent: &mut dyn FnMut()) -> Result<Reply, String> {
        if let Some((stalls, _)) = self.1 {
            stalls.store(true, Ordering::Release);
        }
        let mut reply = self.0.called(request, sent);
        if let (Ok(reply), Some((_, Stall::Acked))) = (&mut reply, self.1) {
            assert_eq!(
                reply.replied,
                Replied::Error,
                "the held lane writes no page"
            );
            reply.replied = Replied::Acked;
        }
        reply
    }
}

/// How long the owner's device keeps its commands from the send of that invalidation, and what the command meets
/// meanwhile.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stall {
    /// Until the owner's record states the invalidation as taken, with its removal unwritten.
    Passes,
    /// As `Passes`, and the connection hands on an acknowledgment of the invalidation.
    Acked,
    /// To the end of the tenure. The command's limit passes ahead of the ask that follows the first answer that states
    /// the invalidation.
    Stays,
    /// As `Stays`, but the limit passes while that next ask waits for its answer.
    Waits,
    /// As `Stays`, but the limit passes ahead of the command's read of the first such answer.
    Unread,
    /// To the end of the tenure. That next ask fails, over a cut entry at its name, with time left.
    Fails,
}

/// Runs `mutate` and returns its exit and its output.
fn mutate(client: &Client<'_>, stall: Option<Stall>) -> (i32, String) {
    let taken = || {
        let base = &client.exercise.base;
        let record = Record::read(&base.state, base, client.ordinal).unwrap();
        (record.and_then(|record| record.pass)).is_some_and(|pass| pass.removal.is_some())
    };
    let stated = || client.stall.load(Ordering::Acquire) && taken();
    // Whether the command read an answer that states the invalidation, and whether its limit passed.
    let (answered, passed) = (Cell::new(false), Cell::new(false));
    let mut clock = || {
        match stall {
            Some(Stall::Passes | Stall::Acked) if stated() => {
                client.stall.store(false, Ordering::Release);
            }
            Some(Stall::Unread) if stated() => passed.set(true),
            _ => {}
        }
        match passed.get() {
            true => Some(u64::MAX),
            false => clock_us(),
        }
    };
    // The command pauses for `ASK_AGAIN` behind each answer that it read, and for `WATCH` ahead of one.
    let mut pause = |pace| {
        if pace == ASK_AGAIN && stated() {
            answered.set(true);
            match stall {
                Some(Stall::Stays) => passed.set(true),
                Some(Stall::Fails) => {
                    let ask = record_name("ask", client.ordinal);
                    std::fs::write(client.exercise.base.state.join(ask), "cut").unwrap();
                }
                _ => {}
            }
        }
        if pace == WATCH && stall == Some(Stall::Waits) && answered.get() {
            passed.set(true);
        }
        std::thread::sleep(pace);
    };
    let timing: Timing<'_> = (&mut clock, &mut pause);
    let connect = |exercise: &Exercise, pattern: &Acts, opening: &Opening| {
        let stalls = stall.map(|stall| (client.stall, stall));
        commands::remote(exercise, pattern, opening).map(|call| Stalling(call, stalls))
    };
    let mut out = Vec::new();
    let exit = mutating(client.exercise, own_euid(), connect, timing, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

/// An act and the owner's reply to it.
type Sent = ((Op, u64, u64), Replied);

/// A connection that notes each act that the owner answered, beside every ledger row that its caller writes.
struct Noting<'n, C>(C, &'n RefCell<Vec<Sent>>);

impl<C: Call> Call for Noting<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let reply = self.0.call(request)?;
        let act = (request.op, request.key, request.version);
        self.1.borrow_mut().push((act, reply.replied.clone()));
        Ok(reply)
    }
}

/// Runs `settle` in the form `published` and returns its exit and what it sent.
fn settle(client: &Client<'_>) -> (i32, Vec<Sent>) {
    let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
    let sent = RefCell::default();
    let connect = |exercise: &Exercise, pattern: &Acts, opening: &Opening| {
        commands::remote(exercise, pattern, opening).map(|call| Noting(call, &sent))
    };
    let exit = settling(client.exercise, own_euid(), connect, timing);
    (exit, sent.into_inner())
}

/// The exits of the three commands, `capture`'s under a limit of 2 seconds, to which it waits for a hold.
fn exits(client: &Client<'_>) -> [i32; 3] {
    let mut exercise = client.exercise.clone();
    exercise.base.limit_s = 2;
    let begun = clock_us().unwrap();
    let last = Cell::new(begun);
    let mut clock = || {
        let now = clock_us();
        last.set(now.unwrap());
        now
    };
    let timing: Timing<'_> = (&mut clock, &mut |pace| std::thread::sleep(pace));
    let mut out = Vec::new();
    let captured = capturing(&exercise, own_euid(), timing, &mut out);
    assert_eq!(out, b"", "no line of a hold");
    let waited_us = last.get() - begun;
    assert!(captured == 2 || waited_us >= 2_000_000, "{waited_us} us");
    [captured, mutate(client, None).0, settle(client).0]
}

/// Runs `reuse`, without which `check` gives a cycle of a held pass no result.
fn reuse(client: &Client<'_>) {
    let exit = reusing(client.exercise, own_euid(), commands::remote, &mut clock_us);
    assert_eq!(exit, 0, "the reuse");
}

fn of(act: &Act) -> (Op, u64, u64) {
    (act.op, act.key, act.version)
}

fn rows(client: &Client<'_>) -> Vec<(Op, u64, u64)> {
    let ledger = client.ledger();
    let row = |line: &Line| (line.op, line.key, line.version);
    ledger.lines.iter().map(row).collect()
}

fn leaving(stage: Stage) -> Given {
    Given {
        leaves: true,
        ..given(stage)
    }
}

/// What `check` says of start 2: its verdict's `ok` and reason code, or why the cycle is no result; and the member
/// `pass` of its report.
fn judged(exercise: &Exercise) -> (Result<(bool, String), String>, Value) {
    let (exit, out) = check(exercise);
    let name = record_name("check", 2);
    let report = state::read(&exercise.base.state, &name).unwrap().unwrap();
    let report: Value = serde_json::from_str(report.trim_end()).unwrap();
    let word = |value: &Value| value.as_str().unwrap().to_owned();
    let verdict = match tagged(&out, "RESULT") {
        Some(result) => {
            assert_eq!((exit, &report["result"]), (0, &result));
            Ok((
                result["ok"].as_bool().unwrap(),
                word(&result["reason_code"]),
            ))
        }
        None => {
            assert_eq!(
                (exit, out.as_str(), &report["result"]),
                (1, "", &Value::Null)
            );
            Err(word(&report["no_result"]))
        }
    };
    (verdict, report["pass"].clone())
}

fn passes() -> Result<(bool, String), String> {
    Ok((true, OPENED_WARM.to_owned()))
}

fn fails(rule: &str) -> Result<(bool, String), String> {
    Ok((false, rule.to_owned()))
}

#[test]
fn a_mutation_at_a_held_publish_is_judged_behind_the_kill_by_where_the_record_places_its_removal() {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::pass::held::a_mutation_at_a_held_publish_is_judged_behind_the_kill_by_where_the_record_places_its_removal";
    crate::exact_child::run(id, CHILD, || {
        for persisted in [true, false] {
            let given = leaving(Stage::PublishSubmitted);
            let cycle = Cycle::new();
            let steps = cycle.acts.acts();
            let sent = KEYS as usize;
            let gone = steps[sent];
            assert_eq!(of(&steps[sent - 1]), (Op::Fill, KEYS - 1, 1));
            assert_eq!(gone.op, Op::Invalidate);
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let mut doubled = Doubled::new();
            let armed = (1, &given, true);
            let (first, (mutated, rows)) = run(&cycle, (&mut rig, &mut doubled), armed, |client| {
                client.fill(&given);
                assert_eq!(mutate(client, None).0, 1, "no hold stands yet");
                assert_eq!(rows(client).len(), sent - 1, "nothing is sent ahead of one");
                client.captured("publish-submitted");
                let stall = if persisted {
                    Stall::Passes
                } else {
                    Stall::Stays
                };
                let mutated = mutate(client, Some(stall));
                client.kill.store(true, Ordering::Release);
                (mutated, rows(client))
            });
            assert_eq!(first.open, Opened::Cold, "{first:?}");
            assert_eq!(mutated.0, 0, "{}", mutated.1);
            let acts: Vec<_> = steps[..sent].iter().map(of).collect();
            assert_eq!(rows, acts, "the invalidation has no row");
            let stands = cycle.record(1).unwrap();
            let printed = format!("\nMUTATED {}\n", line(&stands).trim_end());
            assert_eq!(mutated.1, printed);
            let removal = Removal {
                key: gone.key,
                version: gone.version,
                persisted,
            };
            assert_eq!(passing(&stands).removal, Some(removal));
            assert_eq!((stands.acked, stands.owed), (KEYS, KEYS));
            let fresh = shape().arena(TestPlatform::heap(4096));
            let mut rig = rebooted(&rig, &fresh);
            let (plain, answer) = (Given::default(), if persisted { "miss" } else { "hit" });
            let behind = (2, &plain, false);
            let (second, ()) = run(&cycle, (&mut rig, &mut doubled), behind, |client| {
                reuse(client);
                judgments(client, &stands, answer);
            });
            assert_eq!(second.open, Opened::Warm, "{second:?}");
            stops_clean(&second);
        }
    });
}

/// A checkpoint that a later capture of the session of `ahead` names.
fn another(ahead: Named) -> Named {
    let Named {
        slot,
        session,
        capture,
        units,
    } = ahead;
    named(slot ^ 1, session, capture + 1, units)
}

/// `check` of start 2 over the records of start 1 as they stand and over one change of them at a time. `answer` is
/// what the recovery answers for the key whose removal `stands` states.
fn judgments(client: &Client<'_>, stands: &Record, answer: &str) {
    let (exercise, dir) = (client.exercise, client.exercise.base.state.as_path());
    let publish = |kind: &str, ordinal: u64, text: &str| {
        state::publish(dir, &record_name(kind, ordinal), text.as_bytes()).unwrap();
    };
    let removal = passing(stands).removal.unwrap();
    let stating = |removal: Removal, stage: Stage| {
        let mut record = stands.clone();
        record.pass = Some(Passing {
            stage: Some(stage),
            removal: Some(removal),
            ..passing(stands)
        });
        publish("instant", 1, &line(&record));
    };
    let with = |persisted: bool| Removal {
        persisted,
        ..removal
    };
    let placed = |persisted: bool, stage: Stage| stating(with(persisted), stage);
    let stated = |persisted: bool| {
        let (key, version) = (removal.key, removal.version);
        json!({"key": key, "version": version, "persisted": persisted, "answer": answer})
    };
    let held = Stage::PublishSubmitted;
    let served = match answer {
        "hit" => fails("check:persisted-removal-served"),
        _ => passes(),
    };
    let holds = |persisted: bool| {
        let (verdict, pass) = judged(exercise);
        let expected = if persisted { served.clone() } else { passes() };
        assert_eq!(verdict, expected, "{answer} beside persisted {persisted}");
        assert_eq!(pass["stage"], held.word());
        assert_eq!(pass["removal"], stated(persisted));
    };
    // The records as the owner and the recovery left them.
    holds(removal.persisted);
    // The case plants the record's place of the removal, each with the stage of the hold.
    for persisted in [true, false] {
        placed(persisted, held);
        holds(persisted);
    }
    // A key that the scan of the check asks for in no request.
    for persisted in [true, false] {
        let beyond = Removal {
            key: KEYS,
            ..with(persisted)
        };
        stating(beyond, held);
        let unread = format!(
            "the record of start 1 states the removal of key {KEYS}, and the check read no hit and no miss of it"
        );
        assert_eq!(judged(exercise).0, Err(unread), "persisted {persisted}");
    }
    // The record names another key than the pattern's next act, and the check judges the key that the record names:
    // the pattern's own is a filled key like every other.
    for persisted in [true, false] {
        let named = Removal {
            key: KEYS - 1,
            ..with(persisted)
        };
        stating(named, held);
        let (verdict, pass) = judged(exercise);
        let expected = match (persisted, answer) {
            (true, _) => fails("check:persisted-removal-served"),
            (false, "hit") => passes(),
            (false, _) => fails("check:missed-fill"),
        };
        assert_eq!(verdict, expected, "{answer}: {named:?}");
        let stated = (&pass["removal"]["key"], &pass["removal"]["answer"]);
        assert_eq!(stated, (&json!(KEYS - 1), &json!("hit")));
    }
    placed(true, Stage::Idle);
    let unshown = "the record of start 1 does not show the pass at publish-submitted";
    assert_eq!(judged(exercise).0, Err(unshown.to_owned()));
    std::fs::remove_file(dir.join(record_name("instant", 1))).unwrap();
    let unrecorded = "start 1 was armed with publish-submitted and its owner left no record";
    assert_eq!(judged(exercise).0, Err(unrecorded.to_owned()));
    // The open record of start 1 is lost: the lookup of the start behind which start 2 stands then finds none.
    let taken = |kind: &str| {
        let name = record_name(kind, 1);
        let text = state::read(dir, &name).unwrap().unwrap();
        std::fs::remove_file(dir.join(name)).unwrap();
        text
    };
    placed(true, held);
    let open = taken("open");
    let unopened = "the pass of start 1 left a mark, and cell-open.1 does not stand";
    assert_eq!(judged(exercise).0, Err(unopened.to_owned()), "{answer}");
    let armed = taken("armed");
    assert_eq!(
        judged(exercise).0,
        Err(unopened.to_owned()),
        "a record alone"
    );
    taken("instant");
    publish("armed", 1, &armed);
    assert_eq!(judged(exercise).0, Err(unopened.to_owned()), "a word alone");
    publish("open", 1, &open);
    placed(true, held);
    let ahead = passing(stands).ahead.unwrap();
    loads(exercise, another(ahead));
    assert_eq!(
        judged(exercise).0,
        fails("check:checkpoint"),
        "{answer}: another one loaded"
    );
    std::fs::remove_file(dir.join(record_name("loaded", 2))).unwrap();
    let why = judged(exercise).0.unwrap_err();
    assert!(why.starts_with("cell-loaded.2 does not stand"), "{why}");
    loads(exercise, ahead);
    let open = state::read(dir, &record_name("open", 2)).unwrap().unwrap();
    let mut cold: Value = serde_json::from_str(open.trim_end()).unwrap();
    (cold["open"], cold["reason_code"]) = ("cold".into(), OPENED_COLD.into());
    if cold.get("warm_reads_peak").is_some() {
        cold["warm_reads_peak"] = Value::Null;
    }
    publish("open", 2, &format!("{cold}\n"));
    assert_eq!(judged(exercise).0, fails("check:checkpoint"), "a cold open");
    publish("open", 2, &open);
    // Bytes that no act of the pattern wrote fail by the standing check's rule, which stands ahead of these.
    let foreign = client.sent(&mut client.remote(), (Op::Fill, removal.key, 9));
    assert_eq!(foreign.unwrap().replied, Replied::Acked);
    assert_eq!(judged(exercise).0, fails("check:1"));
}

/// A `mutate` ends with exit 0 where its limit passes behind an answer that states the invalidation as taken, whether
/// or not a later ask waits then, and in no other row: an ask that failed with time left, no answer inside the limit,
/// and an acknowledgment, which disproves the event, each end it above 0 with no line.
#[test]
fn a_mutate_whose_last_ask_failed_or_whose_invalidation_was_acknowledged_exits_above_0_with_no_line()
 {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::pass::held::a_mutate_whose_last_ask_failed_or_whose_invalidation_was_acknowledged_exits_above_0_with_no_line";
    crate::exact_child::run(id, CHILD, || {
        for (stall, exit) in [
            (Stall::Waits, 0),
            (Stall::Unread, 1),
            (Stall::Fails, 1),
            (Stall::Acked, 1),
        ] {
            let (cycle, given) = (Cycle::new(), leaving(Stage::PublishSubmitted));
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let armed = (1, &given, true);
            let (_, mutated) = run(&cycle, (&mut rig, &mut Doubled::new()), armed, |client| {
                client.fill(&given);
                client.captured("publish-submitted");
                let mutated = mutate(client, Some(stall));
                client.kill.store(true, Ordering::Release);
                mutated
            });
            assert_eq!(mutated.0, exit, "{stall:?}: {}", mutated.1);
            let stood = passing(&cycle.record(1).unwrap()).removal;
            assert!(stood.is_some(), "{stall:?}: the owner took it");
            if exit > 0 {
                assert_eq!(mutated.1, "", "{stall:?}");
                continue;
            }
            let printed = tagged(&mutated.1, "MUTATED").expect("the line");
            let printed: Record = serde_json::from_value(printed).unwrap();
            assert_eq!(passing(&printed).removal, stood, "{stall:?}");
        }
    });
}

/// The pattern of ten keys goes on behind the last act of `mutate`, the invalidation of key 7, with the invalidation of
/// key 9. No command sent that one, so a recovery owes the key's fill.
#[test]
fn a_key_that_the_recovery_lost_is_excused_by_no_invalidation_that_only_the_pattern_states() {
    let cycle = Cycle::of(10);
    let given = leaving(Stage::WalkDone);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (mut doubled, armed) = (Doubled::new(), (1, &given, false));
    let (_, sent) = run(&cycle, (&mut rig, &mut doubled), armed, |client| {
        client.fill(&given);
        client.captured("walk-done");
        assert_eq!(mutate(client, None).0, 0);
        client.kill.store(true, Ordering::Release);
        rows(client).len()
    });
    let next = cycle.acts.acts()[sent];
    assert_eq!(of(&next), (Op::Invalidate, 9, 1), "behind {sent} rows");
    let stands = cycle.record(1).unwrap();
    assert_eq!((stands.acked, stands.owed), (sent as u64, sent as u64));
    assert_eq!(passing(&stands).removal, None);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (plain, exercise) = (Given::default(), &cycle.exercise);
    let behind = (2, &plain, false);
    let (second, ()) = run(&cycle, (&mut rig, &mut doubled), behind, |client| {
        reuse(client);
        assert_eq!(judged(exercise).0, passes(), "no key is lost");
        let (exit, result, report) = check_with(exercise, Some(next.key), 2);
        assert_eq!((exit, &result["ok"]), (0, &json!(false)), "{report}");
        assert_eq!(result["reason_code"], "check:missed-fill");
        assert_eq!(report["missed_failing"], 1);
    });
    stops_clean(&second);
}

/// The acts of the case's pattern behind its first fills, as `mutate` sends them at an instant that leaves the lane
/// free. Keys 1, 3, 4 and 5 are filled again. Key 7 is the first one that is invalidated for good, behind the first
/// refill, so its invalidation ends them.
const MUTATION: [(Op, u64, u64); 9] = [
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

#[test]
fn a_mutation_beside_a_free_lane_takes_a_row_for_each_act_and_its_recovery_serves_what_it_left() {
    for stage in [Stage::WalkDone, Stage::UnitsVerified] {
        let word = stage.word();
        let (cycle, given) = (Cycle::new(), leaving(stage));
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let armed = (1, &given, false);
        let (_, (mutated, sent)) = run(&cycle, (&mut rig, &mut doubled), armed, |client| {
            client.fill(&given);
            client.captured(word);
            let mutated = mutate(client, None);
            let sent = rows(client);
            assert_eq!(
                mutate(client, None).0,
                2,
                "the pattern's last first fill is sent"
            );
            client.kill.store(true, Ordering::Release);
            (mutated.0, sent)
        });
        assert_eq!(mutated, 0, "{word}");
        let fills = (0..KEYS).map(|key| (Op::Fill, key, 1));
        assert_eq!(sent, fills.chain(MUTATION).collect::<Vec<_>>(), "{word}");
        let stands = cycle.record(1).unwrap();
        let acts = sent.len() as u64;
        assert_eq!((stands.acked, stands.owed), (acts, acts), "{word}");
        let pass = passing(&stands);
        assert_eq!((pass.stage, pass.removal), (Some(stage), None), "{word}");
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        let behind = (2, &given, false);
        let (second, ()) = run(&cycle, (&mut rig, &mut doubled), behind, |client| {
            assert_eq!(exits(client), [2; 3], "{word}: a later start arms no hold");
            let exercise = client.exercise;
            let unread =
                "no reuse ran behind start 1, which was armed at an instant of the capture pass";
            assert_eq!(judged(exercise).0, Err(unread.to_owned()), "{word}");
            reuse(client);
            assert_eq!(judged(exercise).0, passes(), "{word}");
            // A hit with other bytes, and one that an invalidation of the ledger covers, stand ahead of a checkpoint
            // that is another one.
            loads(exercise, another(pass.ahead.unwrap()));
            assert_eq!(judged(exercise).0, fails("check:checkpoint"), "{word}");
            for standing in [Standing::Other, Standing::Covered] {
                let (exit, out) = check_reading((exercise, client.acts), standing, || {});
                let result = tagged(&out, "RESULT").expect("a RESULT line");
                let code = result["reason_code"].as_str();
                assert_eq!((exit, code), (0, standing.code()), "{word}");
            }
            let kept = client.reads_whole(&mut client.remote());
            let gone = sent.iter().filter(|(op, ..)| *op == Op::Invalidate).count();
            let again = MUTATION.iter().filter(|(op, ..)| *op == Op::Fill).count();
            assert_eq!(kept, KEYS as usize - gone + again, "{word}");
        });
        stops_clean(&second);
    }
}

/// The last row releases a Publish over a record file of another mode, whose write ends unsent.
#[test]
fn a_settled_cycle_releases_its_hold_and_the_invalidation_sent_again_takes_its_row() {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::pass::held::a_settled_cycle_releases_its_hold_and_the_invalidation_sent_again_takes_its_row";
    crate::exact_child::run(id, CHILD, || {
        use std::os::unix::fs::PermissionsExt;
        for (stage, mutates, commits) in [
            (Stage::PublishSubmitted, true, true),
            (Stage::WalkDone, false, true),
            (Stage::PublishCommitted, false, true),
            (Stage::PublishSubmitted, true, false),
        ] {
            let row = (stage.word(), commits);
            let given = Given {
                leaves: mutates,
                ..given(stage)
            };
            let cycle = Cycle::new();
            let shard = (cycle.setup.state.join(crate::soak::STORE_DIR)).join("shard-1");
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let mut doubled = Doubled::new();
            let armed = (1, &given, stage.on_lane());
            let (first, (ledgers, sent)) = run(&cycle, (&mut rig, &mut doubled), armed, |client| {
                client.fill(&given);
                assert_eq!(settle(client).0, 1, "{row:?}: no hold stands yet");
                client.captured(stage.word());
                if mutates {
                    assert_eq!(mutate(client, None).0, 0, "{row:?}");
                }
                let ahead = client.ledger();
                let mode = |mode: u32| std::fs::Permissions::from_mode(mode);
                std::fs::set_permissions(&shard, mode(if commits { 0o600 } else { 0o640 }))
                    .unwrap();
                let (settled, sent) = settle(client);
                assert_eq!(settled, i32::from(!commits), "{row:?}");
                std::fs::set_permissions(&shard, mode(0o600)).unwrap();
                let behind = client.ledger();
                assert_eq!(settle(client).0, 1, "{row:?}: the hold is over");
                ([ahead, behind], sent)
            });
            stops_clean(&first);
            let stands = cycle.record(1).unwrap();
            let (pass, [ahead, behind]) = (passing(&stands), ledgers);
            assert_eq!(pass.stage, Some(Stage::Idle), "{row:?}");
            assert_eq!(pass.published.is_some(), commits, "{row:?}");
            assert_eq!(stored(&cycle), pass.published.or(pass.ahead), "{row:?}");
            assert_eq!(pass.removal.is_some(), mutates, "{row:?}");
            assert_eq!(unanswered(Some(&stands), &ahead), pass.removal, "{row:?}");
            let settled = if commits { None } else { pass.removal };
            assert_eq!(unanswered(Some(&stands), &behind), settled, "{row:?}");
            let again = pass.removal.filter(|_| commits);
            let again =
                again.map(|gone| ((Op::Invalidate, gone.key, gone.version), Replied::Acked));
            assert_eq!(
                sent,
                Vec::from_iter(again),
                "{row:?}: the owner's own replies"
            );
            let sent = usize::from(mutates && commits);
            assert_eq!(behind.lines.len(), ahead.lines.len() + sent, "{row:?}");
            if !commits {
                continue;
            }
            cycle.ended(1);
            let fresh = shape().arena(TestPlatform::heap(4096));
            let mut rig = rebooted(&rig, &fresh);
            let (plain, removal) = (Given::default(), pass.removal);
            let next = (2, &plain, false);
            let (second, answers) = run(&cycle, (&mut rig, &mut doubled), next, |client| {
                let gone = removal.map(|gone| client.get(&mut client.remote(), gone.key));
                assert_eq!(exits(client), [2; 3], "{row:?}: a start with no instant");
                (gone, judged(client.exercise).0)
            });
            stops_clean(&second);
            assert_eq!(
                answers,
                (removal.map(|_| Replied::Miss), passes()),
                "{row:?}"
            );
            assert_eq!(loaded(&cycle, 2), pass.published, "{row:?}");
        }
    });
}

/// An inline lane holds no Publish, so the ordered pass passes its instant by. A hold's record that then stands ahead of
/// an order, or that names another word behind it, is none that the order led to.
#[test]
fn a_capture_whose_pass_passes_its_instant_by_ends_at_its_limit_with_no_line() {
    let (cycle, given) = (Cycle::new(), leaving(Stage::PublishSubmitted));
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let armed = (1, &given, false);
    let (tenured, answer) = run(&cycle, (&mut rig, &mut Doubled::new()), armed, |client| {
        client.fill(&given);
        assert_eq!(exits(client), [1; 3], "no hold stands");
        assert_eq!(rows(client).len(), KEYS as usize - 1, "no act is sent");
        client.asks_until("the order's effect", |pass| pass.published.is_some())
    });
    stops_clean(&tenured);
    let hold = |stage: Stage| {
        let mut hold = answer.clone();
        (hold.instant, hold.ask) = (stage.word().to_owned(), None);
        hold.pass = Some(Passing {
            stage: Some(stage),
            published: None,
            ..passing(&answer)
        });
        hold
    };
    let mut exercise = cycle.exercise.clone();
    exercise.base.limit_s = 2;
    let stands = |record: &Record| {
        let name = record_name("instant", 1);
        state::publish(cycle.dir(), &name, line(record).as_bytes()).unwrap();
    };
    for (what, ahead, behind) in [
        ("a hold ahead", hold(Stage::PublishSubmitted), None),
        (
            "another word",
            answer.clone(),
            Some(hold(Stage::UnitsVerified)),
        ),
    ] {
        stands(&ahead);
        let mut pause = |pace| {
            behind.iter().for_each(&stands);
            std::thread::sleep(pace);
        };
        let (timing, mut out): (Timing<'_>, _) = ((&mut clock_us, &mut pause), Vec::new());
        let exit = capturing(&exercise, own_euid(), timing, &mut out);
        assert_eq!((exit, out), (1, Vec::new()), "{what}");
    }
}

/// The owner compares the launch that an order names with its own, so a command that took none from the open record
/// would order nothing.
#[test]
fn an_order_of_a_command_names_the_launch_that_the_start_s_open_record_states() {
    let mut cycle = Cycle::new();
    cycle.exercise.base.launch = Some(Launch {
        id: "5e".repeat(16),
        state: (1, 2),
    });
    let given = given(Stage::WalkDone);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let armed = (1, &given, false);
    let (tenured, ()) = run(&cycle, (&mut rig, &mut Doubled::new()), armed, |client| {
        // A command reads no launch from its own words.
        let mut exercise = client.exercise.clone();
        exercise.base.launch = None;
        let client = Client {
            exercise: &exercise,
            ..*client
        };
        client.fill(&given);
        client.captured("walk-done");
        let dir = &client.exercise.base.state;
        let [open, ask] = ["open", "ask"].map(|kind| dir.join(record_name(kind, 1)));
        let text = std::fs::read_to_string(&open).unwrap();
        let mut other: Value = serde_json::from_str(text.trim_end()).unwrap();
        other["session"] = (other["session"].as_u64().unwrap() + 2).into();
        other["launch"] = "b2".repeat(16).into();
        let asked = std::fs::read(&ask).unwrap();
        // Between the command's two reads of the open record, another start's takes its name, or the name falls.
        for taken in [Some(format!("{other}\n")), None] {
            let (name, falls) = (open.clone(), taken.is_none());
            let hook = move |_: &str| match &taken {
                Some(other) => std::fs::write(&name, other).unwrap(),
                None => std::fs::remove_file(&name).unwrap(),
            };
            LISTED.set(Some(Box::new(hook)));
            let settled = settle(&client);
            LISTED.set(None);
            std::fs::write(&open, &text).unwrap();
            assert_eq!(settled, (2, Vec::new()), "the name falls: {falls}");
            assert_eq!(std::fs::read(&ask).unwrap(), asked, "no order is given");
        }
        assert_eq!(settle(&client).0, 0);
    });
    stops_clean(&tenured);
}

#[test]
fn a_mutation_needs_the_rows_of_a_fill_that_left_it_an_instant_it_knows_and_both_fates() {
    let cycle = Cycle::new();
    let (acts, session) = (&cycle.acts, 5);
    let ledger = |acts: &Acts, sent: usize, session: u64| Ledger {
        header: cycle.exercise.header(),
        lines: (0..)
            .zip(acts.steps().take(sent))
            .map(|(seq, Act { op, key, version })| Line {
                seq,
                op,
                key,
                version,
                session,
            })
            .collect(),
    };
    let left = KEYS as usize - 1;
    let sends = |acts: &Acts, sent: usize, by: u64, stage: Stage| {
        let sent = mutation(acts, (&ledger(acts, sent, by), session), stage)?;
        Ok::<_, String>(sent.iter().map(of).collect::<Vec<_>>())
    };
    let first = (Op::Fill, KEYS - 1, 1);
    let whole: Vec<_> = [first].into_iter().chain(MUTATION).collect();
    for stage in [Stage::WalkDone, Stage::UnitsVerified] {
        assert_eq!(sends(acts, left, session, stage), Ok(whole.clone()));
    }
    let held = Stage::PublishSubmitted;
    assert_eq!(sends(acts, left, session, held), Ok(whole[..2].to_vec()));
    let refused = |ledger: &Ledger, what: &str| {
        let why = mutation(acts, (ledger, session), held).unwrap_err();
        assert!(
            why.contains("KESTRIKE_CELL_LEAVE=mutation"),
            "{what}: {why}"
        );
    };
    for (sent, by) in [
        (left - 1, session),
        (left + 1, session),
        (left, session + 1),
    ] {
        refused(&ledger(acts, sent, by), &format!("{sent} rows by {by}"));
    }
    // One row ahead of the last, of as many as a fill leaves.
    type Wrong = fn(&mut Line);
    let wrong: [(&str, Wrong); 3] = [
        ("key", |row| row.key += 1),
        ("version", |row| row.version += 1),
        ("session", |row| row.session += 1),
    ];
    for (what, wrong) in wrong {
        let mut ledger = ledger(acts, left, session);
        wrong(&mut ledger.lines[2]);
        refused(&ledger, what);
    }
    for stage in [Stage::UnitWritten, Stage::PublishCommitted] {
        let why = sends(acts, left, session, stage).unwrap_err();
        assert!(why.ends_with(stage.word()), "{why}");
    }
    // The first keys of a pattern of these fates, and what follows the fill of its last key.
    let (gone, again) = (Fate::Invalidated, Fate::Twice);
    let (out, back) = (|key| (Op::Invalidate, key, 1), |key| (Op::Fill, key, 2));
    let rows = [
        ([gone, again, again], Some(vec![out(0), out(1), back(1)])),
        ([again, gone, again], Some(vec![out(0), back(0), out(1)])),
        ([gone, gone, Fate::Once], None),
        ([again, again, Fate::Once], None),
    ];
    for (fates, behind) in rows {
        let mut acts = acts.clone();
        acts.keys = fates.len() as u64;
        let fated = |acts: &Acts| (0..).zip(fates).all(|(key, fate)| acts.fate(key) == fate);
        acts.seed = (0..10_000)
            .find(|seed| {
                acts.seed = *seed;
                fated(&acts)
            })
            .expect("a seed of those fates");
        let sent = sends(&acts, fates.len() - 1, session, Stage::WalkDone);
        let whole = behind.map(|behind| {
            let fill = (Op::Fill, fates.len() as u64 - 1, 1);
            [vec![fill], behind].concat()
        });
        assert_eq!(sent.ok(), whole, "{fates:?}");
    }
}

/// A record that states a taken invalidation names the key itself, and a pass's hold rules out no act behind it.
#[test]
fn a_check_reads_the_unanswered_invalidation_from_the_record_and_no_idle_owner_from_a_held_pass() {
    let cycle = Cycle::new();
    let steps = cycle.acts.acts();
    let line = |(seq, act): (usize, &Act)| Line {
        seq: seq as u64,
        op: act.op,
        key: act.key,
        version: act.version,
        session: SESSION,
    };
    let ledger = |sent: usize| Ledger {
        header: cycle.exercise.header(),
        lines: steps[..sent].iter().enumerate().map(line).collect(),
    };
    let sent = KEYS as usize;
    let stated = |removal: Option<Removal>, pass: bool, ask: Option<u64>| {
        let mut record = held_record(Stage::WalkDone.word(), (0, 0), &[]);
        (record.acked, record.owed, record.ask) = (KEYS, KEYS, ask);
        record.in_flight = None;
        record.pass = pass.then(|| Passing {
            stage: Some(Stage::WalkDone),
            unit: None,
            ahead: Some(named(1, SESSION, 1, 2)),
            published: None,
            removal,
        });
        [Interrupted {
            ordinal: 1,
            session: Some(SESSION),
            armed: None,
            record: Some(record),
            settled: None,
        }]
    };
    let flight = |sent: usize, start: &[Interrupted]| {
        in_flight(&cycle.acts, &ledger(sent), start).map(|flight| flight.map(|(_, key)| key))
    };
    let gone = steps[sent];
    assert_eq!(
        flight(sent, &stated(None, false, None)),
        Ok(None),
        "a parked owner"
    );
    assert_eq!(
        flight(sent, &stated(None, true, None)),
        Ok(None),
        "the owner of a held pass took none"
    );
    // Key 6 is no act that the pattern sends next.
    let other = Some(Removal {
        key: 6,
        version: 1,
        persisted: false,
    });
    assert_eq!(flight(sent, &stated(other, true, Some(1))), Ok(Some(6)));
    let own = Some(Removal {
        key: gone.key,
        version: gone.version,
        persisted: true,
    });
    assert_eq!(
        flight(sent + 2, &stated(own, true, Some(1))),
        Ok(None),
        "it has a row"
    );
}

#[test]
fn the_form_s_word_of_settle_is_held_or_published_and_held_reads_no_other_variable() {
    let var = |word: Option<&'static str>| {
        move |name: &str| {
            assert_eq!(name, format!("KESTRIKE_CELL_{SETTLE}"));
            word.map(std::ffi::OsString::from)
        }
    };
    assert_eq!(settle_command(&var(Some("held"))), 0);
    assert_eq!(Form::read(&var(Some("published"))), Ok(Form::Published));
    // The form `published` goes on to the cycle's own variables, of which none is set here.
    let alone = |name: &str| {
        let form = name == format!("KESTRIKE_CELL_{SETTLE}");
        form.then(|| std::ffi::OsString::from("published"))
    };
    assert_eq!(settle_command(&alone), 2);
    let refused = "KESTRIKE_CELL_SETTLE: it admits held or published";
    for word in ["", "settled", "Held"] {
        assert_eq!(
            Form::read(&var(Some(word))),
            Err(refused.to_owned()),
            "{word:?}"
        );
    }
    assert!(Form::read(&var(None)).is_err());
}
