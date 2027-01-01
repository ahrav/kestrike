//! These tests exercise `Fresh::resume` when the first acquisition stops between its bump and Acquire.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use super::twin::{Life, Seam, Stands};
use super::*;
use crate::failover::fresh::resume::Hold;
use crate::failover::poll::Verdict;
use crate::failover::records::{
    ATTEMPTS_MAX, Ancestry, CreationSource, Lineage, Modification, NamedCheckpoint, PageFormat,
    Reach, Record, Suffix,
};
use crate::net::ownership::ShardGeneration;
use crate::storage::LSN_LIMIT;
use crate::storage::SessionRefusal;
use crate::storage::store::{Outcome, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    /// The resume's admission passes whatever fence page 0 holds.
    NoPageCheck,
}

thread_local! {
    static PLANTED: Cell<Option<Plant>> = const { Cell::new(None) };
}

pub(crate) fn planted(plant: Plant) -> bool {
    PLANTED.with(Cell::get) == Some(plant)
}

struct Planted;

fn plant(plant: Plant) -> Planted {
    PLANTED.with(|planted| planted.set(Some(plant)));
    Planted
}

impl Drop for Planted {
    fn drop(&mut self) {
        PLANTED.with(|planted| planted.set(None));
    }
}

type Resumed = Result<Result<Activated, Refused>, Hold>;

struct Ended {
    store: Shared,
    log: Log,
    local: Records,
    card: Card,
    refusals: Refusals,
}

/// `ended` stops the first acquisition after `FULL[stop_at]`.
fn ended(stop_at: usize) -> Ended {
    let store = store(shard_record(0), volume_record());
    let log = Log::default();
    let mut card = Card {
        stop_at: Some(stop_at),
        ..Card::new(&log)
    };
    let mut local = records(&log);
    run(&store, &mut plane(), &mut local, &mut card).expect_err("the process stops");
    assert_eq!(*log.borrow(), FULL[..=stop_at]);
    assert_eq!(shard_now(&store), shard_record(1));
    assert!(!local.refused);
    card.stop_at = None;
    log.borrow_mut().clear();
    Ended {
        store,
        log,
        local,
        card,
        refusals: Refusals::default(),
    }
}

impl Ended {
    fn resume(&mut self) -> Resumed {
        self.resume_listed(&mut plane())
    }

    fn resume_listed(&mut self, plane: &mut Plane) -> Resumed {
        let mut client = client(&self.store);
        fresh().resume(
            &mut client,
            plane,
            &mut self.local,
            &mut self.card,
            &mut self.refusals,
        )
    }

    fn restart_refuses_unheld(&mut self) {
        let refused =
            restart_run(&self.store, &self.local, &mut self.card).expect_err("nobody holds");
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (restart::Check::Unheld, None, Some(own_target()))
        );
        assert_eq!(*self.log.borrow(), ["start", "ready", "host", "report"]);
        self.log.borrow_mut().clear();
    }

    fn commits(&self, key: Key) -> usize {
        self.store.0.borrow().commit_count(&key)
    }

    fn received(&self) -> u64 {
        self.store.0.borrow().received()
    }

    fn writes(&self) -> Vec<usize> {
        let pages = (0..shard_record(0).pages.get()).map(|page| Key::Page(shard(), page));
        [Key::Shard(shard()), Key::Volume(volume_id())]
            .into_iter()
            .chain(pages)
            .map(|key| self.commits(key))
            .collect()
    }
}

fn raw(store: &Shared, key: Key, value: Vec<u8>) {
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let write = Write::Exact {
        expect: item.version,
        value,
    };
    let written = Store::write(&mut store.clone(), &key, &write);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
}

fn edited<R: Record>(store: &Shared, key: Key, edit: impl FnOnce(R) -> R) {
    let item = store.0.borrow().current(&key).cloned().unwrap();
    raw(store, key, edit(R::decode(&item.value).unwrap()).encode());
}

fn shard_edit(store: &Shared, edit: impl FnOnce(ShardRecord) -> ShardRecord) {
    edited(store, Key::Shard(shard()), edit);
}

fn volume_edit(store: &Shared, edit: impl FnOnce(VolumeRecord) -> VolumeRecord) {
    edited(store, Key::Volume(volume_id()), edit);
}

fn fence_page(store: &Shared, page: u16, fence: u64) {
    edited(store, Key::Page(shard(), page), |held: CoveragePage| {
        CoveragePage { fence, ..held }
    });
}

fn fence_of(store: &Shared, page: u16) -> u64 {
    let read = client(store).read::<CoveragePage>(Key::Page(shard(), page));
    read.unwrap().value().fence
}

fn entries_of_key_zero(count: u64) -> Vec<u8> {
    use crate::storage::CacheVersion;
    use crate::storage::page_coverage::{Interval, encode_entries};
    let entries: Vec<_> = (0..count)
        .map(|at| {
            let (low, high) = (CacheVersion(10 * at + 1), CacheVersion(10 * at + 2));
            ([0; 32], Interval::new(low, high).unwrap())
        })
        .collect();
    encode_entries(&entries)
}

fn malform(store: &Shared, edit: impl FnOnce(&mut CoveragePage)) {
    edited(store, Key::Page(shard(), 0), |mut page: CoveragePage| {
        page.fence = session(generation() - 1, 4);
        edit(&mut page);
        page
    });
}

fn session(generation: u64, epoch: u64) -> u64 {
    (generation << 32) | epoch
}

fn generation() -> u64 {
    shard_record(0).generation.get()
}

#[test]
fn a_resume_activates_behind_an_end_between_the_bump_and_the_acquire() {
    let behind_bump = &[
        "report", "register", "acquire", "report", "look", "write", "read",
    ][..];
    let behind_register = &["report", "acquire", "report", "look", "write", "read"][..];
    for (stop_at, commands) in [(2, behind_bump), (4, behind_register)] {
        let mut ended = ended(stop_at);
        ended.restart_refuses_unheld();
        let Ok(Ok(activated)) = ended.resume() else {
            panic!("stop at {stop_at}: the resume did not activate");
        };
        assert_eq!(*ended.log.borrow(), commands, "stop at {stop_at}");
        assert_eq!(
            (
                activated.session().target(),
                activated.session().epoch().get()
            ),
            (Target::of(&shard_record(2)), 4),
            "stop at {stop_at}: the session is the resume's own bump's"
        );
        assert_eq!(
            shard_now(&ended.store),
            shard_record(2),
            "stop at {stop_at}"
        );
        assert!(!ended.local.refused, "stop at {stop_at}");
        assert!(activated.fencing().coverage().is_some());
        for page in 0..shard_record(0).pages.get() {
            assert_eq!(
                fence_of(&ended.store, page),
                activated.session().get(),
                "stop at {stop_at}: page {page}"
            );
        }
        assert_eq!(activated.recorded, vec![own()], "stop at {stop_at}");
    }
}

type Arrange = Box<dyn Fn(&mut Ended, &mut Plane)>;
type Judged = Box<dyn Fn(&Hold) -> bool>;

