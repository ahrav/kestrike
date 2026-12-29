//! The scout: the hand's passes over read members, made in the maintenance
//! calls that have no victim to take.
//!
//! SIEVE's hand clears a read member's visited bit and passes it, and takes
//! only an unread member (see the `evict` module). A run of read members in
//! front of the hand costs one visit a member before the first victim, and
//! the hand meets the run when room is asked for: a full volume whose
//! residents were each read once makes no room until the hand has crossed
//! them all. A Headroom step whose predicate reads no shortage selects
//! nothing, so its hold has the allowance to make those passes early.
//!
//! [`ahead`] examines members from the hand's toward the head, at most
//! [`VISITS`] a call, from the member `Domain::scout` names:
//!
//! - a read member at the hand has its bit cleared and the hand steps past
//!   it, which is the hand's own pass;
//! - a read member farther on has its bit cleared and moves to the tail side
//!   of the hand's member, where it lies once the hand passed it;
//! - every other member keeps its place and its word. An unread member stays
//!   a candidate in list order, and the hand's visit decides a held, an
//!   unpublished or an abandoned one. At one of these that the hand would
//!   keep as newest (`Newest::spares`) the scout waits: a member is often
//!   read first soon after it links, and a scout that went on would leave
//!   that read's bit for the hand.
//!
//! Invariants:
//!
//! - The scout clears a visited bit only on the head side of the hand, or at
//!   it, and a member it passed lies on the hand's tail side, so each member
//!   is passed at most once between two returns of the hand to the tail. A
//!   read therefore keeps its member for one sweep, as under the hand alone.
//! - The scout evicts nothing and moves no unread member, so victims leave
//!   in the order the hand alone takes them.
//! - A member's bit is cleared no later than the hand would clear it. A read
//!   between the scout's pass and the hand's arrival then counts toward the
//!   next sweep; under the hand alone it is spent on the pass.
//! - While the hand names a member, `Domain::scout` names a member on the
//!   head side of the hand's or the hand's own, [`POLICY_NONE`] or
//!   [`SCOUT_RESTS`]: an unlink moves it head side as it moves the hand, a
//!   selection that examines its member sends the scout back to the hand,
//!   and so does every other write of the hand through the queue. The scout
//!   is read only behind such a write: a hand that names no member is set
//!   on the tail first.
//!
//! Limits. While `Domain::covered` names a member, an allowance round holds
//! the members from the tail through it priced, and a member moved into
//! that range would count as priced; the scout then steps the hand and
//! moves nothing. A volume that takes its victims in the order of place
//! reads no visited bit, and its Headroom step calls no scout. A capture
//! copies the visited bit as its member's read mark, so a member the scout
//! passed is captured unread until it is read again, where the hand alone
//! leaves the bit set until it arrives.
//!
//! The method is idle-time incremental collection: the collector's marking
//! work is paced into the mutator's idle periods so that an allocation
//! never waits for a whole pass (Baker, *List Processing in Real Time on a
//! Serial Computer*, CACM 1978; Degenbaev et al., *Idle Time Garbage
//! Collection Scheduling*, PLDI 2016). The two-handed clock of 4.3BSD's
//! pageout daemon clears reference bits ahead of its evicting hand for the
//! same reason; it evicts a page unread between the two hands, where this
//! scout keeps SIEVE's one sweep.

use std::sync::atomic::Ordering;

use super::budget::{WorkBudget, WorkKind};
use super::evict::{Newest, SELECT_PER_VISIT, clearable, pay_visits};
use super::owner::Pool;
use super::policy::{POLICY_NONE, PolicySlot, SCOUT_RESTS};
use super::prefetch::hint_read;
use super::tables::Tables;
use super::word::VISITED;

/// Members one call examines at most, which bounds the step's time. A hand
/// that takes a victim a call leaves the scout one unread member to examine
/// and, where each new member is read, one read member to pass.
pub(super) const VISITS: usize = 16;

/// Link writes of one pass to the hand's tail side: two that join the
/// member's neighbours and four that link it in.
const PASS_UPDATES: usize = 6;

/// One scout step under the pool-gate hold of a Headroom step that selects
/// nothing, within `steps` of `budget`. The caller checked that the volume
/// reads visited bits and that the hand names a member; `newest` is the
/// bounds its selection would read under this hold.
pub(super) fn ahead(
    tables: &mut Tables<'_>,
    live: &Pool,
    newest: Newest<'_>,
    steps: usize,
    budget: &mut WorkBudget,
) {
    let visits = (steps / (SELECT_PER_VISIT + PASS_UPDATES)).min(VISITS);
    if visits == 0 {
        return;
    }
    let records = live.records();
    let moves = tables.domain.covered == POLICY_NONE;
    let mut queue = tables.queue();
    let mut hand = queue.start();
    let mut at = match queue.scout() {
        SCOUT_RESTS => return,
        POLICY_NONE => hand,
        at => at,
    };
    let (mut visited, mut passed) = (0, 0);
    while at != POLICY_NONE && visited < visits && (moves || at == hand) {
        visited += 1;
        let record = &records[at as usize];
        let newer = record.prev();
        if clearable(record.ident.load(Ordering::Relaxed)) {
            record.ident.fetch_and(!VISITED, Ordering::Relaxed);
            if at == hand {
                hand = newer;
            } else {
                queue.pass(at as usize, hand);
                passed += 1;
            }
        } else if newest.spares(queue.domain(), at) {
            break;
        }
        at = newer;
        if hand == POLICY_NONE {
            break;
        }
    }
    // A hand that passed the head starts its sweep in the next step, and a
    // scout that left no member between the hand and itself is at the hand.
    let scout = match at {
        _ if hand == POLICY_NONE || at == hand || !moves => POLICY_NONE,
        POLICY_NONE => SCOUT_RESTS,
        at => at,
    };
    queue.step_hand(hand, false);
    queue.set_scout(scout);
    if let Some(record) = records.get(at as usize) {
        hint_read(std::ptr::from_ref(record).cast());
    }
    pay_visits(budget, visited);
    let paid = budget.debit_n(WorkKind::Update, PASS_UPDATES * passed);
    debug_assert!(paid.is_ok(), "each visit left a pass's link writes");
}
