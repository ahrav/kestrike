use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use super::tests::{
    SNAPSHOT_AFTER_READS, TEST_VIEW_US, UNBOUNDED_BINDING, periods, records, turn_behind_a_pause,
};
use super::{Duties, LISTING_US, Open, PeriodRefusal, Periods, VIEW_US as VIEW_MAX};
use crate::failover::attachments::InstanceId;
use crate::failover::attachments::{ControlPlane, Unlisted};
use crate::failover::bounds::Bounds;
use crate::failover::fresh::tests::{holder, registrant};
use crate::failover::reconcile::LISTING_HOLD_US;
use crate::failover::records::{
    AttachmentEvent, ERA, EventKind, Host, Record, ShardRecord, VolumeId, VolumeRecord,
};
use crate::failover::report::Enumeration;
use crate::failover::restart::tests::{own, shard_now, volume_id};
use crate::failover::retire::Target;
use crate::failover::serving::{Cause, Event, State};
use crate::failover::takeover::tests::{
    b_host, b_pair, c_host, c_pair, designate, instance_of, stored_c, takeover_of, volume_now,
    with_c_and_b,
};
use crate::failover::withhold::{W_US, Withhold};
use crate::failover::zone_loop::config::DETACH_SETTLE_US;
use crate::host::fencer_tests::fencer_of;
use crate::host::lane::tests::bounds;
use crate::host::lane::{Lane, Plane};
use crate::host::serve::loop_tests::{ROUND_US, Stage, staged, staged_ahead, staged_over};
use crate::host::serve::tests::{host_over, warm_volume_certified};
use crate::host::{Exit, HostGate, Rerun};
use crate::storage::gate_fixture::Ticking;
use crate::storage::gate_fixture::{arena_with, bounds_of, bounds_with, limits};
use crate::storage::store::sim::{Arm, MemLog, Shared};
use crate::storage::store::{Client, Item, Key, Outcome, Store, Tracked, Unavailable, Write};
use crate::storage::store_tests::{client as store_client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::layout;

#[derive(Clone)]
struct Logged {
    inner: Shared,
    now: Rc<Cell<u64>>,
    fail: Rc<Cell<bool>>,
    fail_volume: Rc<Cell<bool>>,
    /// Reads of existing records of the selected kind return malformed bytes at the next version.
    undecodable: Rc<Cell<Option<Undecodable>>>,
    /// Reads of the selected kind find no record.
    absent: Rc<Cell<Option<Undecodable>>>,
    shard_reads: Rc<RefCell<Vec<(u64, bool)>>>,
    /// `pairs` records the zero-based view index of each `read_all` call with keys `[Key::Volume(_), Key::Shard(_)]`.
    pairs: Rc<RefCell<Vec<usize>>>,
    /// The shard-record write requests the store received, refused ones included.
    shard_writes: Rc<Cell<usize>>,
    before_shard_write: Rc<RefCell<Option<Step>>>,
    /// The next `read_all` call with keys `[Key::Volume(_), Key::Shard(_)]` answers the shard record, runs this step
    /// once and then answers the volume record.
    between_answers: Rc<RefCell<Option<Between>>>,
    events: Events,
}

type Between = Box<dyn FnOnce()>;

/// A step the store runs once, before it forwards the shard-record write request of this number.
type Step = (usize, Box<dyn FnOnce()>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Undecodable {
    Volume,
    Shard,
}

impl Store for Logged {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        let fail = self.fail.get();
        if let Key::Volume(_) = key
            && self.fail_volume.get()
        {
            return Err(Unavailable);
        }
        if let Key::Shard(_) = key {
            self.shard_reads.borrow_mut().push((self.now.get(), !fail));
            self.events.lock().unwrap().push("view");
        }
        if fail {
            return Err(Unavailable);
        }
        let undecodable = matches!(
            (key, self.undecodable.get()),
            (Key::Volume(_), Some(Undecodable::Volume)) | (Key::Shard(_), Some(Undecodable::Shard))
        );
        let absent = matches!(
            (key, self.absent.get()),
            (Key::Volume(_), Some(Undecodable::Volume)) | (Key::Shard(_), Some(Undecodable::Shard))
        );
        let item = self.inner.read(key)?.filter(|_| !absent);
        Ok(match item {
            Some(item) if undecodable => Some(Item {
                version: item.version.next().expect("a version below the maximum"),
                value: vec![0; 3],
            }),
            item => item,
        })
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        if matches!(keys, [Key::Volume(_), Key::Shard(_)]) {
            let before = self.shard_reads.borrow().len();
            self.pairs.borrow_mut().push(before);
            let step = self.between_answers.borrow_mut().take();
            if let Some(step) = step {
                let shard = self.read(&keys[1]);
                step();
                return vec![self.read(&keys[0]), shard];
            }
        }
        keys.iter().map(|key| self.read(key)).collect()
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        if let Key::Shard(_) = key {
            self.shard_writes.set(self.shard_writes.get() + 1);
            let due = (self.before_shard_write.borrow().as_ref())
                .is_some_and(|(at, _)| *at == self.shard_writes.get());
            if due && let Some((_, step)) = self.before_shard_write.borrow_mut().take() {
                step();
            }
        }
        self.inner.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

#[derive(Clone)]
pub(super) struct Listing(Arc<Mutex<Listed>>, Events);

type Listed = (Result<Vec<String>, Unlisted>, usize);

pub(super) type Events = Arc<Mutex<Vec<&'static str>>>;

impl Listing {
    pub(super) fn new(events: &Events) -> Self {
        Self(
            Arc::new(Mutex::new((Ok(clean_listing()), 0))),
            Arc::clone(events),
        )
    }

    pub(super) fn set(&self, listed: Result<Vec<String>, Unlisted>) {
        self.0.lock().unwrap().0 = listed;
    }

    pub(super) fn calls(&self) -> usize {
        self.0.lock().unwrap().1
    }
}

impl ControlPlane for Listing {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        assert_eq!(*volume, volume_id(), "the listing names the own volume");
        self.1.lock().unwrap().push("listing");
        let mut held = self.0.lock().unwrap();
        held.1 += 1;
        held.0.clone()
    }
}

const FOREIGN: &str = "i-0eeeeeeeeeeeeeee0";

fn foreign_listing() -> Vec<String> {
    let mut listed = clean_listing();
    listed.push(FOREIGN.to_owned());
    listed
}

pub(super) fn clean_listing() -> Vec<String> {
    [holder().instance, instance_of(c_host())]
        .iter()
        .map(|instance| instance.as_str().to_owned())
        .collect()
}

type ViewDuties<'w> = Duties<'w, Logged, MemLog, TestPlatform>;

fn view_duties<'w>(stage: &Stage<'w>, plane: Option<Listing>) -> (ViewDuties<'w>, Logged) {
    view_duties_under(stage, plane, (bounds(), periods()))
}

fn view_duties_under<'w, D: crate::storage::Disk>(
    stage: &Stage<'w, D>,
    plane: Option<Listing>,
    (bounds, periods): (crate::storage::checkpoint::SuffixBounds, Periods),
) -> (ViewDuties<'w>, Logged) {
    let events = plane
        .as_ref()
        .map_or_else(Events::default, |plane| Arc::clone(&plane.1));
    let store = Logged {
        inner: stage.store.clone(),
        now: Rc::clone(&stage.rounds.now),
        fail: Rc::default(),
        fail_volume: Rc::default(),
        undecodable: Rc::default(),
        absent: Rc::default(),
        shard_reads: Rc::default(),
        pairs: Rc::default(),
        shard_writes: Rc::default(),
        before_shard_write: Rc::default(),
        between_answers: Rc::default(),
        events,
    };
    let lane = Lane::inline(
        Client::open(store.clone(), MemLog::default()).unwrap(),
        stage.storage,
    );
    let plane = plane.map(|plane| Plane(Box::new(plane)));
    let duties = Duties::new(
        (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        lane,
        records(),
        plane,
        bounds,
        periods,
    );
    (duties, store)
}

fn enroll_b(store: &Shared) {
    let mut client = store_client(store);
    let read = client
        .read::<VolumeRecord>(Key::Volume(volume_id()))
        .unwrap();
    let next = crate::storage::warm_sim::stating(VolumeRecord {
        layout: layout(),
        ..with_c_and_b()
    });
    client.replace(&read, next).unwrap();
}

#[test]
fn reads_feed_the_freshness_clock_at_their_send_times() {
    staged(|mut stage| {
        let (mut duties, store) = view_duties(&stage, None);
        let (fail, reads) = (Rc::clone(&store.fail), Rc::clone(&store.shard_reads));
        let mut model = Withhold::default();
        let mut adopted = 0;
        let mut withheld = Vec::new();
        let peer = Cell::new(None::<u64>);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                if turn % 30 == 0 {
                    rounds.skip.set(rounds.skip.get() + 400_000);
                }
                let views = reads.borrow().len();
                fail.set(views >= 6);
                if views >= 40 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                if fail.get() {
                    peer.set(Some(now));
                    owner.authority_event(
                        Event::Peer {
                            read_at: peer.get(),
                        },
                        now,
                    );
                    model.peer(peer.get());
                }
                let exit = duties.turn(owner, now);
                let logged = reads.borrow();
                let landed = logged.len() - usize::from(duties.viewing.is_some());
                for &(at, ok) in &logged[adopted..landed] {
                    if ok {
                        model.refresh(at);
                    } else {
                        model.failed(at);
                    }
                }
                adopted = landed;
                if duties.viewing.is_none() {
                    assert_eq!(owner.withhold(), model, "the freshness inputs at {now}");
                    withheld.push((model.withholds(now), owner.withhold().withholds(now)));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(withheld.iter().all(|(model, owner)| model == owner));
        assert!(!withheld.first().unwrap().0, "fresh reads withhold nothing");
        assert!(
            withheld.last().unwrap().0,
            "failed reads past W_US beside peer reads withhold hits"
        );
        assert!(reads.borrow().iter().filter(|(_, ok)| !ok).count() as u64 * 400_000 > W_US);
    });
}

fn deferral(planted: bool) -> (Exit, bool, bool) {
    SNAPSHOT_AFTER_READS.with(|plant| plant.set(planted));
    let outcome = staged(|mut stage| {
        let (mut duties, _) = view_duties(&stage, None);
        let (store, registry) = (stage.store.clone(), stage.registry.clone());
        let mut phase = 0;
        let (mut deferred, mut cleared) = (false, false);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let turned = duties.turn(owner, now);
                let inline = duties.lane.inline_mut();
                match phase {
                    0 if duties.open == Open::Opened && duties.viewing.is_none() => {
                        inline.hold();
                        phase = 1;
                    }
                    1 if duties.viewing.is_some() => {
                        enroll_b(&store);
                        registry.borrow_mut().entries = vec![
                            registrant(own(), 1, true),
                            registrant(c_pair(), 2, false),
                            registrant(b_pair(), 3, false),
                        ];
                        phase = 2;
                    }
                    2 if owner.authority_report().pending => {
                        deferred = true;
                        inline.release();
                        phase = 3;
                    }
                    3 => {
                        inline.release();
                        cleared = !owner.authority_report().pending;
                    }
                    _ => {}
                }
                turned.or_else(|| cleared.then_some(Exit::Stopped))
            },
        );
        assert!(served.teardown.is_ok());
        (served.exit, deferred, cleared)
    });
    SNAPSHOT_AFTER_READS.with(|plant| plant.set(false));
    outcome
}

#[test]
fn a_pair_enrolled_after_the_last_view_clears_its_deferral_with_no_retirement() {
    let (exit, deferred, cleared) = deferral(false);
    assert!(deferred, "B's Report listing was deferred");
    assert!(cleared, "the next view's volume record enrolled B");
    assert_eq!(exit, Exit::Stopped, "no retirement request");
}

#[test]
fn a_report_snapshot_taken_after_the_reads_retires_the_volume() {
    let (exit, deferred, _) = deferral(true);
    assert!(deferred);
    assert!(matches!(exit, Exit::Retire(_)), "{exit:?}");
}

/// A standby registers only after its takeover write on the shard record commits, and every write of the open
/// conditions on the shard record's version. B's enrollment, takeover write and registration land before the Open's
/// first write: the Open issues that write, which the store refuses, and no reservation. The next view's volume
/// record enrolls B and its shard record shows B's tenure, so the tenure ends deposed with no retirement request.
#[test]
fn a_takeover_ends_a_running_open_at_its_next_write_and_the_next_view_deposes() {
    staged_over(warm_volume_certified(0), |mut stage| {
        designate(&stage.store, Some(b_host()));
        let (mut duties, logged) = view_duties(&stage, None);
        let (store, registry) = (stage.store.clone(), stage.registry.clone());
        let (writes, reads) = (
            Rc::clone(&logged.shard_writes),
            Rc::clone(&logged.shard_reads),
        );
        let taken = Rc::new(Cell::new(None::<usize>));
        let at_takeover = Rc::clone(&taken);
        let viewed = Rc::clone(&reads);
        // The Confirm is the tenure's first shard-record write and the Open's certification its second.
        let takeover = move || {
            enroll_b(&store);
            let mut b = store_client(&store);
            let read = b.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            b.take_over(&read, Target::of(read.value()), b_host())
                .expect("B's takeover write");
            registry.borrow_mut().entries = vec![
                registrant(own(), 1, true),
                registrant(c_pair(), 2, false),
                registrant(b_pair(), 3, false),
            ];
            at_takeover.set(Some(viewed.borrow().len()));
        };
        *logged.before_shard_write.borrow_mut() = Some((2, Box::new(takeover)));
        duties.lane.inline_mut().hold();
        let (mut deferred, mut ended) = (false, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                // The Open's completion waits until a Report listed B's registration.
                deferred |= taken.get().is_some() && owner.authority_report().pending;
                if taken.get().is_none() || deferred {
                    duties.lane.inline_mut().release();
                }
                if exit.is_some() {
                    ended = Some(owner.authority_report());
                }
                exit
            },
        );
        assert!(deferred, "the authority deferred B's registration");
        assert_eq!(served.exit, Exit::Deposed, "no retirement request");
        let ended = ended.expect("the duty returned the exit");
        assert_eq!(
            (ended.state, ended.withdrawal, ended.flip),
            (State::Withdrawn, Some(Cause::Flipped), None)
        );
        assert_eq!(shard_now(&stage.store).owner, b_host());
        assert_eq!(
            writes.get(),
            2,
            "the Confirm, and the one write the Open issued after the takeover"
        );
        let views_before = taken.get().expect("the takeover ran inside the Open");
        assert_eq!(
            (reads.borrow().len(), logged.pairs.borrow().last()),
            (views_before + 2, Some(&views_before)),
            "the first view after the takeover ended the tenure: B's enrollment moved the volume record, so that \
             view read the shard record in its pair and once more"
        );
    });
}

