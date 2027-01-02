//! A planned transfer hands the next tenure every object of a saturated coverage page that no INVALIDATE named, and no
//! object whose INVALIDATE was acknowledged comes back behind it: over a lost removal record, over the cut of an
//! earlier tenure, behind a second start and under every answer of the store to the transfer write.
//!
//! The warm volume's objects lie on two coverage pages that each keep one entry. Two INVALIDATEs of keys that no
//! object holds saturate the page of [`GONE`] and [`KEPT`], and a third one names [`GONE`]. A history's lost writes are
//! made between two tenures: the media, and what the record names on it, go back to the turn of an INVALIDATE.

use std::cell::{Cell, RefCell};
use std::num::NonZeroU16;
use std::rc::Rc;

use super::super::Open;
use super::super::capture_tests::{GetRun, policy_every};
use super::super::cover_tests::stored_covers;
use super::super::roll_tests::deadline;
use super::super::status_tests::{Refused, refusing};
use super::super::step_tests::{
    Held, NEVER, STEP_US, fill, judged, step_duties_on, versioned, warm_objects,
};
use super::{Answer, Answering, Volume, key, own_alone, record_of, transfer_request, warm};
use crate::failover::records::{Handed, ShardRecord, Suffix};
use crate::failover::takeover::tests::{c_host, rewrite};
use crate::host::Exit;
use crate::host::recover_tests::Identity;
use crate::host::serve::loop_tests::{Stage, staged_restart_as};
use crate::net::Outcome;
use crate::net::owner_drain_tests::{Plant, with_plant};
use crate::storage::page_coverage::{Entry, Interval, page_len, page_of};
use crate::storage::store_tests::{PAGE_CAP, PAGES};
use crate::storage::warm_sim::{HANDED_UNCOMPARED, object_key};
use crate::storage::{CacheVersion, InvalidateError, WorkBudget};

/// An object of the saturated page that an INVALIDATE names.
const GONE: u8 = 1;

fn page(n: u8) -> u16 {
    let pages = NonZeroU16::new(PAGES.get()).expect("the record names a page");
    page_of(&object_key(n), pages)
}

/// The INVALIDATE of every version of object `n`.
fn every(n: u8) -> Entry {
    let whole = Interval::new(CacheVersion(0), CacheVersion(u64::MAX));
    (object_key(n), whole.expect("an interval"))
}

/// Two keys on the page of [`GONE`] that no object of the warm volume holds.
fn others() -> [u8; 2] {
    let mut on = (100..=u8::MAX).filter(|&n| page(n) == page(GONE));
    [(); 2].map(|()| on.next().expect("the page holds more keys"))
}

/// The warm objects on other pages than that of [`GONE`], and with `kept` those beside it on its page.
fn left(kept: bool) -> Held {
    let mut objects = warm_objects();
    objects.retain(|&n, _| n != GONE && (kept || page(n) != page(GONE)));
    objects
}

/// How a tenure ends once its reads and its INVALIDATEs are answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Stops,
    /// It hands the shard to its named standby, and the store gives the transfer write this answer.
    Transfers(Answer),
    /// As `Transfers(Answer::Commit)`, with the pool's gate held on each turn from the stop of mutations on.
    TransfersUnread,
    /// As `Transfers(Answer::Commit)`, asked while the owner holds a client's INVALIDATE of [`GONE`] whose removal waits
    /// for the journal's open. The device holds the unit writes of the pass whose Publish opens the journal of a
    /// [`World::closed`] until then.
    TransfersUnremoved,
}

/// The record and the media on the turn of the INVALIDATE of [`GONE`], ahead of it.
type Ahead = (ShardRecord, Vec<u8>);

struct World {
    volume: Volume,
    registry: crate::storage::gate_fixture::Control,
    /// An object that the owner fills itself, ahead of its INVALIDATEs, and that the standby is asked for.
    own: Option<u8>,
}

struct Tenure {
    /// The objects asked for, and what each GET showed ahead of any INVALIDATE of the tenure.
    asked: Vec<u8>,
    answers: Vec<(u8, Outcome, Vec<u8>)>,
    ahead: Option<Ahead>,
    exit: Exit,
}

impl Tenure {
    #[track_caller]
    fn served(&self, objects: &Held) {
        assert!(!self.asked.is_empty(), "the tenure was asked for no object");
        assert_eq!(self.answers.len(), self.asked.len(), "{:?}", self.exit);
        for answer in &self.answers {
            judged(objects, answer.clone()).unwrap_or_else(|failure| panic!("{failure}"));
        }
    }
}

