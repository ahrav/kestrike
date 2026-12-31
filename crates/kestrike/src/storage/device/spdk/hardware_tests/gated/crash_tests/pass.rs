//! The cases of a capture pass that holds at an instant while its owner serves on. The two instants of the Publish
//! run a threaded store lane and recovery helpers on threads, as a cell's owner does; an inline lane holds nothing.

use super::super::super::cell::pattern::Act;
use super::super::commands::ended_clean;
use super::super::commands_tests::{Clocked, asked, remote};
use super::super::instants::{ASKED, ordering};
use super::super::owner::{BRINGING, CAPTURE, WINDOW_US};
use super::super::owner_tests::{shard_read, shard_record, tenured_by};
use super::super::pass::{Loaded, Named, Order, Passing, Removal, Stage};
use super::super::pass_commands::capturing;
use super::*;
use crate::storage::ServingClock;

mod held;

/// The deadline of a case that holds a lane's thread, in a child of its own: a lane that nothing wakes blocks its
/// owner's join, and no watchdog of the tenure ends that.
const CHILD: Duration = Duration::from_secs(240);

fn named(slot: u32, session: u64, capture: u32, units: u32) -> Named {
    Named {
        slot,
        session,
        capture,
        units,
    }
}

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
/// asks for the owner's clean stop. A raised `kill` ends its tenure as a kill does: the owner runs that turn to its
/// end, with the pass held in it as before, so what stands is what a kill one turn later leaves.
struct Client<'c> {
    exercise: &'c Exercise,
    acts: &'c Acts,
    ordinal: u64,
    kill: &'c AtomicBool,
    /// Raised, it keeps every device command of the owner until it falls.
    stall: &'c AtomicBool,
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

    /// Runs `capture` until it relayed the hold at `word` and paused three times behind it, with its limit passed from
    /// then on, and returns the record that it relayed, which stands as the owner's.
    fn captured(&self, word: &str) -> Record {
        let (relayed, waits) = (Cell::new(false), Cell::new(0));
        let mut out = Relayed(&relayed, Vec::new());
        let mut clock = || match waits.get() < 3 {
            true => clock_us(),
            false => Some(u64::MAX),
        };
        let mut pause = |pace| {
            waits.set(waits.get() + u32::from(relayed.get()));
            std::thread::sleep(pace);
        };
        let timing: Timing<'_> = (&mut clock, &mut pause);
        let exit = capturing(self.exercise, own_euid(), timing, &mut out);
        assert_eq!(waits.get(), 3, "the command stands until its limit");
        let record = self.until("the hold", |record| record.ask.is_none());
        let lines = format!("\nHELD {}\n\nINSTANT {word}\n", line(&record).trim_end());
        let out = String::from_utf8(out.1).unwrap();
        assert_eq!((exit, out), (0, lines));
        record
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

    /// Reads each key whose last ledger row is a fill, and requires a hit with the bytes of that row's version.
    fn reads_whole(&self, remote: &mut Clocked) -> usize {
        let keys = filled(&self.ledger());
        for (key, version) in &keys {
            hits(self.acts, (*key, *version), &self.get(remote, *key));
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

/// The output of `capture`, which raises its flag with the line `INSTANT`.
struct Relayed<'r>(&'r Cell<bool>, Vec<u8>);

impl std::io::Write for Relayed<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.set(bytes.starts_with(b"\nINSTANT "));
        self.1.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn run<T: Send>(
    cycle: &Cycle,
    (rig, doubled): (&mut Sim<'_>, &mut Doubled),
    (ordinal, given, threaded): (u64, &Given, bool),
    commands: impl FnOnce(&Client<'_>) -> T + Send,
) -> (Tenured, T) {
    cycle.started(ordinal, given);
    let flag = || Arc::new(AtomicBool::new(false));
    let (kill, stop, stall) = (flag(), flag(), flag());
    let stalled = Arc::clone(&stall);
    let mut kept = Vec::new();
    let device: Device = Box::new(move |control| {
        if stalled.load(Ordering::Acquire) {
            for token in control.ready(crate::storage::device::sim::Stage::Execute) {
                control.hold(token);
                kept.push(token);
            }
        } else {
            kept.drain(..).for_each(|token| control.release(token));
        }
    });
    killable(rig, Arc::clone(&kill), Arc::clone(&stop), device);
    let park: Box<dyn FnMut()> = Box::new(|| panic!("a hold of the pass parked its owner"));
    let keys = cycle.exercise.keys;
    let of = (ordinal, keys);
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
                stall: &stall,
                serving_us: &serving_us,
            })
        });
        let turns = PacedTicks::default();
        let run = Run {
            pattern: counted(acts),
            keys,
            stop: Some(&stop),
            requested: Some(&requested),
            stops_at_open: false,
            opened: &|_| open.store(true, Ordering::Release),
            patience_us: if ordinal == 1 { 200_000 } else { 10_000_000 },
            serving_clock: &|| Box::new(Read(Paced::open(), Arc::clone(&serving_us))),
            ticks_ns: &|| turns.read(),
            threaded,
            launch: cycle.base().launch.as_ref().map(|launch| launch.id.clone()),
            ..Run::of(ordinal)
        };
        let tenured = tenured_by(rig, doubled, &cycle.setup, run);
        open.store(true, Ordering::Release);
        (tenured, client.join().unwrap())
    });
    unhooked();
    ran
}