#[test]
fn a_flip_and_a_retirement_between_a_pair_s_shard_first_answers_end_the_tenure_deposed_with_no_retirement_request()
 {
    use super::tests::rewrite;
    use crate::failover::records::VolumeState;
    staged_over(warm_volume_certified(0), |mut stage| {
        designate(&stage.store, Some(b_host()));
        let (mut duties, logged) = view_duties(&stage, None);
        let store = stage.store.clone();
        let reads = Rc::clone(&logged.shard_reads);
        let flipped = Rc::new(Cell::new(None::<usize>));
        let (at_flip, viewed) = (Rc::clone(&flipped), Rc::clone(&reads));
        let flip_then_retire = move || {
            enroll_b(&store);
            let mut b = store_client(&store);
            let read = b.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            b.take_over(&read, Target::of(read.value()), b_host())
                .expect("B's takeover write");
            rewrite::<VolumeRecord>(&store, Key::Volume(volume_id()), |held| VolumeRecord {
                state: VolumeState::Retired,
                ..held
            });
            at_flip.set(Some(viewed.borrow().len()));
        };
        let mut step = Some(flip_then_retire);
        let mut ended = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let paired = logged.pairs.borrow().len();
                if duties.open == Open::Opened
                    && paired >= 2
                    && let Some(step) = step.take()
                {
                    *logged.between_answers.borrow_mut() = Some(Box::new(step));
                }
                let exit = duties.turn(owner, now);
                if exit.is_some() {
                    ended = Some(owner.authority_report());
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Deposed, "no retirement request");
        let ended = ended.expect("the duty returned the exit");
        assert_eq!(
            (ended.state, ended.withdrawal, ended.flip),
            (State::Withdrawn, Some(Cause::Flipped), None)
        );
        assert_eq!(shard_now(&stage.store).owner, b_host());
        let before = flipped.get().expect("a pair answered shard record first");
        assert_eq!(
            (reads.borrow().len(), logged.pairs.borrow().last()),
            (before + 1, Some(&(before - 1))),
            "the pair's shard read ahead of the flip, and one read behind the retired volume record"
        );
    });
}

#[test]
fn a_takeover_ends_a_step_by_need_at_its_write_and_the_next_view_deposes() {
    use super::step_tests::{Churn, plan_reserve_in_small, wide};
    let _reserve = plan_reserve_in_small();
    staged_over(warm_volume_certified(0), |mut stage| {
        designate(&stage.store, Some(b_host()));
        let stepping = crate::storage::checkpoint::SuffixBounds { step: 16, ..wide() };
        let never = periods().with_step(std::num::NonZeroU64::new(1 << 40).unwrap());
        let (mut duties, logged) = view_duties_under(&stage, None, (stepping, never));
        let (store, registry) = (stage.store.clone(), stage.registry.clone());
        let storage = stage.storage;
        let (writes, reads) = (
            Rc::clone(&logged.shard_writes),
            Rc::clone(&logged.shard_reads),
        );
        let taken = Rc::new(Cell::new(None::<(usize, usize)>));
        let at_takeover = Rc::clone(&taken);
        let (viewed, written) = (Rc::clone(&reads), Rc::clone(&writes));
        let takeover = move || {
            enroll_b(&store);
            let mut b = store_client(&store);
            let read = b.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            b.take_over(&read, Target::of(read.value()), b_host())
                .expect("B's takeover write");
            registry.borrow_mut().entries = vec![
                registrant(own(), 1, true),
                registrant(c_pair(), 2, false),
                registrant(b_pair(), 3, false),
            ];
            at_takeover.set(Some((viewed.borrow().len(), written.get())));
        };
        let mut takeover = Some(Box::new(takeover) as Box<dyn FnOnce()>);
        duties.lane.inline_mut().hold();
        let mut churn = Churn::new();
        let (mut sooner, mut met, mut deferred, mut ended) = (0_u32, false, false, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let (early, at) = (now < duties.step_at, duties.step_at);
                let before = taken.get().is_some();
                let exit = duties.turn(owner, now);
                let stepped = early && duties.stepping && duties.step_at != at;
                sooner += u32::from(stepped && !before);
                met |= stepped && !before && taken.get().is_some();
                if sooner >= 1
                    && let Some(takeover) = takeover.take()
                {
                    *logged.before_shard_write.borrow_mut() = Some((writes.get() + 1, takeover));
                }
                deferred |= taken.get().is_some() && owner.authority_report().pending;
                if taken.get().is_none() || deferred {
                    duties.lane.inline_mut().release();
                }
                if exit.is_some() {
                    ended = Some(owner.authority_report());
                } else if duties.open == Open::Opened {
                    churn.step(owner, storage, now);
                }
                exit
            },
        );
        assert!(met, "the takeover ran inside no step by need");
        assert!(deferred, "the authority deferred B's registration");
        assert_eq!(served.exit, Exit::Deposed, "no retirement request");
        let ended = ended.expect("the duty returned the exit");
        assert_eq!(
            (ended.state, ended.withdrawal, ended.flip),
            (State::Withdrawn, Some(Cause::Flipped), None)
        );
        assert_eq!(shard_now(&stage.store).owner, b_host());
        let (views_before, written) = taken.get().expect("the takeover ran");
        assert_eq!(
            writes.get(),
            written,
            "the one write the step issued after the takeover"
        );
        assert_eq!(
            (reads.borrow().len(), logged.pairs.borrow().last()),
            (views_before + 2, Some(&views_before)),
            "the first view after the takeover ended the tenure: B's enrollment moved the volume record, so that \
             view read the shard record in its pair and once more"
        );
    });
}

#[test]
fn the_first_write_of_a_step_lands_behind_a_takeover_and_the_step_ends_unknown_with_no_end_moved() {
    use super::step_tests::{Churn, STEP_US, plan_reserve_in_small, step_duties_on};
    use crate::storage::checkpoint::WriteRefused;
    use crate::storage::store::sim::Asking;
    use crate::storage::store::{Ask, Pace, Refusal, StoreError};
    let _reserve = plan_reserve_in_small();
    staged_over(warm_volume_certified(0), |mut stage| {
        designate(&stage.store, Some(b_host()));
        let asking = Asking::over(&stage.store);
        let mut duties = step_duties_on(&stage, asking.clone(), None, STEP_US);
        let (store, registry) = (stage.store.clone(), stage.registry.clone());
        let storage = stage.storage;
        let taken = Rc::new(Cell::new(false));
        let at_takeover = Rc::clone(&taken);
        let takeover = move || {
            enroll_b(&store);
            let mut b = store_client(&store);
            let read = b.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            b.take_over(&read, Target::of(read.value()), b_host())
                .expect("B's takeover write");
            registry.borrow_mut().entries = vec![
                registrant(own(), 1, true),
                registrant(c_pair(), 2, false),
                registrant(b_pair(), 3, false),
            ];
            at_takeover.set(true);
        };
        let mut takeover = Some(Box::new(takeover) as Box<dyn FnOnce()>);
        let mut churn = Churn::new();
        let ends = || storage.with_suffix(|log| log.recorded()).unwrap();
        let (mut before, mut unknown, mut ended) = (None, None, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let stepping = duties.stepping;
                let brisk = (asking.asks.borrow().last())
                    .is_some_and(|&(_, ask, pace)| (ask, pace) == (Ask::Short, Pace::Brisk));
                if brisk
                    && !stepping
                    && let Some(takeover) = takeover.take()
                {
                    asking.record.borrow_mut().push_back(Arm::Hold);
                    *asking.rest.borrow_mut() = Some(takeover);
                    before = Some((ends(), asking.asks.borrow().len()));
                }
                let exit = duties.turn(owner, now);
                if stepping && !duties.stepping && taken.get() && unknown.is_none() {
                    unknown = Some((duties.step_refusal, ends()));
                }
                if exit.is_some() {
                    ended = Some(owner.authority_report());
                } else if duties.open == Open::Opened {
                    churn.step(owner, storage, now);
                }
                exit
            },
        );
        let (before, asked) = before.expect("a step was armed behind a brisk short ask");
        assert!(taken.get(), "the takeover ran ahead of no second ask");
        assert_eq!(
            asking.asks.borrow()[asked..]
                .iter()
                .map(|&(_, ask, pace)| (ask, pace))
                .collect::<Vec<_>>(),
            [(Ask::Short, Pace::Silent), (Ask::Rest, Pace::Brisk)],
            "the step sent its write twice and nothing behind the takeover"
        );
        assert_eq!(
            unknown,
            Some((Some(WriteRefused::Store(StoreError::Unknown)), before)),
            "the second ask's failed condition reads as no refusal, and no end of the log moved"
        );
        assert_eq!(served.exit, Exit::Deposed, "no retirement request");
        let ended = ended.expect("the duty returned the exit");
        assert_eq!(
            (ended.state, ended.withdrawal, ended.flip),
            (State::Withdrawn, Some(Cause::Flipped), None)
        );
        let landed = stage.store.release();
        assert_eq!(landed, [Outcome::NotCommitted(Refusal::Condition)]);
        assert_eq!(shard_now(&stage.store).owner, b_host());
        assert_eq!(
            duties.lane.monitors().map(|monitors| monitors.silent),
            Some(1)
        );
    });
}

#[test]
fn a_later_tenure_in_the_view_ends_the_incarnation_deposed() {
    staged(|mut stage| {
        let (mut duties, _) = view_duties(&stage, None);
        let (store, registry) = (stage.store.clone(), stage.registry.clone());
        let start = stage.rounds.now.get();
        let mut taken = false;
        let mut deposed = None;
        let disks = stage.media.clone();
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if !taken && duties.open == Open::Opened && now >= start + 40 * TEST_VIEW_US {
                    let (disk, _control) = host_over(&registry, &disks, c_pair());
                    let arena = arena_with(16, 9);
                    let clock = Ticking::default();
                    let mut fencer = fencer_of(disk, c_pair(), &arena, &clock);
                    crate::failover::takeover::tests::fence_owner(&store);
                    takeover_of(&store, c_host())
                        .run(&mut store_client(&store), &stored_c(), &mut fencer)
                        .expect("C's takeover");
                    taken = true;
                }
                let exit = duties.turn(owner, now);
                if exit.is_some() {
                    deposed = Some(owner.authority_report());
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Deposed);
        assert!(served.teardown.is_ok());
        assert_eq!(shard_now(&stage.store).owner, c_host());
        let deposed = deposed.expect("the duty returned the exit");
        assert_eq!((deposed.state, deposed.flip), (State::Withdrawn, None));
    });
}

#[test]
fn a_volume_record_that_loses_its_name_withdraws_a_serving_owner_and_ends_it_deposed_with_no_flip()
{
    use super::tests::rewrite;
    for named in [None, Some(shard())] {
        staged(|mut stage| {
            let (mut duties, _) = view_duties(&stage, None);
            let store = stage.store.clone();
            let at = Key::Volume(volume_id());
            let mut renamed = None;
            let mut ended = None;
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    if renamed.is_none() && duties.open == Open::Opened {
                        rewrite::<VolumeRecord>(&store, at, |held| VolumeRecord {
                            shard: named,
                            ..held
                        });
                        let commits = store.0.borrow().commit_count(&at);
                        renamed = Some((now, shard_now(&store), commits));
                    }
                    let exit = duties.turn(owner, now);
                    if exit.is_some() {
                        ended = Some(owner.authority_report());
                    }
                    let served_on = renamed
                        .as_ref()
                        .is_some_and(|(at, ..)| now >= at + 8 * TEST_VIEW_US);
                    exit.or_else(|| served_on.then_some(Exit::Stopped))
                },
            );
            let (_, shard_before, commits) = renamed.expect("the open completed");
            assert_eq!(
                shard_now(&stage.store),
                shard_before,
                "naming {named:?}: the shard record keeps this tenure"
            );
            assert_eq!(
                stage.store.0.borrow().commit_count(&at),
                commits,
                "naming {named:?}: no write of the volume record follows the rename"
            );
            if named.is_some() {
                assert_eq!(served.exit, Exit::Stopped, "the owner serves on");
                assert_eq!(ended, None, "no duty ended the tenure");
                return;
            }
            assert_eq!(served.exit, Exit::Deposed);
            let ended = ended.expect("the duty returned the exit");
            assert_eq!(
                (ended.state, ended.withdrawal, ended.flip),
                (State::Withdrawn, Some(Cause::Flipped), None)
            );
        });
    }
}

#[test]
fn a_foreign_listing_parks_the_tenure_retired_with_no_write() {
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, _) = view_duties(&stage, Some(listing.clone()));
        let store = stage.store.clone();
        let mut commits = None;
        let mut retiring = None;
        for known in [
            holder().instance,
            instance_of(b_host()),
            instance_of(c_host()),
        ] {
            assert_ne!(known.as_str(), FOREIGN);
        }
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open == Open::Opened && commits.is_none() {
                    listing.set(Ok(foreign_listing()));
                    duties.listing_at = now;
                    commits = Some(store.0.borrow().commit_count(&Key::Shard(shard())));
                }
                let exit = duties.turn(owner, now);
                if exit.is_some() {
                    retiring = Some(owner.authority_report());
                }
                exit
            },
        );
        let target = Target::of(&shard_now(&stage.store));
        assert_eq!(served.exit, Exit::Retire(target));
        let retiring = retiring.expect("the duty returned the exit");
        assert_eq!(
            (retiring.state, retiring.withdrawal, retiring.flip),
            (State::Withdrawn, Some(Cause::Attachment), Some(target)),
            "the duty withdrew with the attachment cause and the flip"
        );
        assert!(served.exit.parks());
        let after = stage.store.0.borrow().commit_count(&Key::Shard(shard()));
        assert_eq!(Some(after), commits, "a retirement writes nothing");
        assert!(listing.calls() >= 2);
    });
}

#[test]
fn a_foreign_listing_after_a_planned_withdrawal_ends_the_tenure_withdrawn_with_no_write() {
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, _) = view_duties(&stage, Some(listing.clone()));
        let store = stage.store.clone();
        let mut commits = None;
        let mut adopted = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if commits.is_none() {
                    if duties.open == Open::Opened && duties.viewing.is_none() {
                        listing.set(Ok(foreign_listing()));
                        duties.listing_at = now;
                        commits = Some(store.0.borrow().commit_count(&Key::Shard(shard())));
                        duties.lane.inline_mut().hold();
                    }
                    return duties.turn(owner, now);
                }
                let captured = (duties.viewing.as_ref()).is_some_and(|(_, listed, _)| {
                    listed
                        .as_ref()
                        .is_some_and(|(listed, ..)| listed.iter().any(|i| i == FOREIGN))
                });
                let inline = duties.lane.inline_mut();
                if !captured || adopted.is_some() {
                    while inline.release() {}
                    return duties.turn(owner, now);
                }
                if inline.held() == 0 {
                    return duties.turn(owner, now);
                }
                owner.authority_event(Event::Withdraw(Cause::Planned), now);
                while inline.release() {}
                let mut exit = None;
                for _ in 0..8 {
                    exit = duties.turn(owner, now);
                    if exit.is_some() || duties.viewing.is_none() {
                        break;
                    }
                }
                let report = owner.authority_report();
                let landed = duties.viewing.is_none();
                adopted = Some((landed, report.withdrawal, report.flip, exit.clone()));
                exit
            },
        );
        assert_eq!(
            adopted,
            Some((true, Some(Cause::Planned), None, None)),
            "the view with the foreign listing landed after the planned withdrawal, and its turn returned no exit"
        );
        assert_eq!(served.exit, Exit::Rerun(Rerun::Planned));
        assert!(!served.exit.parks());
        let after = stage.store.0.borrow().commit_count(&Key::Shard(shard()));
        assert_eq!(Some(after), commits, "the planned tenure writes nothing");
    });
}

