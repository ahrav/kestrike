//! The completion table's one place for a rekey: what a handle asked, where it stands among the queued requests, the claim of one turn and the answer its caller reads. The state is plain, as the table's is: it holds no lock and reads no clock.
//!
//! Invariants owned by this module:
//!
//! - SINGLE FLIGHT: the slot holds one rekey, from its ask until its caller has read the answer or has left a claimed one. An ask that finds the slot taken is refused `Busy`, claims nothing and is counted nowhere.
//! - ORDERED WITH THE SUBMITS: a rekey stands behind every request that was queued ahead of its ask and ahead of every later one. A turn claims it only once each of the earlier ones left the inbox, so the turn's driver holds every earlier request that has not ended, and takes the later ones behind the decision.
//! - ONE TURN CLAIMS IT, AHEAD OF ITS DEADLINE: a claim gives the rekey the next decision number and hands its key over. At or after the deadline no claim is given: the rekey reads `Expired` and never starts. A claimed rekey whose caller reaches the deadline, or whose runtime is contained, reads `Unknown` with its decision.
//! - THE COUNT AND THE EPOCH CHANGE TOGETHER: a decision writes the count of decided rekeys and, where it committed, the key epoch in force, in one call. So a reader that finds the count at a decision's number reads the key epoch in force behind that decision.

use crate::entropy::EntropyError;

use super::operation::Refusal;

/// A key and its epoch, as a rekey hands them to the driver. It prints its epoch alone.
pub struct Rekey {
    key_epoch: u32,
    key: [u8; 32],
}

impl Rekey {
    pub fn new(key_epoch: u32, key: [u8; 32]) -> Self {
        Self { key_epoch, key }
    }

    pub fn key_epoch(&self) -> u32 {
        self.key_epoch
    }

    pub fn key(&self) -> &[u8; 32] {
        &self.key
    }
}

impl std::fmt::Debug for Rekey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rekey")
            .field("key_epoch", &self.key_epoch)
            .finish_non_exhaustive()
    }
}

/// How a rekey ended for its caller. `decision` is the value that the counters' `rekeys_decided` takes when this rekey's decision is finished; only a rekey that a turn claimed has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "a rekey that was refused changed no key, and one that reads `Unknown` may have"]
pub enum Rekeyed {
    /// Every endpoint's client holds the new key, and every session ended.
    Done { decision: u64 },
    /// No key and no session changed. `Busy` where a request was live, with the count of the live ones and the decision, and `Busy` with neither where another rekey held the runtime's one place for it; `Stopped` or `Contained` where admission was closed ahead of a claim.
    Refused {
        cause: Refusal,
        live: Option<u32>,
        decision: Option<u64>,
    },
    /// No key and no session changed: the key epoch asked for is the one in force.
    SameEpoch { decision: u64 },
    /// No key and no session changed: a boot nonce was not drawn, or was zero or equal to another endpoint's.
    Draw { error: EntropyError, decision: u64 },
    /// No turn claimed the rekey by its deadline, and it never starts.
    Expired,
    /// A turn claimed the rekey, and its caller had no decision by the deadline or by the runtime's containment. The counters tell what is known of it: `rekeys_decided` below `decision`, the decision is not published; equal, `key_epoch` is in force behind this decision; above, only the key epoch now in force is known.
    Unknown { decision: u64 },
}

/// What the polling side decided of the rekey it claimed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decided {
    /// Every client holds the new key.
    Done,
    /// This many requests were live; nothing changed.
    Live(u32),
    /// The key epoch is the one in force; nothing changed.
    SameEpoch,
    /// A boot nonce was refused; nothing changed.
    Draw(EntropyError),
}

/// Where the slot's rekey stands.
enum State {
    Vacant,
    /// Asked and claimed by no turn. `ahead` is the last queued entry among those queued ahead of it, `None` once each has left the inbox.
    Asked {
        rekey: Rekey,
        deadline_us: u64,
        ahead: Option<u32>,
    },
    /// A turn reached it at or after its deadline.
    Lapsed,
    /// A turn holds it under this decision, to `key_epoch`. `left` says that its caller has gone.
    Claimed {
        decision: u64,
        key_epoch: u32,
        left: bool,
    },
    /// Decided, and unread by its caller.
    Answered(Rekeyed),
}

/// The slot, with the key epoch in force and the count of decided rekeys.
pub(super) struct RekeySlot {
    state: State,
    key_epoch: u32,
    decided: u64,
}

impl RekeySlot {
    /// A vacant slot of a runtime whose clients hold their key at `key_epoch`.
    pub(super) fn new(key_epoch: u32) -> Self {
        Self {
            state: State::Vacant,
            key_epoch,
            decided: 0,
        }
    }