/// Requires a hit under no judged error, at version 0 or `version`, with the bytes of `version`.
fn hits(acts: &Acts, (key, version): (u64, u64), replied: &Replied) {
    let whole = match replied {
        Replied::Hit {
            judged_error: false,
            version: stated,
            bytes,
            ..
        } => [0, version].contains(stated) && acts.intact(key, version, bytes),
        _ => false,
    };
    assert!(whole, "key {key} at {version}: {replied:?}");
}

/// Requires a clean stop of the driver and a tenure that ended whole, its lane's client with it.
fn stops_clean(tenured: &Tenured) {
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert!(ended_clean(tenured), "{tenured:?}");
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

/// States `checkpoint` as the one that start 2 loaded.
fn loads(exercise: &Exercise, checkpoint: Named) {
    let base = &exercise.base;
    let (name, text) = Loaded::of((&base.run, base.cycle, 2), Some(checkpoint));
    state::publish(&base.state, &name, text.as_bytes()).unwrap();
}

fn stored(cycle: &Cycle) -> Option<Named> {
    shard_record(&cycle.setup).checkpoint.map(Named::from)
}

#[test]
fn a_pass_holds_at_each_of_its_five_instants_while_reads_are_served_and_the_next_start_loads_what_the_record_names()
 {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::pass::a_pass_holds_at_each_of_its_five_instants_while_reads_are_served_and_the_next_start_loads_what_the_record_names";
    crate::exact_child::run(id, CHILD, || {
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
                    let held = client.captured(word);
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
            assert_eq!(passing(&still), expected, "{word}: {read} reads later");
            let named = expected.published.or(ahead);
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
            let (second, (record, kept, reused, checked, stale)) =
                run(&cycle, (&mut rig, &mut doubled), behind, |client| {
                    let kept = client.reads_whole(&mut client.remote());
                    let record = client.ask(Some(Order::Start));
                    let exercise = client.exercise;
                    let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
                    loads(exercise, ahead.unwrap());
                    let stale = check(exercise);
                    loads(exercise, named.unwrap());
                    (record, kept, reused, check(exercise), stale)
                });
            assert_eq!(second.open, Opened::Warm, "{word}: {second:?}");
            stops_clean(&second);
            assert_eq!(loaded(&cycle, 2), named, "{word}: what loaded");
            assert_eq!(2 * kept, read, "{word}: every owed fill is a hit");
            assert_eq!(record.pass, None, "{word}: a later start arms none");
            assert_eq!((reused, checked.0), (0, 0), "{word}: {}", checked.1);
            let result = tagged(&checked.1, "RESULT").expect("a RESULT line");
            assert_eq!(result["ok"], true, "{word}: {result}");
            // The checkpoint ahead of the pass is the one to load at each instant but the commit's.
            let stale = tagged(&stale.1, "RESULT").expect("a RESULT line");
            let committed = stage == Stage::PublishCommitted;
            assert_eq!(stale["ok"], !committed, "{word}: {stale}");
            let failed = stale["reason_code"] == "check:checkpoint";
            assert_eq!(failed, committed, "{word}: {stale}");
            let report = cycle.report(2);
            assert_eq!(report["result"], result, "{word}");
            let recovery = json!({
                "word": word,
                "stage": word,
                "named": named,
                "open": "warm",
                "loaded": named,
                "removal": null,
            });
            assert_eq!(report["pass"], recovery, "{word}");
        }
    });
}

