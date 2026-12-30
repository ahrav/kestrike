//! The cases of a capture pass that holds at an instant while its owner serves on. The two instants of the Publish
//! run a threaded store lane and recovery helpers on threads, as a cell's owner does; an inline lane holds nothing.

use super::super::super::cell::pattern::Act;
use super::super::commands_tests::{Clocked, asked, remote};
use super::super::instants::ordering;
use super::super::owner::{CAPTURE, WINDOW_US};
use super::super::owner_tests::shard_record;
use super::super::pass::{Loaded, Named, Order, Passing, Removal, Stage};
use super::*;
use crate::storage::ServingClock;

fn given(stage: Stage) -> Given {
    Given {
        instant: Some(Instant::Pass(stage)),
        ..Given::default()
    }
}

/// The paced serving clock, with its last reading kept for the case's own thread.
struct Read(Box<dyn ServingClock>, Arc<AtomicU64>);

impl ServingClock for Read {
    fn now_us(&self) -> Option<u64> {
        let now = self.0.now_us()?;
        self.1.store(now, Ordering::Release);
        Some(now)
    }

    fn clear_suspend(&mut self) {
        self.0.clear_suspend();
    }
}

/// A case's commands on a thread of their own beside the serving owner of start `ordinal`. The end of the commands
/// asks for the owner's clean stop, and a raised `kill` ends its tenure as a kill does.
struct Client<'c> {
    exercise: &'c Exercise,
    acts: &'c Acts,
    ordinal: u64,
    kill: &'c AtomicBool,
    serving_us: &'c AtomicU64,
}