    /// The key epoch in force and the count of decided rekeys.
    pub(super) fn counts(&self) -> (u32, u64) {
        (self.key_epoch, self.decided)
    }

    /// Asks for `rekey` by `deadline_us`, behind queued entry `ahead`, the inbox's last. Returns whether the slot was vacant and took it.
    pub(super) fn ask(&mut self, rekey: Rekey, deadline_us: u64, ahead: Option<u32>) -> bool {
        let vacant = matches!(self.state, State::Vacant);
        if vacant {
            self.state = State::Asked {
                rekey,
                deadline_us,
                ahead,
            };
        }
        vacant
    }

    /// Whether a rekey waits for a turn's claim.
    pub(super) fn waits(&self) -> bool {
        matches!(self.state, State::Asked { .. })
    }

    /// Whether a caller stands behind the slot and is owed a wake where the slot's answer changes.
    pub(super) fn awaited(&self) -> bool {
        !matches!(
            self.state,
            State::Vacant | State::Claimed { left: true, .. }
        )
    }

    /// ORDERED WITH THE SUBMITS: queued entry `at`, behind `before`, leaves the inbox.
    pub(super) fn left(&mut self, at: u32, before: Option<u32>) {
        if let State::Asked { ahead, .. } = &mut self.state
            && *ahead == Some(at)
        {
            *ahead = before;
        }
    }

    /// ORDERED WITH THE SUBMITS: entry `at` is queued first again. Its request was started, so it was queued ahead of a rekey that still waits.
    pub(super) fn returned(&mut self, at: u32) {
        if let State::Asked { ahead, .. } = &mut self.state {
            ahead.get_or_insert(at);
        }
    }

    /// The claim of a turn at `now_us`: the rekey, where one waits, no request queued ahead of it is left and its deadline stands ahead.
    pub(super) fn claim(&mut self, now_us: u64) -> Option<Rekey> {
        let State::Asked {
            deadline_us,
            ahead: None,
            ..
        } = self.state
        else {
            return None;
        };
        if now_us >= deadline_us {
            self.state = State::Lapsed;
            return None;
        }
        let State::Asked { rekey, .. } = std::mem::replace(&mut self.state, State::Vacant) else {
            unreachable!("the slot was read as asked above")
        };
        self.state = State::Claimed {
            decision: self.decided.saturating_add(1),
            key_epoch: rekey.key_epoch,
            left: false,
        };
        Some(rekey)
    }

    /// THE COUNT AND THE EPOCH CHANGE TOGETHER: finishes the claimed rekey's decision and keeps its answer for a caller that still waits.
    ///
    /// # Panics
    ///
    /// Where no turn holds a claim.
    pub(super) fn decide(&mut self, decided: Decided) {
        let State::Claimed {
            decision,
            key_epoch,
            left,
        } = self.state
        else {
            unreachable!("a turn decides the rekey it claimed, once")
        };
        self.decided = decision;
        let answer = match decided {
            Decided::Done => {
                self.key_epoch = key_epoch;
                Rekeyed::Done { decision }
            }
            Decided::Live(live) => Rekeyed::Refused {
                cause: Refusal::Busy,
                live: Some(live),
                decision: Some(decision),
            },
            Decided::SameEpoch => Rekeyed::SameEpoch { decision },
            Decided::Draw(error) => Rekeyed::Draw { error, decision },
        };
        self.state = match left {
            true => State::Vacant,
            false => State::Answered(answer),
        };
    }

    /// The answer the rekey's caller reads at `now_us`, under a deadline of its own `deadline_us` and with admission closed by `closed`; `None` while it waits on. An answer leaves the slot vacant, but for `Unknown`, which leaves it to the turn that holds the claim.
    pub(super) fn answer(
        &mut self,
        now_us: u64,
        deadline_us: u64,
        closed: Option<Refusal>,
    ) -> Option<Rekeyed> {
        let answer = match &mut self.state {
            State::Asked { .. } => match closed {
                Some(cause) => Rekeyed::unclaimed(cause),
                None if now_us >= deadline_us => Rekeyed::Expired,
                None => return None,
            },
            State::Claimed { decision, left, .. } => {
                if now_us < deadline_us && closed != Some(Refusal::Contained) {
                    return None;
                }
                *left = true;
                return Some(Rekeyed::Unknown {
                    decision: *decision,
                });
            }
            State::Lapsed => Rekeyed::Expired,
            State::Answered(answer) => *answer,
            State::Vacant => unreachable!("a caller reads the answer to its own rekey, once"),
        };
        self.state = State::Vacant;
        Some(answer)
    }
}

impl Rekeyed {
    /// A refusal ahead of any claim.
    pub(super) fn unclaimed(cause: Refusal) -> Self {
        Self::Refused {
            cause,
            live: None,
            decision: None,
        }
    }
}