#[test]
fn a_withdrawal_with_nobody_holding_keeps_viewing_each_period() {
    staged(|mut stage| {
        let (mut duties, store) = view_duties(&stage, None);
        let registry = stage.registry.clone();
        let reads = Rc::clone(&store.shard_reads);
        let mut withdrawn_at = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if withdrawn_at.is_some_and(|at| reads.borrow().len() >= at + 5) {
                    return Some(Exit::Stopped);
                }
                if duties.open == Open::Opened && withdrawn_at.is_none() {
                    for entry in &mut registry.borrow_mut().entries {
                        entry.holder = false;
                    }
                }
                if withdrawn_at.is_none() && owner.authority_report().state == State::Withdrawn {
                    assert_eq!(owner.authority_report().withdrawal, Some(Cause::Unheld));
                    withdrawn_at = Some(reads.borrow().len());
                }
                duties.turn(owner, now)
            },
        );
        assert_eq!(served.exit, Exit::Stopped, "five more views raised no exit");
    });
}

#[test]
fn the_first_view_and_a_view_behind_a_failed_read_send_two_calls_and_every_other_view_one() {
    staged(|mut stage| {
        let (mut duties, store) = view_duties(&stage, None);
        let (fail, reads) = (Rc::clone(&store.fail), Rc::clone(&store.shard_reads));
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                let views = reads.borrow().len();
                fail.set(views == 3);
                if views >= 7 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| duties.turn(owner, now),
        );
        assert_eq!(served.exit, Exit::Stopped);
        let answered: Vec<bool> = reads.borrow().iter().map(|&(_, ok)| ok).collect();
        assert_eq!(answered, [true, true, true, false, true, true, true]);
        assert_eq!(
            *store.pairs.borrow(),
            [1, 2, 3, 5, 6],
            "views 0 and 4 send each read in a call of its own"
        );
    });
}

#[test]
fn with_no_control_plane_the_poll_is_unobserved_and_the_tenure_serves() {
    staged(|mut stage| {
        let (mut duties, store) = view_duties(&stage, None);
        let reads = Rc::clone(&store.shard_reads);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if reads.borrow().len() >= 8 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                assert_eq!(owner.authority_report().state, State::Serving);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(duties.unobserved() >= 6, "{}", duties.unobserved());
    });
}

#[test]
fn a_listing_past_its_deadline_counts_as_unread() {
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, _) = view_duties(&stage, Some(listing.clone()));
        let mut held_at = None;
        let mut late = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if late.is_some() {
                    return Some(Exit::Stopped);
                }
                let exit = duties.turn(owner, now);
                if duties.open == Open::Opened && held_at.is_none() && duties.plane.is_some() {
                    assert!(duties.listed.is_some(), "a prompt listing is read");
                    duties.lane.inline_mut().hold();
                    duties.listing_at = now;
                    held_at = Some(now);
                } else if let Some(at) = held_at {
                    let inline = duties.lane.inline_mut();
                    if now > at + 2 * 1_000 && late.is_none() {
                        while inline.release() {}
                    }
                    if duties.plane.is_some() && now > at + 2 * 1_000 {
                        late = Some(duties.listed.is_none());
                    }
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(late, Some(true), "the late listing counts as unread");
    });
}

#[test]
fn a_view_submitted_a_listing_period_behind_the_adoption_carries_no_listing() {
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, _) = view_duties(&stage, Some(listing));
        let listing_us = duties.periods.listing_us;
        let mut adopted = None;
        let mut seen = 0;
        let (mut carried, mut bare) = (0, 0);
        let mut misjudged = Vec::new();
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if bare >= 3 {
                    return Some(Exit::Stopped);
                }
                let exit = duties.turn(owner, now);
                if adopted.is_none()
                    && duties.open == Open::Opened
                    && let Some((_, at, _)) = duties.listed.as_ref()
                {
                    adopted = Some(*at);
                    duties.listing_at = u64::MAX;
                }
                if let (Some(at), Some((_, listed, stamp))) = (adopted, duties.viewing.as_ref())
                    && *stamp != seen
                {
                    seen = *stamp;
                    let within = now.saturating_sub(at) <= listing_us;
                    if within != listed.is_some() {
                        misjudged.push((now - at, listed.is_some()));
                    }
                    carried += u32::from(within);
                    bare += u32::from(!within);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(carried >= 1, "a view inside the period carries the listing");
        assert_eq!(bare, 3, "three views past the period");
        assert_eq!(
            misjudged,
            [],
            "each view carries the listing exactly while it is at most one period old"
        );
    });
}

/// The view's snapshot takes the last listing only while that listing is at most one listing period old at the
/// view's submission. The first view here whose turn samples the clock in the second half of the period pauses
/// for one whole period between that sample and its steps, and the next turn samples the clock behind the pause:
/// the view is submitted on a listing older than the period and carries none. Judging the age at the turn's
/// sample would carry the listing. A turn reads the turn clock behind its sample once where it submits a view
/// over a held listing, and not at all where it submits none.
#[test]
fn a_view_submitted_behind_a_pause_carries_no_listing_older_than_a_period_at_its_submission() {
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, _) = view_duties(&stage, Some(listing));
        let listing_us = duties.periods.listing_us;
        let skipped = Cell::new(0);
        let mut adopted = None;
        let mut seen = 0;
        let (mut carried, mut paused, mut bare) = (0, 0, 0);
        let (mut misjudged, mut misread) = (Vec::new(), Vec::new());
        let (served, _) = stage.serve_until(
            |rounds, _, _| rounds.skip.set(rounds.skip.get() + skipped.take()),
            |owner, now| {
                if bare >= 3 {
                    return Some(Exit::Stopped);
                }
                let Some(at) = adopted else {
                    let exit = duties.turn(owner, now);
                    if duties.open == Open::Opened
                        && let Some((_, at, _)) = duties.listed.as_ref()
                    {
                        adopted = Some(*at);
                        duties.listing_at = u64::MAX;
                        seen = duties.stamp;
                    }
                    return exit;
                };
                let sampled = now - at;
                let pause_us = match paused == 0 && sampled >= listing_us / 2 {
                    true => listing_us,
                    false => 0,
                };
                let (exit, reads) = turn_behind_a_pause(&mut duties, owner, now, pause_us);
                let viewed = (duties.viewing.as_ref()).filter(|(.., stamp)| *stamp != seen);
                if let Some((_, listed, stamp)) = viewed {
                    seen = *stamp;
                    skipped.set(pause_us);
                    let submitted = sampled + pause_us;
                    let within = submitted <= listing_us;
                    if within != listed.is_some() {
                        misjudged.push((sampled, submitted, listed.is_some()));
                    }
                    carried += u32::from(within);
                    paused += u32::from(!within && sampled <= listing_us);
                    bare += u32::from(sampled > listing_us);
                }
                if reads != u32::from(viewed.is_some()) {
                    misread.push((sampled, viewed.is_some(), reads));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(
            carried >= 1,
            "a view submitted inside the period carries the listing"
        );
        assert_eq!(
            paused, 1,
            "one view sampled inside the period and submitted past it"
        );
        assert_eq!(bare, 3, "three views sampled past the period");
        assert_eq!(
            misjudged,
            [],
            "each view carries the listing exactly while it is at most one period old at its submission: (the \
             listing's age at the turn's sample, its age at the view's submission, whether the view carries it)"
        );
        assert_eq!(
            misread,
            [],
            "a turn reads the clock behind its sample once for a view it submits and not otherwise: (the \
             listing's age at the turn's sample, whether the turn submitted a view, its readings)"
        );
    });
}

/// A listing counts as read only where its completion is adopted within the listing deadline of its request.
/// The turn here that adopts a listing's completion samples the clock inside the deadline and pauses for the
/// whole deadline between that sample and its steps, so the adoption stands past the deadline and the listing
/// counts as unread. Judging the age at the turn's sample would adopt it.
#[test]
fn a_listing_adopted_behind_a_pause_past_its_deadline_counts_as_unread() {
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, _) = view_duties(&stage, Some(listing));
        let deadline_us = duties.periods.listing_deadline_us;
        let mut prompt = false;
        let mut sent = None;
        let mut late = None;
        let mut adopting = 0;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if late.is_some() {
                    return Some(Exit::Stopped);
                }
                if !prompt {
                    let exit = duties.turn(owner, now);
                    if duties.open == Open::Opened && duties.plane.is_some() {
                        assert!(duties.listed.is_some(), "a prompt listing is read");
                        (prompt, duties.listed, duties.listing_at) = (true, None, now);
                    }
                    return exit;
                }
                let pause_us = match sent {
                    Some(_) => deadline_us,
                    None => 0,
                };
                let (exit, reads) = turn_behind_a_pause(&mut duties, owner, now, pause_us);
                match sent {
                    None if duties.plane.is_none() => sent = Some(now),
                    Some(sent) if duties.plane.is_some() => {
                        late = Some((now - sent <= deadline_us, duties.listed.is_some()));
                        adopting = reads;
                    }
                    _ => {}
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(
            late,
            Some((true, false)),
            "whether the adopting turn sampled the clock inside the deadline, and whether the listing counts \
             as read"
        );
        assert_eq!(
            adopting, 1,
            "the adopting turn's readings of the clock behind its sample"
        );
    });
}

/// A read listing is stamped with the clock at its adoption, the reading its age was judged on, and its age at
/// a later view's submission counts from that stamp. The turn here that adopts a listing's completion pauses for
/// half the listing deadline between its sample and its steps, so the adoption stands inside the deadline: the
/// listing counts as read, and its stamp reads that turn's sample plus the pause. An owner that judges the age
/// on the adoption's reading and stamps the turn's sample would date the listing early by the pause, and a view
/// would drop it that much short of a listing period behind its adoption.
#[test]
fn a_listing_adopted_behind_a_pause_is_stamped_at_its_adoption() {
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, _) = view_duties(&stage, Some(listing));
        let pause_us = duties.periods.listing_deadline_us / 2;
        let mut prompt = false;
        let mut sent = false;
        let mut adopted = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if adopted.is_some() {
                    return Some(Exit::Stopped);
                }
                if !prompt {
                    let exit = duties.turn(owner, now);
                    if duties.open == Open::Opened && duties.plane.is_some() {
                        assert!(duties.listed.is_some(), "a prompt listing is read");
                        (prompt, duties.listed, duties.listing_at) = (true, None, now);
                    }
                    return exit;
                }
                let paused_us = if sent { pause_us } else { 0 };
                let (exit, _) = turn_behind_a_pause(&mut duties, owner, now, paused_us);
                if !sent {
                    sent = duties.plane.is_none();
                } else if duties.plane.is_some() {
                    let stamp = duties.listed.as_ref().map(|(_, at, _)| *at);
                    adopted = Some((stamp, now + pause_us));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (stamp, paused_to) = adopted.expect("the listing's completion was adopted");
        assert_eq!(
            stamp,
            Some(paused_to),
            "the adopted listing's stamp, and the adopting turn's sample plus its pause"
        );
    });
}

/// The listing deadline counts from the listing's submission. The turn here that submits a listing pauses for
/// the whole deadline between its sample and its steps, the next turn samples the clock behind that pause, one
/// round behind the submission, and adopts the completion: the listing counts as read. Counting the deadline
/// from the submitting turn's sample would count the pause into the listing's age and leave it unread.
#[test]
fn a_listing_submitted_behind_a_pause_counts_its_deadline_from_its_submission() {
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, _) = view_duties(&stage, Some(listing));
        let deadline_us = duties.periods.listing_deadline_us;
        let skipped = Cell::new(0);
        let mut prompt = false;
        let mut sent = None;
        let mut answered = None;
        let mut submitting = 0;
        let (served, _) = stage.serve_until(
            |rounds, _, _| rounds.skip.set(rounds.skip.get() + skipped.take()),
            |owner, now| {
                if answered.is_some() {
                    return Some(Exit::Stopped);
                }
                if !prompt {
                    let exit = duties.turn(owner, now);
                    if duties.open == Open::Opened && duties.plane.is_some() {
                        assert!(duties.listed.is_some(), "a prompt listing is read");
                        (prompt, duties.listed, duties.listing_at) = (true, None, now);
                    }
                    return exit;
                }
                let pause_us = match sent {
                    Some(_) => 0,
                    None => deadline_us,
                };
                let (exit, reads) = turn_behind_a_pause(&mut duties, owner, now, pause_us);
                match sent {
                    None if duties.plane.is_none() => {
                        sent = Some(now + pause_us);
                        submitting = reads;
                        skipped.set(pause_us);
                    }
                    Some(sent) if duties.plane.is_some() => {
                        answered = Some((now - sent, duties.listed.is_some()));
                    }
                    _ => {}
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(
            answered,
            Some((ROUND_US, true)),
            "the completion's age at its adoption, counted from the submission, and whether the listing \
             counts as read"
        );
        assert_eq!(
            submitting, 1,
            "the submitting turn's readings of the clock behind its sample"
        );
    });
}

