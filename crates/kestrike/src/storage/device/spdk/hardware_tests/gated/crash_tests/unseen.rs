//! The cases of an invalidation whose reply the owner has not seen: the store lane holds at the page write that
//! carries it, the owner is killed there, and the next start and its `check` are judged. Each tenure that holds runs a
//! threaded store lane, since an inline lane runs its jobs on the owner's thread and holds nothing.

use super::super::super::cell::ops::key_bytes;
use super::super::super::cell::pattern::Act;
use super::super::commands::ended_clean;
use super::super::commands_tests::{Clocked, asked, remote};
use super::super::owner_tests::shard_read;
use super::super::pass::Removal;
use super::super::unseen::{Adopted, PageWrite, Side, UNJUDGED, replied};
use super::*;
use crate::failover::records::CoveragePage;
use crate::failover::retire::Target;
use crate::host::HostGate;
use crate::host::lane::{Done, Job, LANE_HOOK, Lane, LaneHook, PAGE_ASK, Point};
use crate::soak::{FAULT, Fault, STORE_DIR};
use crate::storage::checkpoint::{PossiblyNamed, SuffixBounds, SuffixLimits};
use crate::storage::page_coverage::{Interval, PageRequest, decode_entries, encode_entries};
use crate::storage::store::{Key, Read, StoreError};
use crate::storage::{CacheVersion, CpuSet, warm_sim};

/// The deadline of a case that holds a lane's thread, in a child of its own: a lane that nothing wakes blocks its
/// owner's join.
const CHILD: Duration = Duration::from_secs(240);

const SIDES: [Side; 2] = [Side::Ahead, Side::Behind];

const THREADED: Hosting<'static> = Hosting {
    threaded: true,
    ..Hosting::OWN
};

fn given(side: Side) -> Given {
    Given {
        instant: Some(Instant::Unseen(side)),
        ..Given::default()
    }
}

/// The pattern's first invalidation, which stands behind one fill of each key.
fn gone(acts: &Acts) -> Act {
    let act = acts.steps().nth(KEYS as usize).unwrap();
    assert_eq!(act.op, Op::Invalidate);
    act
}

fn sent(remote: &mut Clocked, acts: &Acts, act: Act) -> Replied {
    remote.call(asked(acts, act)).unwrap().replied
}

fn got(remote: &mut Clocked, acts: &Acts, key: u64) -> Replied {
    let (op, version) = (Op::Get, 0);
    sent(remote, acts, Act { op, key, version })
}

/// Requires of each key a hit with the bytes of its one fill, and of `removed` a miss.
fn serves(remote: &mut Clocked, acts: &Acts, removed: Option<u64>) {
    for act in acts.steps().take(KEYS as usize) {
        let (key, version) = (act.key, act.version);
        let whole = match got(remote, acts, key) {
            Replied::Miss => removed == Some(key),
            Replied::Hit { bytes, .. } => removed != Some(key) && acts.intact(key, version, &bytes),
            _ => false,
        };
        assert!(whole, "key {key} behind {removed:?}");
    }
}

/// The page of the cycle's shard as a client of the case's own reads it.
fn page(cycle: &Cycle) -> Read<CoveragePage> {
    let (mut client, (shard, ..)) = crate::soak::gated_client(&cycle.setup.lock).unwrap();
    client.read(Key::Page(shard, 0)).unwrap()
}

/// The intervals of `key` in the stored entries of `page`, by the page's codec alone.
fn entries(page: &Read<CoveragePage>, key: u64) -> Vec<[u64; 2]> {
    let key = key_bytes(key);
    (decode_entries(&page.value().entries).unwrap().into_iter())
        .filter(|(other, _)| *other == key)
        .map(|(_, interval)| [interval.low().0, interval.high().0])
        .collect()
}