impl World {
    /// Runs `body` over the warm volume, whose coverage pages keep one entry each.
    fn run(body: impl FnOnce(&Self)) {
        Self::run_with(None, body);
    }

    fn run_with(own: Option<u8>, body: impl FnOnce(&Self)) {
        Self::run_over(warm, own, body);
    }

    /// [`run`](Self::run) over a record that refuses the tenure's journal reservation, so the journal stays closed until
    /// the tenure publishes a checkpoint.
    fn closed(body: impl FnOnce(&Self)) {
        let certified = || crate::host::serve::tests::warm_volume_certified(1);
        Self::run_over(|| refusing(certified(), Refused::Region), None, body);
    }

    fn run_over(volume: impl FnOnce() -> Volume, own: Option<u8>, body: impl FnOnce(&Self)) {
        let cap = PAGE_CAP.replace(u32::try_from(page_len(1)).expect("a page length"));
        let world = Self {
            volume: volume(),
            registry: own_alone(),
            own,
        };
        let objects = [left(false).len(), left(true).len()];
        assert_eq!((objects[0] > 0, objects[0] < objects[1]), (true, true));
        crate::host::serve::tests::inline(|| body(&world));
        PAGE_CAP.set(cap);
    }

    fn record(&self) -> ShardRecord {
        record_of(&self.volume.0)
    }

    fn saturated(&self) -> bool {
        // An entry of a key that no INVALIDATE named is covered by the page's saturation alone.
        let unnamed = (200..=u8::MAX).find(|&n| page(n) == page(GONE) && !others().contains(&n));
        let unnamed = unnamed.expect("the page holds more keys");
        stored_covers(&self.volume.0, page(GONE), every(unnamed))
    }

    /// The store and the device as a loss of every write behind `ahead` leaves them, the coverage pages aside: what the
    /// record names on the media is what it named then, and `edit` makes the last change.
    fn back_to(&self, ahead: &Ahead, edit: impl FnOnce(ShardRecord) -> ShardRecord) {
        let (then, media) = ahead;
        self.volume.1.borrow_mut().clone_from(media);
        rewrite(&self.volume.0, |record| {
            edit(ShardRecord {
                checkpoint: then.checkpoint,
                cut: then.cut,
                ancestry: then.ancestry,
                ..record
            })
        });
    }

    /// One tenure of `host`: with `reads` it answers a GET of each object the warm volume held, then the INVALIDATE of
    /// each key of `named`, each acknowledged ahead of the next, and then it ends as `end` says.
    fn tenure(&self, host: Identity, reads: bool, named: &[u8], end: End) -> Tenure {
        let volume = (self.volume.clone(), self.registry.clone());
        staged_restart_as(host, volume, |stage| {
            self.served_by(stage, host, (reads, named), end)
        })
    }

