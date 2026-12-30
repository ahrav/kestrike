//! The part of an owner's duties that a split volume adds: range 0's owner asks range 1 to stand down for its exit, and
//! range 1's owner stands down ([`Siblings`]).
//!
//! Invariants:
//!
//! - FOLLOWER-FIRST: range 0's planned exit asks as it stops fills, so the captures of both ranges run side by side. Its
//!   machine withdraws once range 1 is out, and until then the exit stays in its first stage, which serves hits and
//!   takes INVALIDATEs.
//! - OUT-AT-THE-WITHDRAWAL: range 1 says that it is out on the turn that withdraws and closes its tenure by the machine's
//!   planned withdrawal, and by no other road: its cut is certified, no coverage write can be acknowledged and, for a
//!   move, the device ended each of its writes. A drain that resumed says that it failed, and so does a tenure that
//!   another cause withdrew. A thread that unwinds or that its loop stops says nothing, and range 0's deadline ends the
//!   wait for it.
//! - TAKEN-BACK: a drain of range 1 that finds the ask gone resumes in place. A range 1 that is out already starts again.
//! - FLIP-LAST: a flip that range 0's withdrawal calls for reaches neither its status nor its exit until range 1 is out.
//!   After [`LEAVES_US`] without that answer the tenure ends with no request, and the process with it, so the next start
//!   of range 0 asks with range 1 down.

use super::super::exit::{Exit, Rerun};
use super::super::serve;
use super::super::siblings::{Ask, Asked, RANGES, Siblings};
use super::roll::{Accepted, Roll, withdraw_planned};
use super::{Duties, State};
use crate::failover::planned::{Follower, Planned, Step};
use crate::failover::report::Resume;
use crate::net::{Datagrams, Owner};
use crate::storage::store::{Store, WatermarkLog};
use crate::storage::{Disk, Platform};

/// The wait of range 0 for the answer to an ask to leave. Range 1 answers on its next turn.
pub(crate) const LEAVES_US: u64 = super::super::plan::ROLL_US;

/// The range that these duties serve, with the words of its split volume.
#[derive(Clone, Copy)]
pub(super) enum Side<'l> {
    Leads(&'l Siblings),
    Follows(&'l Siblings),
}

/// The ask that range 1's machine answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Answering {
    asked: Asked,
    /// The machine runs for the ask alone, and not for an exit of range 1's own that the ask met.
    alone: bool,
}

/// The words of a tenure that ends with no flip request because range 1 did not stand down for it.
fn unanswered() -> String {
    format!(
        "split volume: range 1 did not stop serving within {} s, so range 0 ends without the flip request that \
         its withdrawal calls for; the next start asks for the flip with range 1 down",
        LEAVES_US / 1_000_000
    )
}

impl<'l, S: Store, L: WatermarkLog, P: Platform> Duties<'l, S, L, P> {
    /// These duties for the owner of `range`, with the words of its split volume.
    ///
    /// # Panics
    ///
    /// For a range past [`RANGES`].
    pub fn beside(mut self, siblings: &'l Siblings, range: usize) -> Self {
        self.set_siblings(siblings, range);
        self
    }

    /// [`Duties::beside`] on duties that stay where their caller keeps them.
    pub(in crate::host) fn set_siblings(&mut self, siblings: &'l Siblings, range: usize) {
        assert!(range < RANGES, "a split volume has {RANGES} ranges");
        self.side = Some(match range {
            0 => Side::Leads(siblings),
            _ => Side::Follows(siblings),
        });
    }