/// A write that only returned is no proof: each request of a page, in either job that carries one, meets its two
/// points once, whatever it was answered, and no other job meets one. The read that the hook asks for is made for it
/// alone.
/// A write that only returned is no proof: each request of a page, in either job that carries one, meets its two
/// points once, whatever it was answered, and no other job meets one. The read that the hook asks for is made for it
/// alone.
#[test]
fn each_page_request_of_either_job_meets_both_points_once_and_no_other_job_meets_one() {
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let plain = Given::default();
    let (tenured, (), _) = tenure(&cycle, (&mut rig, &mut Doubled::new()), (1, &plain), |_| ());
    assert!(ended_clean(&tenured), "{tenured:?}");
    let (client, (shard, ..)) = crate::soak::gated_client(&cycle.setup.lock).unwrap();
    let read = shard_read(&cycle.setup);
    let (own, volume, session) = (Target::of(read.value()), read.value().active, 1);
    let told: &'static Mutex<Vec<(Point, Option<u64>)>> = Box::leak(Box::default());
    let hook: LaneHook = Box::leak(Box::new(move |point| {
        told.lock().unwrap().push((point, None));
        if point == Point::PageReturned(0) {
            let asked = move |read: Result<Read<CoveragePage>, StoreError>| {
                let fence = read.unwrap().value().fence;
                told.lock().unwrap().last_mut().unwrap().1 = Some(fence);
            };
            PAGE_ASK.set(Some((Key::Page(shard, 0), Box::new(asked))));
        }
    }));
    let jobs = [
        Job::Page {
            requests: vec![PageRequest::reread(shard, 0)],
        },
        Job::PageStep {
            requests: vec![PageRequest::reread(shard, 0)],
            possible: PossiblyNamed::new((shard, session), warm_sim::layout(), None),
            read,
            own,
            bounds: SuffixBounds {
                limits: SuffixLimits {
                    flush_ns: 1,
                    queue_blocks: 8,
                    oldest_ns: 1 << 40,
                    uncertified: 16,
                    rest_ns: 50_000_000,
                },
                step: 6,
                margin: 5,
            },
            holds: (1_000, 4_000),
        },
        Job::View {
            volume,
            shard,
            sent_at: 7,
            paired: false,
        },
        Job::Mark,
    ];
    let storage = warm_sim::storage(1);
    LANE_HOOK.set(Some(hook));
    let mut kinds = Vec::new();
    std::thread::scope(|scope| {
        let (gate, cpus) = (HostGate::qualified(), CpuSet::current().unwrap());
        let mut lane = Lane::start(&gate, scope, &mut Some(client), &storage, cpus).unwrap();
        for job in jobs {
            lane.submit(job).unwrap();
            kinds.push(match lane.wait().unwrap() {
                Done::Page { .. } => "page",
                Done::PageStep { .. } => "page-step",
                Done::View { .. } => "view",
                Done::Marked => "mark",
                other => panic!("{other:?}"),
            });
        }
        drop(lane.end());
    });
    assert_eq!(kinds, ["page", "page-step", "view", "mark"]);
    let once = [
        (Point::PageSubmitted(0), None),
        (Point::PageReturned(0), Some(page(&cycle).value().fence)),
    ];
    assert_eq!(*told.lock().unwrap(), [once, once].concat());
}

/// The page alone proves an instant. A page that excludes the version under an earlier tenure's fence is an earlier
/// tenure's page, and a page with the fence and no exclusion is the one that the bring-up wrote.
#[test]
fn a_page_proves_the_hold_by_its_exclusion_and_behind_the_write_by_this_tenure_s_fence_too() {
    let acts = super::super::commands_tests::acts();
    let act = acts.steps().find(|act| act.op == Op::Invalidate).unwrap();
    let (key, named) = (key_bytes(act.key), (act.key, act.version));
    let of = |fence: u64, high: Option<u64>| {
        let interval = |high| Interval::new(CacheVersion(1), CacheVersion(high)).unwrap();
        let entries: Vec<_> = high.map(|high| (key, interval(high))).into_iter().collect();
        CoveragePage {
            fence,
            entries: encode_entries(&entries),
            ..CoveragePage::default()
        }
    };
    let rows = [
        (of(SESSION, None), [true, false]),
        (of(SESSION, Some(act.version)), [false, true]),
        (of(SESSION - 1, Some(act.version)), [false, false]),
        (of(SESSION - 1, None), [true, false]),
    ];
    for (page, expected) in rows {
        let proved = SIDES.map(|side| side.proved(&page, SESSION, named));
        assert_eq!(proved, expected, "{page:?}");
    }
}