impl Client<'_> {
    fn until(&self, what: &str, fits: impl Fn(&Record) -> bool) -> Record {
        let (base, begun) = (&self.exercise.base, Reading::now());
        loop {
            let record = Record::read(&base.state, base, self.ordinal).unwrap();
            if let Some(record) = record.filter(&fits) {
                return record;
            }
            assert!(begun.elapsed() < SPAN, "no record of {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn ask(&self, order: Option<Order>) -> Record {
        let base = &self.exercise.base;
        let number = ordering(&base.state, base, self.ordinal, order).unwrap();
        self.until("the ask's answer", |record| record.ask == Some(number))
    }

    /// Asks until an answer's member of the pass fits, and returns that answer.
    fn asks_until(&self, what: &str, fits: impl Fn(&Passing) -> bool) -> Record {
        let begun = Reading::now();
        loop {
            let record = self.ask(None);
            if fits(&passing(&record)) {
                return record;
            }
            assert!(begun.elapsed() < SPAN, "no answer of {what}: {record:?}");
        }
    }

    /// Orders the pass and returns the record of its hold, which can replace the answer to the order unread.
    fn hold(&self) -> Record {
        let base = &self.exercise.base;
        ordering(&base.state, base, self.ordinal, Some(Order::Start)).unwrap();
        self.until("the hold", |record| record.ask.is_none())
    }

    fn fill(&self, given: &Given) {
        let (exit, out) = fill(self.exercise, given);
        assert_eq!((exit, out.as_str()), (0, ""), "the fill relays no instant");
    }

    fn remote(&self) -> Clocked {
        remote(&self.exercise.base.state).unwrap()
    }

    fn ledger(&self) -> Ledger {
        let held = Book::open(&self.exercise.base.state, &self.exercise.header()).unwrap();
        held.expect("the cycle's ledger").0
    }

    /// Reads each key whose last ledger row is a fill, and requires the bytes of that row's version.
    fn reads_whole(&self, remote: &mut Clocked) -> usize {
        let keys = filled(&self.ledger());
        for (key, version) in &keys {
            let replied = self.get(remote, *key);
            let Replied::Hit { bytes, .. } = &replied else {
                panic!("key {key} of a serving owner: {replied:?}");
            };
            assert!(self.acts.intact(*key, *version, bytes), "key {key}");
        }
        keys.len()
    }

    fn get(&self, remote: &mut Clocked, key: u64) -> Replied {
        self.sent(remote, (Op::Get, key, 0)).unwrap().replied
    }

    fn sent(&self, remote: &mut Clocked, act: (Op, u64, u64)) -> Result<Reply, String> {
        let (op, key, version) = act;
        remote.call(asked(self.acts, Act { op, key, version }))
    }
}

fn run<T: Send>(
    cycle: &Cycle,
    (rig, doubled): (&mut Sim<'_>, &mut Doubled),
    (ordinal, given, threaded): (u64, &Given, bool),
    commands: impl FnOnce(&Client<'_>) -> T + Send,
) -> (Tenured, T) {
    cycle.started(ordinal, given);
    let (kill, stop) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    killable(rig, Arc::clone(&kill), Arc::clone(&stop));
    let park: Box<dyn FnMut()> = Box::new(|| panic!("a hold of the pass parked its owner"));
    let of = (ordinal, KEYS);
    let watch = Watch::of(cycle.dir(), cycle.base(), of, given.instant, park).unwrap();
    let _watching = watching(watch);
    let (requested, open) = (AtomicBool::new(false), AtomicBool::new(false));
    let serving_us = Arc::new(AtomicU64::new(0));
    let (exercise, acts) = (&cycle.exercise, &cycle.acts);
    let ran = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _requested = Raised(&requested);
            let begun = Reading::now();
            while !open.load(Ordering::Acquire) && begun.elapsed() < SPAN {
                std::thread::sleep(Duration::from_millis(1));
            }
            commands(&Client {
                exercise,
                acts,
                ordinal,
                kill: &kill,
                serving_us: &serving_us,
            })
        });
        let turns = PacedTicks::default();
        let run = Run {
            pattern: counted(acts),
            keys: KEYS,
            stop: Some(&stop),
            requested: Some(&requested),
            stops_at_open: false,
            opened: &|_| open.store(true, Ordering::Release),
            patience_us: if ordinal == 1 { 200_000 } else { 10_000_000 },
            serving_clock: &|| Box::new(Read(Paced::open(), Arc::clone(&serving_us))),
            ticks_ns: &|| turns.read(),
            threaded,
            ..Run::of(ordinal)
        };
        let tenured = tenured_by(rig, doubled, &cycle.setup, run);
        open.store(true, Ordering::Release);
        (tenured, client.join().unwrap())
    });
    unhooked();
    ran
}

fn passing(record: &Record) -> Passing {
    record
        .pass
        .expect("the record of a tenure armed at an instant of the pass")
}

fn loaded(cycle: &Cycle, ordinal: u64) -> Option<Named> {
    let record: Option<Loaded> =
        recorded(cycle.dir(), Loaded::KIND, ordinal, cycle.base()).unwrap();
    record
        .expect("the record beside an accepted open")
        .checkpoint
}

fn stored(cycle: &Cycle) -> Option<Named> {
    shard_record(&cycle.setup).checkpoint.map(Named::from)
}

