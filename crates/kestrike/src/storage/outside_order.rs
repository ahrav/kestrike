//! Eviction orders for the probe cases, chosen by [`ORDER`] on the calling thread. `0` runs the SIEVE walk. `1` is the clock order: a visited member has its bit cleared and moves to the head. `2` is insertion order: the visited bit plays no part. `3` splits the list at the hand: the members from the hand to the head are on probation, the older members are the main part, and the tail is evicted by the clock rule while the probation part holds less than [`SHARE`] of the members.

use std::cell::{Cell, RefCell};

use super::evict::{EvictReport, Kept, Retained, Victim, retention};
use super::os::Platform;
use super::owner::{Pool, Storage};
use super::policy::{Domain, POLICY_NONE, PolicySlot};
use super::slot::Record;
use super::tables::Tables;
use super::word::{self, VISITED};

thread_local! {
    pub(crate) static ORDER: Cell<u8> = const { Cell::new(0) };
    /// The probation part's share of the members, in hundredths, at which order `3` evicts from it.
    pub(crate) static SHARE: Cell<u64> = const { Cell::new(20) };
    pub(crate) static COUNTS: Cell<Counts> = const { Cell::new(Counts::ZERO) };
    static STATE: RefCell<State> = const { RefCell::new(State::EMPTY) };
}

/// What the orders did on this thread since the last [`take`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Counts {
    /// Members moved to another place of the list.
    pub moves: u64,
    /// Probation members the hand kept for their visited bit.
    pub promoted: u64,
    /// Victims chosen at the hand under order `3`.
    pub small: u64,
    /// Victims chosen at the tail under order `3`.
    pub main: u64,
    /// Victims the retired allowance refused.
    pub refused: u64,
}

impl Counts {
    const ZERO: Self = Self {
        moves: 0,
        promoted: 0,
        small: 0,
        main: 0,
        refused: 0,
    };
}

/// Order `3`'s probation flags by slot, their count, and the last victim with whether the hand named it.
struct State {
    fresh: Vec<bool>,
    count: u64,
    last: Option<(u32, bool)>,
}

impl State {
    const EMPTY: Self = Self {
        fresh: Vec::new(),
        count: 0,
        last: None,
    };

    fn enter(&mut self, slot: usize) {
        if self.fresh.len() <= slot {
            self.fresh.resize(slot + 1, false);
        }
        if !std::mem::replace(&mut self.fresh[slot], true) {
            self.count += 1;
        }
    }

    fn leave(&mut self, slot: usize) {
        if let Some(flag) = self.fresh.get_mut(slot)
            && std::mem::replace(flag, false)
        {
            self.count -= 1;
        }
    }
}

/// Sets the calling thread's order and probation share and clears its state and counts.
pub(crate) fn set(order: u8, share: u64) {
    ORDER.set(order);
    SHARE.set(share);
    COUNTS.set(Counts::ZERO);
    STATE.with_borrow_mut(|state| *state = State::EMPTY);
}

pub(crate) fn take() -> Counts {
    COUNTS.replace(Counts::ZERO)
}

fn count(add: impl FnOnce(&mut Counts)) {
    let mut counts = COUNTS.get();
    add(&mut counts);
    COUNTS.set(counts);
}

/// `slot` linked at the head: under order `3` it enters probation, and the hand names it when the probation part was empty.
pub(super) fn linked(slot: usize, domain: &mut Domain) {
    super::outside_place::linked(slot);
    if ORDER.get() != 3 {
        return;
    }
    STATE.with_borrow_mut(|state| state.enter(slot));
    if domain.hand == POLICY_NONE {
        domain.hand = slot as u32;
    }
}

pub(super) fn unlinked(slot: usize) {
    super::outside_place::unlinked(slot);
    if ORDER.get() == 3 {
        STATE.with_borrow_mut(|state| state.leave(slot));
    }
}

/// The retired allowance refused victim `slot`. Returns whether the hand already stands where the next selection needs it; otherwise the caller moves the hand to `slot`.
pub(super) fn refused(slot: u32) -> bool {
    if super::outside_place::refused(slot) {
        return true;
    }
    if ORDER.get() == 0 {
        return false;
    }
    count(|counts| counts.refused += 1);
    if ORDER.get() != 3 {
        return false;
    }
    STATE.with_borrow_mut(|state| match state.last.take() {
        Some((last, true)) if last == slot => {
            state.enter(slot as usize);
            false
        }
        _ => true,
    })
}