    fn served_by(
        &self,
        mut stage: Stage<'_>,
        host: Identity,
        (reads, named): (bool, &[u8]),
        end: End,
    ) -> Tenure {
        let (transfers, answer) = match end {
            End::Stops => (false, None),
            End::Transfers(answer) => (true, Some(answer)),
            End::TransfersUnread | End::TransfersUnremoved => (true, Some(Answer::Commit)),
        };
        let store = Answering {
            inner: stage.store.clone(),
            answer: Rc::new(Cell::new(answer)),
        };
        let unremoved = end == End::TransfersUnremoved;
        let mut duties = step_duties_on(&stage, store, Some(policy_every(NEVER)), STEP_US)
            .requesting(key(), deadline());
        duties.records = super::super::tests::records_for(host.host);
        super::super::roll_tests::reset();
        let stands_by = host.host == c_host();
        let asked: Vec<u8> = match reads {
            true => (warm_objects().into_keys())
                .chain(self.own.filter(|_| stands_by))
                .collect(),
            false => Vec::new(),
        };
        let mut gets = GetRun::new(&asked);
        let (mut own, mut filling) = (self.own.filter(|_| !stands_by), None);
        let (read, done) = (Cell::new(!reads), Cell::new(false));
        let ahead = RefCell::new(None);
        let (mut waiting, mut named) = (None::<Entry>, named.iter().copied().peekable());
        let sent = Cell::new(false);
        let (asks, mut asked_for, mut writes) = (Cell::new(false), false, Vec::new());
        let storage = stage.storage;
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                read.set(read.get() || gets.turn(rounds));
                if unremoved && !sent.get() {
                    for command in rounds.control.held() {
                        if command.operation == crate::storage::Operation::Write {
                            rounds.control.hold(command.token);
                            writes.push(command.token);
                        }
                    }
                }
                if sent.get() {
                    writes
                        .drain(..)
                        .for_each(|token| rounds.control.release(token));
                }
                if asks.get() && !asked_for {
                    let mut client = rounds.client.borrow_mut();
                    asked_for = client.invalidate(object_key(GONE), 0, u64::MAX).is_ok();
                }
                if done.get() {
                    stop.store(true, std::sync::atomic::Ordering::Release);
                }
            },
            |owner, now| {
                crate::storage::owner_fixture::set_clock(
                    storage,
                    &[Some(super::super::capture::nanos(now))],
                );
                let gated = end == End::TransfersUnread && duties.roll_sealed();
                let exit = match gated {
                    true => storage.with_pool_gate_held(|| duties.turn(owner, now)),
                    false => duties.turn(owner, now),
                };
                if waiting.is_some_and(|entry| duties.acknowledged().contains(&entry)) {
                    waiting = None;
                }
                let opened = duties.open() == Open::Opened && read.get() && exit.is_none();
                if !opened || waiting.is_some() || sent.get() {
                    return exit;
                }
                if let Some(n) = own {
                    if let Some(published) =
                        fill(owner, storage, &mut filling, (n, &versioned(n, 1)))
                    {
                        assert_eq!(published, Ok(()), "premise: object {n} is published");
                        own = None;
                    }
                    return exit;
                }
                match (named.peek().copied(), duties.read.as_ref()) {
                    (Some(n), _) => {
                        let entry = every(n);
                        let mut budget = WorkBudget::new(1 << 20);
                        let then = (record_of(&self.volume.0), self.volume.1.borrow().clone());
                        match owner.invalidate_interval(&entry.0, entry.1, 4, &mut budget) {
                            Ok(removal) => {
                                let removed = removal.is_some_and(|out| out.removed.is_some());
                                assert_eq!(removed, n == GONE, "the INVALIDATE of object {n}");
                                if n == GONE {
                                    ahead.replace(Some(then));
                                }
                                waiting = Some(entry);
                                named.next();
                            }
                            Err(InvalidateError::Contended) => {}
                            Err(refused) => panic!("the INVALIDATE of object {n}: {refused:?}"),
                        }
                    }
                    (None, Some(_)) if unremoved && owner.unremoved_invalidations() == 0 => {
                        asks.set(true);
                    }
                    (None, Some(read)) if transfers => {
                        let request = transfer_request(read.value());
                        duties.deliver(&request);
                        sent.set(true);
                    }
                    (None, _) => done.set(!transfers),
                }
                exit
            },
        );
        let answers = gets.done;
        Tenure {
            asked,
            answers,
            ahead: ahead.into_inner(),
            exit: served.exit,
        }
    }

    /// The owner's tenure: it saturates the page of [`GONE`], removes that object for an INVALIDATE and hands the
    /// shard over. Returns the turn of that INVALIDATE and the digest the record then holds.
    fn handed_over(&self) -> (Ahead, Option<Handed>) {
        let [one, two] = others();
        let end = End::Transfers(Answer::Commit);
        let owner = self.tenure(Identity::owner(), true, &[one, two, GONE], end);
        owner.served(&warm_objects());
        let record = self.record();
        assert_eq!((owner.exit, record.owner), (Exit::Stopped, c_host()));
        assert!(self.saturated(), "premise: the page is saturated");
        let ahead = owner.ahead.expect("the tenure removed the object");
        (ahead, record.handed)
    }

    fn standby(&self, named: &[u8]) -> Tenure {
        let tenure = self.tenure(Identity::standby(), true, named, End::Stops);
        assert_eq!(self.record().handed, None, "its start took the digest");
        tenure
    }

    /// The standby's tenure over a digest that its load does not add up to leaves the saturated page out. The control,
    /// with `compared` false, takes the digest as met all the same and serves [`GONE`], whose INVALIDATE was
    /// acknowledged.
    #[track_caller]
    fn differs(&self, compared: bool) {
        HANDED_UNCOMPARED.set(!compared);
        let standby = self.standby(&[]);
        HANDED_UNCOMPARED.set(false);
        standby.served(&match compared {
            true => left(false),
            false => warm_objects(),
        });
    }
}

