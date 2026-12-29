//! The duties' turns behind a try of the capture mutex that a suffix step lost, over the serve-loop stage with an
//! inline lane. Each case takes the mutex at one point of one step: at its sample, by holding it across the turn
//! that submits the step; and behind the store's commit of its write, by the storage's plant of a held mutex at
//! the suffix entry, which stands from that commit until the submitting turn returned. The property each case
//! holds: the ends the store committed stand in the log on the turn that adopts the step that lost the try, or on
//! the next where that turn loses its try as well, and the sample's own writes are made by a step one turn behind
//! the adoption, with no step period between and where the log shows no need as well; and the next PUT's
//! reservation reads room in the log there. A control holds that an end the store did not commit moves no end of
//! the log.

use super::*;
use crate::failover::records::{Namespace, Record as _};
use crate::storage::SUFFIX_BUSY;
use crate::storage::store::{Item, Outcome, Store, Unavailable, Write};

/// A certified and a reserved end of the tenure's suffix.
type Ends = (u64, u64);

/// The store's ends, and the log's ends with the widest records the log's room takes.
type Stood = (Ends, (Ends, u64));

/// What the lane's store does with the next write of a shard record whose last suffix is of the armed session.
#[derive(Debug, Clone, Copy)]
enum Plant {
    /// The write commits, and from its commit every try at the suffix entry finds the capture mutex held until
    /// the case clears the plant.
    Busy,
    /// The write is not sent: its outcome reads unknown and nothing commits.
    Unsent,
}

/// The session whose next write the store plants at, with the plant; `None` once the plant fired.
type Armed = Rc<Cell<Option<(u64, Plant)>>>;

/// The stage's store as the lane reaches it, with one armed plant.
struct Planted {
    inner: Shared,
    armed: Armed,
}

impl Planted {
    fn over(store: &Shared) -> (Self, Armed) {
        let armed = Armed::default();
        let planted = Self {
            inner: store.clone(),
            armed: Rc::clone(&armed),
        };
        (planted, armed)
    }
}

impl Store for Planted {
    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let own = |session: u64| match write {
            Write::Exact { value, .. } if *key == Key::Shard(shard()) => ShardRecord::decode(value)
                .is_ok_and(|record| {
                    let last = record.ancestry.as_slice().last().copied();
                    last.is_some_and(|last| last.session == session)
                }),
            _ => false,
        };
        match self.armed.get() {
            Some((session, plant)) if own(session) => {
                self.armed.set(None);
                match plant {
                    Plant::Unsent => Outcome::Unknown,
                    Plant::Busy => {
                        let outcome = self.inner.write(key, write);
                        SUFFIX_BUSY.set(u32::MAX);
                        outcome
                    }
                }
            }
            _ => self.inner.write(key, write),
        }
    }
}

/// The certified and the reserved end the store records for the suffix of `session`, `None` while the record's
/// last suffix is of another session.
fn stored(store: &Shared, session: u64) -> Option<Ends> {
    let last = shard_record(store).ancestry.as_slice().last().copied();
    last.filter(|last| last.session == session)
        .map(|last| (last.certified, last.end))
}

/// The certified and the reserved end the log holds, and the widest records its room takes
/// (`SuffixLog::widest_left`), read with the capture mutex free.
fn logged(storage: &Storage<TestPlatform>) -> (Ends, u64) {
    storage
        .with_suffix(|log| {
            let held = log.recorded();
            ((held.certified, held.end), log.widest_left())
        })
        .expect("the capture mutex is free")
}

fn commits(store: &Shared) -> usize {
    store.0.borrow().commit_count(&Key::Shard(shard()))
}