fn row(
    name: &'static str,
    arrange: impl Fn(&mut Ended, &mut Plane) + 'static,
    judged: impl Fn(&Hold) -> bool + 'static,
    reports: usize,
) -> (&'static str, Arrange, Judged, usize) {
    (name, Box::new(arrange), Box::new(judged), reports)
}

fn record_rows() -> Vec<(&'static str, Arrange, Judged, usize)> {
    use crate::storage::store_tests::{ending_at, instance_reach};
    let other = Host::new(SPARE).unwrap();
    let named = NamedCheckpoint {
        slot: 0,
        session: session(generation(), 2),
        capture: 1,
        units: 1,
    };
    vec![
        row(
            "a record of single reach",
            |ended, _| shard_edit(&ended.store, instance_reach),
            |hold| *hold == Hold::Reach(Reach::Instance),
            0,
        ),
        row(
            "E = 0",
            |ended, _| {
                shard_edit(&ended.store, |record| ShardRecord {
                    attempts: 0,
                    ..record
                })
            },
            |hold| *hold == Hold::Tenure,
            0,
        ),
        row(
            "another owner",
            move |ended, _| {
                shard_edit(&ended.store, |record| ShardRecord {
                    owner: other,
                    ..record
                });
            },
            |hold| *hold == Hold::Tenure,
            0,
        ),
        row(
            "another active volume",
            |ended, _| {
                shard_edit(&ended.store, |record| ShardRecord {
                    active: spare_id(),
                    spare: None,
                    ..record
                });
            },
            |hold| *hold == Hold::Tenure,
            0,
        ),
        row(
            "a named checkpoint",
            move |ended, _| {
                shard_edit(&ended.store, |record| ShardRecord {
                    checkpoint: Some(named),
                    ..record
                });
            },
            |hold| *hold == Hold::Served,
            0,
        ),
        row(
            "a suffix beside a checkpoint",
            |ended, _| shard_edit(&ended.store, |record| ending_at(record, LSN_LIMIT - 1)),
            |hold| *hold == Hold::Served,
            0,
        ),
        row(
            "a suffix with no checkpoint",
            |ended, _| {
                let suffix = Suffix {
                    session: session(generation(), 2),
                    start: 0,
                    certified: 3,
                    end: 3,
                };
                shard_edit(&ended.store, |record| ShardRecord {
                    ancestry: Ancestry::new(&[suffix]).unwrap(),
                    ..record
                });
            },
            |hold| *hold == Hold::Served,
            0,
        ),
        row(
            "an exhausted attempt counter",
            |ended, _| {
                shard_edit(&ended.store, |record| ShardRecord {
                    attempts: ATTEMPTS_MAX,
                    ..record
                });
            },
            |hold| *hold == Hold::Exhausted(SessionRefusal::AttemptsExhausted),
            0,
        ),
        row(
            "an exhausted generation",
            |ended, _| {
                shard_edit(&ended.store, |record| ShardRecord {
                    generation: ShardGeneration::new(u64::from(u32::MAX)).unwrap(),
                    ..record
                });
            },
            |hold| *hold == Hold::Exhausted(SessionRefusal::GenerationExhausted),
            0,
        ),
        row(
            "a volume read that returns no value",
            |ended, _| ended.store.schedule(Arm::Unavailable),
            |hold| *hold == Hold::Records(StoreError::Unavailable),
            0,
        ),
        row(
            "a shard read that returns no value",
            |ended, _| {
                for arm in [Arm::Pass, Arm::Unavailable] {
                    ended.store.schedule(arm);
                }
            },
            |hold| *hold == Hold::Records(StoreError::Unavailable),
            0,
        ),
        row(
            "a page cap below the empty page",
            |ended, _| {
                shard_edit(&ended.store, |record| ShardRecord {
                    page_cap: std::num::NonZeroU32::new(1).unwrap(),
                    ..record
                });
            },
            |hold| *hold == Hold::PageCap,
            0,
        ),
    ]
}

fn volume_rows() -> Vec<(&'static str, Arrange, Judged, usize)> {
    let another = Shard::new(shard().get() + 1).unwrap();
    let other = Host::new(SPARE).unwrap();
    let retires = |hold: &Hold, trigger: fn(&Trigger) -> bool| matches!(hold, Hold::Poll(Verdict::Retire(retirement)) if trigger(retirement.trigger()));
    vec![
        row(
            "a volume record that names another shard",
            move |ended, _| {
                volume_edit(&ended.store, |held| VolumeRecord {
                    shard: Some(another),
                    ..held
                });
            },
            |hold| *hold == Hold::Foreign,
            0,
        ),
        row(
            "a volume record that names no shard",
            |ended, _| {
                volume_edit(&ended.store, |held| VolumeRecord {
                    shard: None,
                    ..held
                });
            },
            |hold| *hold == Hold::Poll(Verdict::Deposed),
            0,
        ),
        row(
            "a second listed attachment",
            |_, plane| {
                let listed = plane.listed.get_mut(&volume_id()).unwrap();
                listed.push(FOREIGN.to_owned());
            },
            move |hold| retires(hold, |trigger| matches!(trigger, Trigger::Attachment(_))),
            0,
        ),
        row(
            "a listing that was not read",
            |_, plane| plane.down = 1,
            |hold| *hold == Hold::Poll(Verdict::Unobserved),
            0,
        ),
        row(
            "a second host's attach event",
            move |ended, _| {
                volume_edit(&ended.store, |mut held| {
                    held.push(EventKind::Attach, other, ERA).unwrap();
                    held
                });
            },
            move |hold| retires(hold, |trigger| *trigger == Trigger::Events),
            0,
        ),
        row(
            "a volume made from a snapshot",
            |ended, _| {
                volume_edit(&ended.store, |held| VolumeRecord {
                    lineage: Lineage::Snapshot,
                    ..held
                });
            },
            |hold| *hold == Hold::Origin,
            0,
        ),
        row(
            "a volume another path created",
            |ended, _| {
                volume_edit(&ended.store, |held| VolumeRecord {
                    source: CreationSource::Foreign,
                    ..held
                });
            },
            |hold| *hold == Hold::Origin,
            0,
        ),
        row(
            "a local record of another instance",
            |ended, _| {
                ended.local.record = Some(crate::failover::assignment_tests::other_record());
            },
            |hold| *hold == Hold::Local(Local::Binding),
            0,
        ),
        row(
            "no enrolled pair",
            |ended, _| {
                volume_edit(&ended.store, |mut held| {
                    held.pairs.clear();
                    held
                });
            },
            |hold| *hold == Hold::Local(Local::Unenrolled),
            0,
        ),
        row(
            "a missing local record",
            |ended, _| ended.local.record = None,
            |hold| *hold == Hold::Local(Local::Absent),
            0,
        ),
        row(
            "a retained refusal",
            |ended, _| ended.local.refused = true,
            |hold| *hold == Hold::Local(Local::Retained),
            0,
        ),
        row(
            "an enrolled pair other than the local record's",
            |ended, _| {
                volume_edit(&ended.store, |mut held| {
                    held.pairs[0].pair = foreign();
                    held
                });
            },
            |hold| *hold == Hold::Local(Local::Altered),
            0,
        ),
    ]
}