/// The selection under the thread's order, or `None` under order `0`.
pub(super) fn select(
    tables: &mut Tables<'_>,
    live: &Pool,
    visits: usize,
    report: &mut EvictReport,
    ahead: &mut u32,
) -> Option<Option<Victim>> {
    match ORDER.get() {
        0 | 7 => None,
        3 => Some(split(tables, live, visits, report, ahead)),
        4 => super::outside_place::by_window(tables, live, report),
        6 => Some(super::outside_place::best_of(
            tables, live, visits, report, ahead,
        )),
        order => Some(line(tables, live, visits, report, ahead, order == 1)),
    }
}

pub(super) fn visited(current: u64) -> bool {
    current & VISITED != 0
}

pub(super) fn clear(record: &Record) {
    record.clear_bits(VISITED);
}

fn retained(kind: &Retained, report: &mut EvictReport) {
    match kind {
        Retained::Held => report.held += 1,
        Retained::Unpublished => report.unpublished += 1,
    }
}

/// Orders `1` and `2`: the hand moves from the tail toward the head and wraps. Under `clock` a visited member moves to the head with its bit cleared.
fn line(
    tables: &mut Tables<'_>,
    live: &Pool,
    visits: usize,
    report: &mut EvictReport,
    ahead: &mut u32,
    clock: bool,
) -> Option<Victim> {
    let records = live.records();
    let mut queue = tables.queue();
    let most = visits.min(2 * queue.members_len() + 1);
    let mut at = queue.start();
    let mut made = 0;
    while at != POLICY_NONE {
        if made == most {
            report.budget_exhausted |= made == visits;
            report.blocked_by_readers_or_io |= made < visits;
            break;
        }
        made += 1;
        let slot = at as usize;
        let record = &records[slot];
        let current = record.word();
        let newer = record.prev();
        let next = match newer {
            POLICY_NONE => queue.tail(),
            newer => newer,
        };
        match retention(current) {
            Some(Kept::Detach) => {
                queue.detach(slot);
                report.detached_seen += 1;
                at = match queue.members_len() {
                    0 => POLICY_NONE,
                    _ => next,
                };
            }
            Some(Kept::Retain(kind)) => {
                retained(&kind, report);
                at = next;
            }
            None if clock && visited(current) => {
                clear(record);
                report.cleared += 1;
                queue.requeue(slot, POLICY_NONE);
                count(|counts| counts.moves += 1);
                at = next;
            }
            None => {
                queue.set_hand(newer);
                *ahead = newer;
                report.visited += made;
                return Some(Victim::read(live, slot, word::incarnation(current)));
            }
        }
    }
    queue.set_hand(at);
    report.visited += made;
    None
}