#[test]
fn a_pass_holds_at_each_of_its_five_instants_while_reads_are_served_and_the_next_start_loads_what_the_record_names()
 {
    assert_eq!(
        CAPTURE.fast_unit_ns, CAPTURE.paced_unit_ns,
        "`unit-written` stands behind a read-back with no later run written, as a pass of one unit interval leaves it"
    );
    for stage in Stage::HELD {
        let word = stage.word();
        let (cycle, given) = (Cycle::new(), given(stage));
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let armed = (1, &given, stage.on_lane());
        let (first, (idle, held, still, read)) =
            run(&cycle, (&mut rig, &mut doubled), armed, |client| {
                client.fill(&given);
                let mut remote = client.remote();
                let idle = client.ask(None);
                let held = client.hold();
                let read = client.reads_whole(&mut remote) + client.reads_whole(&mut remote);
                let still = client.ask(None);
                client.kill.store(true, Ordering::Release);
                (idle, held, still, read)
            });
        assert_eq!(first.open, Opened::Cold, "{first:?}");
        assert!(read > 0, "{word}: a read is served beside the hold");
        let ahead = passing(&idle).ahead;
        assert_eq!((held.instant.as_str(), held.ask), (word, None));
        let expected = Passing {
            stage: Some(stage),
            unit: (stage == Stage::UnitWritten).then_some(1),
            ahead,
            published: passing(&held).published,
            removal: None,
        };
        assert_eq!(passing(&held), expected, "{word}");
        assert_eq!(
            passing(&still),
            expected,
            "{word}: the pass made no transition over the turns that served {read} reads"
        );
        let committed = stage == Stage::PublishCommitted;
        assert_eq!(expected.published.is_some(), committed, "{word}");
        let named = expected.published.or(ahead);
        assert!(named.is_some() && (!committed || named != ahead), "{word}");
        assert_eq!(stored(&cycle), named, "{word}: the store's checkpoint");
        assert_eq!(loaded(&cycle, 1), None, "{word}: a fresh open loads none");
        // A command orders this hold, so its record binds to no count of acknowledged acts.
        let mut early = held.clone();
        (early.acked, early.owed) = (1, 1);
        let name = record_name("instant", 1);
        state::publish(cycle.dir(), &name, line(&early).as_bytes()).unwrap();
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        let behind = (2, &given, false);
        let (second, (record, kept, reused, checked)) =
            run(&cycle, (&mut rig, &mut doubled), behind, |client| {
                let kept = client.reads_whole(&mut client.remote());
                let record = client.ask(Some(Order::Start));
                let exercise = client.exercise;
                let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
                (record, kept, reused, check(exercise))
            });
        assert_eq!(second.open, Opened::Warm, "{word}: {second:?}");
        assert_eq!(
            loaded(&cycle, 2),
            named,
            "{word}: the checkpoint that loaded"
        );
        assert_eq!(2 * kept, read, "{word}: every owed fill is a hit");
        assert_eq!(
            record.pass, None,
            "{word}: a start behind an earlier one arms no hold"
        );
        assert_eq!((reused, checked), (0, (1, String::new())), "{word}");
        let report = cycle.report(2);
        let why = report["no_result"].as_str().unwrap_or_default();
        let rule = format!("start 1 was armed with {word}, an instant of the capture pass");
        assert!(why.starts_with(&rule), "{report}");
    }
}

#[test]
fn behind_the_first_publish_an_armed_tenure_starts_no_pass_until_an_order_and_an_unarmed_one_goes_on()
 {
    let ran = |given: Given| {
        let cycle = Cycle::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let tenure = (1, &given, false);
        let (tenured, stated) = run(&cycle, (&mut rig, &mut doubled), tenure, |client| {
            client.fill(&given);
            let records: Vec<Record> = (0..20).map(|_| client.ask(None)).collect();
            records.iter().map(|record| record.pass).collect::<Vec<_>>()
        });
        assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
        (stated, stored(&cycle).expect("a named checkpoint"))
    };
    let (stated, armed) = ran(given(Stage::WalkDone));
    let idle = Passing {
        stage: Some(Stage::Idle),
        unit: None,
        ahead: Some(armed),
        published: None,
        removal: None,
    };
    assert_eq!(stated, vec![Some(idle); 20]);
    let (stated, unarmed) = ran(Given::default());
    assert_eq!(stated, vec![None; 20]);
    assert!(
        armed.capture < unarmed.capture,
        "the same tenure with no instant captures again: {armed:?} {unarmed:?}"
    );
}