/// A second writer of the store names another checkpoint of the first session once the warm start's bring-up runs,
/// so the first view of the serving owner names another one than its load was given.
#[test]
fn the_loaded_record_names_what_the_warm_load_was_given_and_no_later_reading_of_the_store() {
    let cycle = Rc::new(Cycle::new());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (mut doubled, plain) = (Doubled::new(), Given::default());
    let tenure = (1, &plain, false);
    let (tenured, ()) = run(&cycle, (&mut rig, &mut doubled), tenure, |client| {
        client.fill(&plain);
    });
    stops_clean(&tenured);
    let given = stored(&cycle).expect("a named checkpoint");
    let other = named(
        given.slot ^ 1,
        given.session,
        given.capture + 1,
        given.units,
    );
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    cycle.started(2, &plain);
    BRINGING.set(0);
    let wrote = Rc::new(Cell::new(false));
    let (writer, writes) = (Rc::clone(&cycle), Rc::clone(&wrote));
    let second = move || {
        if BRINGING.get() > 0 && !writes.replace(true) {
            let (mut client, _) = crate::soak::gated_client(&writer.setup.lock).unwrap();
            let read = shard_read(&writer.setup);
            let mut next = *read.value();
            let checkpoint = next.checkpoint.as_mut().unwrap();
            (checkpoint.slot, checkpoint.capture) = (other.slot, other.capture);
            client.replace(&read, next).unwrap();
            assert_eq!(stored(&writer), Some(other));
        }
    };
    SERVICING.with(|hook| *hook.borrow_mut() = Some(Box::new(second)));
    let run = Run {
        pattern: counted(&cycle.acts),
        ..Run::of(2)
    };
    let tenured = tenured_by(&mut rig, &mut doubled, &cycle.setup, run);
    unhooked();
    assert_eq!(tenured.open, Opened::Warm, "{tenured:?}");
    assert!(wrote.get(), "the second writer wrote");
    assert_eq!(loaded(&cycle, 2), Some(given));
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
            let first = client.ask(None).pass.map(|pass| pass.ahead.unwrap());
            client.fill(&given);
            let records: Vec<Record> = (0..20).map(|_| client.ask(None)).collect();
            let ahead = |pass: &Passing| pass.ahead == first;
            assert!((records.iter()).all(|record| record.pass.as_ref().is_none_or(ahead)));
            if given.instant.is_some() {
                let armed = client.exercise.base.state.join(record_name("armed", 1));
                std::fs::remove_file(armed).unwrap();
                let checked = check(client.exercise);
                assert_eq!(checked, (1, String::new()), "a pass with no armed record");
            }
            records.iter().map(|record| record.pass).collect::<Vec<_>>()
        });
        stops_clean(&tenured);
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