/// What a case read behind the step that lost its try, and on the turn on which the lost end is to stand in the
/// log: the turn that adopts the step, or the turn behind it where the case holds the mutex across the adopting
/// one.
#[derive(Debug, Default)]
struct Seen {
    /// The PUTs whose room the case asks of `Storage::admits_prepare` beside the one that asks; 0 asks for one.
    more: u32,
    /// The case holds the capture mutex across the turn that adopts the step.
    held: bool,
    /// The turn that submitted the step.
    at: Option<u32>,
    /// The store's ends and the log's ends with its room, behind the step.
    behind: Option<Stood>,
    /// Whether `Storage::admits_prepare` read room behind the step, for a case that asks it there. The question
    /// of a PREPARE that finds the room short records its ask in the log.
    ahead: Option<bool>,
    /// The lane's counts of lost tries on the turn that adopted the step.
    counted: LostTries,
    /// The store's ends, the log's ends with its room and whether `Storage::admits_prepare` reads room for a PUT
    /// of one extent beside `more` others, on the turn on which the end is to stand.
    landed: Option<(Stood, bool)>,
}

impl Seen {
    /// Whether `Storage::admits_prepare` reads room for a PUT of one extent beside `more` others.
    fn admits(&self, storage: &Storage<TestPlatform>) -> bool {
        storage.admits_prepare(1, 1 + self.more) == Ok(Ok(()))
    }

    /// Reads the turn `turn` behind the step submitted at `self.at`: the lane's counts on the adopting turn, and
    /// the ends on the turn on which they are to stand. Returns whether the case has read everything.
    fn read(
        &mut self,
        turn: u32,
        owner: &TestOwner<'_>,
        (shared, storage): (&Shared, &Storage<TestPlatform>),
    ) -> bool {
        let Some(at) = self.at else {
            return false;
        };
        if turn == at + 1 {
            self.counted = owner.report().lane_lost;
        }
        let stands = at + 1 + u32::from(self.held);
        if turn == stands {
            let session = owner.tenure().get();
            let ends = stored(shared, session).expect("the tenure's suffix");
            let log = logged(storage);
            self.landed = Some(((ends, log), self.admits(storage)));
        }
        turn >= stands
    }
}

/// Holds what a case read to the property of a lost try: behind the step the log stood behind the store, as
/// `stale` reads the store's ends and the log's; on the turn that adopts the step, or behind a held adopting turn
/// on the next, the log's ends stand at the store's, at or above the ends the step left in the store, and
/// `Storage::admits_prepare` reads room for the PUTs the case asks for. A case that asked the same reservation
/// behind the step read it short there.
fn landed(seen: &Seen, stale: impl Fn(Ends, Ends) -> bool) {
    let (committed, (behind, room)) = seen.behind.expect("premise: a step lost its try");
    assert!(
        stale(committed, behind),
        "premise: the log stands behind the store behind the lost try: the store {committed:?}, the log \
         {behind:?} with room for {room} records"
    );
    let ((ends, (log, room)), admitted) =
        seen.landed.expect("the turn on which the end is to stand");
    assert!(
        ends.0 >= committed.0 && ends.1 >= committed.1,
        "the store's ends never fall: {committed:?} to {ends:?}"
    );
    assert_eq!(
        log, ends,
        "the log's certified and reserved ends stand at the store's on the turn that adopts the step, or on \
         the turn behind a held one"
    );
    assert!(
        admitted && room >= u64::from(1 + seen.more),
        "the next PUT's PREPARE reads room in the log on that turn: room for {room} records"
    );
    assert_ne!(
        seen.ahead,
        Some(true),
        "premise: behind the lost try the same reservation read the journal short"
    );
}