#[test]
fn a_lane_holds_at_each_side_of_the_first_invalidation_s_page_write_while_the_owner_serves_reads() {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::unseen::a_lane_holds_at_each_side_of_the_first_invalidation_s_page_write_while_the_owner_serves_reads";
    crate::exact_child::run(id, CHILD, || {
        for side in SIDES {
            let (cycle, given) = (Cycle::new(), given(side));
            let (acts, gone, dir) = (&cycle.acts, gone(&cycle.acts), cycle.dir());
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let of = (&mut rig, &mut Doubled::new());
            let (first, answered, parks) =
                tenure_as(&cycle, of, (1, &given), untouched(), &THREADED, |kill| {
                    let mut remote = remote(dir).unwrap();
                    for act in acts.steps().take(KEYS as usize) {
                        assert_eq!(sent(&mut remote, acts, act), Replied::Acked);
                    }
                    serves(&mut remote, acts, None);
                    let answered = sent(&mut remote, acts, gone);
                    for _ in 0..3 {
                        serves(&mut remote, acts, Some(gone.key));
                    }
                    kill.store(true, Ordering::Release);
                    answered
                });
            assert_eq!((first.open, parks), (Opened::Cold, 0), "{first:?}");
            assert_eq!(
                answered,
                Replied::Error,
                "the lane holds: no acknowledgment"
            );
            let record = cycle.record(1).expect("the record of the hold");
            let write = record.page_write.expect("the member of the page write");
            let expected = PageWrite {
                point: side,
                page: 0,
                committed: side == Side::Behind,
                removal: Removal {
                    key: gone.key,
                    version: gone.version,
                    persisted: write.removal.persisted,
                },
            };
            assert_eq!(write, expected);
            let stated = (record.instant.as_str(), record.ask, record.acked);
            assert_eq!(stated, (side.word(), None, KEYS));
            let page = page(&cycle);
            assert_eq!(page.value().fence, record.session, "this tenure's page");
            let held = entries(&page, gone.key);
            let holds = |[low, high]: &[u64; 2]| (*low..=*high).contains(&gone.version);
            assert_eq!(
                held.iter().any(holds),
                side == Side::Behind,
                "{side:?}: {held:?}"
            );
        }
    });
}

/// Three jobs whose return proves nothing: a read of the page that fails on either side, and a page write that the
/// store refused. The hook of the case takes the page's file from the lane's one read at the armed side and gives it
/// back ahead of what follows, or arms the store's refusal of the next write.
#[test]
fn a_page_job_that_proves_no_hold_is_released_with_no_record_and_the_owner_acknowledges_and_serves_on()
 {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::unseen::a_page_job_that_proves_no_hold_is_released_with_no_record_and_the_owner_acknowledges_and_serves_on";
    crate::exact_child::run(id, CHILD, || {
        use std::os::unix::fs::PermissionsExt;
        for (side, refused) in [
            (Side::Ahead, false),
            (Side::Behind, false),
            (Side::Behind, true),
        ] {
            let (cycle, given) = (Cycle::new(), given(side));
            let (acts, gone, dir) = (&cycle.acts, gone(&cycle.acts), cycle.dir());
            let file = dir.join(STORE_DIR).join("page-1-0");
            let moded = |file: &Path, mode: u32| {
                std::fs::set_permissions(file, std::fs::Permissions::from_mode(mode)).unwrap();
            };
            let told: &'static Mutex<Vec<Point>> = Box::leak(Box::default());
            let reads: &'static Mutex<Vec<bool>> = Box::leak(Box::default());
            let wrapped = Cell::new(false);
            let wraps = || {
                if wrapped.get() {
                    return;
                }
                let Some(hook) = LANE_HOOK.take() else {
                    return;
                };
                wrapped.set(true);
                let file = file.clone();
                let spoiling = move |point: Point| {
                    let of_page = matches!(point, Point::PageSubmitted(_) | Point::PageReturned(_));
                    if of_page {
                        let mut told = told.lock().unwrap();
                        if refused && told.is_empty() {
                            FAULT.set(Some(Fault::WriteRefused));
                        }
                        told.push(point);
                    }
                    hook(point);
                    let Some((key, ask)) = PAGE_ASK.take() else {
                        return;
                    };
                    if !refused {
                        moded(&file, 0o640);
                    }
                    let file = file.clone();
                    let spoiled = move |read: Result<Read<CoveragePage>, StoreError>| {
                        moded(&file, 0o600);
                        reads.lock().unwrap().push(read.is_ok());
                        ask(read);
                    };
                    PAGE_ASK.set(Some((key, Box::new(spoiled))));
                };
                LANE_HOOK.set(Some(Box::leak(Box::new(spoiling))));
            };
            let hosting = Hosting {
                turn: &wraps,
                ..THREADED
            };
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let of = (&mut rig, &mut Doubled::new());
            let (tenured, (), _) =
                tenure_as(&cycle, of, (1, &given), untouched(), &hosting, |_| {
                    let mut remote = remote(dir).unwrap();
                    for act in acts.steps().take(KEYS as usize) {
                        assert_eq!(sent(&mut remote, acts, act), Replied::Acked);
                    }
                    let answered = sent(&mut remote, acts, gone);
                    assert_eq!(answered, Replied::Acked, "{side:?} {refused}");
                    serves(&mut remote, acts, Some(gone.key));
                });
            assert!(ended_clean(&tenured), "{side:?} {refused}: {tenured:?}");
            assert_eq!(cycle.record(1), None, "{side:?} {refused}: no hold stood");
            assert_eq!(
                *reads.lock().unwrap(),
                [refused],
                "{side:?}: one read of the page"
            );
            let told = told.lock().unwrap();
            let both = [Point::PageSubmitted(0), Point::PageReturned(0)];
            assert!(
                told.len() >= 2 && told.chunks(2).all(|pair| pair == both),
                "{told:?}"
            );
        }
    });
}

