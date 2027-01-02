//! The duties' turns behind a try of the capture mutex that a suffix step lost, over the serve-loop stage with an
//! inline lane. Each case takes the mutex at one point of one step: at its sample, by holding it across the turn
//! that submits the step; and behind the store's commit of its write, by the storage's plant of a held mutex at
//! the suffix entry, which stands from that commit until the submitting turn returned, and in one case from the
//! second try behind that commit, so that the step's first apply lands and its second loses. Two cases hand the
//! duties a step's completion themselves, behind ends they committed to the record. One case holds an INVALIDATE
//! on the turn that sends the step, so the step shares its lane job with a page write. One case holds the mutex
//! across the turn that sends the step behind a lost sample as well, so that step loses its sample too. Two cases
//! take no mutex: in one the apply of the step's continuation lands above the log's durable prefix, where the log's
//! certified end stops, and in one the store commits the step's write and the lane reads its outcome as unknown, so
//! the step makes no apply. Three cases take the mutex for one try alone, the owner thread's owed try at the head
//! of a turn, so that the sample of the step that the turn sends is the first to take the log: behind a view
//! whose read holds the end, behind such a view with a second record durable, and behind lost applies. Two cases
//! run a continuation whose reserved end stops at the log's capacity, under a set in which the case leaves a
//! second slot. The property each case holds: the ends the store committed stand in the log on the
//! turn that adopts the step that left them unlanded, on the first turn whose try lands where the case holds the
//! mutex across that turn as well, or, behind a step that returned no committed read, on the turn that adopts the
//! view behind it; and the sample's own writes are made by a step one turn behind the adoption, with no step period
//! between and where the log shows no need as well, and a step that loses its own sample is followed as the first
//! lost one is; and the next PUT's reservation reads room in the log there; and a step over a read that holds an
//! end of the tenure's suffix writes none of it to the store again. Five cases read what the duties do in a
//! history for which the record that lists them in `verification/obligations.json` gives another turn: behind a
//! view that fell due on the turn behind the adoption the step goes out one turn later, where the step period
//! has passed it goes out on the adopting turn itself, and where that step loses its own sample the step whose
//! sample lands goes out two turns later; an owed end whose try loses on the turn behind the adopting one as well
//! stands one turn later, and so do the ends that a view supplies where the tries of the turn that adopts it
//! lose. A certified end above the log's durable prefix stays owed
//! until its block is written, and a poisoned mutex ends the debt. A control holds that an end the store did not
//! commit moves no end of the log.

use super::super::cover_tests::{entry, hold, key_on, pages};
use super::*;
use crate::failover::records::{Namespace, Record as _};
use crate::storage::store::{Item, Outcome, Store, Unavailable, Write};
use crate::storage::{AHEAD_OF_SUFFIX_LOCK, SUFFIX_BUSY};

/// A certified and a reserved end of the tenure's suffix.
type Ends = (u64, u64);

/// One reading behind a turn, with the capture mutex free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reading {
    /// The certified and the reserved end the store's record holds for the tenure's suffix.
    store: Ends,
    /// The certified and the reserved end the log holds.
    log: Ends,
    /// The widest records the log's room takes (`SuffixLog::widest_left`).
    room: u64,
    /// The store's count of commits of the shard record.
    commits: usize,
    /// The write attempts on the shard record that the lane's store took, whatever each returned.
    writes: usize,
}

impl Reading {
    fn of(
        (store, writes): (&Shared, &Writes),
        storage: &Storage<TestPlatform>,
        session: u64,
    ) -> Self {
        let (log, room) = logged(storage);
        Self {
            store: stored(store, session).expect("the tenure's suffix"),
            log,
            room,
            commits: commits(store),
            writes: writes.get(),
        }
    }
}

/// What the lane's store does with the next write of a shard record whose last suffix is of the armed session.
#[derive(Debug, Clone, Copy)]
enum Plant {
    /// The write commits, and from its commit every try at the suffix entry finds the capture mutex held until
    /// the case clears the plant.
    Busy,
    /// The write commits, the first try at the suffix entry behind its commit lands, and from the second on every
    /// try there finds the capture mutex held until the case clears the plant.
    BusyPastOne,
    /// The write is not sent: its outcome reads unknown and nothing commits.
    Unsent,
    /// The write commits, and the lane reads its outcome as unknown.
    Unanswered,
}

/// Leaves `act` with the storage, which runs it ahead of its next try at the suffix entry on this thread.
fn ahead_of_the_next_try(act: impl FnOnce() + 'static) {
    AHEAD_OF_SUFFIX_LOCK.with(|ahead| *ahead.borrow_mut() = Some(Box::new(move |_| act())));
}

/// The session whose next write the store plants at, with the plant; `None` once the plant fired.
type Armed = Rc<Cell<Option<(u64, Plant)>>>;

/// The write attempts on the shard record that the lane's store took: each call of its `write` for that key,
/// whatever the store answered and whether or not the write was sent.
type Writes = Rc<Cell<usize>>;

/// The stage's store as the lane reaches it, with one armed plant and the count of its write attempts on the shard
/// record.
struct Planted {
    inner: Shared,
    armed: Armed,
    writes: Writes,
}

impl Planted {
    fn over(store: &Shared) -> (Self, Armed, Writes) {
        let (armed, writes) = (Armed::default(), Writes::default());
        let planted = Self {
            inner: store.clone(),
            armed: Rc::clone(&armed),
            writes: Rc::clone(&writes),
        };
        (planted, armed, writes)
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
        if *key == Key::Shard(shard()) {
            self.writes.set(self.writes.get() + 1);
        }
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
                    Plant::Unanswered => {
                        let _ = self.inner.write(key, write);
                        Outcome::Unknown
                    }
                    Plant::Busy => {
                        let outcome = self.inner.write(key, write);
                        SUFFIX_BUSY.set(u32::MAX);
                        outcome
                    }
                    Plant::BusyPastOne => {
                        let outcome = self.inner.write(key, write);
                        // The storage runs the first act ahead of the next try, which lands, and the act that one
                        // leaves ahead of the try behind it, which finds the mutex held.
                        ahead_of_the_next_try(|| {
                            ahead_of_the_next_try(|| SUFFIX_BUSY.set(u32::MAX))
                        });
                        outcome
                    }
                }
            }
            _ => self.inner.write(key, write),
        }
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// The certified and the reserved end the store records for the suffix of `session`, `None` while the record's
/// last suffix is of another session.
fn stored(store: &Shared, session: u64) -> Option<Ends> {
    stored_in(&shard_record(store), session)
}

/// The certified and the reserved end that `record` holds for the suffix of `session`, `None` while its last
/// suffix is of another session.
fn stored_in(record: &ShardRecord, session: u64) -> Option<Ends> {
    let last = record.ancestry.as_slice().last().copied();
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
/// log: the turn that adopts the step, or the first turn behind those across which the case holds the mutex.
#[derive(Debug, Default)]
struct Seen {
    /// The PUTs whose room the case asks of `Storage::admits_prepare` beside the one that asks; 0 asks for one.
    more: u32,
    /// The turns, from the adopting one on, across which the case holds the capture mutex.
    held: u32,
    /// The turn that submitted the step.
    at: Option<u32>,
    /// Behind that turn, for a case that reads them: whether the duties had a page write and a step under way, and
    /// the lane's count of outstanding jobs.
    sent: Option<(bool, bool, usize)>,
    /// The reading behind the step.
    behind: Option<Reading>,
    /// Whether `Storage::admits_prepare` read room behind the step, for a case that asks it there. The question
    /// of a PREPARE that finds the room short records its ask in the log.
    admitted_behind: Option<bool>,
    /// The lane's counts of lost tries on the turn that adopted the step.
    counted: LostTries,
    /// The reading on the turn on which the end is to stand.
    landed: Option<Reading>,
    /// Whether `Storage::admits_prepare` reads room for a PUT of one extent beside `more` others on that turn.
    admitted_landed: Option<bool>,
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
        (shared, writes, storage): (&Shared, &Writes, &Storage<TestPlatform>),
    ) -> bool {
        let Some(at) = self.at else {
            return false;
        };
        if turn == at + 1 {
            self.counted = owner.report().lane_lost;
        }
        let stands = at + 1 + self.held;
        if turn == stands {
            let session = owner.tenure().get();
            self.landed = Some(Reading::of((shared, writes), storage, session));
            self.admitted_landed = Some(self.admits(storage));
        }
        turn >= stands
    }
}

/// Holds what a case read to the property of a lost try: behind the step the log stood behind the store, as
/// `stale` reads the store's ends and the log's; on the turn that adopts the step, or behind the held turns on the
/// first with the mutex free, the store's ends, its count of commits of the shard record and the lane's count of
/// write attempts on it stand as the step left them, the log's ends stand at the store's, and
/// `Storage::admits_prepare` reads room for the PUTs the case asks for.
fn landed(seen: &Seen, stale: impl Fn(Ends, Ends) -> bool) {
    let behind = seen.behind.expect("premise: a step lost its try");
    assert!(
        stale(behind.store, behind.log),
        "premise: the log stands behind the store behind the lost try: {behind:?}"
    );
    let landed = seen.landed.expect("the turn on which the end is to stand");
    assert_eq!(
        (landed.store, landed.commits, landed.writes),
        (behind.store, behind.commits, behind.writes),
        "no write of the shard record went out between the step and the landed end: the store's ends, its \
         count of commits and the lane's count of write attempts stand as the step left them"
    );
    assert_eq!(
        landed.log, landed.store,
        "the log's certified and reserved ends stand at the store's on the turn that adopts the step, or on \
         the turn behind the held ones"
    );
    assert!(
        seen.admitted_landed == Some(true) && landed.room >= u64::from(1 + seen.more),
        "the next PUT's PREPARE reads room in the log on that turn: room for {} records",
        landed.room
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
        let (store, armed, writes) = Planted::over(&stage.store);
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
                    let behind = Reading::of((&shared, &writes), storage, session);
                    if matches!(plant, Plant::Unsent) {
                        assert_eq!(
                            (behind.commits, (behind.log, behind.room)),
                            (before, ahead),
                            "a write the store did not commit moves no end of the log"
                        );
                    }
                    (seen.at, seen.behind) = (Some(turn), Some(behind));
                    seen.admitted_behind = Some(seen.admits(storage));
                }
                if seen.at.is_some() {
                    let ends = stored(&shared, session).expect("the tenure's suffix");
                    let (log, _) = logged(storage);
                    assert!(
                        log.0 <= ends.0 && log.1 <= ends.1,
                        "turn {turn}: the log's ends {log:?} stand at or below the store's {ends:?}"
                    );
                }
                let read = seen.read(turn, owner, (&shared, &writes, storage));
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
/// so each apply of that step ends its one bounded wait with the mutex held: the store holds the raised ends and
/// the log the ends the step's sample read, with room for no PUT's record, and `Storage::admits_prepare` reads the
/// journal short for one PUT. On the turn that adopts the step the log's certified and reserved ends stand at the
/// store's and `Storage::admits_prepare` reads room for that PUT.
#[test]
fn a_step_whose_applies_lost_the_capture_mutex_lands_its_ends_on_the_turn_that_adopts_it() {
    let seen = step_under(Plant::Busy);
    let both = LostTries {
        certification: 1,
        extension: 1,
        ..LostTries::default()
    };
    assert_eq!(
        (seen.counted, seen.admitted_behind),
        (both, Some(false)),
        "premise: the step lost the two applies of its one write behind the commit and no other try, and the \
         reservation of one PUT reads the journal short there"
    );
    let behind = seen.behind.expect("premise: a step wrote");
    assert_eq!(
        behind.room, 0,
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
        "premise: the lane counted no lost try behind the step whose write failed"
    );
    assert!(
        seen.landed.is_some(),
        "the case read the turns behind the step"
    );
}

/// What a case of [`certification_lost`] does behind the turns across which it holds the capture mutex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    /// Nothing: the mutex is free from the turn behind the last held one, on which the end is to stand. Behind
    /// that turn the case runs one turn with the mutex free and then one turn under the storage's plant of a held
    /// mutex at the suffix entry, which reads every try there as a lost one.
    Lands,
    /// It drops the end the duties owe the log behind the last held turn, as duties that try once and drop the
    /// result would.
    Drops,
    /// It poisons the mutex behind the last held turn, as a holder that unwinds under it does, runs one turn, and
    /// then two turns under the storage's plant of a held mutex at the suffix entry, which reads every try there
    /// as a lost one.
    Poisons,
}