/// Order `3`. While the probation part holds [`SHARE`] of the members or the main part is empty, the hand's member is examined: a visited one has its bit cleared and joins the main part where it stands, and an unvisited one is the victim. Otherwise the tail is examined: a visited one has its bit cleared and moves to the main part's newest end, and an unvisited one is the victim.
fn split(
    tables: &mut Tables<'_>,
    live: &Pool,
    visits: usize,
    report: &mut EvictReport,
    ahead: &mut u32,
) -> Option<Victim> {
    let records = live.records();
    let share = SHARE.get();
    let mut queue = tables.queue();
    // A victim taken at the tail that still stands there was left linked by its commit: it moves to the main part's newest end.
    if let Some((last, false)) = STATE.with_borrow_mut(|state| state.last.take())
        && queue.tail() == last
    {
        queue.requeue(last as usize, queue.hand());
    }
    let most = visits.min(2 * queue.members_len() + 2);
    let mut made = 0;
    loop {
        let members = queue.members_len() as u64;
        if members == 0 {
            break;
        }
        if made == most {
            report.budget_exhausted |= made == visits;
            report.blocked_by_readers_or_io |= made < visits;
            break;
        }
        made += 1;
        let (hand, tail) = (queue.hand(), queue.tail());
        let fresh = STATE.with_borrow(|state| state.count);
        if hand != POLICY_NONE && (fresh * 100 >= share * members || tail == hand) {
            let slot = hand as usize;
            let record = &records[slot];
            let current = record.word();
            let newer = record.prev();
            match retention(current) {
                Some(Kept::Detach) => {
                    queue.detach(slot);
                    report.detached_seen += 1;
                }
                Some(Kept::Retain(kind)) => {
                    retained(&kind, report);
                    STATE.with_borrow_mut(|state| state.leave(slot));
                    queue.set_hand(newer);
                }
                None if visited(current) => {
                    clear(record);
                    report.cleared += 1;
                    STATE.with_borrow_mut(|state| state.leave(slot));
                    queue.set_hand(newer);
                    count(|counts| counts.promoted += 1);
                }
                None => {
                    STATE.with_borrow_mut(|state| {
                        state.leave(slot);
                        state.last = Some((hand, true));
                    });
                    queue.set_hand(newer);
                    *ahead = newer;
                    report.visited += made;
                    count(|counts| counts.small += 1);
                    return Some(Victim::read(live, slot, word::incarnation(current)));
                }
            }
        } else {
            let slot = tail as usize;
            let record = &records[slot];
            let current = record.word();
            match retention(current) {
                Some(Kept::Detach) => {
                    queue.detach(slot);
                    report.detached_seen += 1;
                }
                Some(Kept::Retain(kind)) => {
                    retained(&kind, report);
                    queue.requeue(slot, hand);
                }
                None if visited(current) => {
                    clear(record);
                    report.cleared += 1;
                    queue.requeue(slot, hand);
                    count(|counts| counts.moves += 1);
                }
                None => {
                    STATE.with_borrow_mut(|state| state.last = Some((tail, false)));
                    *ahead = hand;
                    report.visited += made;
                    count(|counts| counts.main += 1);
                    return Some(Victim::read(live, slot, word::incarnation(current)));
                }
            }
        }
    }
    report.visited += made;
    None
}

/// The order's state as a storage holds it: the members' slots from the tail to the head, the slots whose visited bit is set, and the hand. A slot keeps its resident across a clean stop and a warm open; the fingerprint beside it is the tenure's own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Standing {
    pub members: Vec<usize>,
    pub visited: Vec<usize>,
    pub hand: Option<usize>,
}

/// Reads `storage`'s order under the pool gate. A storage with no live pool reads empty.
pub(crate) fn standing<P: Platform>(storage: &Storage<P>) -> Standing {
    let Some(live) = storage.live_pool() else {
        return Standing::default();
    };
    let mut access = live.try_lock().expect("the pool gate");
    let (mut slots, hand) = {
        let mut tables = access.tables();
        let queue = tables.queue();
        (queue.members(), queue.hand())
    };
    access.release();
    slots.reverse();
    let records = live.records();
    Standing {
        visited: (slots.iter().copied())
            .filter(|&slot| visited(records[slot].word()))
            .collect(),
        members: slots,
        hand: (hand != POLICY_NONE).then_some(hand as usize),
    }
}

/// Gives `storage`'s order the parts of the state a warm open leaves, and returns the reading ahead of it. `relink` puts the members in slot order with the lowest slot at the tail, the order in which one lane's install links a checkpoint's entries when one tick takes them all. `clear_bits` clears every member's visited bit. `rest` sets the hand to no member, so the next selection starts at the tail.
pub(crate) fn reopen<P: Platform>(
    storage: &Storage<P>,
    relink: bool,
    clear_bits: bool,
    rest: bool,
) -> Standing {
    let stood = standing(storage);
    let Some(live) = storage.live_pool() else {
        return stood;
    };
    let mut access = live.try_lock().expect("the pool gate");
    {
        let mut tables = access.tables();
        let mut queue = tables.queue();
        if relink {
            let mut slots = stood.members.clone();
            slots.sort_unstable();
            for slot in slots {
                queue.requeue(slot, POLICY_NONE);
            }
        }
        if rest {
            queue.set_hand(POLICY_NONE);
        }
    }
    access.release();
    if clear_bits {
        let records = live.records();
        for &slot in &stood.visited {
            clear(&records[slot]);
        }
    }
    stood
}