fn device_rows() -> Vec<(&'static str, Arrange, Judged, usize)> {
    let holds = |card: &mut Card, pair: Pair| {
        card.entries.retain(|entry| entry.pair != pair);
        card.entries.push(registrant(pair, 9, true));
        card.rtype = 2;
    };
    vec![
        row(
            "a page 0 that does not decode",
            |ended, _| raw(&ended.store, Key::Page(shard(), 0), vec![0; 3]),
            |hold| matches!(hold, Hold::Page(StoreError::Codec(_))),
            0,
        ),
        row(
            "a page 0 read that returns no value",
            |ended, _| {
                for arm in [Arm::Pass, Arm::Pass, Arm::Unavailable] {
                    ended.store.schedule(arm);
                }
            },
            |hold| *hold == Hold::Page(StoreError::Unavailable),
            0,
        ),
        row(
            "a page 0 whose entry bytes are no entries",
            |ended, _| malform(&ended.store, |page| page.entries = vec![0; 7]),
            |hold| *hold == Hold::Malformed,
            0,
        ),
        row(
            "a page 0 that reads saturated beside an entry",
            |ended, _| {
                malform(&ended.store, |page| {
                    page.saturated = true;
                    page.entries = entries_of_key_zero(1);
                });
            },
            |hold| *hold == Hold::Malformed,
            0,
        ),
        row(
            "a page 0 with more intervals of one key than the bound",
            |ended, _| malform(&ended.store, |page| page.entries = entries_of_key_zero(5)),
            |hold| *hold == Hold::Malformed,
            0,
        ),
        // In format 2 the page is well formed: its format alone makes it name other keys than the tenure's.
        row(
            "a page 0 of format 1 that reads saturated and holds no entry",
            |ended, _| {
                malform(&ended.store, |page| {
                    page.format = PageFormat::Prefix;
                    page.saturated = true;
                    page.entries = Vec::new();
                });
            },
            |hold| *hold == Hold::Malformed,
            0,
        ),
        row(
            "a Report that fails",
            |ended, _| ended.card.fail = Some("report"),
            |hold| *hold == Hold::Report(Failed(None)),
            1,
        ),
        row(
            "a Report that does not parse",
            |ended, _| ended.card.report_override = Some(vec![0; 8]),
            |hold| matches!(hold, Hold::Unparsed(_)),
            1,
        ),
        row(
            "the own pair holding",
            move |ended, _| holds(&mut ended.card, own()),
            |hold| *hold == Hold::Held,
            1,
        ),
        row(
            "another pair holding",
            move |ended, _| holds(&mut ended.card, foreign()),
            |hold| *hold == Hold::Held,
            1,
        ),
        row(
            "a Report of type 0 whose own row carries the holder flag",
            |ended, _| {
                ended.card.entries = vec![registrant(own(), 1, true)];
                ended.card.rtype = 0;
            },
            |hold| *hold == Hold::Registrants,
            1,
        ),
        row(
            "two registrations of the own pair",
            |ended, _| {
                ended.card.entries = vec![registrant(own(), 1, false), registrant(own(), 2, false)];
            },
            |hold| *hold == Hold::Registrants,
            1,
        ),
        row(
            "another pair registered",
            |ended, _| ended.card.entries.push(registrant(foreign(), 9, false)),
            |hold| *hold == Hold::Registrants,
            1,
        ),
    ]
}

#[test]
fn each_admission_term_holds_the_resume_with_no_write_and_no_register_or_acquire() {
    let rows = record_rows()
        .into_iter()
        .chain(volume_rows())
        .chain(device_rows());
    for (name, arrange, judged, reports) in rows {
        for stop_at in [2, 4] {
            let mut ended = ended(stop_at);
            let mut plane = plane();
            arrange(&mut ended, &mut plane);
            let (record, held, writes, received) = (
                shard_now_raw(&ended.store),
                ended
                    .store
                    .0
                    .borrow()
                    .current(&Key::Volume(volume_id()))
                    .cloned(),
                ended.writes(),
                ended.received(),
            );
            let Err(hold) = ended.resume_listed(&mut plane) else {
                panic!("{name}, stop at {stop_at}: the resume ran");
            };
            assert!(judged(&hold), "{name}, stop at {stop_at}: {hold:?}");
            assert_eq!(
                *ended.log.borrow(),
                vec!["report"; reports],
                "{name}, stop at {stop_at}: the admission's one Report is its one command"
            );
            assert_eq!(
                (
                    shard_now_raw(&ended.store),
                    ended
                        .store
                        .0
                        .borrow()
                        .current(&Key::Volume(volume_id()))
                        .cloned(),
                    ended.writes(),
                    ended.received()
                ),
                (record, held, writes, received),
                "{name}, stop at {stop_at}: the store receives no write"
            );
            assert_eq!(
                ended.refusals,
                Refusals::default(),
                "{name}, stop at {stop_at}: a hold is no refusal of the fresh path"
            );
        }
    }
}

#[test]
fn a_record_that_a_cold_clear_emptied_holds_the_resume_at_its_fenced_page_0() {
    let mut ended = ended(2);
    let named = NamedCheckpoint {
        slot: 0,
        session: session(generation(), 2),
        capture: 1,
        units: 1,
    };
    shard_edit(&ended.store, |record| ShardRecord {
        checkpoint: Some(named),
        ..record
    });
    let mut owner = client(&ended.store);
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let bumped = owner.bump(&read).unwrap();
    let committed = bumped.committed().clone();
    let tenure = Session::activate(bumped).unwrap();
    fence_page(&ended.store, 0, tenure.get());
    let hold = ended
        .resume()
        .expect_err("a record that names a checkpoint");
    assert_eq!(hold, Hold::Served);
    let cleared = owner.drop_checkpoint(&committed, &tenure, named).unwrap();
    let emptied = shard_record(2);
    assert_eq!(
        cleared.value(),
        &emptied,
        "the clear leaves an empty record"
    );
    let (writes, received) = (ended.writes(), ended.received());
    let hold = ended
        .resume()
        .expect_err("a page 0 fenced at the generation");
    assert_eq!(hold, Hold::Fenced(tenure.get()));
    assert_eq!((ended.writes(), ended.received()), (writes, received));
    assert!(ended.log.borrow().is_empty(), "{:?}", ended.log.borrow());
}

#[test]
fn a_hold_reruns_behind_a_read_that_returned_nothing_or_one_holder_and_parks_behind_every_other() {
    let unavailable = || Check::Records(StoreError::Unavailable);
    let expected = [
        ("a volume read that returns no value", unavailable()),
        ("a shard read that returns no value", unavailable()),
        ("a page 0 read that returns no value", unavailable()),
        ("a listing that was not read", Check::Unobserved),
        ("a Report that fails", Check::Report(Failed(None))),
        (
            "a Report that does not parse",
            Check::NotSole(NotSole::Unreadable),
        ),
        ("the own pair holding", Check::Restart),
        ("another pair holding", Check::Restart),
    ];
    let rows = || {
        record_rows()
            .into_iter()
            .chain(volume_rows())
            .chain(device_rows())
    };
    let mut reruns = 0;
    for (name, arrange, _, _) in rows() {
        let (mut ended, mut plane) = (ended(2), plane());
        arrange(&mut ended, &mut plane);
        let hold = ended.resume_listed(&mut plane).expect_err(name);
        let check = expected.iter().find(|(row, _)| *row == name);
        reruns += usize::from(check.is_some());
        assert_eq!(
            hold.rerun().as_ref(),
            check.map(|(_, check)| check),
            "{name}"
        );
    }
    assert_eq!(reruns, expected.len());
    let unread = Hold::Local(Local::Unreadable).rerun();
    assert_eq!(unread, Some(Check::Local(Local::Unreadable)));
}