fn publish(dir: &Path, name: &str, text: &str) {
    state::publish(dir, name, text.as_bytes()).unwrap();
}

/// The record of a hold reads only with its own page write beside the word, and no other record states one.
#[test]
fn a_hold_at_a_page_write_reads_only_with_its_own_write_and_beside_its_own_flight() {
    let cycle = Cycle::new();
    let read = |record: &Record| {
        publish(cycle.dir(), &record_name("instant", 1), &line(record));
        Record::read(cycle.dir(), cycle.base(), 1)
    };
    for side in SIDES {
        let removal = Removal {
            key: 3,
            version: 1,
            persisted: false,
        };
        let write = PageWrite {
            point: side,
            page: 0,
            committed: side == Side::Behind,
            removal,
        };
        let hold = |change: &dyn Fn(&mut Record)| {
            let mut record = held_record(side.word(), (0, 0), &[]);
            record.page_write = Some(write);
            change(&mut record);
            record
        };
        let flying = |key: u64| {
            let removal = Removal { key, ..removal };
            Some(PageWrite { removal, ..write }.flight())
        };
        for whole in [hold(&|_| {}), hold(&|record| record.in_flight = flying(3))] {
            assert_eq!(read(&whole), Ok(Some(whole.clone())));
        }
        let other = SIDES.into_iter().find(|other| *other != side).unwrap();
        let of = |change: &dyn Fn(&mut PageWrite)| {
            hold(&|record| change(record.page_write.as_mut().unwrap()))
        };
        let torn = [
            hold(&|record| record.page_write = None),
            hold(&|record| record.in_flight = flying(4)),
            hold(&|record| record.ranges = vec![[4096, 8192]]),
            of(&|write| write.point = other),
            of(&|write| write.committed = !write.committed),
            of(&|write| write.page = 1),
            hold(&|record| record.instant = Instant::Streaming.word().to_owned()),
            hold(&|record| {
                (record.instant, record.ask) = (super::super::instants::ASKED.to_owned(), Some(1));
            }),
        ];
        for record in torn {
            read(&record).expect_err(&format!("{record:?}"));
        }
    }
}

/// A fill's connection that gives the invalidation the answer `says` in the place of the one that its owner gave,
/// once `relayed` stands, and counts the reads behind it.
struct Answering<'a, C> {
    call: C,
    says: Option<Replied>,
    relayed: &'a AtomicBool,
    reads: &'a AtomicU64,
}

