//! The cases of the two instants of an invalidation: the lane's hold at a page job, the record of the coverage that the
//! next start adopted, and the rulings of the crash's check behind them. Each case that holds a lane's thread runs in a
//! child of its own: a lane that nothing wakes blocks its owner's join, and no watchdog of the tenure ends that.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant as Reading};

use serde_json::{Value, json};

use super::super::cell::channel::Replied;
use super::super::cell::exercise::record_name;
use super::super::cell::ledger::Book;
use super::super::cell::ops::{Op, Request, key_bytes};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Act, Pattern as Acts};
use super::super::cell::state;
use super::commands_tests::{SPAN, rebooted};
use super::crash_tests::pass::{Client, hits, run};
use super::crash_tests::point::check_with;
use super::crash_tests::{Cycle, driven, tagged};
use super::instants::{Flight, Given, Instant, Record, ask, line};
use super::instants_tests::{OWN, still};
use super::invalidation::{Adopted, Invalidation, PageWrite, Side};
use super::ops::{Counts, PLANT, Plant, Seen};
use super::owner::Tenured;
use super::owner_tests::{Doubled, rig, shape};
use super::pass::{Pass, Removal};
use crate::failover::records::CoveragePage;
use crate::host::lane::{LANE_HOOK, LANE_PAGES, Point};
use crate::net::ownership::Shard;
use crate::storage::CacheVersion;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::page_coverage::{Entry, Interval, decode_entries, encode_entries};
use crate::storage::store::Key;

const CHILD: Duration = Duration::from_secs(240);
const SIDES: [Side; 2] = [Side::Ahead, Side::Behind];

fn given(side: Side) -> Given {
    Given {
        instant: Some(Instant::Invalidation(side)),
        ..Given::default()
    }
}

/// The pattern's first invalidation, and the fills that the pattern sends ahead of it, which are each key's first.
fn first(acts: &Acts) -> (Act, Vec<Act>) {
    let fills = acts.steps().take_while(|act| act.op == Op::Fill).collect();
    let gone = acts.steps().find(|act| act.op == Op::Invalidate);
    (gone.expect("the pattern invalidates a key"), fills)
}

/// The store's coverage page: its fence and its entries, none of it saturated.
fn page(cycle: &Cycle) -> (u64, Vec<Entry>) {
    let (mut client, (shard, ..)) = crate::soak::gated_client(&cycle.setup.lock).unwrap();
    let read = client.read::<CoveragePage>(Key::Page(shard, 0)).unwrap();
    let page = read.into_value();
    assert!(!page.saturated);
    (page.fence, decode_entries(&page.entries).unwrap())
}

fn interval(low: u64, high: u64) -> Interval {
    Interval::new(CacheVersion(low), CacheVersion(high)).unwrap()
}