fn shard_now_raw(store: &Shared) -> Option<crate::storage::store::Item> {
    store.0.borrow().current(&Key::Shard(shard())).cloned()
}

fn fences() -> [(&'static str, u64); 4] {
    [
        (
            "an activated session of the generation",
            session(generation(), 2),
        ),
        ("an odd epoch of the generation", session(generation(), 1)),
        (
            "a later generation with epoch 0",
            session(generation() + 1, 0),
        ),
        ("a later generation", session(generation() + 1, 2)),
    ]
}

fn unactivated_fences() -> [(&'static str, u64); 3] {
    [
        (
            "an odd epoch of an earlier generation",
            session(generation() - 1, 3),
        ),
        (
            "an even epoch above the largest activated epoch",
            session(generation() - 1, 0xFFFF_FFFE),
        ),
        ("generation 0 with an activated epoch", session(0, 4)),
    ]
}

fn fenced_page_holds(fence: u64) -> Result<(), String> {
    page_fence_holds(fence, &Hold::Fenced(fence))
}

fn page_fence_holds(fence: u64, expected: &Hold) -> Result<(), String> {
    let mut ended = ended(2);
    fence_page(&ended.store, 0, fence);
    let before = (
        shard_now_raw(&ended.store),
        ended.writes(),
        ended.received(),
    );
    let resumed = ended.resume();
    let after = (
        shard_now_raw(&ended.store),
        ended.writes(),
        ended.received(),
    );
    let untouched = after == before;
    let log = ended.log.borrow();
    match resumed {
        Err(hold) if hold == *expected && untouched && log.is_empty() => Ok(()),
        other => Err(format!(
            "{other:?}, commands {log:?}, untouched {untouched}"
        )),
    }
}

#[test]
fn a_fence_of_page_0_at_the_record_s_generation_or_later_holds_the_resume() {
    for (name, fence) in fences() {
        fenced_page_holds(fence).unwrap_or_else(|found| panic!("{name}: {found}"));
    }
}

#[test]
fn a_nonzero_fence_of_page_0_below_the_generation_that_no_session_activated_holds_the_resume() {
    let found: Vec<String> = unactivated_fences()
        .into_iter()
        .filter_map(|(name, fence)| {
            let held = page_fence_holds(fence, &Hold::Malformed);
            held.err().map(|found| format!("{name}: {found}"))
        })
        .collect();
    assert!(found.is_empty(), "{found:#?}");
    for (name, fence) in [
        ("a zero fence", 0),
        (
            "an activated session of an earlier generation",
            session(generation() - 1, 4),
        ),
        ("the generation with epoch 0", session(generation(), 0)),
        (
            "an earlier generation with epoch 0",
            session(generation() - 1, 0),
        ),
    ] {
        let mut ended = ended(2);
        fence_page(&ended.store, 0, fence);
        let resumed = ended.resume();
        assert!(
            matches!(resumed, Ok(Ok(_))),
            "{name}: the resume did not activate"
        );
    }
}

#[test]
fn control_a_resume_that_skips_the_page_check_is_caught_by_the_fenced_page_oracle() {
    let _planted = plant(Plant::NoPageCheck);
    for (name, fence) in fences() {
        let found = fenced_page_holds(fence);
        assert!(
            found.is_err(),
            "{name}: the oracle passed a resume over a fenced page"
        );
    }
    for (name, fence) in unactivated_fences() {
        let found = page_fence_holds(fence, &Hold::Malformed);
        assert!(
            found.is_err(),
            "{name}: the oracle passed a resume over a fence no session activated"
        );
    }
}

#[test]
fn a_resume_keeps_the_invalidations_an_earlier_generation_acknowledged() {
    use crate::storage::CacheVersion;
    use crate::storage::page_coverage::{Interval, encode_entries, key_on};
    let mut ended = ended(2);
    let inherited = session(generation() - 1, 4);
    let mut originals = Vec::new();
    let pages = shard_record(0).pages;
    for page in 0..pages.get() {
        let key = key_on(page, pages, 0);
        let interval = Interval::new(CacheVersion(5), CacheVersion(9)).unwrap();
        let original = CoveragePage {
            fence: inherited,
            saturated: page == 1,
            entries: match page {
                1 => Vec::new(),
                _ => encode_entries(&[(key, interval)]),
            },
            ..CoveragePage::default()
        };
        let held = original.clone();
        edited(
            &ended.store,
            Key::Page(shard(), page),
            move |_: CoveragePage| held,
        );
        originals.push((key, original));
    }
    let Ok(Ok(activated)) = ended.resume() else {
        panic!("the resume did not activate");
    };
    let coverage = activated.fencing().coverage().unwrap();
    for (page, (key, original)) in originals.into_iter().enumerate() {
        let read = client(&ended.store).read::<CoveragePage>(Key::Page(shard(), page as u16));
        assert_eq!(
            read.unwrap().value(),
            &CoveragePage {
                fence: activated.session().get(),
                ..original.clone()
            },
            "page {page} keeps its entries under the resume's fence"
        );
        assert!(coverage.covers(&key, CacheVersion(7)), "page {page}");
        assert_eq!(coverage.covers(&key, CacheVersion(10)), original.saturated);
    }
}

fn refused(resumed: Resumed) -> Refused {
    match resumed {
        Ok(Err(refused)) => refused,
        other => panic!("the resume did not refuse behind its admission: {other:?}"),
    }
}

fn bumped_target() -> Target {
    Target::of(&shard_record(2))
}

#[test]
fn a_bump_of_unknown_outcome_refuses_with_no_flip_and_no_retention_and_the_next_resume_bumps_again()
{
    let mut ended = ended(2);
    for arm in [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Hold] {
        ended.store.schedule(arm);
    }
    let held = refused(ended.resume());
    assert_eq!(
        (held.check, held.flip),
        (Check::Bump(StoreError::Unknown), None)
    );
    assert_eq!(
        *ended.log.borrow(),
        ["report"],
        "no Register and no Acquire"
    );
    assert!(
        !ended.local.refused,
        "an unknown bump of the resume retains nothing"
    );
    assert_eq!(shard_now(&ended.store), shard_record(1));
    ended.store.release();
    assert_eq!(
        shard_now(&ended.store),
        shard_record(2),
        "the held bump commits late"
    );
    ended.log.borrow_mut().clear();
    let Ok(Ok(activated)) = ended.resume() else {
        panic!("the next resume did not activate");
    };
    assert_eq!(activated.session().target(), Target::of(&shard_record(3)));
    assert_eq!(shard_now(&ended.store), shard_record(3));
}

#[test]
fn a_record_that_moves_behind_the_admission_refuses_the_bump_with_no_register_or_acquire() {
    let mut ended = ended(2);
    let store = ended.store.clone();
    ended.card.on = Some((
        "report",
        Box::new(move || shard_edit(&store, |record| record)),
    ));
    let lost = refused(ended.resume());
    assert_eq!(
        (lost.check, lost.flip),
        (Check::Bump(StoreError::Refused(Refusal::Condition)), None)
    );
    assert_eq!(*ended.log.borrow(), ["report"]);
    assert_eq!(shard_now(&ended.store), shard_record(1));
    assert!(!ended.local.refused);
}

#[test]
fn a_device_step_that_fails_behind_the_resume_s_bump_requests_the_flip_of_the_bumped_tenure() {
    let conflict = DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);
    type Failing = (&'static str, fn(&mut Card), Check, &'static [&'static str]);
    let rows: [Failing; 3] = [
        (
            "the Register",
            |card| card.fail = Some("register"),
            Check::Register(Failed(None)),
            &["report", "register"],
        ),
        (
            "the Acquire",
            |card| card.fail = Some("acquire"),
            Check::Acquire(Failed(None)),
            &["report", "register", "acquire"],
        ),
        (
            "an Acquire behind another holder",
            |card| card.loss = Some("register"),
            Check::Acquire(Failed(Some(conflict))),
            &["report", "register", "acquire"],
        ),
    ];
    for (name, arrange, check, commands) in rows {
        let mut ended = ended(2);
        arrange(&mut ended.card);
        let failed = refused(ended.resume());
        assert_eq!(
            (failed.check, failed.flip),
            (check, Some(bumped_target())),
            "{name}"
        );
        assert_eq!(*ended.log.borrow(), commands, "{name}");
        assert_eq!(shard_now(&ended.store), shard_record(2), "{name}");
        assert!(
            !ended.local.refused,
            "{name}: no retention ahead of the boundary"
        );
        assert_eq!(fence_of(&ended.store, 0), 0, "{name}");
    }
}

#[test]
fn a_volume_record_that_moves_at_the_fresh_report_refuses_ahead_of_every_medium_command_and_page_fence()
 {
    let another = Shard::new(shard().get() + 1).unwrap();
    type Moved = (
        &'static str,
        Box<dyn Fn(VolumeRecord) -> VolumeRecord>,
        Check,
    );
    let rows: [Moved; 5] = [
        (
            "another shard's name",
            Box::new(move |held| VolumeRecord {
                shard: Some(another),
                ..held
            }),
            Check::Volume(Trigger::VolumeState),
        ),
        (
            "an ended own entry",
            Box::new(|mut held| {
                held.events[0].kind = EventKind::Ended;
                held
            }),
            Check::Local(Local::Ended),
        ),
        (
            "another enrolled pair",
            Box::new(|mut held| {
                held.pairs[0].pair = foreign();
                held
            }),
            Check::Local(Local::Altered),
        ),
        (
            "a retired volume",
            Box::new(|held| VolumeRecord {
                state: VolumeState::Retired,
                ..held
            }),
            Check::Volume(Trigger::VolumeState),
        ),
        (
            "a modification",
            Box::new(|held| VolumeRecord {
                modification: Some(Modification::InProgress),
                ..held
            }),
            Check::Volume(Trigger::Modification),
        ),
    ];
    for (name, edit, check) in rows {
        let mut ended = ended(2);
        let store = ended.store.clone();
        let fired = Rc::new(std::cell::Cell::new(false));
        let hook = Rc::clone(&fired);
        ended.card.skip = 1;
        ended.card.on = Some((
            "report",
            Box::new(move || {
                volume_edit(&store, edit);
                hook.set(true);
            }),
        ));
        let moved = refused(ended.resume());
        assert!(fired.get(), "{name}: the record moved at the fresh Report");
        assert_eq!((moved.check, moved.flip), (check, None), "{name}");
        assert_eq!(
            *ended.log.borrow(),
            ["report", "register", "acquire", "report"],
            "{name}: no activation write"
        );
        assert!(!ended.local.refused, "{name}");
        assert_eq!(
            (fence_of(&ended.store, 0), fence_of(&ended.store, 1)),
            (0, 0),
            "{name}: no page fence"
        );
        assert_eq!(shard_now(&ended.store), shard_record(2), "{name}");
    }
}

#[test]
fn a_fresh_report_that_fails_behind_the_resume_s_acquire_requests_no_flip_and_the_restart_opens() {
    let mut ended = ended(2);
    ended.card.stop_at = Some(3);
    let failed = refused(ended.resume());
    assert_eq!(
        (failed.check, failed.flip),
        (Check::Report(Failed(None)), None)
    );
    assert_eq!(
        *ended.log.borrow(),
        ["report", "register", "acquire", "report"]
    );
    assert!(!ended.local.refused);
    assert_eq!(
        (shard_now(&ended.store), fence_of(&ended.store, 0)),
        (shard_record(2), 0)
    );
    assert_eq!(
        (
            ended.refusals.before_fb,
            ended.refusals.flip_requests,
            ended.refusals.last.clone()
        ),
        (1, 0, Some(Check::Report(Failed(None))))
    );
    ended.card.stop_at = None;
    ended.log.borrow_mut().clear();
    let restarted = restart_run(&ended.store, &ended.local, &mut ended.card).unwrap();
    assert_eq!(
        *ended.log.borrow(),
        ["start", "ready", "host", "report", "preempt", "report"]
    );
    assert_eq!(restarted.session().target(), Target::of(&shard_record(3)));
}

#[test]
fn a_page_other_than_page_0_fenced_at_the_generation_is_fenced_over_by_the_resume() {
    let mut ended = ended(2);
    let earlier = session(generation(), 2);
    fence_page(&ended.store, 1, earlier);
    let Ok(Ok(activated)) = ended.resume() else {
        panic!("the resume did not activate");
    };
    let own_session = activated.session().get();
    assert!(own_session > earlier);
    assert_eq!(
        (fence_of(&ended.store, 0), fence_of(&ended.store, 1)),
        (own_session, own_session)
    );
}

#[test]
fn a_refusal_from_the_activation_write_on_that_requests_a_flip_is_retained_as_the_resume_returns() {
    let mut ended = ended(2);
    let failing = DeviceStatus::Nvme(0x02 << 1);
    ended.card.write_status = Some(failing);
    let failed = refused(ended.resume());
    assert_eq!(
        (failed.check, failed.flip),
        (Check::Write(Failed(Some(failing))), Some(bumped_target()))
    );
    assert!(ended.local.refused, "the refusal is retained");
    assert_eq!(
        (
            ended.refusals.after_fb,
            ended.refusals.flip_requests,
            ended.refusals.last.clone()
        ),
        (1, 1, Some(Check::Write(Failed(Some(failing)))))
    );
    ended.log.borrow_mut().clear();
    let again = restart_run(&ended.store, &ended.local, &mut ended.card).unwrap_err();
    assert_eq!(
        (again.check, again.flip),
        (
            restart::Check::Local(Local::Retained),
            Some(bumped_target())
        )
    );
    assert!(
        ended.log.borrow().is_empty(),
        "the retained start issues no command"
    );
}

#[test]
fn a_flip_that_commits_between_the_resume_s_bump_and_its_acquire_ends_the_resume_superseded() {
    let mut ended = ended(2);
    let store = ended.store.clone();
    ended.card.on = Some((
        "acquire",
        Box::new(move || {
            Reconciler::new(client(&store))
                .flip(&StandbyGate::qualified(), shard(), bumped_target())
                .unwrap();
        }),
    ));
    let superseded = refused(ended.resume());
    assert_eq!(
        (superseded.check, superseded.flip),
        (Check::Superseded, None)
    );
    let flipped = shard_now(&ended.store);
    assert_eq!(
        (flipped.active, flipped.attempts, flipped.generation.get()),
        (spare_id(), 0, generation() + 1),
        "the flip's record stands as the flip wrote it"
    );
    assert_eq!(
        (fence_of(&ended.store, 0), fence_of(&ended.store, 1)),
        (0, 0),
        "the superseded resume fences no page"
    );
    assert!(!ended.local.refused);
}

#[test]
fn a_page_0_the_store_never_held_holds_the_resume() {
    let store = Shared::new();
    let record = shard_record(1);
    let created = Store::write(
        &mut store.clone(),
        &Key::Shard(record.shard),
        &Write::Create(record.encode()),
    );
    assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    let enrolled = volume_record()
        .enroll(host(), own(), &bounds_of(limits()))
        .unwrap()
        .expect("the fresh volume record enrolls the own pair");
    client(&store)
        .create(Key::Volume(volume_id()), enrolled)
        .unwrap();
    assert!(
        store.0.borrow().current(&Key::Page(shard(), 0)).is_none(),
        "premise: the store holds no page 0"
    );
    let log = Log::default();
    let mut local = holding(&log, local_record());
    let mut card = Card::new(&log);
    let received = store.0.borrow().received();
    let resumed = fresh().resume(
        &mut client(&store),
        &mut plane(),
        &mut local,
        &mut card,
        &mut Refusals::default(),
    );
    let Err(hold) = resumed else {
        panic!("the resume ran over an absent page 0");
    };
    assert_eq!(hold, Hold::Page(StoreError::Absent));
    assert!(log.borrow().is_empty(), "no Report: {:?}", log.borrow());
    assert_eq!(shard_now(&store), record);
    let commits = |key| store.0.borrow().commit_count(&key);
    assert_eq!(
        (
            commits(Key::Shard(shard())),
            commits(Key::Page(shard(), 0)),
            store.0.borrow().received()
        ),
        (1, 0, received),
        "the store receives no write"
    );
}

#[test]
fn a_late_acquire_of_the_ended_process_leaves_the_own_pair_the_one_holder_wherever_it_lands() {
    let rows: [(&str, &str, bool); 3] = [
        ("ahead of the admission's Report", "report", false),
        (
            "between that Report and the resume's Acquire",
            "acquire",
            true,
        ),
        ("behind the fresh Report", "write", true),
    ];
    for (name, at, activates) in rows {
        let mut ended = ended(4);
        assert_eq!(ended.card.entries, [registrant(own(), 1, false)], "{name}");
        ended.card.landing = Some((at, own()));
        let resumed = ended.resume();
        assert_eq!(
            (ended.card.delivered, ended.card.landing),
            (Some(true), None),
            "{name}: the late Acquire was delivered to a registered pair"
        );
        assert_eq!(ended.card.entries, [registrant(own(), 1, true)], "{name}");
        match (activates, resumed) {
            (true, Ok(Ok(activated))) => {
                assert_eq!(activated.session().target(), bumped_target(), "{name}");
                assert_eq!(shard_now(&ended.store), shard_record(2), "{name}");
                assert!(!ended.log.borrow().contains(&"register"), "{name}");
            }
            (false, Err(hold)) => {
                assert_eq!(hold, Hold::Held, "{name}");
                assert_eq!(*ended.log.borrow(), ["report"], "{name}");
                assert_eq!(shard_now(&ended.store), shard_record(1), "{name}");
                ended.log.borrow_mut().clear();
                let restarted = restart_run(&ended.store, &ended.local, &mut ended.card);
                let restarted = restarted.expect("the restart takes a holding own pair");
                assert_eq!(restarted.session().target(), bumped_target(), "{name}");
            }
            (_, other) => panic!("{name}: {other:?}"),
        }
    }
}

#[test]
fn a_late_acquire_for_an_unregistered_pair_is_refused_and_creates_no_registration() {
    let mut ended = ended(2);
    assert!(ended.card.entries.is_empty());
    ended.card.landing = Some(("report", own()));
    let Ok(Ok(activated)) = ended.resume() else {
        panic!("the resume did not activate");
    };
    assert_eq!(ended.card.delivered, Some(false));
    assert_eq!(activated.session().target(), bumped_target());
    assert_eq!(
        *ended.log.borrow(),
        [
            "report", "register", "acquire", "report", "look", "write", "read"
        ]
    );
}

#[test]
fn a_late_activation_write_of_the_ended_process_refuses_the_resume_with_no_flip_and_the_restart_opens()
 {
    let mut record = [0; crate::storage::activation::RECORD_LEN];
    let earlier = Activation::of(volume_id(), &crate::storage::session_at(3, 2));
    earlier.encode(crate::storage::Crc32c::detect(), &mut record);
    let mut ended = ended(2);
    ended.card.landed = Some(record.to_vec());
    let torn = refused(ended.resume());
    assert_eq!(
        (torn.check, torn.flip),
        (Check::Activation(Fault::Foreign(earlier)), None)
    );
    assert!(!ended.local.refused);
    assert_eq!(
        (fence_of(&ended.store, 0), shard_now(&ended.store)),
        (0, shard_record(2)),
        "no Confirm and no page fence follow the read-back"
    );
    ended.log.borrow_mut().clear();
    let restarted = restart_run(&ended.store, &ended.local, &mut ended.card).unwrap();
    assert_eq!(
        *ended.log.borrow(),
        ["start", "ready", "host", "report", "preempt", "report"]
    );
    assert_eq!(restarted.session().target(), Target::of(&shard_record(3)));
}

fn park(store: &Shared, key: Key, value: Vec<u8>) {
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let write = Write::Exact {
        expect: item.version,
        value,
    };
    store.schedule(Arm::Hold);
    let parked = Store::write(&mut store.clone(), &key, &write);
    assert!(matches!(parked, Outcome::Unknown), "{parked:?}");
}

#[test]
fn a_late_confirm_of_the_ended_process_meets_the_exact_version_of_the_shard_record() {
    for ahead_of_the_bump in [true, false] {
        let mut ended = ended(2);
        park(&ended.store, Key::Shard(shard()), shard_record(1).encode());
        if ahead_of_the_bump {
            let store = ended.store.clone();
            ended.card.on = Some((
                "report",
                Box::new(move || {
                    let landed = store.release();
                    assert!(matches!(landed[..], [Outcome::Committed(_)]), "{landed:?}");
                }),
            ));
            let lost = refused(ended.resume());
            assert_eq!(
                (lost.check, lost.flip),
                (Check::Bump(StoreError::Refused(Refusal::Condition)), None)
            );
            assert_eq!(*ended.log.borrow(), ["report"]);
            assert_eq!(shard_now(&ended.store), shard_record(1));
            ended.log.borrow_mut().clear();
        }
        let Ok(Ok(activated)) = ended.resume() else {
            panic!("ahead of the bump {ahead_of_the_bump}: the resume did not activate");
        };
        assert_eq!(activated.session().target(), bumped_target());
        let late = ended.store.release();
        let expected: &[Outcome] = match ahead_of_the_bump {
            true => &[],
            false => &[Outcome::NotCommitted(Refusal::Condition)],
        };
        assert_eq!(late, expected, "ahead of the bump {ahead_of_the_bump}");
        assert_eq!(shard_now(&ended.store), shard_record(2));
    }
}

#[test]
fn a_late_page_fence_of_the_ended_process_is_fenced_over_or_meets_the_page_s_exact_version() {
    let earlier = session(generation(), 2);
    let fenced = |fence| CoveragePage {
        fence,
        ..CoveragePage::default()
    };
    for ahead_of_the_fence in [true, false] {
        let mut ended = ended(2);
        park(
            &ended.store,
            Key::Page(shard(), 0),
            fenced(earlier).encode(),
        );
        if ahead_of_the_fence {
            let store = ended.store.clone();
            ended.card.on = Some((
                "acquire",
                Box::new(move || {
                    let landed = store.release();
                    assert!(matches!(landed[..], [Outcome::Committed(_)]), "{landed:?}");
                }),
            ));
        }
        let Ok(Ok(activated)) = ended.resume() else {
            panic!("ahead of the fence {ahead_of_the_fence}: the resume did not activate");
        };
        let own_session = activated.session().get();
        assert!(own_session > earlier);
        let late = ended.store.release();
        let expected: &[Outcome] = match ahead_of_the_fence {
            true => &[],
            false => &[Outcome::NotCommitted(Refusal::Condition)],
        };
        assert_eq!(late, expected, "ahead of the fence {ahead_of_the_fence}");
        assert_eq!(
            (fence_of(&ended.store, 0), fence_of(&ended.store, 1)),
            (own_session, own_session),
            "ahead of the fence {ahead_of_the_fence}"
        );
        assert!(activated.fencing().coverage().is_some());
    }
}

#[test]
fn a_late_fence_of_page_0_admits_a_standby_at_the_resume_s_acquire_and_the_resume_refuses_its_attach()
 {
    use crate::failover::attachments::Peer;
    use crate::failover::reconcile::{Binding, StandbyRefusal, enroll_standby};
    let earlier = session(generation(), 2);
    let late = CoveragePage {
        fence: earlier,
        ..CoveragePage::default()
    };
    let standby = Holder {
        host: Host::new(SPARE).unwrap(),
        instance: InstanceId::new("i-0bbbbbbbbbbbbbbb0").unwrap(),
        ..holder()
    };
    for lands in [true, false] {
        let mut ended = ended(2);
        park(&ended.store, Key::Page(shard(), 0), late.encode());
        let raced = ended.store.clone();
        let stood = Rc::new(Cell::new(None));
        let seen = Rc::clone(&stood);
        ended.card.on = Some((
            "acquire",
            Box::new(move || {
                if lands {
                    let landed = raced.release();
                    assert!(matches!(landed[..], [Outcome::Committed(_)]), "{landed:?}");
                }
                assert_eq!(shard_now(&raced), shard_record(2), "the resume's bump");
                let gate = StandbyGate::qualified();
                let bounds = bounds_of(limits());
                let binding = Binding {
                    instance: standby.instance,
                    unbound: &[Peer {
                        host: holder().host,
                        instance: holder().instance,
                    }],
                    listing: None,
                    stated: &[],
                };
                let recorded = Reconciler::new(client(&raced))
                    .record_standby(
                        &gate,
                        shard(),
                        volume_id(),
                        standby.host,
                        2,
                        &bounds,
                        &binding,
                    )
                    .map(drop);
                let persist = |key| {
                    let binding = crate::failover::record::Binding {
                        instance: standby.instance.as_str().to_owned(),
                        volume: volume_id().as_str().to_owned(),
                        attachment: "vol-0b-attach".to_owned(),
                    };
                    Ok(LocalRecord::fresh(binding, key, || Some([0xB7; 16])).unwrap())
                };
                let mut host = client(&raced);
                let enrolled =
                    enroll_standby(&gate, shard(), &standby, &bounds, &mut host, persist);
                seen.set(Some((recorded, enrolled)));
            }),
        ));
        let resumed = ended.resume();
        let (recorded, enrolled) = stood.take().expect("the standby ran at the Acquire");
        let held = client(&ended.store)
            .read::<VolumeRecord>(Key::Volume(volume_id()))
            .unwrap()
            .into_value();
        if !lands {
            assert_eq!(
                (recorded, enrolled),
                (Err(ReconcileError::Conflict), Err(StandbyRefusal::Tenure)),
                "an unfenced page 0 refuses both steps"
            );
            assert!(held.live(standby.host).is_none());
            let Ok(Ok(activated)) = resumed else {
                panic!("the resume did not activate beside a standby that both steps refused");
            };
            assert_eq!(activated.session().target(), bumped_target());
            continue;
        }
        let pair = enrolled.expect("the late fence passes the enrollment's page check");
        assert_eq!(
            recorded,
            Ok(()),
            "the late fence passes the attach's page check"
        );
        assert!(held.live(standby.host).is_some());
        assert_eq!(held.enrolled(standby.host), Some(pair));
        let moved = refused(resumed);
        assert_eq!(
            (moved.check, moved.flip),
            (Check::Volume(Trigger::Events), None),
            "the volume record read behind the fresh Report holds the standby's attach"
        );
        assert_eq!(
            *ended.log.borrow(),
            ["report", "register", "acquire", "report"],
            "no activation write"
        );
        assert!(!ended.local.refused);
        assert_eq!(shard_now(&ended.store), shard_record(2));
        assert_eq!(
            (fence_of(&ended.store, 0), fence_of(&ended.store, 1)),
            (earlier, 0),
            "the resume fenced no page, and page 0 holds the late fence"
        );
        ended.log.borrow_mut().clear();
        let restarted = restart_run(&ended.store, &ended.local, &mut ended.card).unwrap();
        assert_eq!(
            *ended.log.borrow(),
            ["start", "ready", "host", "report", "preempt", "report"]
        );
        assert_eq!(restarted.session().target(), Target::of(&shard_record(3)));
        let own_session = restarted.session().get();
        assert_eq!(
            (fence_of(&ended.store, 0), fence_of(&ended.store, 1)),
            (own_session, own_session),
            "the restart fences over the late fence"
        );
    }
}

/// How a first start ends behind its fresh Report with no request for a flip.
#[derive(Debug)]
enum Ends {
    /// The process ends at the read-back of the activation unit, ahead of the command's effect.
    ReadBack,
    /// The process ends at the `nth` write that `twin` names so, ahead of the write's effect.
    Write(&'static str, usize),
    Refuses(Check),
}

/// Each fence step of `page` reads it as unavailable, and the other two pages take their fences in the first.
fn unresolved(store: &Shared, page: u16) {
    let mut reads = [Arm::Pass; 3];
    reads[usize::from(page)] = Arm::Unavailable;
    let first = [Arm::Pass; 5].into_iter().chain(reads);
    let later = (1..FENCE_ROUNDS).map(|_| Arm::Unavailable);
    for arm in first.chain([Arm::Pass; 2]).chain(later) {
        store.schedule(arm);
    }
}

/// The first acquisition over `store`, whose requests are the acts of `life`.
fn first_start(
    store: &Shared,
    life: &Rc<Life>,
    local: &mut Records,
    card: &mut Card,
) -> Result<Activated, Refused> {
    let seam = Seam {
        life: Rc::clone(life),
        inner: store.clone(),
    };
    let mut client = Client::open(seam, MemLog::default()).unwrap();
    let refusals = &mut Refusals::default();
    fresh().run(&mut client, &mut plane(), local, card, refusals)
}

/// Whether the enrollment of a standby on the spare's host passes the check of page 0's fence. The host has no
/// attach, so an enrollment that passes refuses behind the check and writes nothing.
fn admits_a_standby(store: &Shared) -> bool {
    use crate::failover::reconcile::{StandbyRefusal, enroll_standby};
    let standby = Holder {
        host: Host::new(SPARE).unwrap(),
        ..holder()
    };
    let refused = enroll_standby(
        &StandbyGate::qualified(),
        shard(),
        &standby,
        &bounds_of(limits()),
        &mut client(store),
        |_| panic!("a host with no attach persists nothing"),
    );
    match refused {
        Err(StandbyRefusal::Tenure) => false,
        Err(StandbyRefusal::Enrollment(Enrollment::Unattached)) => true,
        other => panic!("{other:?}"),
    }
}

/// A first start that ends behind its fresh Report and requests no flip leaves the volume to the restart
/// sequence, wherever it ends: at its read-back, its Confirm or the fence of any page with the step's effect
/// absent, or by the refusal of its activation write, its Confirm or a page. Each leaves `E = 1` with no
/// retention, and the enrollment of a standby passes page 0's tenure check from that page's fence on. A second call
/// of the fresh path then requests no flip and sends no device command. The case calls the restart behind it, which
/// takes the tenure at `E = 2` and fences every page of the record under its own session, those the first start
/// fenced and those it did not.
#[test]
fn a_first_start_that_ends_behind_its_report_with_no_flip_leaves_no_retention_and_the_restart_fences_every_page()
 {
    let three = |attempts| ShardRecord {
        pages: std::num::NonZeroU16::new(3).unwrap(),
        ..shard_record(attempts)
    };
    let whole = Rc::new(Life::default());
    let log = Log::default();
    let store = self::store(three(0), volume_record());
    first_start(&store, &whole, &mut records(&log), &mut Card::new(&log))
        .expect("a first start that nothing ends activates");
    let ending = DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);
    let deposed = Check::Write(Failed(Some(ending)));
    let unsent = Check::Confirm(StoreError::Refused(Refusal::Unsent));
    let page = |page| Ends::Refuses(Check::UnresolvedPage { page });
    // Each end with the shard record's commits, whether the activation unit is written, and the pages fenced.
    let rows = [
        (Ends::ReadBack, 2, true, [0, 0, 0]),
        (Ends::Write("write shard", 1), 2, true, [0, 0, 0]),
        (Ends::Write("write page 0", 0), 3, true, [0, 0, 0]),
        (Ends::Write("write page 1", 0), 3, true, [1, 0, 0]),
        (Ends::Write("write page 2", 0), 3, true, [1, 1, 0]),
        (Ends::Refuses(deposed), 2, false, [0, 0, 0]),
        (Ends::Refuses(unsent), 2, true, [0, 0, 0]),
        (page(0), 3, true, [0, 1, 1]),
        (page(1), 3, true, [1, 0, 1]),
        (page(2), 3, true, [1, 1, 0]),
    ];
    for (ends, commits, written, fenced) in rows {
        let name = format!("{ends:?}");
        let store = self::store(three(0), volume_record());
        let (log, life) = (Log::default(), Rc::new(Life::default()));
        let (mut card, mut local) = (Card::new(&log), records(&log));
        match &ends {
            Ends::ReadBack => {
                card.on = Some(("read", Box::new(|| resume_unwind(Box::new(Stands)))));
            }
            Ends::Write(key, nth) => life.stands_at.set(Some(whole.at(key, *nth))),
            Ends::Refuses(Check::Write(_)) => card.write_status = Some(ending),
            Ends::Refuses(Check::Confirm(_)) => {
                let arms = [Arm::Pass; 4].into_iter().chain([Arm::Unsent]);
                arms.for_each(|arm| store.schedule(arm));
            }
            Ends::Refuses(Check::UnresolvedPage { page }) => unresolved(&store, *page),
            Ends::Refuses(other) => panic!("no row refuses {other:?}"),
        }
        let start = || first_start(&store, &life, &mut local, &mut card).map(drop);
        match (catch_unwind(AssertUnwindSafe(start)), ends) {
            (Err(payload), Ends::ReadBack | Ends::Write(..)) if payload.is::<Stands>() => {}
            (Err(payload), _) => resume_unwind(payload),
            (Ok(Err(refused)), Ends::Refuses(check)) => {
                assert_eq!(refused, Refused { check, flip: None });
            }
            (Ok(ended), _) => panic!("{name}: {ended:?}"),
        }
        let (first, second) = (session(generation(), 2), session(generation(), 4));
        let fences = || [0, 1, 2].map(|page| fence_of(&store, page));
        let committed = store.0.borrow().commit_count(&Key::Shard(shard()));
        assert_eq!(
            (committed, card.unit0.is_some(), fences()),
            (commits, written, fenced.map(|fenced| fenced * first)),
            "{name}: the shard record's commits, the activation unit and the page fences"
        );
        assert_eq!(shard_now(&store), three(1), "{name}");
        // Each end stands behind the fresh Report and the look at the activation unit: at the unit's write where the
        // unit is not written, and at its read-back or a store request behind it where it is.
        let sent = [
            "record", "host", "register", "acquire", "report", "look", "write", "read",
        ];
        let ahead = if written { 8 } else { 7 };
        assert_eq!(log.borrow()[..], sent[..ahead], "{name}");
        assert!(!local.refused, "{name}: no retention");
        assert_eq!(admits_a_standby(&store), fenced[0] == 1, "{name}");

        log.borrow_mut().clear();
        let again = run(&store, &mut plane(), &mut local, &mut card).unwrap_err();
        let (check, flip) = (Check::Restart, None);
        assert_eq!(again, Refused { check, flip }, "{name}: the fresh path");
        let restarted = restart_run(&store, &local, &mut card)
            .unwrap_or_else(|refused| panic!("{name}: the restart refused {refused:?}"));
        assert_eq!(
            *log.borrow(),
            ["start", "ready", "host", "report", "preempt", "report"],
            "{name}"
        );
        assert_eq!(
            (restarted.session().get(), fences(), shard_now(&store)),
            (second, [second; 3], three(2)),
            "{name}: the restart's session, the page fences and the record"
        );
        assert!(!local.refused, "{name}: no retention behind the restart");
    }
}