    /// A turn of duties that hold the words, or of a tenure that keeps a flip request back.
    #[inline(never)]
    pub(super) fn turn_beside<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
        clock: &mut dyn FnMut() -> u64,
    ) -> Option<Exit> {
        let follows = match self.side {
            Some(Side::Follows(siblings)) => Some(siblings),
            Some(Side::Leads(_)) | None => None,
        };
        if let Some(siblings) = follows
            && let Some(exit) = self.stand_down(siblings, owner, now, clock)
        {
            self.publish(owner, now, true);
            return Some(exit);
        }
        let exit = self.turn_alone(owner, now, clock);
        if let Some(siblings) = follows {
            let ends = exit.is_some() || serve::ended(owner).is_some();
            if let Some(asked) = siblings.asked().filter(|_| ends) {
                siblings.say(asked, false);
            }
        }
        if exit.is_none() && owner.flip_held() {
            let exit = self.ask_to_leave(owner, now);
            if exit.is_some() || !owner.flip_held() {
                self.publish(owner, now, true);
            }
            return exit;
        }
        exit
    }

    /// FLIP-LAST. The request is out once [`Owner::flip_held`] reads false.
    fn ask_to_leave<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) -> Option<Exit> {
        let Some(Side::Leads(siblings)) = self.side else {
            return Some(Exit::Rerun(Rerun::Withdrawn));
        };
        siblings.ask(Ask::Leaves);
        if siblings.heard() == Follower::Out {
            owner.follower_out();
            return None;
        }
        let asked_at = *self.leaves_from.get_or_insert(now);
        (now.saturating_sub(asked_at) >= LEAVES_US).then(|| Exit::Fault(unanswered()))
    }

    fn stand_down<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        siblings: &'l Siblings,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
        clock: &mut dyn FnMut() -> u64,
    ) -> Option<Exit> {
        let mut answering = self.rolling.as_deref().and_then(|roll| roll.answering);
        if let Some(Answering { asked, alone }) = answering
            && !siblings.stands(asked)
        {
            self.recalled(alone, owner, now);
            answering = None;
        }
        let asked = siblings.asked()?;
        if asked.ask == Ask::Leaves {
            // A tenure that another cause withdrew ahead of this one keeps that cause's exit.
            let _ = withdraw_planned(owner, now);
            owner.close(now);
            siblings.say(asked, true);
            return Some(serve::ended(owner).unwrap_or(Exit::Rerun(Rerun::Planned)));
        }
        let serves = !matches!(owner.authority_state(), State::Withdrawn | State::Closed);
        let views = self.views;
        let accepts = match self.rolling.as_deref_mut().filter(|_| serves) {
            Some(_) if answering.is_some() => return None,
            Some(roll) => roll.stand_down(asked, (views, clock), owner.tenure()),
            None => false,
        };
        match accepts {
            true => self.view_at = self.view_at.min(now),
            false => siblings.say(asked, false),
        }
        None
    }

    /// TAKEN-BACK, for a machine that has yet to withdraw.
    fn recalled<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        alone: bool,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) {
        let Some(mut roll) = self.rolling.take() else {
            return;
        };
        roll.answering = None;
        if alone {
            let _ = self.perform(&mut roll, Step::Resume(Resume::Deadline), owner, now);
        }
        self.rolling = Some(roll);
    }

    /// FOLLOWER-FIRST: `planned` stopped fills, and range 0's machine asks and waits. Over a leading tenure whose duties
    /// hold no words the machine waits for an answer that never comes, and so it resumes.
    pub(super) fn asks<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        planned: Planned,
    ) -> Planned {
        match self.side {
            Some(Side::Leads(siblings)) => {
                siblings.ask(match planned.moves() {
                    true => Ask::Moves,
                    false => Ask::Restarts,
                });
                planned.leading()
            }
            None if owner.leads() => planned.leading(),
            Some(Side::Follows(_)) | None => planned,
        }
    }

    /// What range 1 answered, for range 0's machine alone.
    pub(super) fn heard(&self) -> Option<Follower> {
        match self.side? {
            Side::Leads(siblings) => Some(siblings.heard()),
            Side::Follows(_) => None,
        }
    }

    /// This range's exit resumed, or met a tenure that another cause withdrew.
    pub(super) fn resumed_beside(&self, answering: Option<Answering>) {
        match (self.side, answering) {
            (Some(Side::Leads(siblings)), _) => siblings.take_back(),
            (Some(Side::Follows(siblings)), Some(Answering { asked, .. })) => {
                siblings.say(asked, false);
            }
            (Some(Side::Follows(_)) | None, _) => {}
        }
    }

    /// OUT-AT-THE-WITHDRAWAL: the machine withdrew range 1's tenure for `answering`, and nothing of it is sent
    /// behind the close.
    pub(super) fn out_beside<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        answering: Option<Answering>,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) {
        if let (Some(Side::Follows(siblings)), Some(Answering { asked, .. })) =
            (self.side, answering)
        {
            owner.close(now);
            siblings.say(asked, true);
        }
    }
}

impl Roll {
    /// Takes `asked` as the exit range 1 runs next, or as one more reason for the exit it runs already. It returns
    /// false for duties that run no planned exit.
    fn stand_down(
        &mut self,
        asked: Asked,
        (views, clock): (u64, &mut dyn FnMut() -> u64),
        session: &crate::storage::Session,
    ) -> bool {
        let Some(cap) = self.cap() else {
            return false;
        };
        let alone = self.planned.is_none() && self.accepted.is_none();
        self.answering = Some(Answering { asked, alone });
        if asked.ask == Ask::Moves {
            self.planned = self.planned.take().map(Planned::beside_a_move);
        }
        if alone {
            let _ = self.ledger(session).start_roll();
            self.accepted = Some(Accepted {
                request: None,
                received_us: clock(),
                views,
                cap,
            });
        }
        true
    }

    /// Whether the volume moves behind the exit that range 1 stands down for.
    pub(super) fn beside_a_move(&self) -> bool {
        (self.answering).is_some_and(|answering| answering.asked.ask == Ask::Moves)
    }
}
