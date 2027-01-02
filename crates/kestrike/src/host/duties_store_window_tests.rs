use std::cell::Cell;
use std::rc::Rc;

use super::super::capture_tests::{policy_every, shard_record};
use super::super::cover_tests::{entry, hold, key_on, pages};
use super::super::step_tests::{
    NEVER, STEP_US, fill, plan_reserve_in_small, step_duties_on, tick_fills,
};
use super::super::tests::Filling;
use super::{leaked, linked};
use crate::failover::records::{Namespace, Reach};
use crate::failover::report::VolumeEntry;
use crate::failover::report::alarm_tests::{entry_rows, fired_on_entries, timed_fired_on_entries};
use crate::failover::serving::State;
use crate::host::duties::Open;
use crate::host::serve::loop_tests::staged_over;
use crate::host::serve::tests::{content, warm_volume_certified};
use crate::host::{Exit, Rerun};
use crate::net::{Outcome as Fetched, SessionState};
use crate::storage::store::dynamo::{Dynamo, Fault};
use crate::storage::store::sim::{Faulting, Shared};
use crate::storage::store::{Item, Key, Outcome, Store, Unavailable, Write};
use crate::storage::warm_sim::object_key;
use crate::storage::{FillPublishError, InvalidateError, SuffixShort, WorkBudget};

/// `Answers` selects the store behavior for a tenure's requests during the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answers {
    /// Every request reaches the store.
    Sound,
    /// Each read reaches the store. Each write returns the service's `AccessDeniedException`.
    Denied,
    /// Each read reaches the store. Each write fails in transport and leaves the store unchanged.
    Unknown,
    /// Each read returns the service's `AccessDeniedException`. Each write reaches the store.
    Unread,
}

#[derive(Clone)]
struct Switched {
    store: Shared,
    answers: Rc<Cell<Answers>>,
}

/// Denied requests use [`Dynamo`]'s production mapping for `AccessDeniedException`.
fn denied() -> Dynamo<Faulting> {
    Dynamo(Faulting(Fault::Error("AccessDeniedException".to_owned())))
}