impl<C: Call> Call for Answering<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut reply = self.call.call(request)?;
        if request.op == Op::Get {
            self.reads.fetch_add(1, Ordering::AcqRel);
        } else if request.op == Op::Invalidate {
            assert_eq!(reply.replied, Replied::Error, "the end of the wire's wait");
            let begun = Reading::now();
            while !self.relayed.load(Ordering::Acquire) && begun.elapsed() < SPAN {
                std::thread::sleep(Duration::from_millis(1));
            }
            reply.replied = self.says.take().unwrap_or(reply.replied);
        }
        Ok(reply)
    }
}

/// The lane's hold outlasts the wire's wait. The fill takes that one error for no act and waits on, and ends as a
/// fill whose owner was killed; an acknowledgment there or a refusal ends it at 1. No answer leaves a row.
#[test]
fn a_fill_at_each_instant_relays_the_hold_and_waits_behind_the_wire_s_own_end_and_writes_no_row() {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::unseen::a_fill_at_each_instant_relays_the_hold_and_waits_behind_the_wire_s_own_end_and_writes_no_row";
    crate::exact_child::run(id, CHILD, || {
        let rows = [
            (Side::Ahead, None, 0),
            (Side::Behind, None, 0),
            (Side::Behind, Some(Replied::Acked), 1),
            (Side::Behind, Some(Replied::Refused), 1),
        ];
        for (side, says, expected) in rows {
            let (cycle, given) = (Cycle::new(), given(side));
            let (exercise, waits) = (&cycle.exercise, says.is_none());
            let row = format!("{side:?} {says:?}");
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let of = (&mut rig, &mut Doubled::new());
            let (_, (exit, out, reads), _) =
                tenure_as(&cycle, of, (1, &given), untouched(), &THREADED, |kill| {
                    let relayed = Arc::new(AtomicBool::new(false));
                    let (reads, returned) = (AtomicU64::new(0), AtomicBool::new(false));
                    let mut out = Relayed::of(Instant::Unseen(side), &relayed);
                    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                        Ok(Answering {
                            call: commands::remote(exercise, acts, opening)?,
                            says,
                            relayed: &relayed,
                            reads: &reads,
                        })
                    };
                    let exit = std::thread::scope(|threads| {
                        let fill = threads.spawn(|| {
                            let _returned = Raised(&returned);
                            let timing: Timing<'_> =
                                (&mut clock_us, &mut |pace| std::thread::sleep(pace));
                            filling(exercise, own_euid(), &given, connect, timing, &mut out)
                        });
                        let begun = Reading::now();
                        let ended = || returned.load(Ordering::Acquire);
                        let waited = || reads.load(Ordering::Acquire) >= 3;
                        while !ended() && !waited() && begun.elapsed() < SPAN {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        assert_eq!(ended(), !waits, "{row}: behind the wire's own end");
                        kill.store(true, Ordering::Release);
                        fill.join().unwrap()
                    });
                    let reads = reads.load(Ordering::Acquire);
                    (exit, String::from_utf8(out.text).unwrap(), reads)
                });
            let record = cycle.record(1).expect("the record of the hold");
            let lines: Vec<&str> = out.lines().filter(|line| !line.is_empty()).collect();
            let held = format!("HELD {}", line(&record).trim_end());
            let word = format!("INSTANT {}", side.word());
            assert_eq!((exit, lines), (expected, vec![&*held, &*word]), "{row}");
            assert_eq!(reads > 0, waits, "{row}: {reads} reads");
            let rows = cycle.ledger().lines;
            assert_eq!(
                rows.len() as u64,
                KEYS,
                "{row}: a row for each acknowledged fill"
            );
            assert!(rows.iter().all(|row| row.op == Op::Fill), "{row}: {rows:?}");
        }
    });
}