/// A history under the load's comparison, and under its control.
const COMPARED: [bool; 2] = [true, false];

#[test]
fn a_transfer_hands_over_every_object_of_a_saturated_page_that_no_invalidate_named() {
    World::run(|world| {
        let (_, handed) = world.handed_over();
        assert!(handed.is_some(), "the record holds a digest");
        world.standby(&[]).served(&left(true));
    });
}

/// The walk reads an object that the owner filled itself from its pool and the load reads it from the checkpoint. Both
/// add the same identity, so it is handed over beside those that the owner had restored.
#[test]
fn an_object_that_the_outgoing_owner_filled_itself_is_handed_over_with_the_others() {
    let held = warm_objects();
    let own = (5..=12).find(|&n| !held.contains_key(&n) && page(n) == page(GONE));
    let own = own.expect("the page holds more keys");
    World::run_with(Some(own), |world| {
        let (_, handed) = world.handed_over();
        assert!(handed.is_some(), "the record holds a digest");
        let mut objects = left(true);
        objects.insert(own, versioned(own, 1));
        world.standby(&[]).served(&objects);
    });
}

/// The record of an outgoing owner that hands no digest over, as an earlier build writes it: the next tenure leaves
/// every object of the saturated page out.
#[test]
fn a_transfer_with_no_digest_hands_over_no_object_of_a_saturated_page() {
    World::run(|world| {
        world.handed_over();
        rewrite(&world.volume.0, |record| ShardRecord {
            handed: None,
            ..record
        });
        world.standby(&[]).served(&left(false));
    });
}

/// The record of the INVALIDATE's removal stands in no block that the next tenure reads: the block never landed, or
/// the record ends the journal ahead of it. The checkpoint holds the object and the journal says nothing of it.
#[test]
fn a_removal_that_no_block_holds_leaves_the_saturated_page_out() {
    for (ends_at_the_certified, compared) in [false, true]
        .into_iter()
        .flat_map(|ends| COMPARED.map(|compared| (ends, compared)))
    {
        World::run(|world| {
            let (ahead, handed) = world.handed_over();
            assert!(handed.is_some(), "premise: a digest");
            world.back_to(&ahead, |record| match ends_at_the_certified {
                true => cut_short(record),
                false => record,
            });
            world.differs(compared);
        });
    }
}

/// `record` with each suffix ended at its certified end, and a suffix with nothing certified left out.
fn cut_short(record: ShardRecord) -> ShardRecord {
    let certified = (record.ancestry.as_slice().iter())
        .filter(|suffix| suffix.start < suffix.certified)
        .map(|suffix| Suffix {
            end: suffix.certified,
            ..*suffix
        });
    let certified: Vec<Suffix> = certified.collect();
    ShardRecord {
        ancestry: crate::failover::records::Ancestry::new(&certified).expect("a shorter chain"),
        ..record
    }
}

/// A tenure acknowledged the INVALIDATE and lost the removal's record with its host. The one behind it left the object
/// out by the coverage alone, so its journal says nothing of it, and handed over a record that still names the first
/// one's checkpoint.
#[test]
fn an_object_that_the_outgoing_owner_left_out_by_the_coverage_alone_stays_out_behind_its_transfer()
{
    for compared in COMPARED {
        World::run(|world| {
            let [one, two] = others();
            let first = world.tenure(Identity::owner(), true, &[one, two, GONE], End::Stops);
            first.served(&warm_objects());
            let ahead = first.ahead.expect("the tenure removed the object");
            world.back_to(&ahead, |record| record);
            let end = End::Transfers(Answer::Commit);
            let second = world.tenure(Identity::owner(), true, &[], end);
            second.served(&left(false));
            let record = world.record();
            assert_eq!(record.owner, c_host(), "premise: the transfer committed");
            assert!(record.handed.is_some(), "premise: a digest");
            world.back_to(&ahead, |record| record);
            world.differs(compared);
        });
    }
}