/// The last row releases a Publish over a record file of another mode, which is no record of the store: the write
/// ends unsent, names no checkpoint and is the tenure's last.
#[test]
fn a_released_pass_publishes_and_no_later_pass_starts_and_an_inline_lane_holds_no_publish() {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::pass::a_released_pass_publishes_and_no_later_pass_starts_and_an_inline_lane_holds_no_publish";
    crate::exact_child::run(id, CHILD, || {
        use std::os::unix::fs::PermissionsExt;
        let rows = [
            (Stage::WalkDone, false, true, 0o600),
            (Stage::UnitWritten, false, true, 0o600),
            (Stage::UnitsVerified, false, true, 0o600),
            (Stage::PublishSubmitted, true, true, 0o600),
            (Stage::PublishCommitted, true, true, 0o600),
            (Stage::PublishSubmitted, false, false, 0o600),
            (Stage::PublishSubmitted, true, true, 0o640),
        ];
        for (stage, threaded, holds, mode) in rows {
            let row = (stage.word(), threaded, mode);
            let commits = mode == 0o600;
            let (cycle, given) = (Cycle::new(), given(stage));
            let shard = (cycle.setup.state.join(crate::soak::STORE_DIR)).join("shard-1");
            let moded = |mode: u32| {
                std::fs::set_permissions(&shard, std::fs::Permissions::from_mode(mode)).unwrap();
            };
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let mut doubled = Doubled::new();
            let armed = (1, &given, threaded);
            let (tenured, (named, behind)) =
                run(&cycle, (&mut rig, &mut doubled), armed, |client| {
                    client.fill(&given);
                    let mut remote = client.remote();
                    if holds {
                        client.hold();
                        moded(mode);
                        client.ask(Some(Order::Release));
                    } else {
                        client.ask(Some(Order::Start));
                    }
                    let ended = client.asks_until("the pass's end", |pass| {
                        pass.stage == Some(Stage::Idle) && pass.published.is_some() == commits
                    });
                    moded(0o600);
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
            stops_clean(&tenured);
            assert!(named != behind, "{row:?}");
            assert_eq!(stored(&cycle), named.or(behind), "{row:?}");
        }
    });
}

#[test]
fn a_clean_stop_ends_a_hold_of_the_lane_and_leaves_its_publish_as_the_hold_found_it() {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::pass::a_clean_stop_ends_a_hold_of_the_lane_and_leaves_its_publish_as_the_hold_found_it";
    crate::exact_child::run(id, CHILD, || {
        for stage in [
            Stage::WalkDone,
            Stage::PublishSubmitted,
            Stage::PublishCommitted,
        ] {
            let (cycle, given) = (Cycle::new(), given(stage));
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let armed = (1, &given, stage.on_lane());
            let (tenured, held) = run(&cycle, (&mut rig, &mut Doubled::new()), armed, |client| {
                client.fill(&given);
                passing(&client.hold())
            });
            stops_clean(&tenured);
            assert_eq!(stored(&cycle), held.published.or(held.ahead), "{stage:?}");
        }
    });
}

#[test]
fn an_owner_whose_lane_is_held_past_one_serving_window_serves_each_read_and_publishes_behind_the_release()
 {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::pass::an_owner_whose_lane_is_held_past_one_serving_window_serves_each_read_and_publishes_behind_the_release";
    crate::exact_child::run(id, CHILD, || {
        let (cycle, given) = (Cycle::new(), given(Stage::PublishSubmitted));
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let (mut doubled, armed) = (Doubled::new(), (1, &given, true));
        let (tenured, (still, published)) =
            run(&cycle, (&mut rig, &mut doubled), armed, |client| {
                client.fill(&given);
                let mut remote = client.remote();
                client.hold();
                let from = client.serving_us.load(Ordering::Acquire);
                let spanned = || client.serving_us.load(Ordering::Acquire) - from;
                while spanned() <= WINDOW_US {
                    client.reads_whole(&mut remote);
                }
                let late = client.reads_whole(&mut remote);
                let still = (late > 0, passing(&client.ask(None)).stage);
                client.ask(Some(Order::Release));
                let published = client.asks_until("the Publish", |pass| pass.published.is_some());
                let published = passing(&published).published;
                client.reads_whole(&mut remote);
                (still, published)
            });
        let served = (true, Some(Stage::PublishSubmitted));
        assert_eq!(still, served, "a read past the window, at the hold");
        stops_clean(&tenured);
        assert_eq!(stored(&cycle), published);
    });
}

#[test]
fn a_fill_that_leaves_the_mutation_lets_a_fill_and_an_unanswered_invalidation_land_at_a_held_publish()
 {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::pass::a_fill_that_leaves_the_mutation_lets_a_fill_and_an_unanswered_invalidation_land_at_a_held_publish";
    crate::exact_child::run(id, CHILD, || {
        let given = Given {
            leaves: true,
            ..given(Stage::PublishSubmitted)
        };
        let cycle = Cycle::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let steps: Vec<Act> = cycle.acts.steps().collect();
        let sent = KEYS as usize - 1;
        let (last, gone) = (steps[sent], steps[sent + 1]);
        let of = |act: Act| (act.op, act.key, act.version);
        assert_eq!((last.op, last.key), (Op::Fill, KEYS - 1));
        assert_eq!(gone.op, Op::Invalidate);
        let armed = (1, &given, true);
        let (first, (rows, flying)) = run(&cycle, (&mut rig, &mut doubled), armed, |client| {
            client.fill(&given);
            let rows: Vec<_> = (client.ledger().lines.iter())
                .map(|line| (line.op, line.key, line.version))
                .collect();
            let acked = client.hold().acked;
            assert_eq!(acked, sent as u64, "the owner acknowledged no act more");
            let mut remote = client.remote();
            let landed = client.sent(&mut remote, of(last)).unwrap();
            assert_eq!(landed.replied, Replied::Acked, "a fill lands at the hold");
            let flying = std::thread::scope(|threads| {
                let ends = threads.spawn(|| {
                    let reply = client.sent(&mut remote, of(gone));
                    reply.map(|reply| reply.replied)
                });
                let flying = client.asks_until("the invalidation the owner took", |pass| {
                    pass.removal.is_some_and(|removal| removal.persisted)
                });
                let ended = ends.join().unwrap();
                assert_eq!(ended, Ok(Replied::Error), "the held lane writes no page");
                [flying, client.ask(None)]
            });
            client.kill.store(true, Ordering::Release);
            (rows, flying)
        });
        assert_eq!(first.open, Opened::Cold, "{first:?}");
        let expected: Vec<_> = steps[..sent].iter().map(|act| of(*act)).collect();
        assert_eq!(rows, expected, "the acts ahead of the last key's fill");
        let [inside, behind] = flying;
        let flight = inside.in_flight.clone().expect("the wire's flight");
        let flight = (flight.op.as_str(), flight.key, flight.version);
        assert_eq!(flight, (Op::Invalidate.word(), gone.key, gone.version));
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
        let (second, answers) = run(&cycle, (&mut rig, &mut doubled), next, |client| {
            let mut remote = client.remote();
            [last.key, gone.key].map(|key| client.get(&mut remote, key))
        });
        stops_clean(&second);
        assert_eq!(loaded(&cycle, 2), passing(&behind).ahead);
        hits(&cycle.acts, (last.key, last.version), &answers[0]);
        assert_eq!(answers[1], Replied::Miss, "a persisted removal");
    });
}

/// The interrupted start's open record is lost behind a kill at a held Publish, and every other record of it stands. A
/// check that looks for the interruption by the open records alone finds none, and would hand on the standing verdict,
/// also where the recovery serves the key whose removal the owner's record states as persisted.
#[test]
fn lost_open_record_of_a_held_publish() {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::pass::lost_open_record_of_a_held_publish";
    crate::exact_child::run(id, CHILD, || {
        let given = Given {
            leaves: true,
            ..given(Stage::PublishSubmitted)
        };
        let cycle = Cycle::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let sent = KEYS as usize - 1;
        let acts: Vec<Act> = cycle.acts.steps().skip(sent).take(2).collect();
        let [last, gone] = [acts[0], acts[1]].map(|act| (act.op, act.key, act.version));
        let armed = (1, &given, true);
        run(&cycle, (&mut rig, &mut doubled), armed, |client| {
            client.fill(&given);
            client.hold();
            let mut remote = client.remote();
            client.sent(&mut remote, last).unwrap();
            std::thread::scope(|threads| {
                let ends = threads.spawn(|| client.sent(&mut remote, gone).unwrap());
                client.asks_until("the persisted removal", |pass| {
                    pass.removal.is_some_and(|removal| removal.persisted)
                });
                assert_eq!(ends.join().unwrap().replied, Replied::Error);
            });
            client.kill.store(true, Ordering::Release);
        });
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        let (plain, exercise) = (Given::default(), &cycle.exercise);
        let next = (2, &plain, false);
        let (second, ()) = run(&cycle, (&mut rig, &mut doubled), next, |client| {
            let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            assert_eq!(reused, 0);
            let dir = &exercise.base.state;
            std::fs::remove_file(dir.join(record_name("open", 1))).unwrap();
            for served in [false, true] {
                if served {
                    let again = (Op::Fill, gone.1, gone.2);
                    client.sent(&mut client.remote(), again).unwrap();
                }
                assert_eq!(check(exercise), (1, String::new()), "served: {served}");
                let report = state::read(dir, &record_name("check", 2)).unwrap().unwrap();
                let why = "the pass of start 1 left a mark, and cell-open.1 does not stand";
                assert!(report.contains(why), "served: {served}: {report}");
            }
        });
        assert_eq!(second.open, Opened::Warm, "{second:?}");
        stops_clean(&second);
    });
}

#[test]
fn an_earlier_start_armed_at_an_instant_of_the_pass_withholds_the_result_and_a_pass_without_its_word_is_refused()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let [stray, armed, other, lost] = behind_two_kills(&cycle, || {
        // Start 1's record answers its fill's ask, start 2 left no word, and the check runs behind both.
        let mut answer = Record::read(dir, base, 1).unwrap().unwrap();
        let pass = Passing {
            stage: Some(Stage::Idle),
            unit: None,
            ahead: Some(named(1, answer.session, 1, 2)),
            published: None,
            removal: None,
        };
        let judged = || {
            let (exit, out) = check(exercise);
            assert_eq!((exit, out.as_str()), (1, ""), "no RESULT line");
            let report = state::read(dir, &record_name("check", 3)).unwrap().unwrap();
            let report: Value = serde_json::from_str(report.trim_end()).unwrap();
            report["no_result"].as_str().unwrap().to_owned()
        };
        answer.pass = Some(pass);
        let third = dir.join(record_name("instant", 3));
        let stray = line(&answer).replacen("\"ordinal\":1,", "\"ordinal\":3,", 1);
        std::fs::write(&third, "cut").unwrap();
        judged();
        std::fs::write(&third, stray).unwrap();
        let stray = judged();
        // An armed word of the judged start changes nothing: a start behind an interruption arms none.
        arm(dir, base, 3, Instant::Pass(Stage::WalkDone));
        assert_eq!(judged(), stray, "start 3 stands behind an interruption");
        std::fs::remove_file(dir.join(record_name("armed", 3))).unwrap();
        std::fs::remove_file(third).unwrap();
        // Start 2 stands behind start 1's accepted open, where a tenure arms no hold: a pass that its record
        // states is refused beside its armed word as well.
        let open = state::read(dir, &record_name("open", 2)).unwrap().unwrap();
        let open: Value = serde_json::from_str(open.trim_end()).unwrap();
        let session = open["session"].as_u64().expect("an accepted open");
        let mut second = answer.clone();
        (second.session, second.acked, second.owed) = (session, 0, 0);
        second.pass = Some(Passing {
            ahead: Some(named(1, session, 1, 2)),
            ..pass
        });
        let second = line(&second).replacen("\"ordinal\":1,", "\"ordinal\":2,", 1);
        std::fs::write(dir.join(record_name("instant", 2)), second).unwrap();
        arm(dir, base, 2, Instant::Pass(Stage::WalkDone));
        let behind = judged();
        for kind in ["instant", "armed"] {
            std::fs::remove_file(dir.join(record_name(kind, 2))).unwrap();
        }
        let later = "cell-instant.2 states a pass, and start 2 stands behind start 1";
        assert!(behind.contains(later), "{behind}");
        arm(dir, base, 1, Instant::Pass(Stage::WalkDone));
        let armed = judged();
        let name = record_name("instant", 1);
        state::publish(dir, &name, line(&answer).as_bytes()).unwrap();
        arm(dir, base, 1, Instant::Streaming);
        let other = judged();
        std::fs::remove_file(dir.join(record_name("armed", 1))).unwrap();
        [stray, armed, other, judged()]
    });
    assert_eq!(stray, "start 3 states a pass that no word armed");
    let rule = "start 1 was armed with walk-done, an instant of the capture pass";
    assert!(armed.starts_with(rule), "{armed}");
    let refusal =
        "cell-instant.1 states a pass, and start 1 holds no armed record of an instant of the pass";
    for why in [other, lost] {
        assert!(why.contains(refusal), "{why}");
    }
}

#[test]
fn an_entry_at_the_loaded_record_s_name_keeps_its_bytes_and_refuses_the_open_and_a_second_owner() {
    let cycle = Cycle::new();
    let entry = cycle.dir().join(record_name(Loaded::KIND, 1));
    assert_eq!(commands::unentered(cycle.dir(), 1), Ok(()));
    std::fs::write(&entry, b"cut").unwrap();
    let refusal = "an owner of start 1 has run".to_owned();
    assert_eq!(commands::unentered(cycle.dir(), 1), Err(refusal));
    let link = cycle.dir().join(record_name(Loaded::KIND, 2));
    std::os::unix::fs::symlink("gone", &link).unwrap();
    assert!(
        commands::unentered(cycle.dir(), 2).is_err(),
        "a link to nothing is an entry"
    );
    std::fs::remove_file(link).unwrap();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &cycle.setup, Run::of(1));
    assert_eq!(tenured.open, Opened::Refused, "{tenured:?}");
    assert_eq!(std::fs::read(&entry).unwrap(), b"cut");
}