/// An acknowledgment that came ahead of the relay keeps its row, and no record is relayed as a hold behind it.
#[test]
fn an_acknowledgment_ahead_of_the_relay_closes_the_fill_s_word_and_each_other_reply_passes_as_it_came()
 {
    struct Silent;
    impl Call for Silent {
        fn call(&mut self, _: Request) -> Result<Reply, String> {
            panic!("no read stands behind a reply ahead of the relay")
        }
    }
    let acts = super::super::commands_tests::acts();
    let gone = acts.steps().find(|act| act.op == Op::Invalidate).unwrap();
    let fill = acts.steps().next().unwrap();
    for (act, said, closes) in [
        (gone, Replied::Acked, true),
        (gone, Replied::Error, false),
        (gone, Replied::Refused, false),
        (fill, Replied::Acked, false),
    ] {
        let word = std::sync::OnceLock::new();
        let reply = Ok(Reply {
            session: SESSION,
            replied: said.clone(),
        });
        let now = || Some(0);
        let taken = replied(&mut Silent, asked(&acts, act), reply, &word, (&now, 1));
        assert_eq!(taken.unwrap().replied, said, "{act:?}");
        assert_eq!(
            matches!(word.get(), Some(Word::Closed)),
            closes,
            "{act:?} {said:?}"
        );
    }
}

/// Start 1 holds at `side` under a `fill` and is killed there, and `judge` runs beside start 2, which opens warm, with
/// the entry that its owner wrote.
fn judged<T: Send>(
    cycle: &Cycle,
    side: Side,
    judge: impl FnOnce(&Record, &Adopted) -> T + Send,
) -> T {
    let (given, exercise, dir) = (given(side), &cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let of = (&mut rig, &mut doubled);
    let (_, ((exit, out), live), _) =
        tenure_as(cycle, of, (1, &given), untouched(), &THREADED, |kill| {
            driven(exercise, &given, kill)
        });
    assert_eq!(
        (exit, live),
        (0, true),
        "the hold stood as the fill waited: {out}"
    );
    assert_eq!(
        cycle.ledger().lines.len() as u64,
        KEYS,
        "no row of the invalidation"
    );
    let record = cycle.record(1).unwrap();
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (base, plain) = (cycle.base(), Given::default());
    let (second, judged, _) = tenure(cycle, (&mut rig, &mut doubled), (2, &plain), |_| {
        let entry = recorded(dir, Adopted::KIND, 2, base).unwrap();
        judge(
            &record,
            &entry.expect("the entry stands ahead of the socket"),
        )
    });
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    judged
}

/// The session that the open record of start `ordinal` names.
fn stated_session(dir: &Path, ordinal: u64) -> u64 {
    let text = state::read(dir, &record_name("open", ordinal))
        .unwrap()
        .unwrap();
    let open: Value = serde_json::from_str(text.trim_end()).unwrap();
    open["session"].as_u64().unwrap()
}

/// What the page of the store holds for the key behind the second start, by the page's codec alone, is what that
/// start's recovery adopted: nothing where the write was never made, and the version where it committed.
#[test]
fn the_next_owner_records_what_its_recovery_adopted_behind_a_kill_at_each_side() {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::unseen::the_next_owner_records_what_its_recovery_adopted_behind_a_kill_at_each_side";
    crate::exact_child::run(id, CHILD, || {
        for side in SIDES {
            let cycle = Cycle::new();
            let dir = cycle.dir();
            let (removal, entry, session) = judged(&cycle, side, |record, entry| {
                let removal = record.page_write.unwrap().removal;
                (removal, entry.clone(), stated_session(dir, 2))
            });
            let named = (entry.session, entry.earlier, entry.key, entry.version);
            assert_eq!(named, (session, 1, removal.key, removal.version));
            assert_eq!(entry.intervals, entries(&page(&cycle), removal.key));
            let holds = |[low, high]: &[u64; 2]| (*low..=*high).contains(&removal.version);
            let held = entry.intervals.iter().any(holds);
            assert_eq!(
                (held, entry.excludes),
                (side == Side::Behind, held),
                "{entry:?}"
            );
        }
    });
}

/// What one `check` of start 2 gave: its exit, the `ok` and the code of its `RESULT`, where it printed one, and its
/// report.
struct Checked {
    exit: i32,
    result: Option<(bool, String)>,
    report: Value,
}

impl Checked {
    /// Runs `check` over a connection that answers the read of a key as `hit` states, and with other bytes in the hit
    /// of `other`.
    fn of(exercise: &Exercise, hit: Option<(u64, Vec<u8>)>, other: Option<u64>) -> Self {
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = Changing {
                call: commands::remote(exercise, acts, opening)?,
                miss: None,
                other,
                sent: None,
            };
            Ok(Stale { call, hit })
        };
        let (exit, result, report) = check_over(exercise, connect, 2);
        let code = |result: &Value| {
            let code = result["reason_code"].as_str().unwrap().to_owned();
            (result["ok"].as_bool().unwrap(), code)
        };
        Self {
            exit,
            result: result.is_object().then(|| code(&result)),
            report,
        }
    }

    fn failed(&self, code: &str) {
        let stated = (self.exit, self.result.clone());
        assert_eq!(
            stated,
            (0, Some((false, code.to_owned()))),
            "{}",
            self.report
        );
        assert_eq!(
            self.report["result"]["reason_code"], code,
            "{}",
            self.report
        );
        assert_eq!(self.report["no_result"], Value::Null, "{}", self.report);
    }

    /// Requires no result, for a reason that holds `text`.
    fn withheld(&self, text: &str) {
        assert_eq!((self.exit, &self.result), (1, &None), "{}", self.report);
        assert_eq!(self.report["result"], Value::Null, "{}", self.report);
        let why = self.report["no_result"].as_str().unwrap();
        assert!(why.contains(text), "{}", self.report);
    }

    fn answered(&self) -> (&Value, &Value) {
        let member = &self.report["page_write"];
        (&member["answer"], &member["adopted"]["excludes"])
    }

    /// Requires the hold and the entry in the report as the two owners wrote them.
    fn states(&self, record: &Record, entry: &Adopted) {
        let member = &self.report["page_write"];
        let written = [
            serde_json::to_value(record.page_write),
            serde_json::to_value(entry),
        ];
        assert_eq!(
            [&member["hold"], &member["adopted"]],
            written.each_ref().map(|of| of.as_ref().unwrap())
        );
    }
}