/// An answer of the turn clock that is no reading starts no act and takes no stamp (STEP-READING). A turn with a
/// listing due whose clock answers a step sends none. Neither does the next turn, on which the serving clock's
/// pass at the request gets no first reading and a second one that reads: such a pass gives no sample for the
/// listing's hold. The turn behind those two, whose clocks read, sends the listing with no new due time set. A
/// turn with no reading of the turn clock adopts no listing that came back, and a view submitted on such a turn
/// carries no listing that was adopted before it. An owner that took the step for a reading would send, adopt and
/// carry on it, and one that took the pass's second reading for a sample would send on that.
#[test]
fn a_turn_whose_clock_gives_no_reading_sends_no_listing_adopts_none_and_views_without_one() {
    use crate::host::turns::TurnTime;
    /// A serving clock that gives its first reading none and reads the stage's clock from then on.
    struct FailsOnce(Cell<bool>, Rc<Cell<u64>>);
    impl crate::storage::ServingClock for FailsOnce {
        fn now_us(&self) -> Option<u64> {
            self.0.replace(true).then(|| self.1.get())
        }
    }
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, _) = view_duties(&stage, Some(listing));
        let serving_clock = Rc::clone(&stage.rounds.now);
        let mut step = 0;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let unread = &mut || TurnTime::Stepped(now + 1_000);
                let exit = match step {
                    0 => {
                        let exit = duties.turn(owner, now);
                        if duties.open != Open::Opened || duties.plane.is_none() {
                            return exit;
                        }
                        assert!(duties.listed.is_some(), "a prompt listing is read");
                        (duties.listed, duties.listing_at) = (None, now);
                        duties.view_at = u64::MAX;
                        exit
                    }
                    1 => {
                        let exit = duties.turn_reading(owner, now, unread);
                        assert!(duties.plane.is_some(), "no reading of the turn clock");
                        exit
                    }
                    2 => {
                        let fails = FailsOnce(Cell::new(false), Rc::clone(&serving_clock));
                        owner.set_serving_clock(Box::new(fails));
                        let exit = duties.turn(owner, now);
                        assert!(duties.plane.is_some(), "no sample of the serving clock");
                        exit
                    }
                    3 | 5 => {
                        if step == 5 {
                            duties.listing_at = now;
                        }
                        let exit = duties.turn(owner, now);
                        assert!(
                            duties.plane.is_none(),
                            "both clocks read: the listing goes out"
                        );
                        exit
                    }
                    4 => {
                        let exit = duties.turn_reading(owner, now, unread);
                        assert!(
                            duties.plane.is_some() && duties.listed.is_none(),
                            "the completion came back and is not adopted"
                        );
                        exit
                    }
                    6 => {
                        let exit = duties.turn(owner, now);
                        assert!(duties.listed.is_some(), "a reading adopts the next one");
                        (duties.listing_at, duties.view_at) = (u64::MAX, now);
                        exit
                    }
                    7 => {
                        let exit = duties.turn_reading(owner, now, unread);
                        let carried = duties.viewing.as_ref().map(|view| view.1.is_some());
                        assert_eq!(carried, Some(false), "the view goes out with no listing");
                        exit
                    }
                    _ => return Some(Exit::Stopped),
                };
                step += 1;
                exit
            },
        );
        assert_eq!((served.exit, step), (Exit::Stopped, 8));
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GoneMark {
    AfterTheRead,
    AtTheRead,
    BeforeTheRead,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stall {
    TurnsRun,
    TurnsStop,
    StopBehindATurnsClockRead,
    /// No turn runs during the stall, and the serving clock gives no sample from the view's submission on: it
    /// stands below the last sample the owner took, so each pass behind it records a clock fault.
    StopWithNoServingSample,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Stalled {
    exit: Exit,
    cause: Option<Cause>,
    stalled_views_listing: Enumeration,
    views_behind: u64,
}

fn b_entry(store: &Shared, kind: EventKind) {
    rewrite_volume(store, |record| {
        let held = record
            .events
            .iter_mut()
            .rfind(|event| event.host == b_host());
        match held {
            Some(entry) => entry.kind = kind,
            None => {
                record.events.push(AttachmentEvent {
                    seq: record.next,
                    kind,
                    host: b_host(),
                    era: ERA,
                    instance: Some(instance_of(b_host())),
                });
                record.next += 1;
            }
        }
    });
}

fn stalled_view(
    age_us: u64,
    mark: GoneMark,
    stall: Stall,
    lists_again: bool,
    bump: bool,
) -> Stalled {
    stalled_view_adopted_behind_a_pause(0, (age_us, mark, stall), lists_again, bump)
}

fn stalled_view_adopted_behind_a_pause(
    pause_us: u64,
    row: (u64, GoneMark, Stall),
    lists_again: bool,
    bump: bool,
) -> Stalled {
    stalled_view_behind_pauses((0, pause_us), row, lists_again, bump)
}

/// [`stalled_view_adopted_behind_a_pause`] over a listing whose request goes out behind a pause too: the owner's
/// thread stands still for `sent_behind_us` between the deadline sample of the turn that sends the tenure's first
/// listing and that turn's duties, so the serving clock and the turn clock both stand that much later at the
/// request, and the next turn samples them behind the pause.
fn stalled_view_behind_pauses(
    (sent_behind_us, pause_us): (u64, u64),
    (age_us, mark, stall): (u64, GoneMark, Stall),
    lists_again: bool,
    bump: bool,
) -> Stalled {
    let (store, media) = warm_volume_certified(1);
    b_entry(&store, EventKind::Attach);
    staged_over((store, media), |mut stage| {
        let listing = Listing::new(&Events::default());
        let mut listed = clean_listing();
        listed.push(instance_of(b_host()).as_str().to_owned());
        listing.set(Ok(listed));
        let (mut duties, _) = view_duties(&stage, Some(listing));
        let (store, registry, disks) = (
            stage.store.clone(),
            stage.registry.clone(),
            stage.media.clone(),
        );
        let serving_clock = Rc::clone(&stage.rounds.now);
        let sent_behind = Cell::new(0);
        let mut sent = sent_behind_us == 0;
        let judged_at = Cell::new(None::<u64>);
        let pausing = Cell::new(false);
        let mut sampled_ahead_of_the_pause = None::<u64>;
        let stalling = Cell::new(false);
        let mut gone = false;
        let mut last_turn = 0;
        let mut landed = None::<(u64, Enumeration)>;
        let mut cause = None;
        let (served, _) = stage.serve_until(
            |rounds, turn, _| {
                rounds.skip.set(rounds.skip.get() + sent_behind.take());
                if pausing.replace(false) {
                    rounds.skip.set(rounds.skip.get() + pause_us);
                }
                let (Some(at), true) = (judged_at.get(), stalling.get()) else {
                    return;
                };
                let left = at.saturating_sub(turn * ROUND_US + rounds.skip.get());
                let jump = match stall {
                    Stall::TurnsRun => left.min(age_us / 40),
                    Stall::TurnsStop
                    | Stall::StopBehindATurnsClockRead
                    | Stall::StopWithNoServingSample => left,
                };
                rounds.skip.set(rounds.skip.get() + jump);
            },
            |owner, now| {
                if landed.is_some_and(|(views, _)| duties.views >= views + 4) {
                    return Some(Exit::Stopped);
                }
                if !sent && duties.plane.is_some() {
                    sent = true;
                    serving_clock.set(now + sent_behind_us);
                    sent_behind.set(sent_behind_us);
                    // The turn submits no view: a view's submission takes a deadline sample of its own, which
                    // would stand between the pause and the listing's request.
                    let view_at = std::mem::replace(&mut duties.view_at, u64::MAX);
                    let (exit, _) = turn_behind_a_pause(&mut duties, owner, now, sent_behind_us);
                    duties.view_at = view_at;
                    assert!(
                        duties.plane.is_none() && duties.viewing.is_none(),
                        "the turn sends the tenure's first listing behind its pause, and no view"
                    );
                    last_turn = now;
                    return exit;
                }
                let idle = duties.open == Open::Opened && duties.viewing.is_none();
                let adopted = idle && duties.listed.is_some() && duties.plane.is_some();
                if pause_us > 0 && adopted && sampled_ahead_of_the_pause.is_none() {
                    sampled_ahead_of_the_pause = Some(now);
                    pausing.set(true);
                    duties.listing_at = now;
                    duties.view_at = u64::MAX;
                    duties.lane.inline_mut().hold();
                    return duties.turn(owner, now);
                }
                if let Some(sampled) = sampled_ahead_of_the_pause
                    .filter(|_| judged_at.get().is_none() && duties.plane.is_none())
                {
                    duties.lane.inline_mut().release_all();
                    assert_eq!(duties.turn(owner, sampled), None);
                    assert!(duties.plane.is_some(), "the turn takes the held listing");
                }
                if judged_at.get().is_none()
                    && idle
                    && let Some((_, adopted_at, _)) = duties.listed
                {
                    judged_at.set(Some(adopted_at + age_us));
                    duties.listing_at = u64::MAX;
                    duties.view_at = now;
                    duties.lane.inline_mut().defer();
                    if mark != GoneMark::Never {
                        b_entry(&store, EventKind::Ended);
                    }
                }
                if stalling.get() && mark == GoneMark::BeforeTheRead && !gone {
                    b_entry(&store, EventKind::Gone);
                    gone = true;
                }
                if stalling.get() && judged_at.get().is_some_and(|at| now >= at) {
                    if mark == GoneMark::AtTheRead {
                        b_entry(&store, EventKind::Gone);
                    }
                    if bump {
                        let (disk, _control) = host_over(&registry, &disks, c_pair());
                        let (arena, clock) = (arena_with(16, 9), Ticking::default());
                        let mut fencer = fencer_of(disk, c_pair(), &arena, &clock);
                        crate::failover::takeover::tests::fence_owner(&store);
                        takeover_of(&store, c_host())
                            .run(&mut store_client(&store), &stored_c(), &mut fencer)
                            .expect("C's takeover");
                    }
                    assert!(duties.lane.inline_mut().release_deferred());
                    if mark == GoneMark::AfterTheRead {
                        b_entry(&store, EventKind::Gone);
                    }
                    stalling.set(false);
                    let turn_clock = match stall {
                        Stall::StopBehindATurnsClockRead => last_turn,
                        Stall::TurnsRun | Stall::TurnsStop | Stall::StopWithNoServingSample => now,
                    };
                    let exit = duties.turn(owner, turn_clock);
                    assert!(duties.viewing.is_none(), "the stalled view landed");
                    landed = Some((duties.views, duties.enumeration));
                    cause = owner.authority_report().withdrawal;
                    if lists_again {
                        duties.listing_at = now;
                    }
                    return exit;
                }
                let exit = duties.turn(owner, now);
                last_turn = now;
                if landed.is_some() {
                    while duties.lane.inline_mut().release_deferred() {}
                    cause = owner.authority_report().withdrawal;
                } else if judged_at.get().is_some() && duties.viewing.is_some() {
                    if stall == Stall::StopWithNoServingSample && !stalling.get() {
                        let sample = owner.serving_sample();
                        owner.set_serving_clock(Box::new(Backward(sample - 1)));
                    }
                    stalling.set(true);
                }
                exit
            },
        );
        let (views, stalled_views_listing) = landed.expect("the stalled view landed");
        Stalled {
            exit: served.exit,
            cause,
            stalled_views_listing,
            views_behind: duties.views - views,
        }
    })
}

const HOLD_LESS_A_DEADLINE_US: u64 = LISTING_HOLD_US - 1_000;

const STALLS: [Stall; 3] = [
    Stall::TurnsRun,
    Stall::TurnsStop,
    Stall::StopBehindATurnsClockRead,
];

#[test]
fn a_view_that_lands_the_hold_behind_its_listing_s_request_leaves_that_listing_unjudged() {
    for (stall, mark) in STALLS.into_iter().flat_map(|stall| {
        [
            (stall, GoneMark::AtTheRead),
            (stall, GoneMark::BeforeTheRead),
        ]
    }) {
        let inside = stalled_view(HOLD_LESS_A_DEADLINE_US - 1, mark, stall, false, false);
        assert!(
            matches!(inside.exit, Exit::Retire(_)),
            "{stall:?} {mark:?}: {inside:?}"
        );
        assert_eq!(
            (inside.cause, inside.stalled_views_listing),
            (Some(Cause::Attachment), Enumeration::Foreign),
            "{stall:?} {mark:?}: a listing one microsecond inside the hold is judged"
        );
        for age_us in [LISTING_HOLD_US, DETACH_SETTLE_US] {
            let row = stalled_view(age_us, mark, stall, false, false);
            assert_eq!(
                (row.exit, row.cause, row.stalled_views_listing),
                (Exit::Stopped, None, Enumeration::Unlisted),
                "{stall:?} {mark:?} at {age_us}"
            );
        }
    }
}

#[test]
fn a_listing_dequeued_behind_an_owner_pause_ages_from_its_request() {
    let pause_us = 5 * ROUND_US;
    for mark in [GoneMark::AtTheRead, GoneMark::BeforeTheRead] {
        let row = (HOLD_LESS_A_DEADLINE_US - 1, mark, Stall::TurnsStop);
        let inside = stalled_view_adopted_behind_a_pause(pause_us, row, false, false);
        assert!(
            matches!(inside.exit, Exit::Retire(_)),
            "{mark:?}: a listing requested less than the hold ahead of the view's read is judged: {inside:?}"
        );
        let row = (LISTING_HOLD_US, mark, Stall::TurnsStop);
        let row = stalled_view_adopted_behind_a_pause(pause_us, row, false, false);
        assert_eq!(
            (row.exit, row.cause, row.stalled_views_listing),
            (Exit::Stopped, None, Enumeration::Unlisted),
            "{mark:?}: the view's read lands the hold behind the listing's request"
        );
    }
}

/// A listing's hold counts from a sample of the serving clock taken at its request (STEP-READING). The owner's
/// thread stands still here for a listing deadline between the deadline sample of the turn that sends the listing
/// and the request, and the view's read lands less than the hold behind the request: the listing is judged, and
/// the foreign attachment it names retires the tenure. A hold counted from that turn's deadline sample, which lies
/// the pause ahead of the request, drops the listing inside its hold, and the attachment reads unlisted. The
/// control: a view whose read lands the hold behind the listing's adoption leaves the listing unjudged.
#[test]
fn a_listing_sent_behind_an_owner_pause_is_held_from_the_serving_clock_s_sample_at_its_request() {
    let sent_behind_us = LISTING_HOLD_US - HOLD_LESS_A_DEADLINE_US;
    for mark in [GoneMark::AtTheRead, GoneMark::BeforeTheRead] {
        let row = (HOLD_LESS_A_DEADLINE_US - 1, mark, Stall::TurnsStop);
        let inside = stalled_view_behind_pauses((sent_behind_us, 0), row, false, false);
        assert!(
            matches!(inside.exit, Exit::Retire(_)),
            "{mark:?}: {inside:?}"
        );
        assert_eq!(
            (inside.cause, inside.stalled_views_listing),
            (Some(Cause::Attachment), Enumeration::Foreign),
            "{mark:?}: a listing requested less than the hold ahead of the view's read is judged"
        );
        let row = (LISTING_HOLD_US, mark, Stall::TurnsStop);
        let past = stalled_view_behind_pauses((sent_behind_us, 0), row, false, false);
        assert_eq!(
            (past.exit, past.cause, past.stalled_views_listing),
            (Exit::Stopped, None, Enumeration::Unlisted),
            "{mark:?}: the view's read lands the hold behind the listing's request"
        );
    }
}

/// The listing's hold is asked of a sample of the serving clock at its far end too, the adoption of the view that
/// carries the listing (STEP-READING). The serving clock here gives no sample from the view's submission on, the
/// view stalls past the hold, and the listed instance's entry goes `Gone` meanwhile. The pass at the view's
/// adoption gives no sample, so the listing counts as aged and goes unjudged, and the instance it names retires
/// nothing. A hold judged on the number that such a pass goes on with, the last sample from before the stall,
/// reads the listing inside its hold and judges an instance that it can no longer know attached. The control: the
/// same view under a serving clock that reads, landing inside the hold, is judged and retires the tenure.
#[test]
fn a_view_adopted_with_no_sample_of_the_serving_clock_leaves_its_listing_unjudged() {
    for mark in [GoneMark::AtTheRead, GoneMark::BeforeTheRead] {
        let inside = stalled_view(
            HOLD_LESS_A_DEADLINE_US - 1,
            mark,
            Stall::TurnsStop,
            false,
            false,
        );
        assert_eq!(
            (inside.cause, inside.stalled_views_listing),
            (Some(Cause::Attachment), Enumeration::Foreign),
            "{mark:?}: the control, inside the hold under a clock that reads: {inside:?}"
        );
        for age_us in [LISTING_HOLD_US, DETACH_SETTLE_US] {
            let stall = Stall::StopWithNoServingSample;
            let unread = stalled_view(age_us, mark, stall, false, false);
            assert!(
                !matches!(unread.exit, Exit::Retire(_)),
                "{mark:?} at {age_us}: {unread:?}"
            );
            assert_eq!(
                (unread.cause, unread.stalled_views_listing),
                (None, Enumeration::Unlisted),
                "{mark:?} at {age_us}: the listing goes unjudged"
            );
        }
    }
}

#[test]
fn a_stalled_view_that_reads_an_ended_entry_retires_nothing_at_any_age() {
    for (stall, age_us) in STALLS.into_iter().flat_map(|stall| {
        [
            (stall, HOLD_LESS_A_DEADLINE_US - 1),
            (stall, DETACH_SETTLE_US),
        ]
    }) {
        let row = stalled_view(age_us, GoneMark::AfterTheRead, stall, false, false);
        let listing = match age_us < HOLD_LESS_A_DEADLINE_US {
            true => Enumeration::Matches,
            false => Enumeration::Unlisted,
        };
        assert_eq!(
            (row.exit, row.cause, row.stalled_views_listing),
            (Exit::Stopped, None, listing),
            "{stall:?} at {age_us}"
        );
    }
}

#[test]
fn an_instance_that_lists_again_behind_a_stalled_view_retires_the_owner_at_the_view_that_carries_it()
 {
    for (stall, mark) in STALLS.into_iter().flat_map(|stall| {
        [
            (stall, GoneMark::AtTheRead),
            (stall, GoneMark::AfterTheRead),
        ]
    }) {
        let row = stalled_view(DETACH_SETTLE_US, mark, stall, true, false);
        assert!(
            matches!(row.exit, Exit::Retire(_)),
            "{stall:?} {mark:?}: {row:?}"
        );
        let views = match stall {
            Stall::StopBehindATurnsClockRead => 2,
            Stall::TurnsRun | Stall::TurnsStop | Stall::StopWithNoServingSample => 1,
        };
        assert_eq!(
            (row.cause, row.stalled_views_listing, row.views_behind),
            (Some(Cause::Attachment), Enumeration::Unlisted, views),
            "{stall:?} {mark:?}: the first view submitted behind the listing's adoption carries it"
        );
    }
}

#[test]
fn a_later_tenure_s_bump_inside_the_stall_ends_the_incarnation_deposed() {
    for (stall, age_us) in STALLS.into_iter().flat_map(|stall| {
        [
            (stall, HOLD_LESS_A_DEADLINE_US - 1),
            (stall, DETACH_SETTLE_US),
        ]
    }) {
        let row = stalled_view(age_us, GoneMark::Never, stall, false, true);
        assert_eq!(row.exit, Exit::Deposed, "{stall:?} at {age_us}");
    }
}

struct Unwinds;

impl ControlPlane for Unwinds {
    fn attachments(&mut self, _: &VolumeId) -> Result<Vec<String>, Unlisted> {
        panic!("a planted listing panic")
    }
}

#[test]
fn a_panicking_listing_ends_the_tenure_with_a_rerun() {
    staged(|mut stage| {
        let (mut duties, _) = view_duties(&stage, None);
        duties.plane = Some(Plane(Box::new(Unwinds)));
        let (served, _) = stage.serve_until(
            |_, turn, stop| {
                if turn > 2_000 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| duties.turn(owner, now),
        );
        assert_eq!(served.exit, Exit::Rerun(Rerun::Unwound));
        assert_eq!(duties.open, Open::Stopped);
        assert!(served.teardown.is_ok(), "the owner still tears down");
    });
}

#[test]
fn a_listing_due_with_a_view_runs_after_the_view() {
    staged(|mut stage| {
        let events = Events::default();
        let listing = Listing::new(&events);
        let (mut duties, _) = view_duties(&stage, Some(listing.clone()));
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if listing.calls() >= 2 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| duties.turn(owner, now),
        );
        assert_eq!(served.exit, Exit::Stopped);
        let events = events.lock().unwrap();
        let first = events.iter().position(|event| *event == "listing").unwrap();
        assert_eq!(
            events[..first],
            ["view"],
            "the first listing ran after the first view"
        );
    });
}

/// A view is two store calls and can wait behind a running listing or a running drop, and the three complete
/// within the view period.
#[test]
fn periods_refuse_deadlines_that_reach_the_view_period() {
    let bounds = bounds_of(limits());
    // A drop ahead of the view: three store calls of 834 outlast the view period.
    assert_eq!(
        Periods::new(&bounds, 2_500, 60_000, (834, 500)),
        Err(PeriodRefusal::Deadlines)
    );
    let admitted = Periods::new(&bounds, 2_500, 60_000, (833, 500)).unwrap();
    assert_eq!(
        (admitted.store_deadline_us(), admitted.listing_deadline_us()),
        (833, 500),
        "the deadlines the store class and the control-plane class are built with"
    );
    assert_eq!(
        Periods::new(&bounds, 2_100, 60_000, (700, 100)),
        Err(PeriodRefusal::Deadlines)
    );
    assert!(Periods::new(&bounds, 2_101, 60_000, (700, 100)).is_ok());
    assert_eq!(
        Periods::new(&bounds, 2_500, 60_000, (u64::MAX, 500)),
        Err(PeriodRefusal::Deadlines)
    );
    assert_eq!(
        Periods::new(&bounds, 2_500, 60_000, (0, 500)),
        Err(PeriodRefusal::Deadlines)
    );
    assert_eq!(
        Periods::new(&bounds, 0, 60_000, (100, 100)),
        Err(PeriodRefusal::View)
    );
    assert_eq!(
        Periods::new(&bounds, 2_500, 60_000, (100, 0)),
        Err(PeriodRefusal::ListingDeadline)
    );
    for listing_us in [0, 2_499] {
        assert_eq!(
            Periods::new(&bounds, 2_500, listing_us, (100, 100)),
            Err(PeriodRefusal::Listing)
        );
    }
    assert!(Periods::new(&bounds, 2_500, 2_500, (100, 100)).is_ok());
    assert_eq!(
        Periods::new(&bounds, VIEW_MAX + 1, 60_000, (100, 100)),
        Err(PeriodRefusal::View)
    );
    assert_eq!(
        Periods::new(&bounds, VIEW_MAX, 60_000_000, (1_000_000, 1_000_001)),
        Err(PeriodRefusal::ListingDeadline)
    );
    assert_eq!(
        Periods::new(&bounds, VIEW_MAX, LISTING_US, (750_000, 1_000_000)),
        Err(PeriodRefusal::Deadlines)
    );
    assert!(Periods::new(&bounds, VIEW_MAX, LISTING_US, (749_999, 1_000_000)).is_ok());
    // Two reads of 1.4 s each and a listing of 1 s outlast the view period, under a window that would admit them.
    assert_eq!(
        Periods::new(
            &bounds_with(limits(), 6_000_000, 0),
            VIEW_MAX,
            LISTING_US,
            (1_400_000, 1_000_000)
        ),
        Err(PeriodRefusal::Deadlines)
    );
}

/// A poll's volume read follows the request of the listing it judges by at most the listing's deadline, the listing
/// period, one lane job ahead of the view and the view's volume read. `Periods::new` admits only periods whose sum
/// of those terms stays below `LISTING_HOLD_US`. A detach settle time must exceed that constant, and `Periods::new`
/// does not check the settle time.
#[test]
fn periods_refuse_a_listing_held_for_the_settle_floor() {
    let bounds = bounds_of(limits());
    // A store call ahead of the view: the listing's 100, the store call's 700 and the volume read's 700.
    let behind_a_store_call = LISTING_HOLD_US - 100 - 700 - 700;
    assert_eq!(
        Periods::new(&bounds, 2_500, behind_a_store_call, (700, 100)),
        Err(PeriodRefusal::Listing)
    );
    assert!(Periods::new(&bounds, 2_500, behind_a_store_call - 1, (700, 100)).is_ok());
    // A listing ahead of the view: the cached listing's 1_000, the running listing's 1_000 and the read's 500.
    let behind_a_listing = LISTING_HOLD_US - 1_000 - 1_000 - 500;
    assert_eq!(
        Periods::new(&bounds, 2_500, behind_a_listing, (500, 1_000)),
        Err(PeriodRefusal::Listing)
    );
    assert!(Periods::new(&bounds, 2_500, behind_a_listing - 1, (500, 1_000)).is_ok());
    assert_eq!(
        Periods::new(&bounds, 2_500, u64::MAX, (500, 1_000)),
        Err(PeriodRefusal::Listing)
    );
}

/// The poll that enrolls a standby completes within one serving window of the first Report that lists it. That
/// Report can be submitted its deadline before the registration, the next view is due one view period after the
/// last, a listing or the open's store call and the drop queued behind it run ahead of it, and it makes two store
/// calls.
#[test]
fn periods_refuse_a_view_that_outlasts_the_serving_window() {
    let report_us = limits().report_timeout();
    let windowed = |window| bounds_with(limits(), window, 0);
    // A listing deadline of 1_000 above the 800 of the open's store call and the drop queued behind it, at 400
    // each: the listing is the job ahead of the view.
    let behind_a_listing = report_us + 2_500 + 1_000 + 2 * 400;
    assert_eq!(
        Periods::new(&windowed(behind_a_listing), 2_500, 60_000, (400, 1_000)),
        Err(PeriodRefusal::Window)
    );
    assert!(Periods::new(&windowed(behind_a_listing + 1), 2_500, 60_000, (400, 1_000)).is_ok());
    let behind_a_write_and_a_drop = report_us + 2_500 + 2 * 700 + 2 * 700;
    assert_eq!(
        Periods::new(
            &windowed(behind_a_write_and_a_drop),
            2_500,
            60_000,
            (700, 100)
        ),
        Err(PeriodRefusal::Window)
    );
    assert!(
        Periods::new(
            &windowed(behind_a_write_and_a_drop + 1),
            2_500,
            60_000,
            (700, 100)
        )
        .is_ok()
    );
    // A Report deadline of 1_800: a Report submitted at 0 lists a pair registered at 1_720, and its deferral
    // lapses at 3_800, before a view due 2_500 after one submitted at 1_600.
    let late_report = Bounds::new(8, 1, 3_800, 1_800, 1_900, 0).unwrap();
    assert_eq!(
        Periods::new(&late_report, 2_500, 60_000, (100, 1_000)),
        Err(PeriodRefusal::Window)
    );
    assert_eq!(
        Periods::new(&windowed(1_000_000), VIEW_MAX, LISTING_US, (1_000, 1_000)),
        Err(PeriodRefusal::Window)
    );
}

#[test]
fn a_failed_volume_read_admits_a_standby_the_last_volume_record_bound() {
    staged(serves_through_failed_volume_reads);
}

/// BIND-AT-ATTACH: C's attach entry binds C's instance, so the binding of the last volume record read holds no peer
/// for C. A view whose volume read fails still admits C's listed instance from that record, and each such view is
/// unobserved while the tenure serves.
#[test]
fn a_failed_volume_read_admits_a_standby_whose_entry_binds_its_instance() {
    let (store, media) = warm_volume_certified(1);
    bind_c(&store, EventKind::Attach);
    staged_over((store, media), serves_through_failed_volume_reads);
}

/// READ-ORDER with BIND-AT-ATTACH: a view that read the volume record after the listing was adopted produced the
/// last binding, and every later volume read fails, so each later view judges that older listing, which names C,
/// against the binding alone. The binding admits C's instance when the caller's lookup binds C, when C's attach
/// entry binds it and when C's ended entry binds it (ENDED-NEVER-RETIRES), so no view retires the volume, the
/// tenure serves and the listing result reads as matching.
#[test]
fn a_failed_volume_read_admits_an_older_listing_of_a_standby_whose_entry_binds_its_instance() {
    for entry in [None, Some(EventKind::Attach), Some(EventKind::Ended)] {
        let (store, media) = warm_volume_certified(1);
        if let Some(kind) = entry {
            bind_c(&store, kind);
        }
        serves_an_older_listing_through_failed_volume_reads((store, media), entry);
    }
}

/// Serves the stage of `volume` until a view that read the volume record after the listing's adoption produced the
/// binding, fails every later volume read, and requires that the views judging that listing, which names C, retire
/// nothing while the tenure serves. `entry` is the kind of C's entry when it binds C's instance.
fn serves_an_older_listing_through_failed_volume_reads(
    volume: (Shared, crate::storage::device::sim::Media),
    entry: Option<EventKind>,
) {
    staged_over(volume, |mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, store) = view_duties(&stage, Some(listing));
        let (fail, reads) = (Rc::clone(&store.fail_volume), Rc::clone(&store.shard_reads));
        let c = instance_of(c_host()).as_str().to_owned();
        let (mut failed_from, mut seen, mut judged) = (None, 0, 0);
        let mut withdrawal = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if failed_from.is_some_and(|from| reads.borrow().len() >= from + 6) {
                    return Some(Exit::Stopped);
                }
                let older = match (&duties.listed, &duties.peers) {
                    (Some((_, _, adopted)), Some((_, bound))) => adopted < bound,
                    _ => false,
                };
                let idle = duties.open == Open::Opened && duties.viewing.is_none();
                if failed_from.is_none() && idle && older {
                    fail.set(true);
                    duties.listing_at = u64::MAX;
                    failed_from = Some(reads.borrow().len());
                }
                let exit = duties.turn(owner, now);
                if let Some((_, listed, stamp)) = &duties.viewing
                    && failed_from.is_some()
                    && *stamp != seen
                {
                    seen = *stamp;
                    judged += usize::from(listed.as_ref().is_some_and(|(l, ..)| l.contains(&c)));
                }
                withdrawal = withdrawal.or(owner.authority_report().withdrawal);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped, "{entry:?}: no retirement");
        assert_eq!(withdrawal, None, "{entry:?}");
        assert!(
            judged >= 2,
            "{entry:?}: {judged} failed views judged the listing that names C"
        );
        assert_eq!(
            duties.enumeration,
            Enumeration::Matches,
            "{entry:?}: the failed views judged every listed record"
        );
        let (binding, _) = duties.peers.as_ref().expect("the binding");
        assert_eq!(
            binding.iter().map(|peer| peer.host).collect::<Vec<_>>(),
            [c_host()],
            "{entry:?}: the binding holds C once"
        );
    });
}