/// Runs start 1 of a cycle armed at `side` on a threaded lane, its `fill` and the kill behind its line `INSTANT`, then
/// `between`, then start 2 over the same device with `commands` beside its serving owner.
fn behind<T: Send>(
    side: Side,
    between: impl FnOnce(&Cycle),
    commands: impl FnOnce(&Client<'_>) -> T + Send,
) -> (Cycle, Tenured, T) {
    let (cycle, given) = (Cycle::new(), given(side));
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let armed = (1, &given, true);
    let (_, ((exit, out), live)) = run(&cycle, (&mut rig, &mut doubled), armed, |client| {
        driven(client.exercise, &given, client.kill)
    });
    assert_eq!((exit, live), (0, true), "{side:?}: {out}");
    between(&cycle);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let next = (2, &given, false);
    let (second, done) = run(&cycle, (&mut rig, &mut doubled), next, commands);
    (cycle, second, done)
}

#[test]
fn the_lane_holds_at_each_side_of_the_page_job_while_the_owner_serves_and_its_record_stands() {
    let id = "storage::device::spdk::hardware_tests::gated::invalidation_tests::the_lane_holds_at_each_side_of_the_page_job_while_the_owner_serves_and_its_record_stands";
    crate::exact_child::run(id, CHILD, || {
        for side in SIDES {
            let (cycle, given) = (Cycle::new(), given(side));
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let (gone, fills) = first(&cycle.acts);
            let armed = (1, &given, true);
            let (_, (held, ended, still)) =
                run(&cycle, (&mut rig, &mut Doubled::new()), armed, |client| {
                    let mut remote = client.remote();
                    let of = |act: &Act| (act.op, act.key, act.version);
                    for act in &fills {
                        let reply = client.sent(&mut remote, of(act)).unwrap();
                        assert_eq!(reply.replied, Replied::Acked, "{act:?}");
                    }
                    let (held, ended) = std::thread::scope(|threads| {
                        let ends = threads.spawn(|| client.sent(&mut remote, of(&gone)));
                        let held = client.until("the hold", |record| record.ask.is_none());
                        (held, ends.join().unwrap())
                    });
                    let base = &client.exercise.base;
                    ask(&base.state, base, 1).unwrap();
                    for _ in 0..3 {
                        for act in fills.iter().filter(|act| act.key != gone.key) {
                            let replied = client.get(&mut remote, act.key);
                            hits(client.acts, (act.key, act.version), &replied);
                        }
                    }
                    let still = client.until("the hold", |_| true);
                    client.kill.store(true, Ordering::Release);
                    (held, ended.map(|reply| reply.replied), still)
                });
            assert_eq!(held.instant, side.word());
            assert_eq!(ended, Ok(Replied::Error), "the owner acknowledges nothing");
            assert_eq!(held.acked, fills.len() as u64);
            let flight = Flight {
                op: "invalidate".to_owned(),
                key: gone.key,
                version: gone.version,
            };
            assert_eq!(held.in_flight, Some(flight));
            let shown = held.page.expect("the member of the page job");
            let expected = PageWrite {
                point: side,
                page: 0,
                committed: side == Side::Behind,
                removal: Removal {
                    key: gone.key,
                    version: gone.version,
                    persisted: shown.removal.persisted,
                },
            };
            assert_eq!(shown, expected);
            assert_eq!(
                still, held,
                "no answer to an ask replaces the hold's record"
            );
            let removed = (key_bytes(gone.key), interval(1, gone.version));
            let entries = match side {
                Side::Ahead => Vec::new(),
                Side::Behind => vec![removed],
            };
            assert_eq!(page(&cycle), (held.session, entries), "{side:?}");
        }
    });
}

#[test]
fn the_lane_holds_only_behind_a_page_that_proves_the_instant_and_at_its_first_page_job_alone() {
    let (key, version) = (3, 5);
    let of = |fence: u64, saturated: bool, held: &[(u64, u64)]| {
        let entry = |&(key, high): &(u64, u64)| (key_bytes(key), interval(1, high));
        let entries: Vec<Entry> = held.iter().map(entry).collect();
        Some(CoveragePage {
            fence,
            saturated,
            entries: encode_entries(&entries),
            ..CoveragePage::default()
        })
    };
    let torn = Some(CoveragePage {
        fence: OWN,
        entries: vec![0; 7],
        ..CoveragePage::default()
    });
    let rows = [
        (Side::Ahead, of(OWN, false, &[]), true),
        (Side::Ahead, of(OWN, false, &[(3, 4), (4, 9)]), true),
        (Side::Ahead, of(OWN, false, &[(3, 5)]), false),
        (Side::Ahead, of(OWN, true, &[]), false),
        (Side::Ahead, torn.clone(), false),
        (Side::Ahead, None, false),
        (Side::Behind, of(OWN, false, &[(3, 5)]), true),
        (Side::Behind, of(OWN - 1, false, &[(3, 5)]), false),
        (Side::Behind, of(OWN, false, &[]), false),
        (Side::Behind, of(OWN, false, &[(3, 4), (4, 9)]), false),
        (Side::Behind, torn, false),
        (Side::Behind, None, false),
    ];
    let storage = crate::storage::owner_fixture::storage(8);
    for (side, page, holds) in rows {
        let row = format!("{side:?} {page:?}");
        let proving = match side {
            Side::Ahead => of(OWN, false, &[]),
            Side::Behind => of(OWN, false, &[(3, 5)]),
        };
        let mut held = Invalidation::new(side);
        held.plant();
        let request = Request {
            op: Op::Invalidate,
            key,
            version,
            class: 0,
        };
        let acts = Counts {
            taken: 1,
            acked: 0,
            flight: Some(request),
        };
        held.note(&still(&storage, acts, 0));
        held.note(&still(&storage, acts, 1));
        let hook = LANE_HOOK.get().unwrap();
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let point = |side: Side, page: Option<CoveragePage>| {
                let read = Box::leak(Box::new((0, page)));
                match side {
                    Side::Ahead => Point::PageAhead(read),
                    Side::Behind => Point::PageBehind(read),
                }
            };
            LANE_PAGES.set(Shard::new(1));
            let reached = std::panic::AssertUnwindSafe(|| {
                if side == Side::Behind {
                    hook(point(Side::Ahead, of(OWN, false, &[])));
                    assert!(LANE_PAGES.get().is_some(), "the other side judges nothing");
                }
                hook(point(side, page));
                hook(point(side, proving));
            });
            let unwound = std::panic::catch_unwind(reached).is_err();
            tell.send((unwound, LANE_PAGES.get())).unwrap();
        });
        if holds {
            let begun = Reading::now();
            while held.held().is_none() {
                assert!(begun.elapsed() < SPAN, "{row}: the lane holds");
                std::thread::yield_now();
            }
            assert_eq!(held.held(), Some(side), "{row}");
            assert!(told.try_recv().is_err(), "{row}: the lane waits");
            held.end();
        }
        assert_eq!(told.recv_timeout(SPAN), Ok((holds, None)), "{row}");
        assert_eq!(held.held().is_some(), holds, "{row}");
        Pass::uproot();
    }
}