/// A key of the pattern other than `key`.
fn another(acts: &Acts, key: u64) -> Option<u64> {
    acts.steps().map(|act| act.key).find(|other| *other != key)
}

/// Each history that fails behind a committed write, and its counterpart that passes. The ledger holds no row of the
/// invalidation in any of them, so a judge that asks for one passes the served version; a judge that reads a miss as
/// an adoption passes the third; and a judge that takes the hold from the job's return passes the cycle whose record
/// shows no committed page.
#[test]
fn a_check_behind_a_committed_unanswered_write_fails_a_served_version_and_an_unadopted_exclusion() {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::unseen::a_check_behind_a_committed_unanswered_write_fails_a_served_version_and_an_unadopted_exclusion";
    crate::exact_child::run(id, CHILD, || {
        let cycle = Cycle::new();
        let (exercise, dir, acts) = (&cycle.exercise, cycle.dir(), &cycle.acts);
        let (served, unadopted) = ("check:unanswered-commit-served", "check:adopted-coverage");
        judged(&cycle, Side::Behind, |record, entry| {
            let removal = record.page_write.unwrap().removal;
            let bytes = acts.content(removal.key, removal.version);
            let hit = || Some((removal.key, bytes.clone()));
            let (miss, held) = (json!("miss"), json!("hit"));

            let passed = Checked::of(exercise, None, None);
            let ok = (passed.exit, passed.result.as_ref().map(|(ok, _)| *ok));
            assert_eq!(ok, (0, Some(true)), "{}", passed.report);
            assert_eq!(passed.answered(), (&miss, &json!(true)));
            passed.states(record, entry);
            let missed = ["missed_failing", "missed_passing"].map(|of| passed.report[of].clone());
            assert_eq!(
                missed,
                [json!(0), json!(1)],
                "the key stays out of the missed fills"
            );
            let failed = Checked::of(exercise, hit(), None);
            failed.failed(served);
            assert_eq!(failed.answered(), (&held, &json!(true)));

            let name = record_name(Adopted::KIND, 2);
            let mut lacking = entry.clone();
            (lacking.intervals, lacking.excludes) = (Vec::new(), false);
            publish(dir, &name, &line(&lacking));
            let failed = Checked::of(exercise, None, None);
            failed.failed(unadopted);
            assert_eq!(failed.answered(), (&miss, &json!(false)));
            let both = Checked::of(exercise, hit(), None);
            both.failed(served);
            assert_eq!(
                both.answered(),
                (&held, &json!(false)),
                "the entry stands beside it"
            );

            let mut foreign = entry.clone();
            foreign.session += 1;
            publish(dir, &name, &line(&foreign));
            Checked::of(exercise, None, None).withheld("another session");
            std::fs::remove_file(dir.join(&name)).unwrap();
            Checked::of(exercise, None, None).withheld("no cell-adopted.2 stands");
            Checked::of(exercise, hit(), None).failed(served);
            publish(dir, &name, &line(entry));
            Checked::of(exercise, None, another(acts, removal.key)).failed("check:1");

            let held = record_name("instant", 1);
            let mut waited = record.clone();
            waited.in_flight = None;
            publish(dir, &held, &line(&waited));
            let behind = Checked::of(exercise, None, None);
            assert_eq!(behind.result, passed.result, "the wire's wait ended first");
            let mut returned = record.clone();
            returned.page_write.as_mut().unwrap().committed = false;
            publish(dir, &held, &line(&returned));
            Checked::of(exercise, hit(), None).withheld("no hold writes");
            std::fs::remove_file(dir.join(&held)).unwrap();
            Checked::of(exercise, None, None).withheld("");
            publish(dir, &held, &line(record));

            let open = record_name("open", 1);
            let stands = std::fs::read_to_string(dir.join(&open)).unwrap();
            std::fs::remove_file(dir.join(&open)).unwrap();
            Checked::of(exercise, None, None).withheld("an instant of a page write");
            publish(dir, &open, &stands);
            let again = Checked::of(exercise, None, None);
            assert_eq!(again.result, passed.result, "the records as they stood");
        });
    });
}