/// One FILL's record is written and durable and the head lies outside the margin of the reserved end, so a step
/// certifies the durable prefix and extends nothing. The capture mutex is taken once the store committed that
/// write and held until the submitting turn returned: the store holds the certified end 24 and the reserved end
/// 31, and the log the certified end 23 with room left for one PUT's record and no bound near, so the log shows no
/// need. The case sends the step on the second turn that finds the record durable and the lane idle, so
/// `Duties::needed` has sampled the log as the FILL left it and no turn behind the step samples it again: the
/// pool's count then reads the tries of the owed apply alone. The case holds the mutex across `held` turns from
/// the adopting one on, and behind them does what `then` names. A case whose end lands runs two turns more behind
/// the landing: one with the mutex free, on which `Duties::needed` samples the log as the landing left it, and one
/// under the storage's plant of a held mutex at the suffix entry, on which duties that owe nothing try nothing.
/// Returns what the case read, the rise of the pool's count of lost tries across each turn behind the step, from
/// the adopting one on, and the lane's counts behind the last turn.
fn certification_lost(held: u32, then: Then) -> (Seen, Vec<usize>, LostTries) {
    certification_lost_beside(false, held, then)
}

/// [`certification_lost`], and with `paged` set one INVALIDATE of an absent key held on the turn that sends the
/// step, so the turn's page request and the step leave in one lane job. An INVALIDATE of a key with no object
/// puts no record into the log, so the log's ends and its room stand as without it. What the case read holds, in
/// `Seen::sent`, the duties' marks and the lane's count behind the turn that sent the step.
fn certification_lost_beside(paged: bool, held: u32, then: Then) -> (Seen, Vec<usize>, LostTries) {
    let mut seen = Seen {
        held,
        ..Seen::default()
    };
    let (mut pool, mut lane) = (Vec::new(), LostTries::default());
    staged_over(warm_volume_certified(0), |mut stage| {
        let (store, armed, writes) = Planted::over(&stage.store);
        let mut duties = step_duties_on(&stage, store, None, 1 << 40);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let mut filling = None;
        let (mut turn, mut filled, mut rested) = (0_u32, false, false);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                let session = owner.tenure().get();
                let idle = duties.lane.outstanding() == 0 && settled_end(storage).is_some();
                let due = filled && seen.at.is_none() && idle && rested;
                rested = filled && idle;
                if due {
                    armed.set(Some((session, Plant::Busy)));
                    duties.step_at = 0;
                }
                if due && paged {
                    let count = pages(owner);
                    hold(owner, entry(key_on(0, count, 0)));
                }
                let behind = seen.at.map_or(0, |at| turn.saturating_sub(at));
                let poisons = then == Then::Poisons && behind > held;
                if poisons && behind == held + 1 {
                    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        storage
                            .with_suffix(|_| panic!("a holder unwinds with the capture mutex held"))
                    }));
                    assert!(unwound.is_err());
                    assert_eq!(
                        storage.with_suffix(|_| ()),
                        Err(crate::storage::CaptureError::Poisoned),
                        "premise: the capture mutex is poisoned"
                    );
                }
                if poisons && behind > held + 1 {
                    SUFFIX_BUSY.set(u32::MAX);
                }
                // Behind a landing: one turn with the mutex free, on which the duties sample the log as the landing
                // left it, and then one turn on which every try at the suffix entry reads as a lost one.
                let quiet = then == Then::Lands && behind == held + 3;
                if quiet {
                    SUFFIX_BUSY.set(u32::MAX);
                }
                let before = storage.capture_lost();
                let exit = match (1..=held).contains(&behind) {
                    true => storage
                        .with_suffix(|_| duties.turn(owner, now))
                        .expect("the capture mutex"),
                    false => duties.turn(owner, now),
                };
                SUFFIX_BUSY.set(0);
                if behind >= 1 {
                    pool.push(storage.capture_lost() - before);
                }
                if then == Then::Drops && behind == held {
                    duties.owed_ends = None;
                }
                lane = owner.report().lane_lost;
                if due && armed.get().is_none() {
                    let behind = Reading::of((&shared, &writes), storage, session);
                    (seen.at, seen.behind) = (Some(turn), Some(behind));
                    seen.sent = Some((duties.paging, duties.stepping, duties.lane.outstanding()));
                }
                let read = match poisons {
                    true => behind >= held + 3,
                    false => seen.read(turn, owner, (&shared, &writes, storage)),
                };
                let read = read && (then != Then::Lands || quiet);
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
        let stopped = match then {
            Then::Poisons => Exit::Fault(crate::host::serve::TAIL_UNREAD.to_owned()),
            _ => Exit::Stopped,
        };
        assert_eq!(
            served.exit, stopped,
            "a poisoned capture mutex gives the stop no count of its pending records"
        );
    });
    let certification = LostTries {
        certification: 1,
        ..LostTries::default()
    };
    assert_eq!(
        seen.counted, certification,
        "premise: the step lost the apply of its certified end and no other try"
    );
    let behind = seen.behind.expect("premise: a step certified");
    assert_eq!(
        (behind.store, behind.log, behind.room),
        ((24, 31), (23, 31), 1),
        "premise: behind the lost apply the store holds the certified end 24 and the log 23, under the reserved \
         end 31, and the log's room takes one PUT's record, so the log shows no need"
    );
    (seen, pool, lane)
}

/// A step's certified end whose apply lost its try, where the log shows no need: on the turn that adopts the
/// step the log's certified end stands at the store's, with no step of the period and no need between. The stale
/// certified end leaves no reservation short here: the room ends at the reserved end 31, which lies below the
/// certified end plus the allowance of 16 blocks at 23 and at 24.
#[test]
fn a_step_whose_certification_lost_the_capture_mutex_lands_the_certified_end_on_the_turn_that_adopts_it()
 {
    let (seen, pool, _) = certification_lost(0, Then::Lands);
    landed(&seen, |store, log| log.0 < store.0 && log.1 == store.1);
    assert_eq!(
        pool,
        [0, 0, 0],
        "the apply that landed on the adopting turn raised nothing in the pool's count of lost tries, and \
         behind the landing the duties try nothing: the turn on which every try at the suffix entry reads as \
         lost counts none"
    );
}

/// A step that shares its lane job with a page write owes as a step that leaves alone does. The history is the
/// one of the lost certification above with one INVALIDATE held on the turn that sends the step: the turn's page
/// request and the step leave in one lane job, the store takes the page's write and then the record's, and the
/// plant takes the mutex at the record's commit, so the step's apply of the certified end 24 loses its try while
/// the log holds 23 under the reserved end 31. On the turn that adopts that job's completion the log's certified
/// end stands at the store's, 24. Duties that owe an end only at the completion of a step that left alone leave
/// the log at 23 on that turn, and the check fails.
#[test]
fn a_page_step_whose_certification_lost_the_capture_mutex_lands_the_certified_end_on_the_turn_that_adopts_it()
 {
    let (seen, pool, _) = certification_lost_beside(true, 0, Then::Lands);
    assert_eq!(
        seen.sent,
        Some((true, true, 1)),
        "premise: the turn that sent the step left a page write and the step under way in one lane job"
    );
    landed(&seen, |store, log| log.0 < store.0 && log.1 == store.1);
    assert_eq!(
        pool,
        [0, 0, 0],
        "the apply that landed on the adopting turn raised nothing in the pool's count of lost tries, and \
         behind the landing the duties try nothing: the turn on which every try at the suffix entry reads as \
         lost counts none"
    );
}

/// Contention that repeats: the capture mutex is held again across the turn that adopts the step and across the
/// turn behind it, so the try that makes the lost apply again loses on both. The certified end stays owed across
/// the two and stands in the log on the third turn, with the mutex free. Each held turn's lost try raises the
/// pool's count by one and the try that lands raises nothing, and none adds to the lane's counts, which hold the
/// step's one lost certification. Behind the landing the debt is paid: the turn on which every try at the suffix
/// entry reads as lost counts none. Duties that keep the end owed behind its landing try on that turn too, and
/// the plant counts it. The record that lists this case in `verification/obligations.json` gives another turn for
/// this history, the turn behind the adopting one, and the case reads what the code does.
#[test]
fn a_certified_end_whose_apply_and_two_repeats_lost_the_capture_mutex_lands_on_the_turn_behind_them()
 {
    let (seen, pool, lane) = certification_lost(2, Then::Lands);
    landed(&seen, |store, log| log.0 < store.0 && log.1 == store.1);
    assert_eq!(
        (pool, lane),
        (vec![1, 1, 0, 0, 0], seen.counted),
        "each repeat on a held turn counts one lost try in the pool's count, the landed one counts nothing, the \
         turn behind the landing on which every try at the suffix entry reads as lost counts none, and the \
         lane's counts stand as the step left them"
    );
}

/// The control: duties that drop the owed end once the repeat lost its try, as one try whose result is dropped
/// does, leave the log's certified end below the store's on the next turn, and the check fails.
#[test]
#[should_panic(expected = "the log's certified and reserved ends stand at the store's")]
fn negative_control_duties_that_drop_an_owed_end_at_a_lost_repeat_fail_the_check() {
    let (seen, ..) = certification_lost(1, Then::Drops);
    landed(&seen, |store, log| log.0 < store.0 && log.1 == store.1);
}