#[test]
fn a_page_job_that_fails_its_read_goes_on_and_leaves_no_record_of_the_instant() {
    let id = "storage::device::spdk::hardware_tests::gated::invalidation_tests::a_page_job_that_fails_its_read_goes_on_and_leaves_no_record_of_the_instant";
    crate::exact_child::run(id, CHILD, || {
        use std::os::unix::fs::PermissionsExt;
        for side in SIDES {
            let (cycle, given) = (Cycle::new(), given(side));
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let (gone, fills) = first(&cycle.acts);
            let stored = (cycle.setup.state.join(crate::soak::STORE_DIR)).join("page-1-0");
            let moded = |mode: u32| {
                std::fs::set_permissions(&stored, std::fs::Permissions::from_mode(mode)).unwrap();
            };
            let armed = (1, &given, true);
            let (_, (ahead, ended)) =
                run(&cycle, (&mut rig, &mut Doubled::new()), armed, |client| {
                    let mut remote = client.remote();
                    for act in &fills {
                        let act = (act.op, act.key, act.version);
                        client.sent(&mut remote, act).unwrap();
                    }
                    moded(0o640);
                    let act = (gone.op, gone.key, gone.version);
                    std::thread::scope(|threads| {
                        let ends = threads.spawn(|| client.sent(&mut remote, act));
                        std::thread::sleep(Duration::from_millis(300));
                        let ahead = ends.is_finished();
                        moded(0o600);
                        (ahead, ends.join().unwrap().map(|reply| reply.replied))
                    })
                });
            assert!(!ahead, "{side:?}: no acknowledgment without the page");
            assert_eq!(ended, Ok(Replied::Acked), "{side:?}: no job is held");
            assert_eq!(cycle.record(1), None, "{side:?}");
        }
    });
}