/// Ahead of the write no rule judges the key, whatever it answers. An entry that excludes the version is evidence of a
/// write that the record says was never made, and a standing failure is named ahead of every other reason.
#[test]
fn a_check_behind_a_write_held_ahead_of_its_request_gives_no_result_and_states_what_it_read() {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::unseen::a_check_behind_a_write_held_ahead_of_its_request_gives_no_result_and_states_what_it_read";
    crate::exact_child::run(id, CHILD, || {
        let cycle = Cycle::new();
        let (exercise, dir, acts) = (&cycle.exercise, cycle.dir(), &cycle.acts);
        judged(&cycle, Side::Ahead, |record, entry| {
            let removal = record.page_write.unwrap().removal;
            let bytes = acts.content(removal.key, removal.version);
            let plain = Checked::of(exercise, None, None);
            plain.withheld(UNJUDGED);
            plain.states(record, entry);
            assert!([json!("hit"), json!("miss")].contains(plain.answered().0));
            let hit = Checked::of(exercise, Some((removal.key, bytes)), None);
            hit.withheld(UNJUDGED);
            assert_eq!(hit.answered(), (&json!("hit"), &json!(false)));

            let name = record_name(Adopted::KIND, 2);
            let mut written = entry.clone();
            written.intervals = vec![[removal.version, removal.version]];
            written.excludes = true;
            publish(dir, &name, &line(&written));
            Checked::of(exercise, None, another(acts, removal.key)).withheld("check:1 fails");
            Checked::of(exercise, None, None).withheld("adopted an exclusion");
            std::fs::remove_file(dir.join(&name)).unwrap();
            Checked::of(exercise, None, None).withheld("no cell-adopted.2 stands");
        });
    });
}

/// The rules of a hold at a page write read the recovery directly behind it. Behind a later interruption they judge
/// nothing, and the standing verdict alone would pass the cycle.
#[test]
fn an_earlier_start_armed_at_a_page_write_withholds_the_result_behind_a_later_interruption() {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let (plain, armed) = behind_two_kills(&cycle, || {
        let plain = check_with(exercise, None, 3);
        arm(dir, base, 1, Instant::Unseen(Side::Behind));
        (plain, check_with(exercise, None, 3))
    });
    assert_eq!((plain.0, &plain.1["ok"]), (0, &json!(true)), "{}", plain.2);
    assert_eq!((armed.0, &armed.1), (1, &Value::Null), "{}", armed.2);
    let why = armed.2["no_result"].as_str().unwrap();
    let rule =
        "start 1 was armed with invalidation-committed-unanswered, an instant of a page write";
    assert!(why.starts_with(rule), "{why}");
}