/// A poisoned capture mutex ends the debt. The mutex is held across the turn that adopts the step, so the
/// certified end is owed behind it, and a holder then unwinds under the mutex, which stays poisoned. The next
/// turn's try finds it poisoned, which the pool's count leaves out. On the two turns behind that one the storage's
/// plant reads every try at the suffix entry as a lost one, and the pool counts none: the duties try nothing, so
/// the poisoned try ended the debt. Duties that keep an end owed under a poisoned mutex try once a turn for the
/// rest of the tenure, and the plant counts each.
#[test]
fn a_poisoned_capture_mutex_ends_the_debt_of_a_certified_end_so_no_later_turn_tries_for_it() {
    let (_, pool, lane) = certification_lost(1, Then::Poisons);
    let certification = LostTries {
        certification: 1,
        ..LostTries::default()
    };
    assert_eq!(
        (pool, lane),
        (vec![1, 0, 0, 0], certification),
        "the held adopting turn lost the owed apply's try, the try under the poisoned mutex raised nothing, and \
         the two turns behind it, on which every try at the suffix entry reads as lost, tried nothing"
    );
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
/// durable end and the reserved end to the lesser of the head plus 16 and the capacity, 44. The plant lets the
/// first apply behind that commit land, the certified end's, and takes the mutex ahead of the second, the reserved
/// end's: the lane counts one lost extension and no lost certification, and the log holds the certified end at the
/// store's, the reserved end at 39, the head outside the margin of it, and no need. The log's room takes one
/// PUT's record, 39 less the head less 1 over a widest record of 5 blocks, where the reservation of two PUTs needs
/// room for two and the store's ends give it. The case asks `Storage::admits_prepare` nothing behind the step: a
/// PREPARE that finds the room short records its ask in the log, and that ask makes an extension due. On the turn
/// that adopts the step the log's reserved end stands at 44 and `Storage::admits_prepare` reads room for the two.
/// Duties that owe nothing for a lost extension leave the reserved end at 39 on that turn, and the check fails.
/// A second row runs the history under the plant that loses both applies behind the commit: the lane counts one
/// lost certification and one lost extension, and the case then raises the log's certified end to the store's
/// itself, which leaves the log as a landed certification and a lost extension leave it.
#[test]
fn an_extension_whose_apply_lost_the_capture_mutex_beside_a_landed_certification_lands_with_no_need_standing()
 {
    extension_lost(Plant::BusyPastOne);
    extension_lost(Plant::Busy);
}

/// The history of the split loss under `plant`, [`Plant::BusyPastOne`] or [`Plant::Busy`], held to its property.
fn extension_lost(plant: Plant) {
    let split = matches!(plant, Plant::BusyPastOne);
    let mut seen = Seen {
        more: 1,
        ..Seen::default()
    };
    let (mut sampled, mut needs) = (None, None);
    let SuffixBounds { step, margin, .. } = far();
    staged_over(warm_volume_certified(0), |mut stage| {
        let (store, armed, writes) = Planted::over(&stage.store);
        let mut duties = step_duties_on(&stage, store, None, 1 << 40);
        duties.bounds = far();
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
                    armed.set(Some((session, plant)));
                }
                let exit = duties.turn(owner, now);
                SUFFIX_BUSY.set(0);
                if arm && armed.get().is_none() {
                    let ends = stored(&shared, session).expect("the tenure's suffix");
                    let need = storage.with_suffix(|log| {
                        if !split {
                            log.certified(ends.0);
                        }
                        log.extension(step, margin).is_some()
                            || log.certification_due(margin)
                            || log.handoff_due(margin)
                            || log.publication_due(margin)
                    });
                    needs = Some(need.expect("the capture mutex is free"));
                    let behind = Reading::of((&shared, &writes), storage, session);
                    (seen.at, seen.behind) = (Some(turn), Some(behind));
                    sampled = ahead;
                }
                let read = seen.read(turn, owner, (&shared, &writes, storage));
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
    let alone = LostTries {
        extension: 1,
        ..LostTries::default()
    };
    let both = LostTries {
        certification: 1,
        ..alone
    };
    if split {
        assert_eq!(
            seen.counted, alone,
            "premise: the step lost the apply of its reserved end and no other try: the certified end's apply \
             landed"
        );
    } else {
        assert_eq!(
            seen.counted, both,
            "premise: the plant lost both applies of the step's one write"
        );
    }
    let (head, durable) = sampled.expect("premise: a step wrote");
    let behind = seen.behind.expect("premise: a step wrote");
    assert_eq!(
        (head, behind.store, behind.log, behind.room, needs),
        (30, (durable, 44), (durable, 39), 1, Some(false)),
        "premise: at the head 30 the step commits the durable end {durable} and the reserved end 44, and the \
         log keeps the reserved end 39 with room for one record, where two PUTs need room for two, and shows \
         no need"
    );
    landed(&seen, |store, log| log.0 == store.0 && log.1 < store.1);
}

/// The log's inheritance flag and its capacity, `None` where the read of the log is refused.
type Flagged = Option<(bool, u64)>;

/// The certified and the reserved end that the duties owe the log, `None` while they owe none.
type Debt = Option<Ends>;

/// The log's inheritance flag, read as `SuffixLog::past_entry_cap` of no row in a pool past every cap, which is
/// the flag of an open log, and the log's capacity.
fn flag_and_capacity(storage: &Storage<TestPlatform>) -> Flagged {
    let read = storage.with_suffix(|log| (log.past_entry_cap(0, usize::MAX), log.capacity()));
    read.ok()
}

/// What the turns behind a lost sample hold for the step that follows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Schedule {
    /// The step period never ends, and no view falls due on the turns the case reads.
    Quiet,
    /// The step period never ends, and a view falls due on the turn behind the adoption.
    ViewDue,
    /// The step period is one microsecond from the lost step on, so it has passed by the adopting turn's sample,
    /// and no view falls due on the turns the case reads.
    PeriodPassed,
    /// The step period never ends, the case moves the view's deadline behind the turns it reads, so no view falls
    /// due on them, and it holds the capture mutex across the turn behind the adoption as well, so the step that
    /// turn sends loses its sample too.
    HeldAgain,
}

/// What a case of [`sample_lost`] read. Each turn is counted from the one that submitted the lost step, so that
/// step's adoption is turn 1.
#[derive(Debug, Default)]
struct Sampled {
    /// Whether the log showed a need on the turn that lost the sample, and whether that turn left a step under way.
    needs: Option<(bool, bool)>,
    /// The rise of the lane's count of lost samples across the adopting turn.
    lost: u64,
    /// The log's inheritance flag and its capacity ahead of the lost step.
    before: Option<(bool, u64)>,
    /// The turns on which a view went out, up to the turn that sent the last step the case reads.
    viewed: Vec<u32>,
    /// Each step that went out behind the lost one, up to the last the case reads: its turn, and whether it left
    /// ahead of the deadline that the step period held ahead of its submission, the turn's sample below it.
    ahead: Vec<(u32, bool)>,
    /// Under [`Schedule::HeldAgain`], the turn that sent a step with the capture mutex held by the case, and the
    /// flag and the capacity behind that turn.
    held: Option<(u32, Option<(bool, u64)>)>,
    /// The turn that sent the next step with the capture mutex free.
    stepped: Option<u32>,
    /// The flag and the capacity behind that turn.
    after: Option<(bool, u64)>,
    /// The rise of the lane's count of lost samples from the lost step to that turn.
    counted: u64,
}

/// A lost sample where the log shows no need. The warm tenure's log opens at 23 over a record that names its
/// predecessor's checkpoint, so the log inherits and its capacity is the floor 22 plus the region's 22 blocks,
/// 44. The tenure publishes its own checkpoint at the cut 23 with every reserved block left, and the step behind
/// that Publish runs with the capture mutex held, so its sample loses its try and makes none of its writes: the
/// flag stays set, under which `storage/publication.rs` refuses a fill whose pool holds more slots than the
/// layout's entry cap, and the capacity stays 44. The log shows no need: no extension, no certification, no
/// signal. The case reads the turns behind the lost step under `schedule`, to the one that sends a step with the
/// capture mutex free, whose sample clears the flag and raises the capacity to 45, the floor 23 plus 22.
fn sample_lost(schedule: Schedule) -> Sampled {
    let mut read = Sampled::default();
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_every(&stage, Some(policy_every(NEVER)), 1 << 40);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let first = shard_record(&shared).checkpoint;
        let SuffixBounds { step, margin, .. } = wide();
        let (mut turn, mut lost_at, mut owed, mut lost) = (0_u32, None::<u32>, false, 0);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                if duties.open != Open::Opened {
                    return duties.turn(owner, now);
                }
                // The pass, the step behind its Publish and the step behind that one fit between two views, so no
                // view holds the lane on the turns the case reads but the one the schedule makes due.
                let clear = duties.viewing.is_none() && duties.view_at >= now + 23 * ROUND_US;
                if !owed && clear {
                    duties.owe_publication();
                    owed = true;
                }
                let published = shard_record(&shared).checkpoint != first;
                let behind = lost_at.map(|lost| turn - lost);
                if schedule == Schedule::ViewDue && behind == Some(2) {
                    duties.view_at = 0;
                }
                let (at, views) = (duties.step_at, duties.views);
                let again = schedule == Schedule::HeldAgain && behind == Some(2);
                let exit = match published && lost_at.is_none() {
                    true => {
                        if schedule == Schedule::PeriodPassed {
                            duties.periods = duties.periods.with_step(NonZeroU64::MIN);
                        }
                        if schedule == Schedule::HeldAgain {
                            // This schedule reads two turns more, which reach the turn on which the next view
                            // falls due: the case moves that deadline behind them.
                            duties.view_at = duties.view_at.max(now + 5 * ROUND_US);
                        }
                        read.before = flag_and_capacity(storage);
                        lost = owner.report().lane_lost.sample;
                        let turned = storage.with_suffix(|log| {
                            let needs = log.extension(step, margin).is_some()
                                || log.certification_due(margin)
                                || log.handoff_due(margin)
                                || log.publication_due(margin);
                            (duties.turn(owner, now), needs)
                        });
                        let (exit, need) = turned.expect("the capture mutex");
                        (lost_at, read.needs) = (Some(turn), Some((need, duties.stepping)));
                        exit
                    }
                    false if again => storage
                        .with_suffix(|_| duties.turn(owner, now))
                        .expect("the capture mutex"),
                    false => duties.turn(owner, now),
                };
                if let Some(behind) = behind {
                    if behind == 1 {
                        read.lost = owner.report().lane_lost.sample - lost;
                    }
                    if duties.views != views {
                        read.viewed.push(behind);
                    }
                    if duties.stepping && duties.step_at != at {
                        read.ahead.push((behind, now < at));
                        let sent = flag_and_capacity(storage);
                        if again {
                            read.held = Some((behind, sent));
                        } else {
                            (read.stepped, read.after) = (Some(behind), sent);
                            read.counted = owner.report().lane_lost.sample - lost;
                        }
                    }
                }
                let ended = read.stepped.is_some() || turn > 6_000;
                exit.or(ended.then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
    });
    assert_eq!(
        (read.needs, read.lost, read.before),
        (Some((false, true)), 1, Some((true, 44))),
        "premise: the turn that adopts the Publish submits the step behind it, whose sample loses its try, over \
         a log that shows no need, inherits and holds the capacity 44"
    );
    read
}

/// With the step period not passed and no view due, the step behind a lost sample goes out one turn behind the
/// lost step's adoption, where the log shows no need.
#[test]
fn a_step_whose_sample_lost_the_capture_mutex_goes_again_where_the_log_shows_no_need() {
    let read = sample_lost(Schedule::Quiet);
    assert_eq!(
        (read.viewed.as_slice(), read.stepped),
        (&[][..], Some(2)),
        "no view goes out on the two turns behind the lost step, and one turn behind its adoption a step goes \
         out, where the log shows no need"
    );
    assert_eq!(
        read.ahead,
        [(2, true)],
        "that step is the one step behind the lost one, and it leaves ahead of the step period's deadline, \
         which stands above the turn's sample as the lost step's submission set it"
    );
    assert_eq!(
        read.after,
        Some((false, 45)),
        "that step's sample clears the inheritance flag and raises the capacity to the settled floor's"
    );
}

/// A view that falls due on the turn behind the adoption goes out ahead of the step and holds the lane, so the step
/// behind the lost sample goes out on the next turn, the one that adopts the view and comes to its step with the
/// lane idle. The record that lists this case in `verification/obligations.json` gives another turn for this
/// history, the turn behind the adoption, and the case reads what the code does.
#[test]
fn a_step_behind_a_lost_sample_waits_for_the_lane_behind_a_view_that_fell_due_on_its_turn() {
    let read = sample_lost(Schedule::ViewDue);
    assert_eq!(
        (read.viewed.as_slice(), read.stepped),
        (&[2][..], Some(3)),
        "the view that fell due one turn behind the lost step's adoption goes out on that turn and holds the \
         lane, and the step goes out on the next turn, which adopts the view"
    );
    assert_eq!(
        read.ahead,
        [(3, true)],
        "that step is the one step behind the lost one, and it leaves ahead of the step period's deadline"
    );
    assert_eq!(
        read.after,
        Some((false, 45)),
        "that step's sample clears the inheritance flag and raises the capacity to the settled floor's"
    );
}

/// Where the step period has passed by the adopting turn's sample, the step behind the lost sample goes out on the
/// adopting turn itself. The record that lists this case in `verification/obligations.json` gives another turn for
/// this history, the turn behind the adoption, and the case reads what the code does.
#[test]
fn a_step_behind_a_lost_sample_goes_out_on_the_adopting_turn_where_the_step_period_has_passed() {
    let read = sample_lost(Schedule::PeriodPassed);
    assert_eq!(
        (read.viewed.as_slice(), read.stepped),
        (&[][..], Some(1)),
        "no view goes out ahead of it, and the turn that adopts the lost step sends a step again, its period \
         having passed"
    );
    assert_eq!(
        read.ahead,
        [(1, false)],
        "that step is the one step behind the lost one, and it leaves at or behind the step period's deadline, \
         which the adopting turn's sample has reached"
    );
    assert_eq!(
        read.after,
        Some((false, 45)),
        "that step's sample clears the inheritance flag and raises the capacity to the settled floor's"
    );
}