impl Store for Switched {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        match self.answers.get() {
            Answers::Unread => denied().read(key),
            Answers::Sound | Answers::Denied | Answers::Unknown => self.store.read(key),
        }
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        match self.answers.get() {
            Answers::Denied => denied().write(key, write),
            Answers::Unknown => Dynamo(Faulting(Fault::Transport)).write(key, write),
            Answers::Sound | Answers::Unread => self.store.write(key, write),
        }
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Stretch {
    gets_whole: u64,
    gets_other: u64,
    fills_acknowledged: u32,
    fills_without_room: u32,
    fills_refused: Vec<FillPublishError>,
    invalidates_refused: Vec<InvalidateError>,
}

struct Through {
    exit: Exit,
    entries: Vec<VolumeEntry>,
    /// The index in `entries` of the first entry sealed inside the window.
    opened_at: usize,
    acknowledged: usize,
    ahead: Stretch,
    inside: Stretch,
}

const WARM_GET: u8 = 1;
const WARM_LIVE: u8 = 3;
const TURNS_A_MUTATION: u64 = 100;
const FILLS_AHEAD: u32 = 4;

fn rows_fired(entries: &[VolumeEntry]) -> Vec<(String, usize)> {
    let (counted, timed) = entry_rows();
    let counted = counted.into_iter().map(|id| {
        let fired = fired_on_entries(&id, entries);
        (id, fired)
    });
    let timed = timed.into_iter().map(|(id, _)| {
        let fired = timed_fired_on_entries(&id, entries);
        (id, fired)
    });
    counted
        .chain(timed)
        .filter(|(_, fired)| *fired != 0)
        .collect()
}

fn through(answers: Answers, window: usize) -> Through {
    through_holding(answers, window, false)
}

fn through_holding(answers: Answers, window: usize, holds: bool) -> Through {
    staged_over(warm_volume_certified(1), |mut stage| {
        let link = leaked();
        let switch = Rc::new(Cell::new(Answers::Sound));
        let store = Switched {
            store: stage.store.clone(),
            answers: Rc::clone(&switch),
        };
        let policy = Some(policy_every(NEVER));
        let mut duties = step_duties_on(&stage, store, policy, STEP_US).linked(linked(link));
        let storage = stage.storage;
        let gets = Cell::new((0_u64, 0_u64));
        let mut pending = None;
        let mut entries = Vec::new();
        let (mut opened_at, mut ahead, mut counts) = (None, Stretch::default(), Stretch::default());
        let (mut turn, mut due, mut key) = (0_u64, 0_u32, 11_u8);
        let mut acknowledged = 0;
        let mut filling: Filling<'_> = None;
        let (served, _) = stage.serve_until(
            |rounds, _, _| {
                let (mut whole, mut other) = gets.get();
                let active = rounds.client.borrow().state() == SessionState::Active;
                if active
                    && pending.is_none()
                    && let Ok(id) = rounds.try_get(WARM_GET)
                {
                    pending = Some((id, Vec::new()));
                }
                if let Some((id, bytes)) = pending.as_mut()
                    && let Some(outcome) = rounds.fetched(*id, bytes)
                {
                    whole += u64::from(outcome == Fetched::Complete);
                    other += u64::from(outcome != Fetched::Complete);
                    pending = None;
                }
                gets.set((whole, other));
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                acknowledged += duties.acknowledged().len();
                tick_fills(storage, now);
                if let Some(status) = link.status.take() {
                    entries.extend(status.entry);
                }
                if exit.is_some() {
                    return exit;
                }
                if !matches!(duties.open(), Open::Opened | Open::Stopped) {
                    return None;
                }
                if opened_at.is_none() && counts.fills_acknowledged >= FILLS_AHEAD {
                    switch.set(answers);
                    opened_at = Some(entries.len());
                    if holds {
                        let page = pages(owner);
                        hold(owner, entry(key_on(0, page, 0)));
                    }
                    (counts.gets_whole, counts.gets_other) = gets.replace((0, 0));
                    ahead = std::mem::take(&mut counts);
                }
                if opened_at.is_some_and(|at| entries.len() >= at + window) {
                    return Some(Exit::Stopped);
                }
                due += u32::from(turn.is_multiple_of(TURNS_A_MUTATION));
                turn += 1;
                if due == 0 && filling.is_none() {
                    return None;
                }
                match fill(owner, storage, &mut filling, (key, &content(key, key))) {
                    None if filling.is_some() => return None,
                    None => counts.fills_without_room += u32::from(storage.awaits_certified()),
                    Some(published) => {
                        due -= 1;
                        let removed = match published {
                            Ok(()) => {
                                counts.fills_acknowledged += 1;
                                key
                            }
                            Err(refused) => {
                                counts.fills_refused.push(refused);
                                WARM_LIVE
                            }
                        };
                        let mut budget = WorkBudget::new(1 << 20);
                        if let Err(refused) = owner.invalidate(&object_key(removed), 4, &mut budget)
                        {
                            counts.invalidates_refused.push(refused);
                        }
                    }
                }
                key = if key == 60 { 11 } else { key + 1 };
                None
            },
        );
        (counts.gets_whole, counts.gets_other) = gets.get();
        assert_eq!(shard_record(&stage.store).reach, Reach::Shared);
        Through {
            exit: served.exit,
            entries,
            opened_at: opened_at.expect("the window opened"),
            acknowledged,
            ahead,
            inside: counts,
        }
    })
}

const WINDOW: usize = 40;

fn store_gains(ran: &Through) -> [u64; 3] {
    let (open, last) = (&ran.entries[ran.opened_at - 1], ran.entries.last().unwrap());
    let gain = |count: fn(&VolumeEntry) -> Option<u64>| count(last).unwrap() - count(open).unwrap();
    [
        gain(|entry| entry.store.unknown),
        gain(|entry| entry.store.unavailable),
        gain(|entry| entry.store.refused),
    ]
}

fn serves_through_the_window(ran: &Through) {
    assert_eq!(ran.exit, Exit::Stopped, "the fixture stops the tenure");
    assert_eq!(ran.entries.len(), ran.opened_at + WINDOW);
    assert_eq!(ran.ahead.fills_acknowledged, FILLS_AHEAD, "{:?}", ran.ahead);
    for entry in &ran.entries[ran.opened_at..] {
        assert_eq!(
            (entry.serving, entry.refusal, entry.withheld),
            (Some(State::Serving), None, false),
            "{entry:?}"
        );
    }
    let gets = (ran.inside.gets_whole, ran.inside.gets_other);
    assert!(gets.0 >= WINDOW as u64 && gets.1 == 0, "{gets:?}");
}

fn refuses_mutations(ran: &Through) -> usize {
    let inside = &ran.inside;
    assert!(
        !inside.fills_refused.is_empty()
            && (inside.fills_refused.iter())
                .all(|refused| *refused == FillPublishError::History(SuffixShort::Room)),
        "{inside:?}"
    );
    assert!(
        !inside.invalidates_refused.is_empty()
            && (inside.invalidates_refused.iter())
                .all(|refused| *refused == InvalidateError::History),
        "{inside:?}"
    );
    inside.fills_refused.len() + inside.invalidates_refused.len()
}

#[test]
fn a_row_fires_while_an_owner_refuses_mutations_behind_refused_store_writes() {
    let _reserve = plan_reserve_in_small();
    let ran = through(Answers::Denied, WINDOW);
    serves_through_the_window(&ran);
    let refused = refuses_mutations(&ran);
    assert_eq!(
        store_gains(&ran),
        [0, 0, WINDOW as u64 + 1],
        "one step a period, and one at once behind the first refusal"
    );
    assert_eq!(
        rows_fired(&ran.entries),
        [("store-refused-rate".to_owned(), 1)],
        "{refused} mutations refused"
    );
}

#[test]
fn control_a_row_fires_while_an_owner_refuses_mutations_behind_unknown_store_writes() {
    let _reserve = plan_reserve_in_small();
    let ran = through(Answers::Unknown, WINDOW);
    serves_through_the_window(&ran);
    let refused = refuses_mutations(&ran);
    assert_eq!(
        store_gains(&ran),
        [WINDOW as u64 + 1, 0, 0],
        "one step a period, and one at once behind the first unknown outcome"
    );
    assert_eq!(
        rows_fired(&ran.entries),
        [("store-unknown-rate".to_owned(), 1)],
        "{refused} mutations refused"
    );
}

fn first_row(ran: &Through) -> Option<usize> {
    (1..=ran.entries.len() - ran.opened_at)
        .find(|sealed| !rows_fired(&ran.entries[..ran.opened_at + sealed]).is_empty())
}

#[test]
fn a_row_fires_while_an_owner_refuses_fills_for_room_behind_store_writes_that_do_not_commit() {
    for (answers, row) in [
        (Answers::Denied, "store-refused-rate"),
        (Answers::Unknown, "store-unknown-rate"),
    ] {
        let ran = through(answers, WINDOW);
        serves_through_the_window(&ran);
        let inside = &ran.inside;
        assert_eq!(
            inside.fills_acknowledged, 4,
            "the pool holds five removed units above the certified end: the one of the last FILL ahead of the \
             window and one of each FILL inside it. A pool that takes a unit back behind the flush alone \
             acknowledges FILLs up to the log's bound: {inside:?}"
        );
        assert!(inside.fills_without_room > 0, "{inside:?}");
        assert!(
            inside.fills_refused.is_empty() && inside.invalidates_refused.is_empty(),
            "the pool refuses ahead of the log: {inside:?}"
        );
        assert_eq!(rows_fired(&ran.entries), [(row.to_owned(), 1)]);
        let roomy = {
            let _reserve = plan_reserve_in_small();
            through(answers, WINDOW)
        };
        assert_eq!(
            (first_row(&ran), first_row(&roomy)),
            (Some(2), Some(2)),
            "{row} counts three store writes: the first period's step, the one at once behind it and the second \
             period's, whether the pool or the log refuses the FILLs"
        );
    }
}

#[test]
fn control_no_row_fires_over_a_window_in_which_the_store_answers() {
    let ran = through(Answers::Sound, WINDOW);
    serves_through_the_window(&ran);
    let inside = &ran.inside;
    let refused = inside.fills_refused.len() + inside.invalidates_refused.len();
    assert!(inside.fills_acknowledged > 0 && refused == 0, "{inside:?}");
    assert_eq!(store_gains(&ran), [0, 0, 0]);
    assert_eq!(rows_fired(&ran.entries), []);
}

#[test]
fn a_row_fires_while_an_owner_s_store_reads_fail_and_its_writes_commit() {
    let sound = through(Answers::Sound, WINDOW);
    let ran = through(Answers::Unread, WINDOW);
    serves_through_the_window(&ran);
    assert_eq!(
        ran.inside, sound.inside,
        "the tenure's service is the sound one's"
    );
    let [unknown, unavailable, refused] = store_gains(&ran);
    assert_eq!((unknown, refused), (0, 0));
    assert!(unavailable >= WINDOW as u64, "{unavailable} failed reads");
    assert_eq!(
        rows_fired(&ran.entries),
        [("store-unavailable-rate".to_owned(), 1)],
        "{unavailable} failed reads"
    );
}

#[test]
fn an_owner_whose_store_reads_fail_past_its_journal_s_room_refuses_changes_and_serves_its_hits() {
    crate::host::serve::tests::inline(|| {
        const PAST_THE_JOURNAL: usize = 4 * WINDOW;
        let serves = |answers| {
            let ran = through(answers, PAST_THE_JOURNAL);
            assert_eq!(ran.exit, Exit::Stopped, "the fixture stops the tenure");
            assert!(
                (ran.entries[ran.opened_at..].iter())
                    .all(|entry| entry.serving == Some(State::Serving) && !entry.withheld),
                "the tenure serves, and no peer withholds its hits"
            );
            let gets = (ran.inside.gets_whole, ran.inside.gets_other);
            assert!(gets.0 >= PAST_THE_JOURNAL as u64 && gets.1 == 0, "{gets:?}");
            ran
        };
        let sound = serves(Answers::Sound).inside;
        assert_eq!(
            (
                sound.fills_refused.as_slice(),
                sound.invalidates_refused.as_slice()
            ),
            (&[][..], &[][..]),
            "premise: over readable records the publications keep the journal's room"
        );
        let ran = serves(Answers::Unread);
        refuses_mutations(&ran);
        assert!(
            ran.inside.fills_acknowledged < sound.fills_acknowledged,
            "{:?}",
            ran.inside
        );
        assert_eq!(
            rows_fired(&ran.entries),
            [
                ("publication-stuck".to_owned(), 1),
                ("store-unavailable-rate".to_owned(), 1)
            ],
            "no pass publishes over a record that no view read"
        );
    });
}

#[test]
fn a_denied_owner_s_held_invalidate_ends_its_tenure_with_no_row_fired() {
    let ran = through_holding(Answers::Denied, WINDOW, true);
    assert_eq!(ran.exit, Exit::Rerun(Rerun::Withdrawn));
    assert_eq!(
        ran.acknowledged, 0,
        "the denied page write acknowledges nothing"
    );
    assert_eq!(
        ran.entries.len(),
        ran.opened_at + 1,
        "the tenure's last status"
    );
    assert_eq!(store_gains(&ran), [0, 0, 1], "the denied page write");
    assert_eq!(rows_fired(&ran.entries), []);
}

#[test]
fn control_a_held_invalidate_that_commits_leaves_the_owner_serving_with_no_row_fired() {
    let ran = through_holding(Answers::Sound, WINDOW, true);
    serves_through_the_window(&ran);
    assert_eq!(
        ran.acknowledged, 1,
        "the page write acknowledges the held INVALIDATE"
    );
    assert_eq!(store_gains(&ran), [0, 0, 0]);
    assert_eq!(rows_fired(&ran.entries), []);
}