/// OWNER-EVENTS at a view that read its volume record: host B, which the caller's lookup does not bind, holds a
/// retained ended entry that binds B's instance and a later live attach that binds none and has no pair. The
/// binding for a later view without the record holds B through the ended entry. The view that read the record
/// judges the attach events by the peers its lookup bound, so B's unbound attach retires the volume.
#[test]
fn a_view_that_read_its_volume_record_judges_attach_events_by_the_lookup_bound_peers() {
    fn without_b(host: Host) -> Option<InstanceId> {
        (host != b_host()).then(|| instance_of(host))
    }
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, _) = view_duties(&stage, Some(listing));
        duties.records.instance = &without_b;
        let shared = stage.store.clone();
        let (mut planted, mut retiring) = (false, None);
        let (served, _) = stage.serve_until(
            |_, turn, stop| {
                if turn >= 2_000 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let idle = duties.open == Open::Opened && duties.viewing.is_none();
                if !planted && idle && duties.peers.is_some() {
                    rewrite_volume(&shared, |record| {
                        let ended = record.push(EventKind::Attach, b_host(), ERA).unwrap();
                        let entry = (record.events.iter_mut())
                            .find(|event| event.seq == ended)
                            .unwrap();
                        entry.kind = EventKind::Ended;
                        entry.instance = Some(instance_of(b_host()));
                        record.push(EventKind::Attach, b_host(), ERA).unwrap();
                    });
                    planted = true;
                }
                let exit = duties.turn(owner, now);
                if exit.is_some() {
                    retiring = Some((owner.authority_report(), duties.peers.clone()));
                }
                exit
            },
        );
        let target = Target::of(&shard_now(&stage.store));
        assert_eq!(served.exit, Exit::Retire(target));
        let (retiring, binding) = retiring.expect("the duty returned the exit");
        assert_eq!(retiring.withdrawal, Some(Cause::Attachment));
        let (binding, _) = binding.expect("the retiring view bound the standbys");
        assert_eq!(
            binding.iter().map(|peer| peer.host).collect::<Vec<_>>(),
            [c_host(), b_host()],
            "the binding holds C by the lookup and B by its ended entry"
        );
    });
}