/// A run of lost samples. The history is the one of the lost sample with the step period unpassed and no view due,
/// and the case holds the capture mutex across the turn behind the lost step's adoption as well: the step that
/// turn sends loses its sample too and makes none of its writes, so behind it the log still inherits at the
/// capacity 44. That step is followed as the first lost one is. The turn that adopts it sends no step, its period
/// being unpassed, and the turn behind that one, turn 4, sends a third step with the mutex free, whose sample
/// lands, clears the flag and raises the capacity to 45. The lane counts the two lost samples. Duties that go
/// again for the first lost sample of a run alone send no third step ahead of the step period's end, which never
/// comes here. The record that lists this case in `verification/obligations.json` gives another turn for this
/// history, the turn behind the first adoption, and the case reads what the code does.
#[test]
fn a_step_behind_a_lost_sample_that_loses_its_own_sample_is_followed_by_a_further_step() {
    let read = sample_lost(Schedule::HeldAgain);
    assert_eq!(
        read.held,
        Some((2, Some((true, 44)))),
        "premise: the step that goes out one turn behind the lost step's adoption, under the held mutex, loses \
         its sample as well: behind it the log inherits and holds the capacity 44"
    );
    assert_eq!(
        (read.viewed.as_slice(), read.stepped, read.counted),
        (&[][..], Some(4), 2),
        "no view goes out on the turns behind the lost step, one turn behind the adoption of the second lost \
         step a third step goes out, and the lane counts two lost samples"
    );
    assert_eq!(
        read.ahead,
        [(2, true), (4, true)],
        "the second and the third step each leave ahead of the step period's deadline, which the step ahead of \
         each set above the turn's sample"
    );
    assert_eq!(
        read.after,
        Some((false, 45)),
        "that step's sample clears the inheritance flag and raises the capacity to the settled floor's"
    );
}

/// Behind the step that a lost sample sent. The history is the one of [`sample_lost`] to the lost sample, with
/// the step period unpassed and no view due, where the log shows no need: the step sent one turn behind its
/// adoption samples, finds no work and writes nothing.
/// FILLs then move the head toward the reserved end 31. The steps by need still stand: three FILLs, each with its
/// INVALIDATE in a block of its own, move the head from 23 to 26, which lies within the margin of 5 blocks of
/// 31, and a step by need records the head plus 8, 34, as the reserved end, so no FILL is refused at 31, at its
/// reservation or at its publication. Duties that count the sent step as an early step that found no work hold
/// every step by need to the end of the step period, which never ends here, and the FILL that reaches the reserved
/// end is refused. The lane's store counts the write attempts on the shard record, so a step that sent a write
/// the store refused reads as a write.
#[test]
fn a_step_sent_behind_a_lost_sample_that_finds_no_work_leaves_the_steps_by_need_standing() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let (store, _, writes) = Planted::over(&stage.store);
        let mut duties = step_duties_on(&stage, store, Some(policy_every(NEVER)), 1 << 40);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let first = shard_record(&shared).checkpoint;
        let (mut turn, mut lost_at, mut owed) = (0_u32, None::<u32>, false);
        let mut churn = Churn::new();
        let (mut written, mut sent, mut raised) = (0, None, None);
        // Behind the turn that lost the sample and behind each of the three turns behind it: whether a step is
        // under way, and the log's inheritance flag and capacity.
        let mut steps = [None; 4];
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
                        (lost_at, written) = (Some(turn), writes.get());
                        held.expect("the capture mutex")
                    }
                    false => duties.turn(owner, now),
                };
                if let Some(behind) = lost_at.map(|lost| (turn - lost) as usize)
                    && behind < steps.len()
                {
                    steps[behind] = Some((duties.stepping, flag_and_capacity(storage)));
                }
                // The turn three behind the lost step adopts the step sent for it.
                if let Some(lost) = lost_at.filter(|lost| turn >= lost + 3) {
                    let ((_, end), _) = logged(storage);
                    if turn == lost + 3 {
                        let head = storage.with_suffix(|log| log.head()).ok();
                        sent = Some((writes.get() - written, head, end));
                    }
                    let risen = sent.is_some_and(|(_, _, was)| end > was);
                    if risen && raised.is_none() {
                        raised = Some((end, churn.published));
                    }
                    churn.step(owner, storage, now);
                }
                let refused = !churn.refused.is_empty() || churn.unreserved > 0;
                let ended = raised.is_some() || refused || turn > 6_000;
                exit.or(ended.then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(
            steps,
            [
                Some((true, Some((true, 44)))),
                Some((false, Some((true, 44)))),
                Some((true, Some((false, 45)))),
                Some((false, Some((false, 45))))
            ],
            "premise: the step behind the Publish is under way behind the turn that lost its sample, over a log \
             that inherits at the capacity 44; the turn that adopts it sends none; one turn behind that adoption \
             a step is under way whose sample cleared the flag and raised the capacity to 45; and the turn \
             behind that one adopts it, ahead of the first FILL"
        );
        assert_eq!(
            sent,
            Some((0, Some(23), 31)),
            "premise: the step sent for the lost sample made no write attempt on the shard record, over a log at \
             the head 23 with the reserved end 31"
        );
        assert_eq!(
            (raised, churn.refused.len(), churn.unreserved),
            (Some((34, 3)), 0, 0),
            "behind three published FILLs a step by need raises the reserved end to 34, ahead of any FILL \
             refused at its publication or at its reservation"
        );
    });
}

/// Bounds under which the reservation of three PUTs can ask for an extension: reservations of 16 blocks under an
/// allowance of 16 uncertified blocks, extended once the head lies within 5 blocks of the reserved end.
fn roomy() -> SuffixBounds {
    let mut bounds = wide();
    bounds.step = 16;
    bounds
}