#[test]
fn a_fill_at_each_instant_prints_the_hold_and_its_word_and_ends_behind_the_kill_alone() {
    let id = "storage::device::spdk::hardware_tests::gated::invalidation_tests::a_fill_at_each_instant_prints_the_hold_and_its_word_and_ends_behind_the_kill_alone";
    crate::exact_child::run(id, CHILD, || {
        for (side, past) in [
            (Side::Ahead, false),
            (Side::Behind, false),
            (Side::Behind, true),
        ] {
            let (cycle, given) = (Cycle::new(), given(side));
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let seen = Rc::new(RefCell::new(Vec::new()));
            PLANT.set(Plant {
                wait_us: past.then_some(300_000),
                seen: Some(Rc::clone(&seen)),
                ..Plant::default()
            });
            let armed = (1, &given, true);
            let (_, ((exit, out), live)) =
                run(&cycle, (&mut rig, &mut Doubled::new()), armed, |client| {
                    let told = AtomicBool::new(false);
                    std::thread::scope(|threads| {
                        let fill = threads.spawn(|| driven(client.exercise, &given, &told).0);
                        while !told.load(Ordering::Acquire) {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        if past {
                            std::thread::sleep(Duration::from_secs(1));
                        }
                        let live = !fill.is_finished();
                        client.kill.store(true, Ordering::Release);
                        (fill.join().unwrap(), live)
                    })
                });
            let word = side.word();
            assert_eq!((exit, live), (0, true), "{word}: {out}");
            let ended = seen.borrow().contains(&Seen::Late(Op::Invalidate));
            assert_eq!(ended, past, "{word}: the wire's wait passed");
            let record = cycle.record(1).expect("the hold's record");
            let lines: Vec<&str> = out.lines().filter(|line| !line.is_empty()).collect();
            let expected = [
                format!("HELD {}", line(&record).trim_end()),
                format!("INSTANT {word}"),
            ];
            assert_eq!(lines, expected);
            let rows: Vec<_> = (cycle.ledger().lines.iter())
                .map(|line| (line.op, line.key, line.version))
                .collect();
            let fills = first(&cycle.acts).1;
            let fills: Vec<_> = fills
                .iter()
                .map(|act| (act.op, act.key, act.version))
                .collect();
            assert_eq!(rows, fills, "{word}: the invalidation in flight has no row");
        }
    });
}

fn stored(dir: &Path, kind: &str, ordinal: u64) -> Value {
    let text = state::read(dir, &record_name(kind, ordinal)).unwrap();
    serde_json::from_str(text.expect("a record").trim_end()).unwrap()
}

/// Runs the crash's check with each key's answer as the owner gives it, and returns its exit, its `RESULT` object, null
/// for none, and its report.
fn checked(client: &Client<'_>) -> (i32, Value, Value) {
    checked_with(client, |_, replied| replied)
}

fn checked_with(
    client: &Client<'_>,
    plant: impl FnMut(Request, Replied) -> Replied,
) -> (i32, Value, Value) {
    let (exit, out) = check_with(client.exercise, plant);
    let result = tagged(&out, "RESULT").unwrap_or_default();
    assert_eq!(result.is_null(), out.is_empty(), "{out}");
    let report = stored(&client.exercise.base.state, "check", 2);
    assert_eq!(report.get("result"), Some(&result), "{report}");
    (exit, result, report)
}

/// The answer of the owner to a read of `gone`'s key in place of its own: a hit with the bytes of `gone`'s version, or
/// a miss.
fn answering(acts: &Acts, gone: Act, hit: bool) -> impl FnMut(Request, Replied) -> Replied {
    let bytes = acts.content(gone.key, gone.version);
    move |request, replied| match (request.op, request.key == gone.key, hit) {
        (Op::Get, true, true) => Replied::Hit {
            version: gone.version,
            bytes: bytes.clone(),
            at_us: None,
            judged_error: false,
        },
        (Op::Get, true, false) => Replied::Miss,
        _ => replied,
    }
}

/// The record of start `ordinal` at `name` of `kind` in the place of the one that stands.
fn laid(dir: &Path, name: &str, text: &str) {
    state::publish(dir, name, text.as_bytes()).unwrap();
}

#[test]
fn the_next_start_records_the_adopted_intervals_and_one_of_another_start_or_hold_is_refused() {
    let id = "storage::device::spdk::hardware_tests::gated::invalidation_tests::the_next_start_records_the_adopted_intervals_and_one_of_another_start_or_hold_is_refused";
    crate::exact_child::run(id, CHILD, || {
        for side in SIDES {
            let unheld = |cycle: &Cycle| {
                let name = cycle.dir().join(record_name(Adopted::KIND, 1));
                assert!(!name.exists(), "a start behind no hold adopts from none");
            };
            let (cycle, second, (whole, refused)) = behind(side, unheld, |client| {
                let dir = &client.exercise.base.state;
                let name = record_name(Adopted::KIND, 2);
                let whole = state::read(dir, &name)
                    .unwrap()
                    .expect("the adopted record");
                let stated = checked(client).2["removal"]["adopted"].clone();
                assert_eq!(stated, stored(dir, Adopted::KIND, 2));
                let mut refused = Vec::new();
                let gone = first(client.acts).0;
                for (member, value) in [
                    ("run", json!("another")),
                    ("ordinal", json!(3)),
                    ("session", json!(9)),
                    ("earlier", json!(2)),
                    ("earlier_session", json!(9)),
                    ("instant", json!(given(Side::Ahead).instant)),
                    ("instant", json!(given(Side::Behind).instant)),
                    ("page", json!(1)),
                    ("key", json!(gone.key + 1)),
                    ("version", json!(gone.version + 1)),
                    ("excludes", json!(false)),
                ] {
                    let from = format!("\"{member}\":{}", stored(dir, Adopted::KIND, 2)[member]);
                    let to = format!("\"{member}\":{value}");
                    if from == to {
                        continue;
                    }
                    let changed = whole.replacen(&from, &to, 1);
                    laid(dir, &name, &changed);
                    let (exit, result, report) = checked(client);
                    let row = (member, exit, result, report["removal"]["adopted"].clone());
                    let why = report["removal"]["refused"].as_str().unwrap_or_default();
                    refused.push((row, why.contains(&name)));
                    laid(dir, &name, &whole);
                }
                (whole, refused)
            });
            assert_eq!(second.open, Opened::Warm, "{second:?}");
            let gone = first(&cycle.acts).0;
            let session = |ordinal: u64| stored(cycle.dir(), "open", ordinal)["session"].clone();
            let intervals = match side {
                Side::Ahead => json!([]),
                Side::Behind => json!([[1, gone.version]]),
            };
            let expected = json!({
                "form": 1,
                "run": cycle.base().run,
                "cycle": cycle.base().cycle,
                "ordinal": 2,
                "session": session(2),
                "earlier": 1,
                "earlier_session": session(1),
                "instant": side.word(),
                "page": 0,
                "key": gone.key,
                "version": gone.version,
                "intervals": intervals,
                "excludes": side == Side::Behind,
            });
            assert_eq!(serde_json::from_str::<Value>(&whole).unwrap(), expected);
            let rows = 9 + usize::from(side == Side::Behind);
            assert_eq!(refused.len(), rows, "{refused:?}");
            for ((member, exit, result, adopted), named) in refused {
                let row = (exit, result, adopted, named);
                let expected = (1, Value::Null, Value::Null, true);
                assert_eq!(row, expected, "{side:?}: another {member}");
            }
        }
    });
}

#[test]
fn an_entry_at_the_adopted_record_s_name_keeps_its_bytes_and_refuses_the_open() {
    let id = "storage::device::spdk::hardware_tests::gated::invalidation_tests::an_entry_at_the_adopted_record_s_name_keeps_its_bytes_and_refuses_the_open";
    crate::exact_child::run(id, CHILD, || {
        let entry = |cycle: &Cycle| cycle.dir().join(record_name(Adopted::KIND, 2));
        let lay = |cycle: &Cycle| std::fs::write(entry(cycle), b"cut").unwrap();
        let (cycle, second, ()) = behind(Side::Behind, lay, |_| ());
        assert_eq!(second.open, Opened::Refused, "{second:?}");
        assert_eq!(std::fs::read(entry(&cycle)).unwrap(), b"cut");
    });
}

#[test]
fn a_record_that_shows_no_hold_at_the_named_point_gives_no_result() {
    let id = "storage::device::spdk::hardware_tests::gated::invalidation_tests::a_record_that_shows_no_hold_at_the_named_point_gives_no_result";
    crate::exact_child::run(id, CHILD, || {
        for side in SIDES {
            let (_, _, rows) = behind(
                side,
                |_| (),
                |client| {
                    let base = &client.exercise.base;
                    let name = record_name("instant", 1);
                    let whole = Record::read(&base.state, base, 1).unwrap().unwrap();
                    let held = whole.page.unwrap();
                    let other = match held.point {
                        Side::Ahead => Side::Behind,
                        Side::Behind => Side::Ahead,
                    };
                    let mut flight = whole.in_flight.clone().unwrap();
                    flight.key += 1;
                    let paged = |change: &dyn Fn(&mut PageWrite)| {
                        let mut record = whole.clone();
                        record.page.as_mut().map(change);
                        Some(record)
                    };
                    let (mut bare, mut flown) = (whole.clone(), whole.clone());
                    (bare.page, flown.in_flight) = (None, Some(flight));
                    let changes = [
                        ("no member", Some(bare)),
                        ("another point", paged(&|page| page.point = other)),
                        ("another page", paged(&|page| page.page = 1)),
                        ("the other commit", paged(&|page| page.committed ^= true)),
                        ("another act in flight", Some(flown)),
                        ("no record", None),
                    ];
                    changes.map(|(what, change)| {
                        match change {
                            Some(record) => laid(&base.state, &name, &line(&record)),
                            None => std::fs::remove_file(base.state.join(&name)).unwrap(),
                        }
                        let (exit, result, report) = checked(client);
                        let why = report["no_result"].as_str().unwrap().to_owned();
                        (what, exit, result, report["removal"]["hold"].clone(), why)
                    })
                },
            );
            for (what, exit, result, hold, why) in rows {
                let row = (exit, result, hold);
                assert_eq!(row, (1, Value::Null, Value::Null), "{side:?} {what}: {why}");
                assert!(
                    side == Side::Behind || why.contains(side.word()),
                    "{what}: {why}"
                );
            }
        }
    });
}

#[test]
fn a_cycle_held_ahead_of_the_page_write_gets_no_verdict_and_its_report_names_the_reason() {
    let id = "storage::device::spdk::hardware_tests::gated::invalidation_tests::a_cycle_held_ahead_of_the_page_write_gets_no_verdict_and_its_report_names_the_reason";
    crate::exact_child::run(id, CHILD, || {
        let (cycle, second, rows) = behind(
            Side::Ahead,
            |_| (),
            |client| {
                let exercise = client.exercise;
                let (dir, acts) = (&exercise.base.state, client.acts);
                let (gone, fills) = first(acts);
                let hit = checked_with(client, answering(acts, gone, true));
                let miss = checked_with(client, answering(acts, gone, false));
                let name = record_name(Adopted::KIND, 2);
                let whole = state::read(dir, &name).unwrap().unwrap();
                let covering = format!("\"intervals\":[[1,{}]],\"excludes\":true", gone.version);
                let excluding = whole.replacen("\"intervals\":[],\"excludes\":false", &covering, 1);
                assert_ne!(excluding, whole);
                laid(dir, &name, &excluding);
                let covered = checked_with(client, answering(acts, gone, true));
                laid(dir, &name, &whole);
                let other = fills.iter().find(|act| act.key != gone.key).unwrap().key;
                let changed = checked_with(client, |request, replied| match replied {
                    Replied::Hit {
                        version,
                        mut bytes,
                        at_us,
                        judged_error,
                    } if request.key == other => {
                        bytes[0] ^= 1;
                        Replied::Hit {
                            version,
                            bytes,
                            at_us,
                            judged_error,
                        }
                    }
                    replied => replied,
                });
                let session = stored(dir, "open", 1)["session"].as_u64().unwrap();
                let (_, mut book) = Book::open(dir, &exercise.header()).unwrap().unwrap();
                (book.append(gone.op, gone.key, gone.version, session)).unwrap();
                drop(book);
                let served = checked_with(client, answering(acts, gone, true));
                [hit, miss, covered, changed, served]
            },
        );
        assert_eq!(second.open, Opened::Warm, "{second:?}");
        let gone = first(&cycle.acts).0;
        let hit = json!({"hit": gone.version});
        let (key, version) = (gone.key, gone.version);
        let unjudged = "start 1 was armed with invalidation-unwritten, and no rule of this check judges the key \
                        behind a removal that was taken and not acknowledged"
            .to_owned();
        let covered = format!(
            "start 1 was armed with invalidation-unwritten, and the coverage that start 2 adopted excludes version \
             {version} of key {key} already"
        );
        let expected = [
            (Some(hit.clone()), unjudged.clone()),
            (Some(json!("miss")), unjudged.clone()),
            (Some(hit.clone()), covered),
            (None, format!("check:1; {unjudged}")),
            (Some(hit), format!("check:2; {unjudged}")),
        ];
        for ((exit, result, report), (answer, why)) in rows.into_iter().zip(expected) {
            assert_eq!((exit, result), (1, Value::Null), "{report}");
            assert_eq!(report["no_result"], json!(why));
            let removal = &report["removal"];
            assert!(
                answer.is_none_or(|answer| removal["answer"] == answer),
                "{report}"
            );
            assert_eq!(removal["hold"]["point"], json!("ahead"), "{report}");
            assert_eq!(removal["adopted"]["ordinal"], json!(2), "{report}");
            assert_eq!(
                removal["failed"],
                json!([]),
                "no rule judges the key: {report}"
            );
        }
    });
}

#[test]
fn a_committed_removal_fails_a_hit_and_an_adopted_coverage_that_does_not_exclude_it() {
    let id = "storage::device::spdk::hardware_tests::gated::invalidation_tests::a_committed_removal_fails_a_hit_and_an_adopted_coverage_that_does_not_exclude_it";
    crate::exact_child::run(id, CHILD, || {
        let (_, second, rows) = behind(
            Side::Behind,
            |_| (),
            |client| {
                let (dir, acts) = (&client.exercise.base.state, client.acts);
                let gone = first(acts).0;
                let own = checked(client);
                let served = checked_with(client, answering(acts, gone, true));
                let name = record_name(Adopted::KIND, 2);
                let whole = state::read(dir, &name).unwrap().unwrap();
                let covering = format!("\"intervals\":[[1,{}]],\"excludes\":true", gone.version);
                let bare = whole.replacen(&covering, "\"intervals\":[],\"excludes\":false", 1);
                assert_ne!(bare, whole);
                laid(dir, &name, &bare);
                let missing = checked_with(client, answering(acts, gone, false));
                let both = checked_with(client, answering(acts, gone, true));
                [own, served, missing, both]
            },
        );
        assert_eq!(second.open, Opened::Warm, "{second:?}");
        let (adopted, served) = ("check:adopted-coverage", "check:unanswered-commit-served");
        let expected = [
            (true, None, json!([])),
            (false, Some(served), json!([served])),
            (false, Some(adopted), json!([adopted])),
            (false, Some(adopted), json!([adopted, served])),
        ];
        for ((exit, result, report), (ok, rule, failed)) in rows.into_iter().zip(expected) {
            assert_eq!((exit, &result["ok"]), (0, &json!(ok)), "{report}");
            if let Some(rule) = rule {
                assert_eq!(result["reason_code"], json!(rule), "{report}");
            }
            assert_eq!(report["removal"]["failed"], failed, "{report}");
            assert_eq!(report["no_result"], Value::Null, "{report}");
        }
    });
}

#[test]
fn the_key_in_flight_stays_outside_the_missed_fill_rule_and_another_owed_key_s_miss_fails() {
    let id = "storage::device::spdk::hardware_tests::gated::invalidation_tests::the_key_in_flight_stays_outside_the_missed_fill_rule_and_another_owed_key_s_miss_fails";
    crate::exact_child::run(id, CHILD, || {
        for side in SIDES {
            let (_, _, rows) = behind(
                side,
                |_| (),
                |client| {
                    let (base, acts) = (&client.exercise.base, client.acts);
                    let (gone, fills) = first(acts);
                    let whole = Record::read(&base.state, base, 1).unwrap().unwrap();
                    let owed = &fills[..whole.owed as usize];
                    assert!(
                        owed.contains(&Act {
                            op: Op::Fill,
                            ..gone
                        }),
                        "{whole:?}"
                    );
                    let other = owed.iter().find(|act| act.key != gone.key);
                    let other = *other.expect("another owed fill");
                    let own = checked_with(client, answering(acts, gone, false));
                    let another = checked_with(client, answering(acts, other, false));
                    let mut ended = whole;
                    ended.in_flight = None;
                    laid(&base.state, &record_name("instant", 1), &line(&ended));
                    let ended = checked_with(client, answering(acts, gone, false));
                    [own, ended, another]
                },
            );
            let failing = rows
                .each_ref()
                .map(|(.., report)| report["missed_failing"].clone());
            assert_eq!(failing, [json!(0), json!(0), json!(1)], "{side:?}");
            let [own, ended, another] = rows;
            match side {
                Side::Ahead => {
                    assert_eq!((another.0, &another.1), (1, &Value::Null));
                    let why = another.2["no_result"].as_str().unwrap();
                    assert!(why.starts_with("check:missed-fill; "), "{why}");
                }
                Side::Behind => {
                    for (exit, result, report) in [own, ended] {
                        assert_eq!((exit, &result["ok"]), (0, &json!(true)), "{report}");
                    }
                    assert_eq!((another.0, &another.1["ok"]), (0, &json!(false)));
                    assert_eq!(another.1["reason_code"], json!("check:missed-fill"));
                }
            }
        }
    });
}