/// The next tenure restores the object under the digest, acknowledges its INVALIDATE from the saturated page, and loses
/// the removal's record with its host. Its second start finds no digest. One that still found it would take the same
/// load for the set that was handed over, and serve the object.
#[test]
fn a_second_start_behind_a_transfer_serves_no_object_of_the_saturated_page() {
    for kept in [false, true] {
        World::run(|world| {
            let [one, two] = others();
            let end = End::Transfers(Answer::Commit);
            world.tenure(Identity::owner(), true, &[one, two], end);
            let handed = world.record().handed;
            assert!(handed.is_some(), "premise: a digest");
            let first = world.standby(&[GONE]);
            first.served(&warm_objects());
            let ahead = first.ahead.expect("the tenure removed the object");
            world.back_to(&ahead, |record| ShardRecord {
                handed: handed.filter(|_| kept),
                ..record
            });
            let second = world.standby(&[]);
            match kept {
                false => second.served(&left(false)),
                true => second.served(&warm_objects()),
            }
        });
    }
}

/// A start that ends ahead of its first answer has consumed the digest, so the objects miss behind the next one.
#[test]
fn a_start_that_ends_ahead_of_its_first_answer_loses_the_objects_of_the_saturated_page() {
    World::run(|world| {
        world.handed_over();
        world.tenure(Identity::standby(), false, &[], End::Stops);
        world.standby(&[]).served(&left(false));
    });
}

/// A transfer write with no reply committed or did not. Where it committed, the next tenure finds the digest. Where it
/// did not, the owner's restart finds none in a record that still names it, and leaves the page's objects out.
#[test]
fn a_transfer_with_a_lost_reply_hands_over_what_its_record_holds() {
    for commit in [true, false] {
        World::run(|world| {
            let [one, two] = others();
            let end = End::Transfers(Answer::Unknown { commit });
            let owner = world.tenure(Identity::owner(), true, &[one, two, GONE], end);
            let record = world.record();
            let restarts = Exit::Rerun(crate::host::Rerun::Planned);
            match commit {
                true => {
                    assert_eq!((owner.exit, record.owner), (Exit::Deposed, c_host()));
                    world.standby(&[]).served(&left(true));
                }
                false => {
                    assert_eq!((owner.exit, record.handed), (restarts, None));
                    let again = world.tenure(Identity::owner(), true, &[], End::Stops);
                    again.served(&left(false));
                }
            }
        });
    }
}

/// The walk for the digest finds the pool's gate held on every turn. The transfer goes out at the walk's limit, hands
/// no digest over, and the next tenure leaves the saturated page out.
#[test]
fn a_walk_that_passes_its_limit_holds_no_transfer_and_hands_nothing_over() {
    World::run(|world| {
        let [one, two] = others();
        let end = End::TransfersUnread;
        let owner = world.tenure(Identity::owner(), true, &[one, two, GONE], end);
        let record = world.record();
        assert_eq!((owner.exit, record.owner), (Exit::Stopped, c_host()));
        assert_eq!(record.handed, None);
        world.standby(&[]).served(&left(false));
    });
}

/// With no saturated page a transfer writes the record of the formats that every earlier reader takes.
#[test]
fn a_transfer_with_no_saturated_page_writes_no_digest() {
    World::run(|world| {
        let end = End::Transfers(Answer::Commit);
        world.tenure(Identity::owner(), true, &[GONE], end);
        let record = world.record();
        assert_eq!((record.owner, record.handed), (c_host(), None));
        assert!(!world.saturated(), "premise: one entry saturates no page");
        world.standby(&[]).served(&left(true));
    });
}

/// The owner holds an INVALIDATE whose removal waits for the journal's open, and the stop of mutations drops it with no
/// answer, so its object is still a member. Its client never learned an outcome: the record carries no digest, and the
/// next tenure leaves the saturated page out. The control hands a digest over all the same, and the next tenure serves
/// the object.
#[test]
fn an_invalidate_that_the_stop_drops_ahead_of_its_removal_leaves_the_saturated_page_out() {
    for handed_all_the_same in [false, true] {
        World::closed(|world| {
            let [one, two] = others();
            let end = End::TransfersUnremoved;
            let tenure = || world.tenure(Identity::owner(), true, &[one, two], end);
            let owner = match handed_all_the_same {
                true => with_plant(Plant::LeftMemberHanded, tenure),
                false => tenure(),
            };
            owner.served(&warm_objects());
            let record = world.record();
            assert_eq!((owner.exit, record.owner), (Exit::Stopped, c_host()));
            assert!(world.saturated(), "premise: the page is saturated");
            assert_eq!(record.handed.is_some(), handed_all_the_same);
            world.standby(&[]).served(&match handed_all_the_same {
                true => warm_objects(),
                false => left(false),
            });
        });
    }
}