/// A continuation's apply that lost its try, the third of a step's three. The log opens at 23 with its reserved
/// end at 39 under [`roomy`], and its capacity is 44. Two FILLs' records are written, one block each, so the head
/// and the durable prefix stand at 25, and a third FILL's record stands in the open block, which stays unwritten
/// while the case holds the storage's clock. The case commits to the tenure's record the ends a continuation's
/// write leaves, the certified end at a cut one block above the durable prefix, 26, and the reserved end 40, and
/// hands the duties that step's completion: its committed read and one lost continuation. On the adopting turn
/// the log's reserved end stands at 40, and its certified end at the durable prefix 25, below the cut, so the
/// certified end stays owed. While it is owed, the reservation of three PUTs reads the journal short, 14 blocks
/// of room where three widest records need 16, and records its ask in the log; the owed apply of the turns behind
/// it leaves that ask standing, since the reserved end stands already, and a step by need serves it: one commit
/// raises the reserved end to the head plus 16, 41. Once the clock moves and the block is written, the log's
/// certified end stands at 26 with no further commit. Duties that owe nothing for a lost continuation leave the
/// reserved end at 39; duties that end the debt at the first try that lands leave the certified end at 25; and
/// duties whose owed apply extends on every try clear the ask, so no step extends for it.
#[test]
fn a_continuation_s_ends_behind_a_lost_apply_land_the_reserved_end_at_once_and_the_cut_once_its_block_is_written()
 {
    use crate::failover::records::Ancestry;
    use crate::host::duties::tests::rewrite;
    use crate::host::lane::Done;
    staged_over(warm_volume_certified(0), |mut stage| {
        let (store, _, writes) = Planted::over(&stage.store);
        let mut duties = step_duties_on(&stage, store, None, 1 << 40);
        duties.bounds = roomy();
        let (storage, shared) = (stage.storage, stage.store.clone());
        let mut filling = None;
        let (mut turn, mut filled, mut at) = (0_u32, 0_u8, None::<u32>);
        let (mut adopted, mut asked, mut extended, mut written) = (None, None, None, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                let session = owner.tenure().get();
                let opened = duties.open == Open::Opened;
                let idle = duties.lane.outstanding() == 0 && duties.set_here();
                // The clock moves while the first two records are written, and again once the ask is served.
                if (opened && filled < 3 && at.is_none()) || extended.is_some() {
                    tick_fills(storage, now);
                }
                let durable = settled_end(storage);
                if opened && filled < 3 && durable == Some(23 + u64::from(filled)) {
                    let key = 11 + filled;
                    let published = fill(owner, storage, &mut filling, (key, &content(key, key)));
                    filled += u8::from(published == Some(Ok(())));
                }
                if filled == 3 && at.is_none() && idle && duties.read.is_some() {
                    rewrite::<ShardRecord>(&shared, Key::Shard(shard()), |record| {
                        let mut chain = record.ancestry.as_slice().to_vec();
                        let own = chain.iter_mut().find(|suffix| suffix.session == session);
                        let own = own.expect("the tenure's suffix");
                        (own.certified, own.end) = (26, 40);
                        ShardRecord {
                            ancestry: Ancestry::new(&chain).expect("the chain as it was"),
                            ..record
                        }
                    });
                    let mut reader = Client::open(shared.clone(), MemLog::default()).unwrap();
                    let read = reader.read::<ShardRecord>(Key::Shard(shard())).unwrap();
                    let stepped = Done::Step {
                        possible: duties.take_set(),
                        stepped: Ok(read),
                        due: None,
                        lost: LostTries {
                            continuation: 1,
                            ..LostTries::default()
                        },
                        short: false,
                    };
                    (duties.writing, duties.stepping) = (true, true);
                    let ahead = storage.with_suffix(|log| (log.head(), log.durable(), log.idle()));
                    let before = Reading::of((&shared, &writes), storage, session);
                    assert_eq!(duties.adopt(owner, stepped, now, &mut || now), None);
                    at = Some(turn);
                    let exit = duties.turn(owner, now);
                    let behind = Reading::of((&shared, &writes), storage, session);
                    adopted = Some((ahead, before, behind));
                    asked = Some(storage.admits_prepare(1, 3));
                    return exit;
                }
                let exit = duties.turn(owner, now);
                let Some((_, _, behind)) = adopted else {
                    return exit;
                };
                let reading = Reading::of((&shared, &writes), storage, session);
                let waited = at.is_some_and(|at| turn >= at + 8);
                if extended.is_none() && (reading.commits > behind.commits || waited) {
                    extended = Some((reading, storage.admits_prepare(1, 3)));
                } else if extended.is_some() && durable == Some(26) {
                    written = Some(reading);
                }
                let read = written.is_some() || turn > 4_000;
                exit.or(read.then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (ahead, before, behind) = adopted.expect("premise: the step's completion");
        assert_eq!(
            (ahead, behind.store),
            (Ok((25, 25, false)), (26, 40)),
            "premise: the head and the durable prefix stand at 25 with a record in the open block, and the store \
             holds the cut 26 and the reserved end 40"
        );
        assert_eq!(
            (before.store, before.log),
            ((26, 40), (23, 39)),
            "premise: ahead of the adoption of the handed completion the store holds the ends the case committed \
             and the log holds the ends it opened with"
        );
        assert_eq!(
            (behind.commits, behind.writes),
            (before.commits, before.writes),
            "the adopting turn sends no write of the shard record: the store's count of commits and the lane's \
             count of write attempts stand as they stood ahead of the adoption"
        );
        assert_eq!(
            (behind.log, behind.room),
            ((25, 40), 2),
            "on the adopting turn the log's reserved end stands at the store's, and its certified end at the \
             durable prefix, below the cut"
        );
        assert_eq!(
            asked,
            Some(Ok(Err(crate::storage::SuffixShort::Room))),
            "premise: with the certified end owed, the reservation of three PUTs reads the journal short"
        );
        let (served, admitted) = extended.expect("the turns behind the ask");
        assert_eq!(
            (
                served.store,
                served.log,
                served.commits - behind.commits,
                served.writes - behind.writes,
                admitted
            ),
            ((26, 41), (25, 41), 1, 1, Ok(Ok(()))),
            "the ask stands across the owed apply: one step by need commits the reserved end 41 by its one write \
             and the log takes it, with the certified end still owed, and the reservation reads room"
        );
        let landed = written.expect("the first turn that finds the block written");
        assert_eq!(
            (
                landed.log,
                landed.store,
                landed.commits - behind.commits,
                landed.writes - behind.writes
            ),
            ((26, 41), (26, 41), 1, 1),
            "once the cut's block is written the log's certified end stands at the store's, with one write of the \
             shard record behind the adoption, the extension's by need, which committed, and no other"
        );
    });
}

/// A continuation's apply that landed above the log's durable prefix. The log opens at 23 with its reserved end at
/// 31. Eight FILLs, each of a key of its own, put one record a block into the log: seven blocks are written, so
/// the durable prefix stands at 30, and the eighth record stands in the open block when the case fails every
/// sample of the storage's clock, so the delta writer takes no block from there on. No step by need goes out ahead
/// of the Publish, so the reserved end stays at 31. The tenure's pass starts over that log: its start seals the
/// open block, so its cut is 31, the reserved end, with block 30 unwritten, and its Publish drops the tenure's
/// suffix from the record. The step behind that Publish records the continuation from the cut, the certified end
/// 31 and the reserved end 39, and its apply lands: the log's reserved end stands at 39 and its certified end
/// stops at the durable prefix, 30, with no lost try in the lane's counts. The cut stays owed. Once the clock
/// moves and block 30 is written, the first turn that finds it durable reads the log's certified end at 31, with
/// no commit of the shard record behind the continuation's. Duties that owe an end only behind a lost try leave
/// the log's certified end at 30 on that turn.
#[test]
fn a_continuation_s_cut_above_the_durable_prefix_stays_owed_behind_its_landed_apply_until_its_block_is_written()
 {
    staged_over(warm_volume_certified(0), |mut stage| {
        let (store, _, writes) = Planted::over(&stage.store);
        let mut duties = step_duties_on(&stage, store, Some(policy_every(NEVER)), 1 << 40);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let first = shard_record(&shared).checkpoint;
        let mut filling = None;
        let (mut turn, mut filled, mut owed) = (0_u32, 0_u8, false);
        let (mut sealed, mut continued, mut adopted, mut written) = (None, None, None, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                if duties.open != Open::Opened {
                    return duties.turn(owner, now);
                }
                let session = owner.tenure().get();
                let published = shard_record(&shared).checkpoint != first;
                if !published {
                    // No step by need raises the reserved end ahead of the Publish.
                    duties.need_at = u64::MAX;
                }
                if filled < 8 {
                    // One record a block: a FILL begins once the log is idle with every block written.
                    tick_fills(storage, now);
                    if settled_end(storage) == Some(23 + u64::from(filled)) {
                        let key = 11 + filled;
                        let done = fill(owner, storage, &mut filling, (key, &content(key, key)));
                        filled += u8::from(done == Some(Ok(())));
                    }
                    if filled == 8 {
                        set_clock(storage, &[None]);
                    }
                }
                // The pass, the step behind its Publish and the turns the case reads fit between two views.
                let clear = duties.viewing.is_none() && duties.view_at >= now + 23 * ROUND_US;
                if filled == 8 && !owed && clear {
                    sealed = storage
                        .with_suffix(|log| (log.head(), log.durable(), log.idle()))
                        .ok();
                    duties.owe_publication();
                    owed = true;
                }
                if adopted.is_some() {
                    tick_fills(storage, now);
                }
                let durable = storage.with_suffix(|log| log.durable()).ok();
                let exit = duties.turn(owner, now);
                let ends = stored(&shared, session).filter(|_| published);
                if let Some((at, _, _)) = continued.filter(|_| adopted.is_none()) {
                    if turn == at + 1 {
                        let cut = shard_record(&shared).cut;
                        let reading = Reading::of((&shared, &writes), storage, session);
                        adopted = Some((cut, durable, reading, owner.report().lane_lost));
                    }
                } else if continued.is_none() && ends.is_some() {
                    let reading = Reading::of((&shared, &writes), storage, session);
                    continued = Some((turn, (commits(&shared), writes.get()), reading));
                }
                if adopted.is_some() && durable >= Some(31) && written.is_none() {
                    written = Some(Reading::of((&shared, &writes), storage, session));
                }
                let read = written.is_some() || turn > 4_000;
                exit.or(read.then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(
            sealed,
            Some((30, 30, false)),
            "premise: seven blocks are written and the eighth record stands in the open block 30"
        );
        let (_, recorded, committed) =
            continued.expect("premise: the step behind the Publish recorded a continuation");
        assert_eq!(
            (committed.store, committed.log),
            ((31, 39), (30, 39)),
            "behind the continuation's commit, ahead of the turn that adopts the step, the step's own apply has \
             raised the log's reserved end to the store's and its certified end to the durable prefix, below \
             the cut"
        );
        let (cut, durable, behind, lost) = adopted.expect("the turn that adopts that step");
        assert_eq!(
            (cut, durable, behind.store, lost),
            (31, Some(30), (31, 39), LostTries::default()),
            "premise: the Publish's cut is 31 with block 30 unwritten, the step behind it recorded the \
             continuation from the cut to 39, and no apply lost its try"
        );
        assert_eq!(
            (behind.log, (behind.commits, behind.writes)),
            ((30, 39), recorded),
            "the landed apply raised the log's reserved end to the store's and its certified end to the durable \
             prefix, below the cut"
        );
        let landed = written.expect("the first turn that finds block 30 written");
        assert_eq!(
            (landed.log, landed.store, (landed.commits, landed.writes)),
            ((31, 39), (31, 39), recorded),
            "on the first turn that finds the cut's block written the log's certified end stands at the cut, \
             with no write of the shard record behind the continuation's"
        );
    });
}

/// A step's write that committed and answered unknown. One FILL's record is durable at 24 and the log's certified
/// end stands at 23, with the head outside the margin of the reserved end 31, so the step certifies the durable
/// prefix alone. The store commits that write and the lane reads its outcome as unknown: the step ends in a store
/// error ahead of its apply, so it loses no try, and the log holds 23 under the store's 24. The duties drop their
/// read and view the record on the turn that adopts the step; behind that turn the log's certified end and the
/// volume's certain end both stand at 23. In the first row the capture mutex is free on the turn that adopts that
/// view, and the view's read of the tenure's record feeds the apply: the log's certified end stands at 24 on that
/// turn, with no write of the shard record behind the step's. Duties that leave the ends to the next view only
/// behind a lost try leave the log at 23 on that turn. In the second row the case holds the capture mutex across
/// the turn that adopts the view, so the owed try loses: behind that turn the volume's certain end stands at 24
/// and the log's certified end at 23, and on the next turn, with the mutex free, the log's certified end stands
/// at 24, with no write of the shard record behind the step's. Duties that raise the volume's certain end only
/// where the owed try takes the log leave it at 23 behind the held turn.
#[test]
fn a_certified_end_behind_a_step_whose_committed_write_answered_unknown_lands_from_the_next_view_s_read()
 {
    for held in [false, true] {
        answered_unknown(held);
    }
}

/// The history of the write that committed and answered unknown, held to its property, with the capture mutex
/// held across the turn that adopts the view where `held` is set.
fn answered_unknown(held: bool) {
    staged_over(warm_volume_certified(0), |mut stage| {
        let (store, armed, writes) = Planted::over(&stage.store);
        let mut duties = step_duties_on(&stage, store, None, 1 << 40);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let mut filling = None;
        let (mut turn, mut filled, mut rested) = (0_u32, false, false);
        let (mut stepped, mut viewing, mut viewed, mut freed) = (None, None, None, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                let session = owner.tenure().get();
                let idle = duties.lane.outstanding() == 0 && settled_end(storage).is_some();
                let due = filled && stepped.is_none() && idle && rested;
                rested = filled && idle;
                if due {
                    armed.set(Some((session, Plant::Unanswered)));
                    duties.step_at = 0;
                }
                let views = duties.views;
                let adopts = viewing.is_some() && viewed.is_none();
                let exit = match adopts && held {
                    true => storage
                        .with_suffix(|_| duties.turn(owner, now))
                        .expect("the capture mutex"),
                    false => duties.turn(owner, now),
                };
                if due && armed.get().is_none() {
                    let behind = Reading::of((&shared, &writes), storage, session);
                    stepped = Some((turn, behind));
                } else if let Some((at, _)) = stepped {
                    let reading = Reading::of((&shared, &writes), storage, session);
                    let certain = owner.certified_to();
                    if viewing.is_none() && duties.views != views {
                        viewing = Some((turn - at, owner.report().lane_lost, reading.log, certain));
                    } else if adopts {
                        viewed = Some((reading, certain));
                    } else if viewed.is_some() {
                        freed = Some((reading, certain));
                    }
                }
                if duties.open == Open::Opened && stepped.is_none() {
                    tick_fills(storage, now);
                    if !filled {
                        let published = fill(owner, storage, &mut filling, (11, &content(11, 11)));
                        filled = published == Some(Ok(()));
                    }
                }
                exit.or((freed.is_some() || turn > 4_000).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (_, behind) = stepped.expect("premise: a step wrote");
        assert_eq!(
            (behind.store, behind.log, behind.room),
            ((24, 31), (23, 31), 1),
            "premise: the store committed the certified end 24 and the log holds 23, with room for a record"
        );
        assert_eq!(
            viewing,
            Some((1, LostTries::default(), (23, 31), 23)),
            "premise: the turn that adopts the step, which lost no try, sends the view behind its store error, \
             and behind that turn the log's certified end and the volume's certain end both stand at 23"
        );
        let (landed, certain) = viewed.expect("the turn that adopts the view");
        let log = if held { (23, 31) } else { (24, 31) };
        assert_eq!(
            (certain, landed.log, landed.store),
            (24, log, (24, 31)),
            "held {held}: the turn that adopts the view raises the volume's certain end to the 24 its read \
             holds, whatever its owed try finds; with the mutex free the log's certified end stands at the \
             store's on that turn, and with the mutex held it stays at 23"
        );
        let (freed, certain) = freed.expect("the turn behind the one that adopts the view");
        assert_eq!(
            (certain, freed.log, freed.store),
            (24, (24, 31), (24, 31)),
            "held {held}: with the mutex free the log's certified end stands at the store's"
        );
        assert_eq!(
            [
                (landed.commits, landed.writes),
                (freed.commits, freed.writes)
            ],
            [(behind.commits, behind.writes); 2],
            "held {held}: no write of the shard record went out behind the step's, on the turn that adopts the \
             view and on the turn behind it"
        );
    });
}

/// A step that ends in a refusal behind a committed write returns no committed read. One FILL's record is durable
/// at 24 and the log's certified end stands at 23. The case commits the certified end 24 to the tenure's record,
/// as a step's certification does, and hands the duties the completion of that step: its apply of the certified
/// end lost its try, and the step returned `refusal`. Returns what the case read: the durable end, the store's
/// ends, the log's ends and room, the lane's count of write attempts and the volume's certain end behind that
/// completion; when the first view behind that completion went out; the store's ends, the log's ends, the
/// count of write attempts and the volume's certain end on the turn behind that view, which adopts it; and the
/// version of the read the duties held ahead of that completion and of the one they hold right behind its adoption.
fn refused_behind_a_lost_certification(
    refusal: WriteRefused,
) -> (AtCompletion, ViewSent, AtView, Kept) {
    use crate::failover::records::Ancestry;
    use crate::host::duties::tests::rewrite;
    use crate::host::lane::Done;
    let (mut behind, mut sent, mut viewed) = (None, None, None);
    let (mut deadline, mut due, mut kept) = (None, None, None);
    staged_over(warm_volume_certified(0), |mut stage| {
        let (store, _, writes) = Planted::over(&stage.store);
        let mut duties = step_duties_on(&stage, store, None, 1 << 40);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let mut filling = None;
        let (mut turn, mut filled, mut at) = (0_u32, false, None::<u32>);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                let session = owner.tenure().get();
                let idle = duties.lane.outstanding() == 0 && duties.set_here();
                let durable = settled_end(storage).filter(|_| filled && at.is_none() && idle);
                let views = duties.views;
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
                        stepped: Err(refusal),
                        due: None,
                        lost: LostTries {
                            certification: 1,
                            ..LostTries::default()
                        },
                        short: false,
                    };
                    (duties.writing, duties.stepping) = (true, true);
                    deadline = Some((duties.view_at, now));
                    let held = duties.read.as_ref().map(|read| read.version());
                    assert_eq!(duties.adopt(owner, stepped, now, &mut || now), None);
                    kept = Some((held, duties.read.as_ref().map(|read| read.version())));
                    let ends = stored(&shared, session).expect("the tenure's suffix");
                    let certain = owner.certified_to();
                    behind = Some((durable, ends, logged(storage), writes.get(), certain));
                    at = Some(turn);
                }
                let exit = duties.turn(owner, now);
                if let Some(at) = at {
                    if due.is_none() && deadline.is_some_and(|(deadline, _)| now >= deadline) {
                        due = Some(turn - at);
                    }
                    if sent.is_none() && duties.views != views {
                        sent = Some(turn - at);
                    } else if sent.is_some() && viewed.is_none() {
                        let ends = stored(&shared, session).expect("the tenure's suffix");
                        let (log, _) = logged(storage);
                        viewed = Some((ends, log, writes.get(), owner.certified_to()));
                    }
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
    });
    let (deadline, completed) = deadline.expect("premise: the step's completion");
    (
        behind.expect("premise: the step's completion"),
        ViewSent {
            at: sent.expect("a view behind the completion"),
            lead: deadline.saturating_sub(completed),
            due,
        },
        viewed.expect("the turn that adopts that view"),
        kept.expect("premise: the step's completion"),
    )
}

/// When the first view behind a step's completion went out. Each turn is counted from the one that took the
/// completion.
#[derive(Debug, Clone, Copy)]
struct ViewSent {
    /// The turn on which the view went out.
    at: u32,
    /// The microseconds from the completion's reading to the view deadline that the duties held ahead of the
    /// completion (`view_at`); 0 where that deadline had passed.
    lead: u64,
    /// The first turn whose reading stood at or past that deadline; `None` where the case ended ahead of one.
    due: Option<u32>,
}

/// The durable end, the store's ends, the log's ends and room, the lane's count of write attempts on the shard
/// record and the volume's certain end, behind a step's completion.
type AtCompletion = (u64, Ends, (Ends, u64), usize, u64);

/// The store's ends, the log's ends, the lane's count of write attempts on the shard record and the volume's
/// certain end, on the turn that adopts a view.
type AtView = (Ends, Ends, usize, u64);

/// The version of the read the duties hold ahead of a step's completion, and of the one they hold right behind its
/// adoption, each `None` where they hold none.
type Kept = (Option<Version>, Option<Version>);

/// Behind a step that lost the apply of its certified end and returned a refusal, the next view that the duties
/// take for their read supplies the end: on the turn that adopts it the log's certified end stands at 24, where no
/// step went out and the log shows no need, and the volume's certain end, under which retired slots return, stands
/// at 24 as well, as it does behind the adoption of a committed read. The first row hands in a store error of
/// unknown outcome, behind which the duties drop their read and send the view on the same turn. The second hands
/// in `Chain`, behind which the duties keep their read and the view goes out at its own deadline, turns later:
/// the case keeps the deadline that the duties held ahead of the completion and reads the view on the first turn
/// whose reading stands at or past it, so duties that ask for a view behind `Chain` send it ahead of that turn,
/// and duties that leave the ends to the next view behind a store error alone leave the log at 23 there. `Chain` is
/// what a step returns beside a lost certification where the reservation of the same sample is refused ahead of
/// its request, the certification goes out alone, and the reservation is refused again; by a reading of the step
/// and its reservation, which no case runs, no step of a deployed owner comes to that refusal.
#[test]
fn a_certified_end_behind_a_step_that_ended_in_a_store_error_lands_from_the_next_view_s_read() {
    let rows = [
        (WriteRefused::Store(StoreError::Unknown), true),
        (WriteRefused::Chain, false),
    ];
    let read = rows.map(|(refusal, _)| refused_behind_a_lost_certification(refusal));
    for ((refusal, at_once), (behind, sent, _, kept)) in rows.iter().zip(&read) {
        let (held, adopted) = *kept;
        assert!(
            held.is_some(),
            "{refusal:?}: premise: the duties hold a read ahead of the completion"
        );
        assert_eq!(
            adopted,
            held.filter(|_| !*at_once),
            "{refusal:?}: right behind the adoption of the completion the duties hold the read they held ahead \
             of it behind `Chain`, and none behind the store error"
        );
        let (durable, committed, (log, room), _, certain) = *behind;
        assert_eq!(
            (durable, committed, log, room, certain),
            (24, (24, 31), (23, 31), 1, 23),
            "{refusal:?}: premise: the store holds the certified end 24, the log holds 23 and its room takes a \
             record, and the volume's certain end stands at 23"
        );
        assert_eq!(
            sent.at == 0,
            *at_once,
            "{refusal:?}: premise: the view goes out on the turn of the completion behind a store error and \
             on a later turn behind another refusal: {sent:?}"
        );
    }
    let (_, chain, _, _) = read[1];
    assert!(
        chain.lead >= 2 * ROUND_US,
        "premise: ahead of the completion that returned `Chain` the view's deadline lay two rounds or more \
         behind it, so a view sent one turn behind the completion goes out ahead of its deadline: {chain:?}"
    );
    assert_eq!(
        Some(chain.at),
        chain.due,
        "behind `Chain` the view goes out at its own deadline, on the first turn whose reading stands at or \
         past the deadline that the duties held ahead of the completion: {chain:?}"
    );
    // For each row: the log's ends, the store's ends and the write attempts on the shard record since the
    // completion, on the turn that adopts the view.
    let landed = read
        .map(|((.., written, _), _, (ends, log, attempts, _), _)| (log, ends, attempts - written));
    assert_eq!(
        landed,
        [((24, 31), (24, 31), 0); 2],
        "on the turn that adopts the view behind the step, the log's certified end stands at the store's, and \
         no write of the shard record went out between the step and the landed end, behind the store error and \
         behind `Chain`"
    );
    let certain = read.map(|(_, _, (.., certain), _)| certain);
    assert_eq!(
        certain,
        [24, 24],
        "the turn that adopts the view raises the volume's certain end to the certified end the view's read \
         holds, behind the store error and behind `Chain`"
    );
}

/// An owed end over a log that never opened, on a storage attached under another pair. On the tenure's first turn,
/// ahead of its open, the case reads the block write the unused log packs under, sets the storage's attachment to
/// the other block write under a pair of another session, and owes the log the ends 24 and 31. The turn's try
/// takes the log and refuses it for the pair: the log's ends stand where they stood, its packer packs as it did,
/// the debt stands, and the try counts no lost try. Duties whose try enters by the entry that packs an unused log
/// under the storage's block write ahead of the closure leave the log packing under the foreign attachment's.
#[test]
fn an_owed_end_leaves_an_unopened_log_as_it_found_it_on_a_storage_attached_under_another_pair() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_on(&stage, stage.store.clone(), None, 1 << 40);
        let storage = stage.storage;
        let mut read = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let state = || {
                    let state = storage.with_suffix_attached(|log, attachment| {
                        (log.block_write(), log.tenure(), log.recorded(), attachment)
                    });
                    state.expect("the capture mutex is free")
                };
                let (own, write) = (storage.attached_pair(), storage.block_write());
                let (own, write) = own.zip(write).expect("the stage's attach");
                let (packed, ..) = state();
                let foreign = (own.0, own.1 + 1);
                storage
                    .set_block_write(packed.other())
                    .expect("a live pool");
                storage.set_attached_pair(foreign).expect("a live pool");
                let (before, lost) = (state(), storage.capture_lost());
                duties.owed_ends = Some((24, 31));
                let exit = duties.turn(owner, now);
                let lost = storage.capture_lost() - lost;
                read = Some((foreign, before, state(), duties.owed_ends, lost));
                storage.set_block_write(write).expect("a live pool");
                storage.set_attached_pair(own).expect("a live pool");
                exit.or(Some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (foreign, before, after, owed, lost) = read.expect("the tenure's first turn");
        let (packed, tenure, ends, attachment) = before;
        assert_eq!(
            (tenure, attachment),
            (None, Some((packed.other(), Some(foreign)))),
            "premise: the log never opened, and the storage's attachment holds the other block write under \
             another pair"
        );
        assert_eq!(
            (after.0, after.2, owed, lost),
            (packed, ends, Some((24, 31)), 0),
            "the try left the log's packer as it found it, moved no end of the log and kept the debt, and it \
             lost no try"
        );
    });
}

/// Bounds under which the open reserves to the log's capacity: a reservation of 21 blocks from the start 23 ends
/// at 44, the floor 22 plus the region's 22 blocks.
fn reaching() -> SuffixBounds {
    let mut bounds = wide();
    bounds.step = 21;
    bounds
}

/// How the log's capacity rises behind the continuation of [`continued_at_the_capacity`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rise {
    /// The case raises the capacity over the cut itself, as a step's sample over a settled floor does, and no step
    /// goes out: the owner thread's owed try is the first to take the log.
    ByHand,
    /// The case makes a step due. Its sample raises the capacity over the floor that the continuation's commit
    /// settled, so the lane is the first to take the log.
    ByStep,
}

/// What a case of [`continued_at_the_capacity`] read.
#[derive(Debug)]
struct Continued {
    /// The log's head, its durable prefix and whether it is idle, ahead of the pass.
    sealed: Option<(u64, u64, bool)>,
    /// For a case that runs a step over a read of the tenure's suffix behind the Publish that dropped it: the
    /// ends that read holds, the log's ends ahead of the step and behind it, the record's cut, whether the step
    /// returned that read, and the commits of the shard record across the step.
    stale: Option<(Ends, Ends, Ends, u64, bool, usize)>,
    /// Behind the turn that ran the continuation's step, ahead of its adoption: the record's cut, the reading, and
    /// the log's inheritance flag and capacity.
    committed: Option<(u64, Reading, Flagged)>,
    /// Behind the turn that adopts that step: the reading, the lane's counts of lost tries and the duties' debt.
    adopted: Option<(Reading, LostTries, Debt)>,
    /// Whether `Storage::admits_prepare` read the journal short for the room of one PUT ahead of the turn on
    /// which the capacity rises, behind the rise where the case raises it.
    asked: Option<bool>,
    /// Behind the turn on which the capacity rose: the reading, the capacity, whether the turn left a step under
    /// way, the duties' debt, and the reserved end a step would record for the log as that turn left it.
    risen: Option<(Reading, Flagged, bool, Debt, Option<u64>)>,
    /// Behind the turn behind that one: the reading and the duties' debt.
    paid: Option<(Reading, Debt)>,
}

/// A continuation whose reserved end alone stops short. The log opens at 23 under [`reaching`], so its reserved end
/// stands at its capacity, 44. Twenty-one FILLs, one record a block and each block written, move the head and the
/// durable prefix to 44; one step between them certifies the written blocks, and no step by need goes out. The
/// tenure's pass starts over that log: its cut is 44, the reserved end, and its Publish drops the tenure's suffix
/// from the record. The case then leaves a second slot in the duties' set, as an own write of unknown outcome
/// does, so the set settles no floor, and makes a step due. That step's sample leaves the capacity at 44, and the
/// step records the continuation from the cut with the reserved end one block above it, 45. Its apply lands: the
/// log's certified end stands at the cut, its reserved end stops at the capacity, and the lane counts no lost try.
/// The case reads the turn that ran the step, the turn that adopts it, the turn on which the capacity rises as
/// `rise` names, ahead of which one PUT asks for room, and the turn behind that one.
///
/// With `stale` set the case first builds a read of the tenure's suffix that the log lies below, and runs a step
/// over it behind the Publish that dropped that suffix. Ahead of the pass a step certifies the durable prefix 44
/// and loses its apply, the case holds the capture mutex across the turn that adopts it and then drops the duties'
/// debt, as duties that try once do, so the log's certified end stays at 33 under a read that holds 44. Behind the
/// Publish the case hands that read to a step of its own over the duties' set. From that step on, on every turn,
/// the case holds the log's ends to the ends the record holds for the tenure: its suffix's, or the cut where the
/// record holds no suffix of the tenure.
fn continued_at_the_capacity(rise: Rise, stale: bool) -> Continued {
    let mut read = Continued {
        sealed: None,
        stale: None,
        committed: None,
        adopted: None,
        asked: None,
        risen: None,
        paid: None,
    };
    let SuffixBounds { step, margin, .. } = reaching();
    staged_over(warm_volume_certified(0), |mut stage| {
        let (store, armed, writes) = Planted::over(&stage.store);
        let mut duties = step_duties_on(&stage, store, Some(policy_every(NEVER)), 1 << 40);
        duties.bounds = reaching();
        // Every step of this case is one of the period, which the case makes due itself.
        duties.period_only = true;
        let (storage, shared) = (stage.storage, stage.store.clone());
        let first = shard_record(&shared).checkpoint;
        let mut filling = None;
        let (mut turn, mut filled, mut certified, mut owed) = (0_u32, 0_u8, false, false);
        let (mut at, mut lost_at, mut kept) = (None::<u32>, None::<u32>, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                if duties.open != Open::Opened {
                    return duties.turn(owner, now);
                }
                let session = owner.tenure().get();
                let published = shard_record(&shared).checkpoint != first;
                let idle = duties.lane.outstanding() == 0 && duties.set_here();
                let settled = settled_end(storage);
                if !owed {
                    // One record a block: a FILL begins once the log is idle with every block written.
                    tick_fills(storage, now);
                    if filled < 21 && settled == Some(23 + u64::from(filled)) {
                        let key = 11 + filled;
                        let done = fill(owner, storage, &mut filling, (key, &content(key, key)));
                        filled += u8::from(done == Some(Ok(())));
                    }
                }
                // The allowance of 16 uncertified blocks ends at 39: one step certifies the ten written blocks.
                if filled == 10 && !certified && idle && settled == Some(33) {
                    duties.step_at = 0;
                    certified = true;
                }
                let full = filled == 21 && idle && settled == Some(44);
                if stale && full && lost_at.is_none() {
                    // The step that certifies 44 loses its apply.
                    armed.set(Some((session, Plant::Busy)));
                    duties.step_at = 0;
                    lost_at = Some(turn);
                } else if stale && lost_at == Some(turn - 1) {
                    // The turn that adopts it loses its owed try, and the case drops the debt.
                    let exit = storage
                        .with_suffix(|_| duties.turn(owner, now))
                        .expect("the capture mutex");
                    duties.owed_ends = None;
                    kept = duties.read.clone();
                    return exit;
                }
                // The pass, the continuation's step and the turns the case reads fit between two views.
                let clear = duties.viewing.is_none() && duties.view_at >= now + 23 * ROUND_US;
                if full && !owed && clear && (!stale || kept.is_some()) {
                    read.sealed = storage
                        .with_suffix(|log| (log.head(), log.durable(), log.idle()))
                        .ok();
                    duties.owe_publication();
                    owed = true;
                }
                let behind = at.map(|at| turn - at);
                if published && at.is_none() && idle && duties.read.is_some() {
                    if let Some(kept) = kept.take() {
                        // A step of the case's own over the read that holds the dropped suffix.
                        let own = owner.tenure().target();
                        let held = stored_in(kept.value(), session).expect("the tenure's suffix");
                        let (ahead, _) = logged(storage);
                        let mut client = Client::open(shared.clone(), MemLog::default()).unwrap();
                        let mut possible = duties.take_set();
                        let before = commits(&shared);
                        let version = kept.version();
                        let (stepped, _) = crate::storage::checkpoint::suffix_step(
                            &mut client,
                            &mut possible,
                            (kept, own),
                            storage,
                            duties.bounds,
                            &mut LostTries::default(),
                        );
                        duties.returned(possible);
                        let same = stepped.is_ok_and(|read| read.version() == version);
                        let cut = shard_record(&shared).cut;
                        let (log, _) = logged(storage);
                        read.stale = Some((held, ahead, log, cut, same, commits(&shared) - before));
                    }
                    let super::super::Set::Here(set) = &mut duties.possible else {
                        panic!("the set stands on the owner thread");
                    };
                    // A second slot that an own write of unknown outcome may have named.
                    let _ = set.submit(first.map(|named| named.slot));
                    duties.step_at = 0;
                    at = Some(turn);
                } else if behind == Some(2) {
                    match rise {
                        Rise::ByHand => {
                            let cut = shard_record(&shared).cut;
                            storage
                                .with_suffix(|log| log.covered(cut))
                                .expect("the capture mutex is free");
                        }
                        Rise::ByStep => duties.step_at = 0,
                    }
                    let short = Ok(Err(crate::storage::SuffixShort::Room));
                    read.asked = Some(storage.admits_prepare(1, 1) == short);
                }
                let exit = duties.turn(owner, now);
                SUFFIX_BUSY.set(0);
                if read.stale.is_some() {
                    // What the record holds for the tenure: its suffix's ends, or the cut where it holds none.
                    let cut = shard_record(&shared).cut;
                    let held = stored(&shared, session).unwrap_or((cut, cut));
                    let (log, _) = logged(storage);
                    assert!(
                        log.0 <= held.0 && log.1 <= held.1,
                        "turn {turn}: the log's ends {log:?} stand at or below what the record holds for the \
                         tenure, {held:?}"
                    );
                }
                if let Some(at) = at {
                    let reading = Reading::of((&shared, &writes), storage, session);
                    let debt = duties.owed_ends;
                    match turn - at {
                        0 => {
                            let cut = shard_record(&shared).cut;
                            read.committed = Some((cut, reading, flag_and_capacity(storage)));
                        }
                        1 => read.adopted = Some((reading, owner.report().lane_lost, debt)),
                        2 => {
                            let capacity = flag_and_capacity(storage);
                            let due = storage.with_suffix(|log| log.extension(step, margin));
                            let due = due.expect("the capture mutex is free");
                            read.risen = Some((reading, capacity, duties.stepping, debt, due));
                        }
                        _ => read.paid = Some((reading, debt)),
                    }
                }
                let ended = read.paid.is_some() || turn > 6_000;
                exit.or(ended.then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
    });
    read
}

/// Holds what a case of [`continued_at_the_capacity`] read to the property of a reserved end that stopped short:
/// the end stays owed behind the turn that adopts the continuation, and it stands in the log behind the turn on
/// which the capacity rises. `lost` is the lane's count of lost tries that the case's history holds. `ends`,
/// `written` and `due` are the rise's turn's: the ends the store and the log then hold, the writes of the shard
/// record that went out behind the continuation's, each a commit, and the reserved end that a step would record
/// for the log as that turn left it.
fn stays_owed_and_lands(
    read: &Continued,
    (rise, lost): (Rise, LostTries),
    (ends, written, due): (Ends, usize, Option<u64>),
) {
    assert_eq!(
        read.sealed,
        Some((44, 44, true)),
        "premise: twenty-one blocks are written and the head stands at the reserved end 44 with no open record"
    );
    let (cut, committed, capacity) = read.committed.expect("the turn that ran the step");
    assert_eq!(
        (
            cut,
            committed.store,
            committed.log,
            capacity.map(|(_, capacity)| capacity)
        ),
        (44, (44, 45), (44, 44), Some(44)),
        "premise: behind the continuation's commit, ahead of its adoption, the store holds the cut 44 and the \
         reserved end 45, and the log holds its certified end at the cut and its reserved end at the capacity 44"
    );
    let (adopted, counted, debt) = read.adopted.expect("the turn that adopts the step");
    assert_eq!(
        (counted, adopted.log, adopted.store),
        (lost, (44, 44), (44, 45)),
        "premise: the lane's counts hold the lost tries of the case's history and none of the continuation's \
         step, and on the turn that adopts it the log's reserved end stands at the capacity, below the store's"
    );
    assert_eq!(
        (debt, adopted.commits, adopted.writes),
        (Some((44, 45)), committed.commits, committed.writes),
        "the reserved end that stopped at the capacity stays owed behind the turn that adopts the step, and that \
         turn sends no write of the shard record"
    );
    let (risen, capacity, stepping, _, extension) =
        read.risen.expect("the turn on which the capacity rose");
    assert_eq!(
        (capacity.map(|(_, capacity)| capacity), stepping, read.asked),
        (Some(66), rise == Rise::ByStep, Some(true)),
        "premise: the capacity stands at 66 behind that turn, the settled floor 44 plus the region's 22 blocks, \
         a step is under way where the case sent one, and one PUT that asked ahead of that turn read the \
         journal short for room"
    );
    assert_eq!(
        (
            risen.log,
            risen.store,
            risen.commits - committed.commits,
            risen.writes - committed.writes
        ),
        (ends, ends, written, written),
        "on the first turn that can take it the log's reserved end stands at the store's, and no write of the \
         shard record repeats the continuation's reserved end"
    );
    assert_eq!(
        extension, due,
        "behind that turn a step is due for the PUT that asked ahead of it wherever the log's reserved end \
         lies within the margin of the head: the owed apply's extension clears the log's ask, and the margin \
         keeps the step due"
    );
    let (paid, debt) = read.paid.expect("the turn behind that one");
    assert_eq!(
        (debt, paid.log, paid.store, paid.commits, paid.writes),
        (None, ends, ends, risen.commits, risen.writes),
        "the debt is paid on the turn behind the rise at the latest, the ends stand, and that turn sends no \
         write of the shard record"
    );
}

/// The owner thread's owed try takes a reserved end that stopped at the capacity. The case raises the capacity
/// itself with no step under way, and one PUT then asks for room, which records its ask in the log. The try of
/// that turn raises the log's reserved end to the store's 45, with no write of the shard record behind the
/// continuation's, and a step stays due for that PUT: the head 44 lies within the margin of 45, and a step would
/// record the head plus 21, 65. In the product a step's sample alone raises the capacity, and that sample takes
/// the end as well, as the case below this one reads; this row holds the debt apart from that sample. A step
/// that marks its continuation's apply short only where the certified end stops below the cut reports this apply
/// as whole: the duties owe nothing, and the check of the debt fails.
#[test]
fn a_continuation_s_reserved_end_that_stopped_at_the_capacity_stays_owed_and_lands_once_the_capacity_rises()
 {
    let read = continued_at_the_capacity(Rise::ByHand, false);
    stays_owed_and_lands(
        &read,
        (Rise::ByHand, LostTries::default()),
        ((44, 45), 0, Some(65)),
    );
}

/// The sample of the next step takes a reserved end that stopped at the capacity. That sample raises the capacity
/// over the floor the continuation's commit settled, to 66, and the log takes the reserved end 45 that the step's
/// base read holds there, ahead of the question whether an extension is due. Under the raised capacity one is:
/// the step records the head plus 21, 65, by one write, which commits, and the log takes it, so no step is due
/// behind it. The owed try of the turn behind finds both owed ends standing and ends the debt.
#[test]
fn a_continuation_s_reserved_end_that_stopped_at_the_capacity_lands_at_the_sample_of_the_step_that_raises_it()
 {
    let read = continued_at_the_capacity(Rise::ByStep, false);
    stays_owed_and_lands(
        &read,
        (Rise::ByStep, LostTries::default()),
        ((44, 65), 1, None),
    );
}

/// A step over a read whose suffix a Publish dropped raises the log no further than that Publish's cut. The read
/// holds the certified end 44 and the reserved end 44 for the tenure's suffix, and the log's certified end stands
/// at 33, the debt for it dropped by the case. The tenure's Publish at the cut 44 dropped that suffix from the
/// record, since its reserved end lay at or below the cut. The step takes the read's ends into the log at its
/// sample: the log's certified end stands at 44, the cut, and its reserved end at 44. The step then finds nothing
/// due, sends no write and returns the read it was given. On that turn and on each turn behind it the log's ends
/// stand at or below what the record holds for the tenure, the cut and then the continuation's ends. The history
/// behind that step is the one of the reserved end that stopped at the capacity, and holds as it does there.
#[test]
fn a_step_over_a_read_whose_suffix_a_publish_dropped_raises_the_log_no_further_than_the_cut() {
    let read = continued_at_the_capacity(Rise::ByHand, true);
    assert_eq!(
        read.stale,
        Some(((44, 44), (33, 44), (44, 44), 44, true, 0)),
        "the read holds the ends 44 and 44 and the log 33 and 44 ahead of the step; behind it the log's ends \
         stand at 44 and 44 under the cut 44, the step returned the read it was given, and no commit of the \
         shard record went out"
    );
    let lost = LostTries {
        certification: 1,
        ..LostTries::default()
    };
    stays_owed_and_lands(&read, (Rise::ByHand, lost), ((44, 45), 0, Some(65)));
}

/// Which try takes the log first on the turn that adopts the view behind a write that committed with a lost reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum First {
    /// The owner thread's owed try: the capture mutex is free across the turn.
    Owner,
    /// The sample of the step that the turn sends: the turn's first try at the suffix entry, the owed one, finds
    /// the mutex held, and every try behind it finds the mutex free.
    Lane,
}

/// What a case of [`stepped_behind_the_view_of_a_committed_write`] read.
#[derive(Debug)]
struct Viewed {
    /// The reading behind the step whose write committed and answered unknown.
    lost: Reading,
    /// The log's durable prefix ahead of the turn that adopts the view.
    durable: Option<u64>,
    /// Across the turn that adopts the view: the rise of the pool's count of lost tries, and behind it whether the
    /// turn left a step under way, the duties' debt and the volume's certain end.
    turned: (usize, bool, Option<Ends>, u64),
    /// The reading behind the turn that adopts the view, on which the step behind it ran.
    viewed: Reading,
    /// The reading behind the next turn, which adopts that step, and the duties' debt there.
    adopted: (Reading, Option<Ends>),
}

/// The step behind the view of a write that committed with a lost reply. One FILL's record is durable at 24 and the
/// log's certified end stands at 23, with the head outside the margin of the reserved end 31, so a step certifies
/// the durable prefix alone. The store commits that write and the lane reads its outcome as unknown, so the step
/// ends in a store error ahead of its apply and the log holds 23 under the store's 24. The duties view the record,
/// and the case makes the step of the period due on the turn that adopts that view, whose read holds 24: that
/// turn takes the view for the duties' read and sends a step over it. Under [`First::Lane`] the turn's owed try
/// finds the capture mutex held and the step's sample finds it free. With `second` set the case holds the view's
/// completion back until a second FILL's record is durable at 25, so the step behind the view has an end to
/// write that its read does not hold.
fn stepped_behind_the_view_of_a_committed_write(first: First, second: bool) -> Viewed {
    let mut read = None;
    staged_over(warm_volume_certified(0), |mut stage| {
        let (store, armed, writes) = Planted::over(&stage.store);
        let mut duties = step_duties_on(&stage, store, None, 1 << 40);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let mut filling = None;
        let (mut turn, mut filled, mut rested) = (0_u32, 0_u8, false);
        let (mut stepped, mut sent, mut released) = (None, false, false);
        let (mut turned, mut viewed) = (None, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                let session = owner.tenure().get();
                let idle = duties.lane.outstanding() == 0 && settled_end(storage).is_some();
                let due = filled == 1 && stepped.is_none() && idle && rested;
                rested = filled == 1 && idle;
                if due {
                    armed.set(Some((session, Plant::Unanswered)));
                    duties.step_at = 0;
                }
                if duties.open == Open::Opened && (stepped.is_none() || (second && !released)) {
                    tick_fills(storage, now);
                    let wanted = if stepped.is_some() { 2 } else { 1 };
                    if filled < wanted {
                        let key = 11 + filled;
                        let done = fill(owner, storage, &mut filling, (key, &content(key, key)));
                        filled += u8::from(done == Some(Ok(())));
                    }
                }
                // The view's completion lands once the second record is durable, where the case asks for one.
                let ready = !second || settled_end(storage) == Some(25);
                if sent && !released && ready {
                    duties.inline_lane().release_all();
                    released = true;
                    // The turn that adopts the view: the step's period has passed.
                    duties.step_at = 0;
                    let durable = storage.with_suffix(|log| log.durable()).ok();
                    let lost = storage.capture_lost();
                    if first == First::Lane {
                        SUFFIX_BUSY.set(1);
                    }
                    let exit = duties.turn(owner, now);
                    SUFFIX_BUSY.set(0);
                    let lost = storage.capture_lost() - lost;
                    let certain = owner.certified_to();
                    turned = Some((durable, (lost, duties.stepping, duties.owed_ends, certain)));
                    viewed = Some(Reading::of((&shared, &writes), storage, session));
                    return exit;
                }
                let views = duties.views;
                if stepped.is_some() && !sent {
                    duties.inline_lane().hold();
                }
                let exit = duties.turn(owner, now);
                if due && armed.get().is_none() {
                    stepped = Some(Reading::of((&shared, &writes), storage, session));
                } else if stepped.is_some() && !sent {
                    sent = duties.views != views;
                } else if let Some(viewed) = viewed.filter(|_| released) {
                    let (durable, turned) = turned.expect("the turn that adopts the view");
                    read = Some(Viewed {
                        lost: stepped.expect("the step behind the FILL"),
                        durable,
                        turned,
                        viewed,
                        adopted: (
                            Reading::of((&shared, &writes), storage, session),
                            duties.owed_ends,
                        ),
                    });
                }
                exit.or((read.is_some() || turn > 4_000).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
    });
    let read = read.expect("the turn that adopts the step behind the view");
    assert_eq!(
        (read.lost.store, read.lost.log, read.lost.room),
        ((24, 31), (23, 31), 1),
        "premise: the store committed the certified end 24 and the log holds 23, with room for a record"
    );
    let (lost, stepping, _, certain) = read.turned;
    assert_eq!(
        (lost, stepping, certain),
        (usize::from(first == First::Lane), true, 24),
        "premise: the turn that adopts the view loses its owed try where the case holds the mutex at it and no \
         other try, sends a step over the view's read, and raises the volume's certain end to the 24 that read \
         holds"
    );
    read
}

/// Behind a view whose read holds the end, no write of the shard record repeats it, whichever try takes the log
/// first. The history is the one of the write that committed and answered unknown, with the step's period passed
/// on the turn that adopts the view. In the first row the owner thread's owed try raises the log to 24 ahead of
/// the step. In the second that try finds the capture mutex held, and the step's sample, with the mutex free,
/// finds the log at 23 under a base read that holds 24: the log takes the end there and the step writes nothing.
/// In both rows the log's certified end stands at the store's behind that turn, and the store's count of commits
/// and the lane's count of write attempts stand as the lost reply left them. A step that asks whether a
/// certification is due of the log's own end alone writes the record again in the second row, with the end its
/// base read already holds.
#[test]
fn a_step_behind_a_view_whose_read_holds_the_certified_end_writes_nothing_whichever_try_takes_the_log_first()
 {
    for first in [First::Owner, First::Lane] {
        let read = stepped_behind_the_view_of_a_committed_write(first, false);
        let (_, _, debt, _) = read.turned;
        assert_eq!(
            (read.durable, debt.is_some()),
            (Some(24), first == First::Lane),
            "{first:?}: premise: the durable prefix stands at 24, and the certified end is still owed behind the \
             turn only where its try lost"
        );
        assert_eq!(
            (read.viewed.log, read.viewed.store),
            ((24, 31), (24, 31)),
            "{first:?}: behind the turn that adopts the view and sends the step, the log's certified end stands \
             at the store's"
        );
        let (adopted, debt) = read.adopted;
        assert_eq!(
            [
                (read.viewed.commits, read.viewed.writes),
                (adopted.commits, adopted.writes)
            ],
            [(read.lost.commits, read.lost.writes); 2],
            "{first:?}: no write of the shard record went out behind the one whose reply was lost: the store's \
             count of commits and the lane's count of write attempts stand as that step left them"
        );
        assert_eq!(
            (debt, adopted.log, adopted.store),
            (None, (24, 31), (24, 31)),
            "{first:?}: the debt is paid on the turn that adopts the step, and the ends stand"
        );
    }
}

/// A write that is due for an end its base read does not hold goes out as before. The history is the one above with
/// a second record durable at 25 ahead of the turn that adopts the view, whose owed try finds the capture mutex
/// held: the step's sample takes 24 from its base read and then finds the durable prefix 25 above it, so the step
/// certifies 25 by one write, which commits, and the log takes it.
#[test]
fn a_step_behind_a_view_writes_once_for_a_certified_end_that_the_view_s_read_does_not_hold() {
    let read = stepped_behind_the_view_of_a_committed_write(First::Lane, true);
    assert_eq!(
        read.durable,
        Some(25),
        "premise: a second record is durable ahead of the turn that adopts the view"
    );
    assert_eq!(
        (
            read.viewed.log,
            read.viewed.store,
            read.viewed.commits - read.lost.commits,
            read.viewed.writes - read.lost.writes
        ),
        ((25, 31), (25, 31), 1, 1),
        "the step behind the view certifies the durable prefix 25 by one write of the shard record, which \
         commits, and the log's certified end stands at it"
    );
    let (adopted, debt) = read.adopted;
    assert_eq!(
        (debt, adopted.log, adopted.store, adopted.writes),
        (None, (25, 31), (25, 31), read.viewed.writes),
        "the turn that adopts that step pays the debt and sends no further write"
    );
}

/// A step by need behind lost applies, where the owed tries lose as well. FILLs move the head into the margin of
/// the reserved end while the case holds every step by need, and the case lets the step go once the log is idle
/// with every block written, so no block becomes durable behind that step's sample. Its one write raises the
/// certified and the reserved end, and the plant takes the capture mutex at the commit: the store holds the raised
/// ends and the log the ends the step's sample read, with the head within the margin, so the log shows a need. On
/// the turn that adopts that
/// step, which sends no step by need, and on the turn behind it, the owed try, each turn's first at the suffix
/// entry, finds the capture mutex held, and every try behind it finds the mutex free. The second of those turns
/// sends a step by need, whose base read is the lost step's committed read. Its sample takes both ends from that
/// read and finds nothing due, so the step writes nothing: the log's ends stand at the store's behind that turn,
/// with the store's count of commits and the lane's count of write attempts as the lost step left them. A step
/// that asks what is due of the log's own ends alone finds the certification and the extension due again and
/// writes the record a second time with the ends its base read holds.
#[test]
fn a_step_by_need_behind_lost_applies_writes_no_end_again_where_the_owed_tries_lose_as_well() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let (store, armed, writes) = Planted::over(&stage.store);
        let mut duties = step_duties_on(&stage, store, None, 1 << 40);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let mut churn = Churn::new();
        let (mut turn, mut at) = (0_u32, None::<u32>);
        let (mut behind, mut adopted, mut sent, mut next) = (None, None, None, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                let session = owner.tenure().get();
                let opened = duties.open == Open::Opened;
                let filled = churn.published >= 3;
                let arm = opened && at.is_none() && filled && settled_end(storage).is_some();
                if opened && at.is_none() {
                    duties.need_at = if arm { 0 } else { u64::MAX };
                }
                if arm {
                    armed.set(Some((session, Plant::Busy)));
                }
                let since = at.map(|at| turn - at);
                let (lost, due) = (storage.capture_lost(), duties.step_at);
                if matches!(since, Some(1 | 2)) {
                    SUFFIX_BUSY.set(1);
                }
                let exit = duties.turn(owner, now);
                SUFFIX_BUSY.set(0);
                let lost = storage.capture_lost() - lost;
                let stepped = duties.stepping && duties.step_at != due;
                if arm && armed.get().is_none() {
                    at = Some(turn);
                    behind = Some(Reading::of((&shared, &writes), storage, session));
                }
                match since {
                    Some(1) => adopted = Some((lost, stepped, owner.report().lane_lost)),
                    Some(2) => {
                        let reading = Reading::of((&shared, &writes), storage, session);
                        sent = Some((reading, lost, stepped));
                    }
                    Some(3) => {
                        let reading = Reading::of((&shared, &writes), storage, session);
                        next = Some((reading, duties.owed_ends));
                    }
                    _ => {}
                }
                if at.is_none() && opened {
                    match filled {
                        false => churn.step(owner, storage, now),
                        true => tick_fills(storage, now),
                    }
                }
                exit.or((next.is_some() || turn > 4_000).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let behind = behind.expect("premise: a step wrote");
        let both = LostTries {
            certification: 1,
            extension: 1,
            ..LostTries::default()
        };
        assert!(
            behind.log.0 < behind.store.0 && behind.log.1 < behind.store.1,
            "premise: behind the lost applies both of the log's ends stand below the store's: {behind:?}"
        );
        assert_eq!(
            adopted,
            Some((1, false, both)),
            "premise: the step lost both applies of its one write, and the turn that adopts it loses its owed \
             try and no other and sends no step"
        );
        let (sent, lost, stepped) = sent.expect("the turn behind the adopting one");
        assert_eq!(
            (lost, stepped),
            (1, true),
            "premise: the turn behind the adopting one loses its owed try and no other, and sends a step"
        );
        assert_eq!(
            (sent.log, sent.store, sent.commits, sent.writes),
            (behind.store, behind.store, behind.commits, behind.writes),
            "behind the turn that sent the step by need the log's ends stand at the store's, and no write of the \
             shard record went out behind the lost step's"
        );
        let (next, debt) = next.expect("the turn that adopts the step by need");
        assert_eq!(
            (debt, next.log, next.store, next.commits, next.writes),
            (
                None,
                behind.store,
                behind.store,
                behind.commits,
                behind.writes
            ),
            "the turn that adopts the step by need pays the debt, and the ends and the counts stand"
        );
    });
}