#[test]
fn a_released_pass_publishes_and_no_later_pass_starts_and_an_inline_lane_holds_no_publish() {
    let rows = [
        (Stage::WalkDone, false, true),
        (Stage::UnitsVerified, false, true),
        (Stage::PublishSubmitted, true, true),
        (Stage::PublishCommitted, true, true),
        (Stage::PublishSubmitted, false, false),
    ];
    for (stage, threaded, holds) in rows {
        let row = (stage.word(), threaded);
        let (cycle, given) = (Cycle::new(), given(stage));
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let armed = (1, &given, threaded);
        let (tenured, (named, behind)) = run(&cycle, (&mut rig, &mut doubled), armed, |client| {
            client.fill(&given);
            let mut remote = client.remote();
            if holds {
                client.hold();
                client.ask(Some(Order::Release));
            } else {
                client.ask(Some(Order::Start));
            }
            let ended = client.asks_until("the pass's end", |pass| {
                pass.stage == Some(Stage::Idle) && pass.published.is_some()
            });
            let ended = passing(&ended);
            let (key, version) = filled(&client.ledger())[0];
            let refilled = client.sent(&mut remote, (Op::Fill, key, version)).unwrap();
            assert_eq!(refilled.replied, Replied::Acked, "{row:?}");
            client.ask(Some(Order::Start));
            let behind: Vec<_> = (0..20).map(|_| passing(&client.ask(None))).collect();
            assert_eq!(behind, vec![ended; 20], "{row:?}: a tenure takes one order");
            assert!(client.reads_whole(&mut remote) > 0);
            (ended.published, ended.ahead)
        });
        assert_eq!(tenured.stopped, Stopped::Clean, "{row:?}: {tenured:?}");
        assert!(named != behind, "{row:?}");
        assert_eq!(stored(&cycle), named, "{row:?}");
    }
}

#[test]
fn an_order_over_an_unchanged_journal_stands_until_an_act_and_a_release_ahead_of_the_hold_ends_nothing()
 {
    let (cycle, given) = (Cycle::new(), given(Stage::WalkDone));
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let armed = (1, &given, false);
    let (tenured, (idle, held)) = run(&cycle, (&mut rig, &mut Doubled::new()), armed, |client| {
        client.ask(Some(Order::Start));
        client.ask(Some(Order::Release));
        let idle: Vec<_> = (0..20).map(|_| passing(&client.ask(None)).stage).collect();
        let Act { op, key, version } = client.acts.steps().next().unwrap();
        let filled = client.sent(&mut client.remote(), (op, key, version));
        assert_eq!(filled.unwrap().replied, Replied::Acked);
        let held = client.until("the hold", |record| record.ask.is_none());
        (idle, passing(&held).stage)
    });
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert_eq!(idle, vec![Some(Stage::Idle); 20]);
    assert_eq!(held, Some(Stage::WalkDone));
}