/// Runs the tenure to its first step that writes the shard record, with `plant` armed for that write, and reads
/// the turn that adopts it, and behind a write the store did not commit the two turns behind that one as well.
/// The lane's store is the stage's behind [`Planted`]. The step period never ends, so each step behind the open's
/// first one is a step by need or one the duties owe. Behind the planted step the case reads
/// `Storage::admits_prepare` for one PUT. On each turn from the planted one on, the log's ends stand at or below
/// the ends the store's record holds, and behind a write the store did not commit the log's ends and its room
/// stand where they stood ahead of that turn.
fn step_under(plant: Plant) -> Seen {
    let mut seen = Seen::default();
    staged_over(warm_volume_certified(0), |mut stage| {
        let (store, armed) = Planted::over(&stage.store);
        let mut duties = step_duties_on(&stage, store, None, 1 << 40);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let mut churn = Churn::new();
        let mut turn = 0_u32;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                let session = owner.tenure().get();
                let opened = duties.open == Open::Opened;
                let ahead = (opened && seen.at.is_none()).then(|| logged(storage));
                if ahead.is_some() {
                    armed.set(Some((session, plant)));
                }
                let before = commits(&shared);
                let exit = duties.turn(owner, now);
                SUFFIX_BUSY.set(0);
                if let Some(ahead) = ahead.filter(|_| armed.get().is_none()) {
                    let ends = stored(&shared, session).expect("the tenure's suffix");
                    let log = logged(storage);
                    if matches!(plant, Plant::Unsent) {
                        assert_eq!(
                            (commits(&shared), log),
                            (before, ahead),
                            "a write the store did not commit moves no end of the log"
                        );
                    }
                    (seen.at, seen.behind) = (Some(turn), Some((ends, log)));
                    seen.ahead = Some(seen.admits(storage));
                }
                if seen.at.is_some() {
                    let ends = stored(&shared, session).expect("the tenure's suffix");
                    let (log, _) = logged(storage);
                    assert!(
                        log.0 <= ends.0 && log.1 <= ends.1,
                        "turn {turn}: the log's ends {log:?} stand at or below the store's {ends:?}"
                    );
                }
                let read = seen.read(turn, owner, (&shared, storage));
                let behind = if matches!(plant, Plant::Unsent) { 3 } else { 1 };
                let read = read && seen.at.is_some_and(|at| turn >= at + behind);
                if seen.at.is_none() && opened {
                    churn.step(owner, storage, now);
                }
                exit.or((read || turn > 4_000).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
    });
    seen
}

/// The capture mutex is taken once the store committed a step's write and held until the submitting turn returned,
/// so each apply of that step loses its one try: the store holds the raised ends and the log the ends the step's
/// sample read, with room for no PUT's record, and `Storage::admits_prepare` reads the journal short for one
/// PUT. On the turn that adopts the step the log's certified and reserved ends stand at the store's and
/// `Storage::admits_prepare` reads room for that PUT.
#[test]
fn a_step_whose_applies_lost_the_capture_mutex_lands_its_ends_on_the_turn_that_adopts_it() {
    let seen = step_under(Plant::Busy);
    assert_eq!(
        (seen.counted.sample, seen.counted.extension, seen.ahead),
        (0, 1, Some(false)),
        "premise: the step lost the apply of its reserved end behind the commit, and the reservation of one \
         PUT reads the journal short there: {:?}",
        seen.counted
    );
    let (_, (_, room)) = seen.behind.expect("premise: a step wrote");
    assert_eq!(
        room, 0,
        "premise: behind the lost apply the log's room took no PUT's record"
    );
    landed(&seen, |store, log| log.1 < store.1);
}

/// The control: a step whose write the store did not commit moves no end of the log on its own turn, and on each
/// turn behind it the log's ends stand at or below the ends the store's record holds.
#[test]
fn control_an_end_the_store_did_not_commit_moves_no_end_of_the_log() {
    let seen = step_under(Plant::Unsent);
    assert_eq!(
        seen.counted,
        LostTries::default(),
        "premise: the step whose write failed tried no apply"
    );
    assert!(
        seen.landed.is_some(),
        "the case read the turns behind the step"
    );
}

/// One FILL's record is written and durable and the head lies outside the margin of the reserved end, so a step
/// certifies the durable prefix and extends nothing. The capture mutex is taken once the store committed that
/// write and held until the submitting turn returned: the store holds the certified end and the log the end
/// below it, with room left for a PUT's record and no bound near, so the log shows no need. With `held`, the
/// case holds the mutex across the turn that adopts the step as well, and with `dropped` it then drops the end
/// the duties owe the log, as duties that try once and drop the result would. Returns what the case read, the
/// rise of the pool's count of lost tries across the adopting turn and across the turn behind it, and the lane's
/// counts behind the last turn.
fn certification_lost(held: bool, dropped: bool) -> (Seen, [usize; 2], LostTries) {
    let mut seen = Seen {
        held,
        ..Seen::default()
    };
    let (mut lost, mut lane) = ([0_usize; 2], LostTries::default());
    staged_over(warm_volume_certified(0), |mut stage| {
        let (store, armed) = Planted::over(&stage.store);
        let mut duties = step_duties_on(&stage, store, None, 1 << 40);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let mut filling = None;
        let (mut turn, mut filled) = (0_u32, false);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                let session = owner.tenure().get();
                let idle = duties.lane.outstanding() == 0 && settled_end(storage).is_some();
                let due = filled && seen.at.is_none() && idle;
                if due {
                    armed.set(Some((session, Plant::Busy)));
                    duties.step_at = 0;
                }
                let behind = seen.at.map_or(0, |at| turn.saturating_sub(at));
                let before = storage.capture_lost();
                let exit = match held && behind == 1 {
                    true => storage
                        .with_suffix(|_| duties.turn(owner, now))
                        .expect("the capture mutex"),
                    false => duties.turn(owner, now),
                };
                if let Some(turned) = lost.get_mut(behind.wrapping_sub(1) as usize) {
                    *turned = storage.capture_lost() - before;
                }
                if dropped && behind == 1 {
                    duties.owed = None;
                }
                lane = owner.report().lane_lost;
                SUFFIX_BUSY.set(0);
                if due && armed.get().is_none() {
                    let ends = stored(&shared, session).expect("the tenure's suffix");
                    (seen.at, seen.behind) = (Some(turn), Some((ends, logged(storage))));
                }
                let read = seen.read(turn, owner, (&shared, storage));
                if duties.open == Open::Opened && seen.at.is_none() {
                    tick_fills(storage, now);
                    if !filled {
                        let published = fill(owner, storage, &mut filling, (11, &content(11, 11)));
                        filled = published == Some(Ok(()));
                    }
                }
                exit.or((read || turn > 4_000).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
    });
    let certification = LostTries {
        certification: 1,
        ..LostTries::default()
    };
    assert_eq!(
        seen.counted, certification,
        "premise: the step lost the apply of its certified end and no other try"
    );
    let (_, (_, room)) = seen.behind.expect("premise: a step certified");
    assert!(
        room >= 1,
        "premise: behind the lost apply the log's room takes a PUT's record, so the log shows no need"
    );
    (seen, lost, lane)
}

/// A step's certified end whose apply lost its try, where the log shows no need: on the turn that adopts the
/// step the log's certified end stands at the store's, with no step of the period and no need between. The stale
/// certified end leaves no reservation short here: the room ends at the reserved end 31, which lies below the
/// certified end plus the allowance of 16 blocks at 23 and at 24.
#[test]
fn a_step_whose_certification_lost_the_capture_mutex_lands_the_certified_end_on_the_turn_that_adopts_it()
 {
    let (seen, lost, _) = certification_lost(false, false);
    landed(&seen, |store, log| log.0 < store.0 && log.1 == store.1);
    assert_eq!(
        lost[0], 0,
        "the apply that landed on the adopting turn raised nothing in the pool's count of lost tries"
    );
}

/// Contention that repeats: the capture mutex is held again across the turn that adopts the step, so the try
/// that makes the lost apply again loses as well. The certified end stays owed and stands in the log on the next
/// turn, with the mutex free. The lost try raises the pool's count by one and the try that lands raises nothing,
/// and neither adds to the lane's counts, which hold the step's one lost certification.
#[test]
fn a_certified_end_whose_apply_and_whose_repeat_lost_the_capture_mutex_lands_on_the_turn_behind_the_repeat()
 {
    let (seen, lost, lane) = certification_lost(true, false);
    landed(&seen, |store, log| log.0 < store.0 && log.1 == store.1);
    assert_eq!(
        (lost, lane),
        ([1, 0], seen.counted),
        "the repeat on the held turn counts one lost try in the pool's count, the landed one counts nothing, \
         and the lane's counts stand as the step left them"
    );
}

/// The control: duties that drop the owed end once the repeat lost its try, as one try whose result is dropped
/// does, leave the log's certified end below the store's on the next turn, and the check fails.
#[test]
#[should_panic(expected = "the log's certified and reserved ends stand at the store's")]
fn negative_control_duties_that_drop_an_owed_end_at_a_lost_repeat_fail_the_check() {
    let (seen, ..) = certification_lost(true, true);
    landed(&seen, |store, log| log.0 < store.0 && log.1 == store.1);
}

/// Bounds under which a certification alone makes an extension due: an allowance of 12 uncertified blocks under
/// reservations of 16, extended once the head lies within 5 blocks of the reserved end.
fn far() -> SuffixBounds {
    let mut bounds = wide();
    (bounds.limits.uncertified, bounds.step, bounds.margin) = (12, 16, 5);
    bounds
}

/// A split loss, with no need left behind it. The log opens at 23 with its reserved end at 39 under [`far`], in a
/// delta region of 22 blocks over a floor of 22, so its capacity is 44. FILLs move the head to 30, where the
/// head plus the margin reaches the certified end 23 plus the allowance 12 and the reserved end is still 9
/// blocks away: a step is due for the certification alone, and its one write raises the certified end to the
/// durable end and the reserved end to the lesser of the head plus 16 and the capacity, 44. The plant loses both
/// applies behind that commit, and the case then raises the log's certified end to the store's itself, which
/// leaves the log as a landed certification and a lost extension leave it: the certified end at the store's, the
/// reserved end at 39, the head outside the margin of it, and no need. The log's room takes one PUT's record, 39
/// less the head less 1 over a widest record of 5 blocks, where the reservation of two PUTs needs room for two
/// and the store's ends give it. The case asks `Storage::admits_prepare` nothing behind the step: a PREPARE
/// that finds the room short records its ask in the log, and that ask makes an extension due. On the turn that
/// adopts the step the log's reserved end stands at 44 and `Storage::admits_prepare` reads room for the two.
#[test]
fn an_extension_whose_apply_lost_the_capture_mutex_beside_a_landed_certification_lands_with_no_need_standing()
 {
    let mut seen = Seen {
        more: 1,
        ..Seen::default()
    };
    let (mut sampled, mut needs) = (None, None);
    let SuffixBounds { step, margin, .. } = far();
    staged_over(warm_volume_certified(0), |mut stage| {
        let (store, armed) = Planted::over(&stage.store);
        let client = Client::open(store, MemLog::default()).unwrap();
        let gates = (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        );
        let lane = Lane::inline(client, stage.storage);
        let periods = crate::host::duties::tests::periods();
        let periods = periods.with_step(NonZeroU64::new(1 << 40).unwrap());
        let mut duties = Duties::new(gates, lane, records(), None, far(), periods);
        duties.margin_only = true;
        let (storage, shared) = (stage.storage, stage.store.clone());
        let mut filling = None;
        let (mut turn, mut key) = (0_u32, 11_u8);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                let session = owner.tenure().get();
                let opened = duties.open == Open::Opened;
                let arm = opened && seen.at.is_none();
                let ahead = storage.with_suffix(|log| (log.head(), log.durable())).ok();
                if arm {
                    armed.set(Some((session, Plant::Busy)));
                }
                let exit = duties.turn(owner, now);
                SUFFIX_BUSY.set(0);
                if arm && armed.get().is_none() {
                    let ends = stored(&shared, session).expect("the tenure's suffix");
                    let certified = storage.with_suffix(|log| {
                        log.certified(ends.0);
                        log.extension(step, margin).is_some()
                            || log.certification_due(margin)
                            || log.handoff_due(margin)
                            || log.publication_due(margin)
                    });
                    needs = Some(certified.expect("the capture mutex is free"));
                    (seen.at, seen.behind) = (Some(turn), Some((ends, logged(storage))));
                    sampled = ahead;
                }
                let read = seen.read(turn, owner, (&shared, storage));
                if opened && seen.at.is_none() {
                    tick_fills(storage, now);
                    let published = fill(owner, storage, &mut filling, (key, &content(key, key)));
                    key += u8::from(published.is_some());
                }
                exit.or((read || turn > 4_000).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
    });
    let both = LostTries {
        certification: 1,
        extension: 1,
        ..LostTries::default()
    };
    assert_eq!(
        seen.counted, both,
        "premise: the plant lost both applies of the step's one write"
    );
    let (head, durable) = sampled.expect("premise: a step wrote");
    let (committed, (behind, room)) = seen.behind.expect("premise: a step wrote");
    assert_eq!(
        (head, committed, behind, room, needs),
        (30, (durable, 44), (durable, 39), 1, Some(false)),
        "premise: at the head 30 the step commits the durable end {durable} and the reserved end 44, and the \
         log keeps the reserved end 39 with room for one record, where two PUTs need room for two, and shows \
         no need"
    );
    landed(&seen, |store, log| log.0 == store.0 && log.1 < store.1);
}

/// The log's inheritance flag, read as `SuffixLog::past_entry_cap` of no row in a pool past every cap, which is
/// the flag of an open log, and the log's capacity.
fn flag_and_capacity(storage: &Storage<TestPlatform>) -> Option<(bool, u64)> {
    let read = storage.with_suffix(|log| (log.past_entry_cap(0, usize::MAX), log.capacity()));
    read.ok()
}

/// A lost sample where the log shows no need. The warm tenure's log opens at 23 over a record that names its
/// predecessor's checkpoint, so the log inherits and its capacity is the floor 22 plus the region's 22 blocks,
/// 44. The tenure publishes its own checkpoint at the cut 23 with every reserved block left, and the step behind
/// that Publish runs with the capture mutex held, so its sample loses its try and makes none of its writes: the
/// flag stays set, under which `storage/publication.rs` refuses a fill whose pool holds more slots than the
/// layout's entry cap, and the capacity stays 44. The log shows no need: no extension, no certification, no
/// signal. One turn behind the lost step's adoption a step goes out again, and its sample clears the flag and
/// raises the capacity to 45, the floor 23 plus 22.
#[test]
fn a_step_whose_sample_lost_the_capture_mutex_goes_again_where_the_log_shows_no_need() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_every(&stage, Some(policy_every(NEVER)), 1 << 40);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let first = shard_record(&shared).checkpoint;
        let SuffixBounds { step, margin, .. } = wide();
        let (mut turn, mut lost_at, mut stepped_at) = (0_u32, None::<u32>, None::<u32>);
        let (mut before, mut after, mut needs) = (None, None, None);
        let (mut lost, mut owed, mut views) = ((0, 0), false, (0, 0));
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                if duties.open != Open::Opened {
                    return duties.turn(owner, now);
                }
                // The pass, the step behind its Publish and the step behind that one fit between two views, so no
                // view holds the lane on the turns the case reads.
                let clear = duties.viewing.is_none() && duties.view_at >= now + 23 * ROUND_US;
                if !owed && clear {
                    duties.owe_publication();
                    owed = true;
                }
                let published = shard_record(&shared).checkpoint != first;
                let at = duties.step_at;
                let exit = match published && lost_at.is_none() {
                    true => {
                        before = flag_and_capacity(storage);
                        lost.0 = owner.report().lane_lost.sample;
                        let turned = storage.with_suffix(|log| {
                            let needs = log.extension(step, margin).is_some()
                                || log.certification_due(margin)
                                || log.handoff_due(margin)
                                || log.publication_due(margin);
                            (duties.turn(owner, now), needs)
                        });
                        let (exit, need) = turned.expect("the capture mutex");
                        (lost_at, needs) = (Some(turn), Some((need, duties.stepping)));
                        views.0 = duties.views;
                        exit
                    }
                    false => duties.turn(owner, now),
                };
                if lost_at.is_some_and(|lost| lost + 1 == turn) {
                    lost.1 = owner.report().lane_lost.sample;
                }
                let early = duties.step_at != at && now < at;
                if lost_at.is_some_and(|lost| lost < turn) && stepped_at.is_none() && early {
                    stepped_at = Some(turn);
                }
                if lost_at.is_some_and(|lost| lost + 2 == turn) {
                    after = flag_and_capacity(storage);
                    views.1 = duties.views;
                }
                exit.or((after.is_some() || turn > 6_000).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let lost_at = lost_at.expect("premise: the tenure's pass published");
        assert_eq!(
            (needs, lost.1 - lost.0, before, views.1 - views.0),
            (Some((false, true)), 1, Some((true, 44)), 0),
            "premise: the turn that adopts the Publish submits the step behind it, whose sample loses its try, \
             over a log that shows no need, inherits and holds the capacity 44, and no view goes out on the two \
             turns behind it"
        );
        assert_eq!(
            stepped_at,
            Some(lost_at + 2),
            "one turn behind the lost step's adoption a step goes out, where the log shows no need"
        );
        assert_eq!(
            after,
            Some((false, 45)),
            "that step's sample clears the inheritance flag and raises the capacity to the settled floor's"
        );
    });
}

/// Behind the step that a lost sample sent. The history is the one of the case above to the lost sample, where
/// the log shows no need: the step sent one turn behind its adoption samples, finds no work and writes nothing.
/// FILLs then move the head toward the reserved end 31. The steps by need still stand: three FILLs, each with its
/// INVALIDATE in a block of its own, move the head from 23 to 26, which lies within the margin of 5 blocks of
/// 31, and a step by need records the head plus 8, 34, as the reserved end, so no FILL is refused at 31. Duties
/// that count the sent step as an early step that found no work hold every step by need to the end of the step
/// period, which never ends here, and the FILL that reaches the reserved end is refused.
#[test]
fn a_step_sent_behind_a_lost_sample_that_finds_no_work_leaves_the_steps_by_need_standing() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_every(&stage, Some(policy_every(NEVER)), 1 << 40);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let first = shard_record(&shared).checkpoint;
        let (mut turn, mut lost_at, mut owed) = (0_u32, None::<u32>, false);
        let mut churn = Churn::new();
        let (mut written, mut sent, mut raised) = (0, None, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                if duties.open != Open::Opened {
                    return duties.turn(owner, now);
                }
                let clear = duties.viewing.is_none() && duties.view_at >= now + 23 * ROUND_US;
                if !owed && clear {
                    duties.owe_publication();
                    owed = true;
                }
                let published = shard_record(&shared).checkpoint != first;
                let exit = match published && lost_at.is_none() {
                    true => {
                        let held = storage.with_suffix(|_| duties.turn(owner, now));
                        (lost_at, written) = (Some(turn), commits(&shared));
                        held.expect("the capture mutex")
                    }
                    false => duties.turn(owner, now),
                };
                // The turn three behind the lost step adopts the step sent for it.
                if let Some(lost) = lost_at.filter(|lost| turn >= lost + 3) {
                    let ((_, end), _) = logged(storage);
                    if turn == lost + 3 {
                        let head = storage.with_suffix(|log| log.head()).ok();
                        sent = Some((commits(&shared) - written, head, end));
                    }
                    let risen = sent.is_some_and(|(_, _, was)| end > was);
                    if risen && raised.is_none() {
                        raised = Some((end, churn.published));
                    }
                    churn.step(owner, storage, now);
                }
                let ended = raised.is_some() || !churn.refused.is_empty() || turn > 6_000;
                exit.or(ended.then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(
            sent,
            Some((0, Some(23), 31)),
            "premise: the step sent for the lost sample wrote nothing, over a log at the head 23 with the \
             reserved end 31"
        );
        assert_eq!(
            (raised, churn.refused.len()),
            (Some((34, 3)), 0),
            "behind three published FILLs a step by need raises the reserved end to 34, ahead of any refused FILL"
        );
    });
}