/// Binds C's instance in C's entry of the stored volume record and moves the entry to `kind`, as the reconciler's
/// standby attach binds it and its end of the attach marks it.
fn bind_c(store: &Shared, kind: EventKind) {
    rewrite_volume(store, |record| {
        let entry = (record.events.iter_mut())
            .rfind(|event| event.host == c_host())
            .unwrap();
        entry.kind = kind;
        entry.instance = Some(instance_of(c_host()));
    });
    assert!(!volume_now(store).bound_by_lookup(c_host()));
}

/// Replaces the stored volume record with `edit` of it by a raw exact-version write, as a writer outside this host
/// makes it, and requires that the decoder reads the result.
pub(super) fn rewrite_volume(store: &Shared, edit: impl FnOnce(&mut VolumeRecord)) {
    let key = Key::Volume(volume_id());
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let mut record = VolumeRecord::decode(&item.value).unwrap();
    edit(&mut record);
    assert_eq!(VolumeRecord::decode(&record.encode()), Ok(record.clone()));
    let write = Write::Exact {
        expect: item.version,
        value: record.encode(),
    };
    let mut raw = store.clone();
    assert!(matches!(
        Store::write(&mut raw, &key, &write),
        Outcome::Committed(_)
    ));
}

/// Serves `stage` under the clean listing of the owner and C, fails every volume read once the tenure is open and
/// the listing adopted, and requires five further views, each unobserved, with the tenure serving throughout.
fn serves_through_failed_volume_reads(mut stage: Stage<'_>) {
    {
        let listing = Listing::new(&Events::default());
        let (mut duties, store) = view_duties(&stage, Some(listing));
        let (fail, reads) = (Rc::clone(&store.fail_volume), Rc::clone(&store.shard_reads));
        let failed_from = Cell::new(None::<(usize, u64)>);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if failed_from
                    .get()
                    .is_some_and(|(from, _)| reads.borrow().len() >= from + 6)
                {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let listed = duties.listed.is_some() && duties.viewing.is_none();
                if duties.open == Open::Opened && listed && failed_from.get().is_none() {
                    fail.set(true);
                    failed_from.set(Some((reads.borrow().len(), duties.unobserved())));
                }
                assert_eq!(owner.authority_report().state, State::Serving);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (_, before) = failed_from.get().expect("the reads failed");
        assert!(
            duties.unobserved() >= before + 5,
            "each failed view is unobserved"
        );
        assert!(
            reads.borrow().iter().all(|(_, ok)| *ok),
            "the shard reads passed"
        );
    }
}

/// A view whose volume read fails still judges the listed records no standby binding could admit: the own
/// instance listed twice, or a standby listed twice, retires the volume with no write.
#[test]
fn a_failed_volume_read_still_retires_a_duplicate_own_attachment() {
    for twice in [holder().instance, instance_of(c_host())] {
        staged(|mut stage| {
            let listing = Listing::new(&Events::default());
            let (mut duties, store) = view_duties(&stage, Some(listing.clone()));
            let fail = Rc::clone(&store.fail_volume);
            let mut commits = None;
            let mut retiring = None;
            let (served, _) = stage.serve_until(
                |_, turn, stop| {
                    if turn >= 2_000 {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    if duties.open == Open::Opened && commits.is_none() && duties.viewing.is_none()
                    {
                        let mut listed = clean_listing();
                        listed.push(twice.as_str().to_owned());
                        listing.set(Ok(listed));
                        fail.set(true);
                        duties.listing_at = now;
                        commits = Some(stage_commits(&store.inner));
                    }
                    let exit = duties.turn(owner, now);
                    if exit.is_some() {
                        retiring = Some(owner.authority_report());
                    }
                    exit
                },
            );
            let target = Target::of(&shard_now(&stage.store));
            let twice = twice.as_str();
            assert_eq!(served.exit, Exit::Retire(target), "{twice} listed twice");
            let retiring = retiring.expect("the duty returned the exit");
            assert_eq!(retiring.withdrawal, Some(Cause::Attachment));
            assert_eq!(
                Some(stage_commits(&stage.store)),
                commits,
                "a retirement writes nothing"
            );
        });
    }
}

fn stage_commits(store: &Shared) -> usize {
    store.0.borrow().commit_count(&Key::Shard(shard()))
}

/// A view adopted at or after the next view's due time leaves its adopting turn to the open's write and the listing,
/// so slow views still let the tenure open its suffix and list its attachments.
#[test]
fn views_adopted_late_leave_turns_for_the_open_and_the_listing() {
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, store) = view_duties(&stage, Some(listing.clone()));
        let reads = Rc::clone(&store.shard_reads);
        duties.lane.inline_mut().hold();
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if reads.borrow().len() >= 40 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if duties.open == Open::Opened && listing.calls() > 0 {
                    return Some(Exit::Stopped);
                }
                if duties.viewing.is_none() || now >= duties.view_at {
                    let inline = duties.lane.inline_mut();
                    while inline.release() {}
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(duties.open, Open::Opened, "the open reached its log");
        assert!(listing.calls() > 0, "a listing ran");
        assert!(reads.borrow().len() < 40);
    });
}

/// POST-WITHDRAWAL-POLL: under C's recorded hold, views whose shard reads fail keep the tenure withdrawn
/// with no exit, and the first view whose shard read names the tenure ends it `Rerun(RecordedHolder)`.
#[test]
fn a_recorded_holder_reruns_only_on_a_view_whose_shard_read_names_the_tenure() {
    staged(|mut stage| {
        let (mut duties, store) = view_duties(&stage, None);
        let registry = stage.registry.clone();
        let (fail, reads) = (Rc::clone(&store.fail), Rc::clone(&store.shard_reads));
        let (mut held, mut withdrawn_at) = (false, None);
        let mut exits = Vec::new();
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if !held && duties.open == Open::Opened && duties.viewing.is_none() {
                    fail.set(true);
                    registry.borrow_mut().entries =
                        vec![registrant(own(), 1, false), registrant(c_pair(), 2, true)];
                    held = true;
                }
                let withdrawal = owner.authority_report().withdrawal;
                if withdrawn_at.is_none() && withdrawal == Some(Cause::RecordedHolder) {
                    withdrawn_at = Some(reads.borrow().len());
                }
                if withdrawn_at.is_some_and(|at| reads.borrow().len() >= at + 3) {
                    fail.set(false);
                }
                let exit = duties.turn(owner, now);
                if let Some(exit) = &exit {
                    exits.push((exit.clone(), fail.get(), withdrawal));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Rerun(Rerun::RecordedHolder));
        assert_eq!(
            exits,
            [(
                Exit::Rerun(Rerun::RecordedHolder),
                false,
                Some(Cause::RecordedHolder)
            )],
            "the failed views under the hold returned no exit"
        );
        let logged = reads.borrow();
        let at = withdrawn_at.expect("the tenure withdrew under the recorded holder");
        assert!(logged[at..].iter().filter(|(_, ok)| !ok).count() >= 2);
    });
}

/// A listing call that fails replaces the foreign listing before it: the next view's poll is unobserved and
/// retires nothing.
#[test]
fn an_unlisted_reply_after_a_foreign_listing_leaves_the_next_poll_unobserved() {
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, _) = view_duties(&stage, Some(listing.clone()));
        let (mut phase, mut calls, mut unobserved) = (0, 0, 0);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                let idle = duties.plane.is_some() && duties.viewing.is_none();
                match phase {
                    0 if duties.open == Open::Opened && idle => {
                        listing.set(Ok(foreign_listing()));
                        (duties.listing_at, duties.view_at) = (now, u64::MAX);
                        (calls, phase) = (listing.calls(), 1);
                    }
                    1 if idle && listing.calls() == calls + 1 => {
                        assert!(duties.listed.is_some(), "the foreign listing was read");
                        listing.set(Err(Unlisted));
                        duties.listing_at = now;
                        phase = 2;
                    }
                    2 if idle && listing.calls() == calls + 2 => {
                        assert!(duties.listed.is_none());
                        duties.view_at = now;
                        unobserved = duties.unobserved();
                        phase = 3;
                    }
                    3 if duties.unobserved() > unobserved => return Some(Exit::Stopped),
                    _ => {}
                }
                exit
            },
        );
        assert_eq!(
            served.exit,
            Exit::Stopped,
            "the failed listing retired nothing"
        );
    });
}

/// A shard read below the client's watermark withdraws the tenure under `Cause::Regression`, which reruns.
#[test]
fn a_regressed_view_read_withdraws_the_tenure() {
    staged(|mut stage| {
        let (mut duties, store) = view_duties(&stage, None);
        let reads = Rc::clone(&store.shard_reads);
        let (scheduled, mut withdrawal) = (Cell::new(None::<usize>), None);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if scheduled
                    .get()
                    .is_some_and(|at| reads.borrow().len() >= at + 3)
                {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let idle = duties.open == Open::Opened && duties.viewing.is_none();
                if scheduled.get().is_none() && idle {
                    store.inner.schedule(Arm::Pass);
                    store.inner.schedule(Arm::StaleCurrentRead);
                    scheduled.set(Some(reads.borrow().len()));
                }
                let exit = duties.turn(owner, now);
                withdrawal = withdrawal.or(owner.authority_report().withdrawal);
                exit
            },
        );
        assert_eq!(withdrawal, Some(Cause::Regression));
        assert_eq!(served.exit, Exit::Rerun(Rerun::Withdrawn));
    });
}

/// READ-ORDER: a view whose volume read fails judges a listing adopted before the view that produced the last binding
/// against that binding, so a duplicate standby or an instance outside the binding retires the volume with
/// `Cause::Attachment`. The test holds views back until the listing is adopted, then drops the listing from the
/// binding view's snapshot, so the failed read's view is the first poll to judge it.
#[test]
fn a_failed_volume_read_retires_an_older_listing_the_last_binding_refuses() {
    for (case, entry_binds) in [
        ("duplicate standby", false),
        ("foreign instance", false),
        ("duplicate standby whose entry binds it", true),
        (
            "foreign instance beside a standby whose entry binds it",
            true,
        ),
    ] {
        let (store, media) = warm_volume_certified(1);
        if entry_binds {
            bind_c(&store, EventKind::Attach);
        }
        staged_over((store, media), |mut stage| {
            let listing = Listing::new(&Events::default());
            let (mut duties, store) = view_duties(&stage, Some(listing.clone()));
            let fail = Rc::clone(&store.fail_volume);
            let (mut phase, mut calls) = (0, 0);
            let mut retiring = None;
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    let exit = duties.turn(owner, now);
                    if exit.is_some() {
                        retiring = Some((owner.authority_report(), duties.peers.clone()));
                        return exit;
                    }
                    let idle = duties.plane.is_some() && duties.viewing.is_none();
                    match phase {
                        0 if duties.open == Open::Opened && idle => {
                            let mut listed = clean_listing();
                            listed.push(match case {
                                _ if case.starts_with("duplicate") => {
                                    instance_of(c_host()).as_str().to_owned()
                                }
                                _ => FOREIGN.to_owned(),
                            });
                            listing.set(Ok(listed));
                            (duties.listing_at, duties.view_at) = (now, u64::MAX);
                            (calls, phase) = (listing.calls(), 1);
                        }
                        1 if idle && listing.calls() == calls + 1 => {
                            assert!(duties.listed.is_some(), "{case}: the listing was adopted");
                            (duties.listing_at, duties.view_at) = (u64::MAX, now);
                            phase = 2;
                        }
                        2 if duties.viewing.is_some() => {
                            let snapshot = duties.viewing.as_mut().expect("the binding view");
                            assert!(snapshot.1.is_some(), "{case}: the view took the listing");
                            snapshot.1 = None;
                            fail.set(true);
                            phase = 3;
                        }
                        _ => {}
                    }
                    exit
                },
            );
            let target = Target::of(&shard_now(&stage.store));
            assert_eq!(phase, 3, "{case}");
            assert_eq!(served.exit, Exit::Retire(target), "{case}");
            let (retiring, peers) = retiring.expect("the duty returned the exit");
            assert_eq!(retiring.withdrawal, Some(Cause::Attachment), "{case}");
            let (peers, _) = peers.expect("the binding view bound the standbys");
            assert_eq!(peers.len(), 1, "{case}: the binding holds C alone");
        });
    }
}