/// A record file of another mode is no record of the store, so the write to it ends unsent.
#[test]
fn a_publish_whose_store_write_failed_names_no_checkpoint_and_no_pass_follows_it() {
    use std::os::unix::fs::PermissionsExt;
    let (cycle, given) = (Cycle::new(), given(Stage::PublishSubmitted));
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let armed = (1, &given, true);
    let moded = |mode: u32| {
        let entries = std::fs::read_dir(cycle.setup.state.join(crate::soak::STORE_DIR)).unwrap();
        let shard = (entries.map(|entry| entry.unwrap()))
            .find(|entry| entry.file_name().to_str().unwrap().starts_with("shard-"))
            .expect("the shard record's file");
        std::fs::set_permissions(shard.path(), std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let (tenured, (ended, behind)) =
        run(&cycle, (&mut rig, &mut Doubled::new()), armed, |client| {
            client.fill(&given);
            client.hold();
            moded(0o640);
            client.ask(Some(Order::Release));
            let idle = |pass: &Passing| pass.stage == Some(Stage::Idle);
            let ended = passing(&client.asks_until("the pass's end", idle));
            moded(0o600);
            client.ask(Some(Order::Start));
            let behind: Vec<_> = (0..20).map(|_| passing(&client.ask(None))).collect();
            (ended, behind)
        });
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert_eq!(ended.published, None);
    assert_eq!(behind, vec![ended; 20]);
    assert_eq!(stored(&cycle), ended.ahead);
}

#[test]
fn a_clean_stop_ends_a_hold_of_the_lane_and_leaves_its_publish_unwritten() {
    let (cycle, given) = (Cycle::new(), given(Stage::PublishSubmitted));
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (tenured, held) = run(
        &cycle,
        (&mut rig, &mut doubled),
        (1, &given, true),
        |client| {
            client.fill(&given);
            passing(&client.hold())
        },
    );
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert!(held.ahead.is_some());
    assert_eq!(stored(&cycle), held.ahead);
}

#[test]
fn an_owner_whose_lane_is_held_past_one_serving_window_serves_each_read_and_publishes_behind_the_release()
 {
    let (cycle, given) = (Cycle::new(), given(Stage::PublishSubmitted));
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (tenured, (spanned, still, published)) = run(
        &cycle,
        (&mut rig, &mut doubled),
        (1, &given, true),
        |client| {
            client.fill(&given);
            let mut remote = client.remote();
            client.hold();
            let from = client.serving_us.load(Ordering::Acquire);
            let spanned = || client.serving_us.load(Ordering::Acquire) - from;
            while spanned() <= WINDOW_US + WINDOW_US / 20 {
                client.reads_whole(&mut remote);
            }
            let (spanned, still) = (spanned(), passing(&client.ask(None)).stage);
            client.ask(Some(Order::Release));
            let published = client.asks_until("the Publish", |pass| pass.published.is_some());
            let published = passing(&published).published;
            client.reads_whole(&mut remote);
            (spanned, still, published)
        },
    );
    assert!(spanned > WINDOW_US && spanned < 2 * WINDOW_US, "{spanned}");
    assert_eq!(still, Some(Stage::PublishSubmitted));
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert_eq!(stored(&cycle), published);
}

#[test]
fn a_fill_that_leaves_the_mutation_lets_a_fill_and_an_unanswered_invalidation_land_at_a_held_publish()
 {
    use super::super::ops::{PLANT, Plant};
    let given = Given {
        leaves: true,
        ..given(Stage::PublishSubmitted)
    };
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let steps: Vec<Act> = cycle.acts.steps().collect();
    let sent = steps
        .iter()
        .position(|act| (act.op, act.key) == (Op::Fill, KEYS - 1))
        .unwrap();
    let (last, gone) = (steps[sent], steps[sent + 1]);
    assert_eq!((sent as u64, gone.op), (KEYS - 1, Op::Invalidate));
    PLANT.with(|plant| {
        *plant.borrow_mut() = Plant {
            wait_us: Some(2_000_000),
            ..Plant::default()
        }
    });
    let armed = (1, &given, true);
    let (first, (rows, flying)) = run(&cycle, (&mut rig, &mut doubled), armed, |client| {
        client.fill(&given);
        let rows: Vec<_> = (client.ledger().lines.iter())
            .map(|line| (line.op, line.key, line.version))
            .collect();
        client.hold();
        let mut remote = client.remote();
        let landed = client
            .sent(&mut remote, (last.op, last.key, last.version))
            .unwrap();
        assert_eq!(landed.replied, Replied::Acked, "a fill lands at the hold");
        let flying = std::thread::scope(|threads| {
            let ends = threads.spawn(|| {
                let reply = client.sent(&mut remote, (gone.op, gone.key, gone.version));
                reply.map(|reply| reply.replied)
            });
            let flying = client.asks_until("the invalidation the owner took", |pass| {
                pass.removal.is_some_and(|removal| removal.persisted)
            });
            let ended = ends.join().unwrap();
            assert_eq!(
                ended,
                Ok(Replied::Error),
                "the lane writes no page while it holds"
            );
            [flying, client.ask(None)]
        });
        client.kill.store(true, Ordering::Release);
        (rows, flying)
    });
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    let expected: Vec<_> = (steps[..sent].iter())
        .map(|act| (act.op, act.key, act.version))
        .collect();
    assert_eq!(
        rows, expected,
        "the fill of the last key and every act behind it stay unsent"
    );
    let [inside, behind] = flying;
    let flight = inside.in_flight.clone().expect("the wire's flight");
    assert_eq!(
        (flight.op.as_str(), flight.key, flight.version),
        (Op::Invalidate.word(), gone.key, gone.version)
    );
    assert_eq!(behind.in_flight, None, "the wire's wait has passed");
    let removal = Removal {
        key: gone.key,
        version: gone.version,
        persisted: true,
    };
    for record in [&inside, &behind] {
        let stated = (passing(record).stage, passing(record).removal);
        let expected = (Some(Stage::PublishSubmitted), Some(removal));
        assert_eq!(stated, expected, "{record:?}");
    }
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let plain = Given::default();
    let next = (2, &plain, false);
    let (_, answers) = run(&cycle, (&mut rig, &mut doubled), next, |client| {
        let mut remote = client.remote();
        [last.key, gone.key].map(|key| client.get(&mut remote, key))
    });
    assert_eq!(loaded(&cycle, 2), passing(&behind).ahead);
    let Replied::Hit { bytes, .. } = &answers[0] else {
        panic!("the owed fill of key {}: {:?}", last.key, answers[0]);
    };
    assert!(cycle.acts.intact(last.key, last.version, bytes));
    assert_eq!(
        answers[1],
        Replied::Miss,
        "a removal inside the persisted prefix"
    );
}

#[test]
fn a_hold_of_the_pass_reads_only_with_the_pass_at_its_word_and_a_write_s_hold_states_no_pass() {
    let named = |capture: u32| {
        Some(Named {
            slot: capture,
            session: SESSION,
            capture,
            units: 2,
        })
    };
    let stated = |stage: Stage| Passing {
        stage: Some(stage),
        unit: (stage == Stage::UnitWritten).then_some(1),
        ahead: named(1),
        published: named(2).filter(|_| stage == Stage::PublishCommitted),
        removal: None,
    };
    let cycle = Cycle::new();
    let read = |record: &Record| {
        let name = record_name("instant", 1);
        state::publish(cycle.dir(), &name, line(record).as_bytes()).unwrap();
        Record::read(cycle.dir(), cycle.base(), 1)
    };
    let refused = |record: Record, what: &str| {
        let refusal = read(&record).expect_err(what);
        assert_eq!(
            refusal, "cell-instant.1 states a hold that no hold writes",
            "{what}"
        );
    };
    for stage in Stage::HELD {
        let hold = |pass: Option<Passing>| {
            let mut record = held_record(stage.word(), (0, 0), &[]);
            record.pass = pass;
            record
        };
        let whole = hold(Some(stated(stage)));
        assert_eq!(read(&whole), Ok(Some(whole.clone())), "{stage:?}");
        refused(hold(None), "no pass");
        for other in Stage::HELD.into_iter().filter(|other| *other != stage) {
            refused(hold(Some(stated(other))), "the pass at another instant");
        }
        let pass = stated(stage);
        let changes = [
            Passing {
                stage: Some(Stage::Idle),
                ..pass
            },
            Passing {
                stage: None,
                ..pass
            },
            Passing {
                ahead: None,
                ..pass
            },
            Passing {
                unit: Some(0),
                ..pass
            },
            Passing {
                published: pass.ahead,
                ..pass
            },
        ];
        for change in changes {
            refused(hold(Some(change)), &format!("{change:?}"));
        }
        let mut ranged = whole;
        ranged.ranges = vec![[4096, 8192]];
        refused(ranged, "a range");
    }
    let mut parked = held_record(Instant::PayloadWrite.word(), (1, 0), &[]);
    assert!(!line(&parked).contains("pass\""), "no member of a pass");
    assert_eq!(read(&parked), Ok(Some(parked.clone())));
    parked.pass = Some(stated(Stage::WalkDone));
    refused(parked, "a parked owner's pass");
}