/// A step that ends in a refusal behind a committed write returns no committed read. One FILL's record is durable
/// at 24 and the log's certified end stands at 23. The case commits the certified end 24 to the tenure's record,
/// as a step's certification does, and hands the duties the completion of that step: its apply of the certified
/// end lost its try, and the write behind it ended unknown. The duties drop their read and view the record. On
/// the turn that adopts that view, the view's read of the tenure's record feeds the apply: the log's certified
/// end stands at 24, where no step went out and the log shows no need.
#[test]
fn a_certified_end_behind_a_step_that_ended_in_a_store_error_lands_from_the_next_view_s_read() {
    use crate::failover::records::Ancestry;
    use crate::host::duties::tests::rewrite;
    use crate::host::lane::Done;
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_on(&stage, stage.store.clone(), None, 1 << 40);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let mut filling = None;
        let (mut turn, mut filled, mut at) = (0_u32, false, None::<u32>);
        let (mut behind, mut viewed) = (None, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                let session = owner.tenure().get();
                let idle = duties.lane.outstanding() == 0 && duties.set_here();
                let durable = settled_end(storage).filter(|_| filled && at.is_none() && idle);
                if let Some(durable) = durable.filter(|_| duties.read.is_some()) {
                    rewrite::<ShardRecord>(&shared, Key::Shard(shard()), |record| {
                        let mut chain = record.ancestry.as_slice().to_vec();
                        let own = chain.iter_mut().find(|suffix| suffix.session == session);
                        own.expect("the tenure's suffix").certified = durable;
                        ShardRecord {
                            ancestry: Ancestry::new(&chain).expect("the chain as it was"),
                            ..record
                        }
                    });
                    let stepped = Done::Step {
                        possible: duties.take_set(),
                        stepped: Err(WriteRefused::Store(StoreError::Unknown)),
                        due: None,
                        lost: LostTries {
                            certification: 1,
                            ..LostTries::default()
                        },
                    };
                    (duties.writing, duties.stepping) = (true, true);
                    assert_eq!(duties.adopt(owner, stepped, now), None);
                    let ends = stored(&shared, session).expect("the tenure's suffix");
                    let read = (durable, ends, logged(storage), commits(&shared));
                    (at, behind) = (Some(turn), Some(read));
                }
                let exit = duties.turn(owner, now);
                if at.is_some_and(|at| turn == at + 1) {
                    let ends = stored(&shared, session).expect("the tenure's suffix");
                    viewed = Some((ends, logged(storage), commits(&shared)));
                }
                if duties.open == Open::Opened && at.is_none() {
                    tick_fills(storage, now);
                    if !filled {
                        let published = fill(owner, storage, &mut filling, (11, &content(11, 11)));
                        filled = published == Some(Ok(()));
                    }
                }
                exit.or((viewed.is_some() || turn > 4_000).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (durable, committed, (log, room), written) =
            behind.expect("premise: the step's completion");
        assert_eq!(
            (durable, committed, log, room),
            (24, (24, 31), (23, 31), 1),
            "premise: the store holds the certified end 24, the log holds 23, and its room takes a record"
        );
        let (ends, (log, _), commits) = viewed.expect("the turn behind the completion");
        assert_eq!(
            (log, ends),
            ((24, 31), (24, 31)),
            "on the turn that adopts the view behind the step, the log's certified end stands at the store's"
        );
        assert_eq!(
            commits, written,
            "no write of the shard record went out between the step and the landed end"
        );
    });
}