/// READ-ORDER: B enrolls in the volume record and attaches after the last view that read the record, and every volume
/// read after it fails. The listing that names B is later than the last binding, so each poll judges only the listed
/// records no binding admits and retires nothing, while the device reservation fences B's writes.
#[test]
fn a_standby_attached_after_the_last_volume_read_retires_nothing_while_the_reads_fail() {
    let (exit, withdrawal, judged) = attached_after_the_binding(false);
    assert_eq!(exit, Exit::Stopped, "no retirement");
    assert_eq!(withdrawal, None, "the tenure kept serving");
    assert!(
        judged >= 2,
        "{judged} failed views judged a listing that names B"
    );
}

/// The planted control: with the last binding admitted for every listing, the same history retires the volume as an
/// attachment outside the binding.
#[test]
fn the_unbounded_binding_retires_a_standby_attached_after_the_last_volume_read() {
    let (exit, withdrawal, judged) = attached_after_the_binding(true);
    assert!(matches!(exit, Exit::Retire(_)), "{exit:?}");
    assert_eq!(withdrawal, Some(Cause::Attachment));
    assert!(judged >= 1);
}

/// Runs the history of B attached after the last volume read, returns the exit, the authority's withdrawal and the
/// number of views with a failed volume read whose snapshot listing named B.
fn attached_after_the_binding(unbounded: bool) -> (Exit, Option<Cause>, usize) {
    UNBOUNDED_BINDING.with(|plant| plant.set(unbounded));
    let outcome = staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, store) = view_duties(&stage, Some(listing.clone()));
        let (fail, reads) = (Rc::clone(&store.fail_volume), Rc::clone(&store.shard_reads));
        let shared = stage.store.clone();
        let b = instance_of(b_host()).as_str().to_owned();
        let (mut failed_from, mut seen, mut judged) = (None, 0, 0);
        let mut withdrawal = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if failed_from.is_some_and(|from| reads.borrow().len() >= from + 6) {
                    return Some(Exit::Stopped);
                }
                let bound = duties.peers.is_some();
                let idle = duties.open == Open::Opened && duties.viewing.is_none();
                if failed_from.is_none() && idle && bound {
                    enroll_b(&shared);
                    let mut listed = clean_listing();
                    listed.push(b.clone());
                    listing.set(Ok(listed));
                    fail.set(true);
                    duties.listing_at = now;
                    failed_from = Some(reads.borrow().len());
                }
                let exit = duties.turn(owner, now);
                if let Some((_, listed, stamp)) = &duties.viewing
                    && failed_from.is_some()
                    && *stamp != seen
                {
                    seen = *stamp;
                    judged += usize::from(listed.as_ref().is_some_and(|(l, ..)| l.contains(&b)));
                }
                withdrawal = withdrawal.or(owner.authority_report().withdrawal);
                exit
            },
        );
        (served.exit, withdrawal, judged)
    });
    UNBOUNDED_BINDING.with(|plant| plant.set(false));
    outcome
}

#[test]
fn a_view_record_that_does_not_decode_ends_the_tenure() {
    for record in [Undecodable::Volume, Undecodable::Shard] {
        staged(|mut stage| {
            let (mut duties, store) = view_duties(&stage, None);
            let (undecodable, reads) =
                (Rc::clone(&store.undecodable), Rc::clone(&store.shard_reads));
            let mut from = None;
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    if from.is_some_and(|from| reads.borrow().len() >= from + 4) {
                        return Some(Exit::Stopped);
                    }
                    let idle = duties.open == Open::Opened && duties.viewing.is_none();
                    if from.is_none() && idle {
                        undecodable.set(Some(record));
                        from = Some(reads.borrow().len());
                    }
                    duties.turn(owner, now)
                },
            );
            assert_eq!(served.exit, Exit::Rerun(Rerun::Withdrawn), "{record:?}");
            let from = from.expect("the record stopped decoding");
            assert_eq!(
                reads.borrow().len(),
                from + 1,
                "{record:?}: the first such view ended the tenure"
            );
        });
    }
}

/// A view of an opened tenure whose store read holds no volume record, or no shard record, ends the tenure with
/// `Rerun(Withdrawn)` on the first such view and stops the open. The lane client marks the shard record it read
/// and keeps no mark for a volume record: the turn that ends the tenure over the missing volume record reports no
/// withdrawal, and over the missing shard record it reports the authority withdrawn under `Cause::Regression`.
#[test]
fn an_absent_view_record_ends_the_tenure() {
    let mut outcomes = Vec::new();
    for record in [Undecodable::Volume, Undecodable::Shard] {
        staged(|mut stage| {
            let (mut duties, store) = view_duties(&stage, None);
            let (absent, reads) = (Rc::clone(&store.absent), Rc::clone(&store.shard_reads));
            let (mut from, mut withdrawal) = (None, None);
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    if from.is_some_and(|from| reads.borrow().len() >= from + 4) {
                        return Some(Exit::Stopped);
                    }
                    let idle = duties.open == Open::Opened && duties.viewing.is_none();
                    if from.is_none() && idle {
                        absent.set(Some(record));
                        from = Some(reads.borrow().len());
                    }
                    let exit = duties.turn(owner, now);
                    if exit.is_some() {
                        withdrawal = owner.authority_report().withdrawal;
                    }
                    exit
                },
            );
            let from = from.expect("the record went absent");
            let views = reads.borrow().len() - from;
            outcomes.push((record, served.exit, views, withdrawal, duties.open));
        });
    }
    let (withdrawn, stopped) = (Exit::Rerun(Rerun::Withdrawn), Open::Stopped);
    let regression = Some(Cause::Regression);
    let expected = [
        (Undecodable::Volume, withdrawn.clone(), 1, None, stopped),
        (Undecodable::Shard, withdrawn, 1, regression, stopped),
    ];
    assert_eq!(outcomes, expected, "the first such view ended the tenure");
}

/// A first view whose store read holds no volume record, or no shard record, on a lane client that holds no mark for
/// the shard yet, ends the tenure with `Rerun(Withdrawn)` before the open builds its set.
#[test]
fn a_record_absent_from_the_first_view_ends_the_tenure() {
    let mut outcomes = Vec::new();
    for record in [Undecodable::Volume, Undecodable::Shard] {
        staged(|mut stage| {
            let (mut duties, store) = view_duties(&stage, None);
            let reads = Rc::clone(&store.shard_reads);
            store.absent.set(Some(record));
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    if reads.borrow().len() >= 4 {
                        return Some(Exit::Stopped);
                    }
                    duties.turn(owner, now)
                },
            );
            outcomes.push((record, served.exit, reads.borrow().len(), duties.open));
        });
    }
    let withdrawn = Exit::Rerun(Rerun::Withdrawn);
    let expected = [
        (Undecodable::Volume, withdrawn.clone(), 1, Open::Stopped),
        (Undecodable::Shard, withdrawn, 1, Open::Stopped),
    ];
    assert_eq!(outcomes, expected, "the first view ended the tenure");
}

/// A first view whose shard record sits below the tenure's `(g, E)`, read by a lane client that holds no mark for
/// the shard, adopted on the turn a force detach withdrew the authority, keeps the flip request: the tenure parks
/// with `Exit::Retire` and `has_successor` stays false. The exit the view's poll names goes ahead of the
/// `Rerun(Withdrawn)` a missing record ends the tenure with: the same view with no volume record returns the same
/// exit.
#[test]
fn a_regressed_first_view_after_a_force_detach_keeps_the_retirement() {
    for (case, absent) in [
        ("the volume record read", None),
        ("no volume record", Some(Undecodable::Volume)),
    ] {
        staged(|mut stage| {
            let (mut duties, store) = view_duties(&stage, None);
            store.absent.set(absent);
            let mut client = store_client(&stage.store);
            let read = client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            assert!(
                read.value().attempts > 0,
                "the staged tenure took over at least once"
            );
            let lower = ShardRecord {
                attempts: read.value().attempts - 1,
                ..*read.value()
            };
            let key = Key::Shard(shard());
            let value = lower.encoded(&key).unwrap();
            let expect = read.version();
            let written = stage
                .store
                .clone()
                .write(&key, &Write::Exact { expect, value });
            assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
            let (mut detached, mut ended) = (false, None);
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    if !detached && duties.viewing.is_some() {
                        owner.authority_event(Event::Withdraw(Cause::ForceDetach), now);
                        detached = true;
                    }
                    let exit = duties.turn(owner, now);
                    if exit.is_some() {
                        let flip = owner.authority_flip().is_some();
                        ended = Some((owner.has_successor(), flip, exit.clone()));
                    }
                    exit
                },
            );
            assert!(
                detached,
                "{case}: the force detach preceded the view's adoption"
            );
            let (successor, flip, turned) = ended.expect("the turn returned the exit");
            assert_eq!(
                (successor, flip),
                (false, true),
                "{case}: the flip request stands"
            );
            assert_eq!(
                turned,
                Some(served.exit.clone()),
                "{case}: the turn names the tenure's exit"
            );
            assert!(
                matches!(served.exit, Exit::Retire(_)),
                "{case}: {:?}",
                served.exit
            );
        });
    }
}

/// A view whose snapshot holds the own pair's holding Report, taken before a deadline sample recorded a clock fault,
/// and whose volume read ends the own attach: the poll withdraws on the record, and the withdrawal cause reads the
/// snapshot as no Report, so the tenure withdraws with `Cause::Unheld` and the view returns no exit.
#[test]
fn a_view_across_a_clock_fault_takes_its_withdrawal_cause_from_no_report() {
    viewed_across_a_fault(false);
}

#[test]
#[should_panic(expected = "the view's copy taken before the fault chose no withdrawal cause")]
fn negative_control_a_view_across_a_clock_fault_keeps_its_copy_for_the_cause() {
    viewed_across_a_fault(true);
}

/// A serving clock that stands at one reading. Set below the last sample an owner took, it gives each later pass
/// no sample, and the pass records a clock fault.
struct Backward(u64);

impl crate::storage::ServingClock for Backward {
    fn now_us(&self) -> Option<u64> {
        Some(self.0)
    }
}

/// The history of a view submitted before a clock fault and adopted after it. `planted` sets the planted defect
/// under which `Duties::viewed` keeps its snapshot's copy of the Report across the fault.
fn viewed_across_a_fault(planted: bool) {
    crate::storage::fault_plant::KEEP_COPY.set(planted);
    staged(|mut stage| {
        let (mut duties, _) = view_duties(&stage, None);
        let shared = stage.store.clone();
        let host = records().holder.host;
        let (mut phase, mut adopted) = (0, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                match phase {
                    0 if duties.open == Open::Opened && duties.viewing.is_none() => {
                        rewrite_volume(&shared, |record| {
                            let entry = (record.events.iter_mut())
                                .rfind(|event| event.host == host)
                                .unwrap();
                            entry.kind = EventKind::Ended;
                        });
                        duties.lane.inline_mut().hold();
                        phase = 1;
                    }
                    1 if duties.viewing.is_some() => {
                        let (polled, ..) = duties.viewing.as_ref().unwrap();
                        let polled = polled.as_ref().expect("the snapshot holds a parsed Report");
                        assert!(
                            polled.report().entries.iter().any(|entry| entry.holder),
                            "the own pair holds in the snapshot's Report"
                        );
                        let sample = owner.serving_sample();
                        assert!(polled.report().submitted_at <= sample && sample > 0);
                        owner.set_serving_clock(Box::new(Backward(sample - 1)));
                        phase = 2;
                    }
                    _ => {}
                }
                if phase == 2 {
                    duties.lane.inline_mut().release_all();
                }
                let exit = duties.turn(owner, now);
                if phase == 2 && duties.viewing.is_none() {
                    adopted = Some((exit.clone(), owner.authority_report()));
                    return Some(Exit::Stopped);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (exit, report) = adopted.expect("the view over the snapshot was adopted");
        assert_eq!(
            report.refusal,
            Some(crate::storage::AuthorityRefusal::Clock),
            "a deadline sample recorded the clock fault before the view was adopted"
        );
        assert_eq!(
            report.state,
            State::Withdrawn,
            "the ended own attach withdrew the tenure"
        );
        assert_eq!(
            (report.withdrawal, exit),
            (Some(Cause::Unheld), None),
            "the view's copy taken before the fault chose no withdrawal cause"
        );
    });
}

#[test]
fn a_recorded_holder_reruns_on_a_naming_view_whose_snapshot_holds_no_report() {
    staged(|mut stage| {
        let (mut duties, store) = view_duties(&stage, None);
        let registry = stage.registry.clone();
        let (fail, reads) = (Rc::clone(&store.fail), Rc::clone(&store.shard_reads));
        let (mut phase, mut replaced_at) = (0, 0);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                let withdrawal = owner.authority_report().withdrawal;
                match phase {
                    0 if duties.open == Open::Opened && duties.viewing.is_none() => {
                        fail.set(true);
                        registry.borrow_mut().entries =
                            vec![registrant(own(), 1, false), registrant(c_pair(), 2, true)];
                        phase = 1;
                    }
                    1 if withdrawal == Some(Cause::RecordedHolder) && duties.viewing.is_none() => {
                        fail.set(false);
                        duties.lane.inline_mut().hold();
                        phase = 2;
                    }
                    2 if duties.viewing.is_some() => {
                        duties.viewing = Some((
                            Err(crate::storage::PolledRefusal::UNREADABLE),
                            None,
                            duties.stamp,
                        ));
                        replaced_at = reads.borrow().len();
                        phase = 3;
                    }
                    3 if reads.borrow().len() >= replaced_at + 4 => return Some(Exit::Stopped),
                    _ => {}
                }
                if phase == 3 {
                    duties.lane.inline_mut().release_all();
                }
                exit
            },
        );
        assert_eq!(phase, 3, "a view ran over a snapshot with no Report");
        assert_eq!(served.exit, Exit::Rerun(Rerun::RecordedHolder));
        assert_eq!(
            reads.borrow().len(),
            replaced_at,
            "the view over that snapshot ended the tenure"
        );
    });
}