#[test]
fn a_hold_of_the_pass_reads_only_with_the_pass_at_its_word_and_a_write_s_hold_states_no_pass() {
    let stated = |stage: Stage| Passing {
        stage: Some(stage),
        unit: (stage == Stage::UnitWritten).then_some(1),
        ahead: Some(named(1, SESSION, 1, 2)),
        published: (stage == Stage::PublishCommitted).then(|| named(2, SESSION, 2, 2)),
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
        let texts = [("hold", "hold writes"), ("pass", "armed owner states")];
        let texts = texts.map(|(of, by)| format!("cell-instant.1 states a {of} that no {by}"));
        assert!(texts.contains(&refusal), "{what}: {refusal}");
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
        let bare = |unit: Option<u32>| Passing { unit, ..pass };
        let ahead = |ahead: Option<Named>| Passing { ahead, ..pass };
        let published = |published: Option<Named>| Passing { published, ..pass };
        let at = |stage: Option<Stage>| Passing {
            stage,
            unit: None,
            ..pass
        };
        // No armed owner states one of the first group, beside an answer either.
        let torn = [
            bare(Some(0)),
            bare((stage != Stage::UnitWritten).then_some(1)),
            ahead(Some(named(1, 9, 1, 2))),
            ahead(Some(named(1, SESSION, 1, 0))),
            published(Some(named(1, SESSION, 1, 2))),
            published(Some(named(2, 9, 2, 2))),
            published(Some(named(2, SESSION, 2, 0))),
            published(Some(named(1, SESSION, 2, 2))),
            published(Some(named(2, SESSION, 1, 2))),
        ];
        let late = (stage != Stage::PublishCommitted).then(|| named(2, SESSION, 2, 2));
        let bare = Passing {
            ahead: None,
            ..published(None)
        };
        let short = [at(Some(Stage::Idle)), at(None), bare, published(late)];
        let answer = |pass: Passing| {
            let mut answer = hold(Some(pass));
            (answer.instant, answer.ask) = (ASKED.to_owned(), Some(1));
            answer
        };
        for change in torn {
            refused(hold(Some(change)), &format!("{change:?}"));
            refused(answer(change), &format!("an answer: {change:?}"));
        }
        for change in short {
            refused(hold(Some(change)), &format!("{change:?}"));
            let answer = answer(change);
            assert_eq!(read(&answer), Ok(Some(answer.clone())), "{change:?}");
        }
        for (ranges, unlisted_rise) in [(vec![[4096, 8192]], 0), (Vec::new(), 1)] {
            let mut ranged = whole.clone();
            (ranged.ranges, ranged.unlisted_rise) = (ranges, unlisted_rise);
            refused(ranged, "a range or a rise");
        }
    }
    let mut parked = held_record(Instant::PayloadWrite.word(), (1, 0), &[]);
    assert!(!line(&parked).contains("pass\""), "no member of a pass");
    assert_eq!(read(&parked), Ok(Some(parked.clone())));
    parked.pass = Some(stated(Stage::WalkDone));
    refused(parked, "a parked owner's pass");
}