#[test]
fn a_view_refreshes_the_freshness_clock_on_the_serving_clock() {
    const AHEAD_US: u64 = 3_600_000_000;
    staged_ahead(AHEAD_US, |mut stage| {
        let (mut duties, store) = view_duties(&stage, None);
        let reads = Rc::clone(&store.shard_reads);
        let mut ages = Vec::new();
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if reads.borrow().len() >= 8 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if reads.borrow().len() >= 4 && duties.viewing.is_none() {
                    ages.push(owner.authority_report().freshness_age_us);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(!ages.is_empty(), "views were adopted");
        for age in ages {
            assert!(
                age.is_some_and(|age| age <= 2 * TEST_VIEW_US),
                "the read age {age:?} counts from the view's send on a serving clock {AHEAD_US} ahead"
            );
        }
    });
}

struct Views {
    gaps: Vec<u64>,
    closed: Vec<u64>,
}

fn views_of<D: crate::storage::Disk>(mut stage: Stage<'_, D>, fails: &[usize]) -> Views {
    let (mut duties, store) = view_duties_under(&stage, None, (bounds(), periods()));
    let (fail, reads) = (Rc::clone(&store.fail), Rc::clone(&store.shard_reads));
    let mut closed = Vec::new();
    let mut shut = false;
    let (served, _) = stage.serve_until(
        |_, _, stop| {
            let views = reads.borrow().len();
            fail.set(fails.contains(&views));
            if views >= 16 {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, now| {
            let exit = duties.turn(owner, now);
            let refused = owner.authority_report().refusal.is_some();
            if reads.borrow().len() >= 3 && refused {
                match closed.last_mut().filter(|_| shut) {
                    Some(stretch) => *stretch += ROUND_US,
                    None => closed.push(ROUND_US),
                }
            }
            shut = refused;
            exit
        },
    );
    assert_eq!(served.exit, Exit::Stopped);
    let reads = reads.borrow();
    for (at, (_, answered)) in reads.iter().enumerate() {
        assert_eq!(*answered, !fails.contains(&at), "premise: view {at}");
    }
    let gaps = reads.windows(2).map(|pair| pair[1].0 - pair[0].0).collect();
    Views { gaps, closed }
}

#[test]
fn a_single_reach_owner_views_again_a_millisecond_behind_a_failed_view_once_and_then_by_the_period()
{
    use super::step_tests::power_cut_tests::{ATTACHED, INSTANCE, on_a_blank_single_volume};
    const RETRY: u64 = 1_000 + ROUND_US;
    const FAILS: [usize; 5] = [4, 7, 8, 9, 12];
    for kind in [INSTANCE, ATTACHED] {
        let views = on_a_blank_single_volume(kind, |stage| views_of(stage, &FAILS));
        assert_eq!(
            views.gaps[4..15],
            [
                RETRY,
                TEST_VIEW_US,
                TEST_VIEW_US,
                RETRY,
                TEST_VIEW_US,
                TEST_VIEW_US,
                TEST_VIEW_US,
                TEST_VIEW_US,
                RETRY,
                TEST_VIEW_US,
                TEST_VIEW_US,
            ],
            "{kind:?}: the views behind views 4, 7 and 12 come a millisecond behind the failure's adoption, and \
             the views behind the second and the third failure in a row by the period: {:?}",
            views.gaps
        );
        assert_eq!(
            views.closed,
            [RETRY, RETRY + 2 * TEST_VIEW_US, RETRY],
            "{kind:?}: the serving window stands closed until the next answered view"
        );
    }
}

#[test]
fn an_owner_whose_reports_renew_its_window_views_by_the_period_behind_a_failed_view() {
    let views = staged(|stage| views_of(stage, &[4, 7, 8]));
    assert_eq!(views.gaps[3..15], [TEST_VIEW_US; 12], "{:?}", views.gaps);
    assert!(views.closed.is_empty(), "a failed view closes no window");
}

/// The serving window of the histories behind a port's recovery, sixty rounds: the window the authority's
/// deferrals, its lapse judgment and the age of a stored Report count on.
const REPORT_WINDOW: u64 = 60 * ROUND_US;

/// One history of a view sent behind a recovery of the owner's port.
#[derive(Clone, Copy)]
struct PortRecovery {
    /// Whether the tenure's store reads fail from the foreign pair's Register until the recovery, so its deferral
    /// of the pair lapses and it withdraws with `Cause::Unverified` ahead of the recovery.
    lapsed: bool,
    /// Whether the last Report stored ahead of the recovery lists the foreign pair. A listed pair leaves the table
    /// inside the recovery's hold. An unlisted pair left the table at the tenure's withdrawal and registers again
    /// inside the hold.
    listed: bool,
    /// The microseconds the recovery holds the owner's thread inside the turn's reclaim.
    hold_us: u64,
}

/// What a [`PortRecovery`] history showed.
struct Behind {
    exit: Exit,
    /// The tenure's own `(g, owner, E)`, read before the history.
    target: Target,
    /// The turns on which the authority's report went from no flip request to one.
    flips: u32,
    /// Behind the turn that adopted the view sent on the recovery's turn: whether a flip request stood, and whether
    /// the lapse read verified.
    adopted: Option<(bool, bool)>,
    /// The serving clock's value at the submission of the view sent on the recovery's turn, as the history set it.
    submitted: Option<u64>,
    /// The last refresh of the tenure's freshness clock behind the turn that adopted that view. The adoption of a
    /// view whose shard read names the tenure refreshes that clock at the stamp of the view's reads.
    refreshed: Option<u64>,
    /// The premises the history did not meet.
    unmet: Vec<&'static str>,
}

/// Where a [`PortRecovery`] history stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum At {
    /// Ahead of the foreign pair's Register.
    Open,
    /// Ahead of the withdrawal of a tenure whose reads fail.
    Lapse,
    /// From this turn time on, the turn ahead of the next due view arms the recovery.
    Wait(u64),
    Recovery,
    Adoption,
    Rest,
}

/// Serves the stage's tenure through one view sent behind a recovery of its port. A pair no record names registers
/// behind a view's submission, so no snapshot ahead of the recovery's turn judges it against a volume record. The
/// turn on which the next view is due recovers its port at its reclaim: the owner's poll ends there, ahead of its
/// deadline sample, and the serving clock stands `hold_us` later when the duties run, as it does where the recovery
/// held the thread inside the reclaim. The table changes inside the hold as [`PortRecovery::listed`] states, the
/// store answers from then on, and the duties send the view on that turn. The history ends four view periods
/// behind that view's adoption, or at the tenure's exit. Each history holds the refresh that the view's adoption
/// makes to the serving clock's value at the view's submission: a view that took the Report at a deadline sample of
/// its own and stamped its reads with the deadline sample of the turn before fails there alone.
fn sent_behind_a_recovery(history: PortRecovery) -> Behind {
    use super::lapse_tests::{register, stranger};
    use crate::net::owner_tests::RECLAIM_RECOVERS;
    staged(|mut stage| {
        let (mut duties, store) = view_duties(&stage, None);
        let (registry, clock) = (stage.registry.clone(), Rc::clone(&stage.rounds.now));
        let target = Target::of(&shard_now(&stage.store));
        let leaves = || {
            let mut table = registry.borrow_mut();
            table.entries.retain(|entry| entry.pair != stranger());
        };
        let held = Cell::new(0);
        let mut at = At::Open;
        let (mut windowed, mut flipped) = (false, false);
        let (mut flips, mut until) = (0, u64::MAX);
        let (mut adopted, mut unmet) = (None, Vec::new());
        let (mut submitted, mut refreshed) = (None, None);
        let (served, _) = stage.serve_until(
            |rounds, _, _| rounds.skip.set(rounds.skip.get() + held.take()),
            |owner, now| {
                if now >= until {
                    return Some(Exit::Stopped);
                }
                if !std::mem::replace(&mut windowed, true) {
                    owner.set_deferral_window(REPORT_WINDOW);
                }
                let exit = if at == At::Recovery {
                    let stored = owner.poll_report().is_ok_and(|polled| {
                        let report = polled.report();
                        let age = owner.serving_sample().checked_sub(report.submitted_at);
                        let lists = report.entries.iter().any(|entry| entry.pair == stranger());
                        age.is_some_and(|age| age < REPORT_WINDOW) && lists == history.listed
                    });
                    if !stored {
                        unmet.push(
                            "the stored Report lies inside its window at the last deadline sample",
                        );
                    }
                    if owner.serving_sample() >= now {
                        unmet.push("the owner's poll ended ahead of its deadline sample");
                    }
                    clock.set(now + history.hold_us);
                    held.set(history.hold_us);
                    submitted = Some(now + history.hold_us);
                    store.fail.set(false);
                    match history.listed {
                        true => leaves(),
                        false => register(&registry, stranger()),
                    }
                    let exit =
                        duties.turn_reading(owner, now, &mut || (now + history.hold_us).into());
                    if duties.viewing.is_none() {
                        unmet.push("the duties sent a view on the recovery's turn");
                    }
                    exit
                } else {
                    duties.turn(owner, now)
                };
                let flip = owner.authority_report().flip.is_some();
                flips += u32::from(flip && !flipped);
                flipped = flip;
                match at {
                    At::Open if duties.open == Open::Opened && duties.viewing.is_some() => {
                        register(&registry, stranger());
                        store.fail.set(history.lapsed);
                        at = match history.lapsed {
                            true => At::Lapse,
                            false => At::Wait(now),
                        };
                    }
                    At::Lapse if owner.authority_report().withdrawal == Some(Cause::Unverified) => {
                        if !history.listed {
                            leaves();
                        }
                        // The Reports in flight at the withdrawal end ahead of the recovery.
                        at = At::Wait(now + 5 * ROUND_US);
                    }
                    At::Wait(from)
                        if now >= from
                            && duties.viewing.is_none()
                            && now + ROUND_US >= duties.view_at =>
                    {
                        RECLAIM_RECOVERS.set(true);
                        at = At::Recovery;
                    }
                    At::Recovery => at = At::Adoption,
                    At::Adoption => {
                        adopted = Some((flip, owner.lapse_verified()));
                        refreshed = owner.withhold().refreshed_at();
                        until = now + 4 * TEST_VIEW_US;
                        at = At::Rest;
                    }
                    _ => {}
                }
                exit
            },
        );
        if RECLAIM_RECOVERS.replace(false) {
            unmet.push("a reclaim took the recovery");
        }
        Behind {
            exit: served.exit,
            target,
            flips,
            adopted,
            submitted,
            refreshed,
            unmet,
        }
    })
}

/// The runs of one history behind a hold of no length and behind a hold of two windows, each with its premises
/// met.
fn inside_and_past(lapsed: bool, listed: bool) -> (Behind, Behind) {
    let [inside, past] = [0, 2 * REPORT_WINDOW].map(|hold_us| {
        let run = sent_behind_a_recovery(PortRecovery {
            lapsed,
            listed,
            hold_us,
        });
        assert!(
            run.unmet.is_empty(),
            "premises behind a hold of {hold_us} us: {:?}",
            run.unmet
        );
        run
    });
    (inside, past)
}

/// A view judges the stored Report, and stamps its reads, at a deadline sample taken behind every hold of the
/// thread that precedes its submission. A serving owner whose Reports renew its window stores a Report that lists
/// a registrant no record knows, and its next view is due on a turn whose reclaim recovers the port: the owner's
/// poll ends there and takes no deadline sample, and the duties send the view. The registrant leaves the table
/// inside the recovery's hold. Behind a hold of no length the Report lies inside its window at the send, and the
/// view's poll retires the volume on it at the tenure's own target. Behind a hold of two windows the Report is
/// past its window at the send: the view's poll takes no Report and requests no flip, and the tenure serves on
/// until the history stops it. A view that judged the Report at the deadline sample of the turn before would read
/// it inside its window and retire the volume.
#[test]
fn a_view_sent_behind_a_port_s_recovery_judges_its_report_at_a_sample_taken_behind_the_hold() {
    let (inside, past) = inside_and_past(false, true);
    assert_eq!(
        (inside.adopted, inside.exit, inside.flips),
        (Some((true, false)), Exit::Retire(inside.target), 1),
        "control: a Report inside its window at the send retires the volume"
    );
    assert_eq!(
        (past.adopted, past.exit, past.flips),
        (Some((false, false)), Exit::Stopped, 0),
        "a Report past its window at the send gives no verdict to retire, and the tenure stays"
    );
    assert_eq!(
        (inside.refreshed, past.refreshed),
        (inside.submitted, past.submitted),
        "behind either hold the view's reads carry the serving clock's value at its submission"
    );
}

/// LAPSE-UNVERIFIED behind a port's recovery: a machine withdrawn with `Cause::Unverified` retires a lapsed pair
/// only on a Report that lay inside its window at the deadline sample of the view's submission, taken behind every
/// hold of the thread ahead of that step. The tenure's reads fail until its deferral of a foreign pair lapses
/// and it withdraws. Its next view is due on a turn whose reclaim recovers the port; the pair leaves the table
/// inside the recovery's hold, and the store answers from that turn on. Behind a hold of no length the last
/// Report stored ahead of the recovery, which lists the pair, and the volume record read behind it retire the
/// volume with one flip request. Behind a hold of two windows that Report is past its window at the send: the
/// view's poll takes no Report and requests no flip, and the tenure ends verified, with no flip request, on a
/// later Report that lists no deferred pair. A view that judged the Report and stamped its reads at the deadline
/// sample of the turn before would retire the volume on the Report past its window.
#[test]
fn a_lapsed_pair_retires_on_no_report_past_its_window_at_a_send_behind_a_port_s_recovery() {
    let (inside, past) = inside_and_past(true, true);
    assert_eq!(
        (inside.adopted, inside.exit, inside.flips),
        (Some((true, false)), Exit::Retire(inside.target), 1),
        "control: a Report inside its window at the send retires the volume"
    );
    assert_eq!(
        (past.adopted, past.exit, past.flips),
        (Some((false, false)), Exit::Rerun(Rerun::Withdrawn), 0),
        "a Report past its window at the send retires nothing, and a later Report verifies the lapse"
    );
    assert_eq!(
        (inside.refreshed, past.refreshed),
        (inside.submitted, past.submitted),
        "behind either hold the view's reads carry the serving clock's value at its submission"
    );
}

/// LAPSE-UNVERIFIED behind a port's recovery: a Report that lists no deferred pair verifies a lapse only where it
/// lay inside its window when the view's reads were sent. The lapsed pair of
/// [`a_lapsed_pair_retires_on_no_report_past_its_window_at_a_send_behind_a_port_s_recovery`] leaves the table at
/// the tenure's withdrawal, so the Reports stored from then on list no deferred pair while the reads still fail,
/// and it registers again inside the recovery's hold. Behind a hold of no length the last Report stored ahead of
/// the recovery verifies the lapse beside the shard read that names the tenure, and the tenure ends with no flip
/// request. Behind a hold of two windows that Report is past its window at the send and verifies nothing: the
/// tenure ends retired, with one flip request, on a later Report that lists the pair and the volume record read
/// behind it. A view that judged the Report and stamped its reads at the deadline sample of the turn before would
/// verify the lapse on the Report past its window and end the tenure beside a registrant no record names.
#[test]
fn a_lapse_is_verified_on_no_report_past_its_window_at_a_send_behind_a_port_s_recovery() {
    let (inside, past) = inside_and_past(true, false);
    assert_eq!(
        (inside.adopted, inside.exit, inside.flips),
        (Some((false, true)), Exit::Rerun(Rerun::Withdrawn), 0),
        "control: a Report inside its window at the send verifies the lapse"
    );
    assert_eq!(
        (past.adopted, past.exit, past.flips),
        (Some((false, false)), Exit::Retire(past.target), 1),
        "a Report past its window at the send verifies nothing, and a later Report retires the volume"
    );
    assert_eq!(
        (inside.refreshed, past.refreshed),
        (inside.submitted, past.submitted),
        "behind either hold the view's reads carry the serving clock's value at its submission"
    );
}

#[path = "duties_view_exposure_tests.rs"]
mod exposure_tests;
