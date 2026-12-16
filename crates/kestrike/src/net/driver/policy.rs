//! The session policy: one record for the peer and the one decision that says when the driver opens a session with it again.
//!
//! Invariants owned by this module:
//!
//! - PURE: [`decide`] reads the record, one signal and the passed time, and returns the next record with at most one action. It reads no clock and no engine; the driver's turn gathers the signals and carries the actions out.
//! - ONE OPENING AT A TIME: [`Action::Open`] is returned only from a record with no opening in flight, and leaves the record with one. From a record that reads down it is returned only at or after the record's next-open time.
//! - BOUNDED: an opening in flight for twice the opening time `T_open = (bootstrap_attempts + 1) × bootstrap_retry_us` is abandoned, and the opening behind failed opening `k` waits `min(T_open × 2^k, backoff_ceiling_us)`, computed without overflow and with no jitter. An activating READY resets `k`.
//! - An `Unrouted` refusal goes into backoff and never straight into an opening.
//! - SILENCE is one deadline, held only while the record reads up: the floor past the admission of the oldest request that ended in silence. A datagram of the peer and a new generation clear it; a client with no such request holds none and sends no probe.
//!
//! # The heal is conditional
//!
//! The client serves again within `silence_floor_us + 2 × T_open` of the end of the request that showed the silence, where turns advance, the route admits the answering owner's tenure and the handshake is delivered within the opening that silence starts. An opening that spends its resends and fails starts the bound anew with the next.

use crate::net::client::ClientConfig;

use super::DriverError;
#[cfg(test)]
use super::operation::{Plant, planted};

/// The two values of the session policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionPolicy {
    /// The most microseconds an opening waits behind a failed one. At or above the opening time `T_open = (bootstrap_attempts + 1) × bootstrap_retry_us` of the driver's client.
    pub backoff_ceiling_us: u64,
    /// Microseconds from the admission of a request that ended in silence to the opening that silence starts. At or above the larger retry interval of the client's fetch and upload, so an owner that answers a resent frame is heard first.
    pub silence_floor_us: u64,
}

/// A policy's values checked against its client's timing, with the opening time they give.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::net) struct Bounds {
    /// `T_open`: the time in which the engine fails an opening no owner answers.
    open_us: u64,
    ceiling_us: u64,
    floor_us: u64,
}

impl Bounds {
    /// The bounds `policy` gives a driver whose client runs under `client`.
    ///
    /// # Errors
    ///
    /// `BackoffCeiling` where the opening time passes `u64` or the ceiling lies below it, then `SilenceFloor` where the floor lies below the larger retry interval of fetch and upload.
    pub(in crate::net) fn new(
        policy: SessionPolicy,
        client: &ClientConfig,
    ) -> Result<Self, DriverError> {
        let open_us = (u64::from(client.bootstrap_attempts) + 1)
            .checked_mul(client.bootstrap_retry_us)
            .filter(|open_us| *open_us <= policy.backoff_ceiling_us)
            .ok_or(DriverError::BackoffCeiling)?;
        if policy.silence_floor_us < client.fetch.retry_us.max(client.upload.retry_us) {
            return Err(DriverError::SilenceFloor);
        }
        Ok(Self {
            open_us,
            ceiling_us: policy.backoff_ceiling_us,
            floor_us: policy.silence_floor_us,
        })
    }

    /// The wait behind failed opening `failed`: `min(T_open × 2^failed, backoff_ceiling_us)`. The product is taken in 128 bits, where an opening time of 64 bits shifted by at most 64 fits.
    fn backoff_us(&self, failed: u32) -> u64 {
        let scaled = u128::from(self.open_us) << failed.min(u64::BITS);
        scaled.min(u128::from(self.ceiling_us)) as u64
    }

    /// When an opening that began at `began_us` is abandoned: twice the opening time later.
    fn abandon_us(&self, began_us: u64) -> u64 {
        began_us.saturating_add(self.open_us.saturating_mul(2))
    }

    /// The silence deadline a request admitted at `admitted_us` sets.
    fn silence_us(&self, admitted_us: u64) -> u64 {
        #[cfg(test)]
        if planted(Plant::ZeroFloor) {
            return admitted_us;
        }
        admitted_us.saturating_add(self.floor_us)
    }
}

/// Where the peer's session stands for the policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::net) enum Standing {
    /// No session serves and no opening is in flight; one may start at `next_open_us`.
    Down { next_open_us: u64 },
    /// An opening is in flight since `began_us`.
    Opening { began_us: u64 },
    /// The session of the record's generation serves. `silence_us` is the deadline at which the driver opens again unless a datagram of the peer clears it first; `None` while no request ended in silence.
    Up { silence_us: Option<u64> },
}

/// The policy's record of one peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::net) struct Record {
    /// The driver's count of activating READYs. A request counts toward a trigger only when it was admitted under this generation.
    pub(in crate::net) generation: u64,
    /// Openings that failed since the last activating READY: the exponent `k` of the next backoff.
    pub(in crate::net) failed: u32,
    pub(in crate::net) standing: Standing,
}

impl Record {
    /// The record of a driver before its first turn: down, with an opening due at once.
    pub(in crate::net) const START: Self = Self {
        generation: 0,
        failed: 0,
        standing: Standing::Down { next_open_us: 0 },
    };

    /// The earliest time at which [`Signal::Tick`] alone changes the record: the next-open time, the abandonment of the opening in flight, or the silence deadline.
    pub(super) fn wake_us(&self, bounds: &Bounds) -> Option<u64> {
        match self.standing {
            Standing::Down { next_open_us } => Some(next_open_us),
            Standing::Opening { began_us } => Some(bounds.abandon_us(began_us)),
            Standing::Up { silence_us } => silence_us,
        }
    }
}

/// What a turn observed, one signal a decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::net) enum Signal {
    /// Time passed and nothing else.
    Tick,
    /// The engine accepted an activating READY.
    Activated,
    /// The engine's state reads `Failed`: its last opening spent its resends, or the session table refused it.
    Failed,
    /// The engine's state reads `Opening`: an opening of the policy's, or one a late CHALLENGE reopened.
    Reopened,
    /// The engine refused a request with `NoSession`, or a request admitted under the record's generation was ended by its session.
    Lost,
    /// The engine refused a request with `Unrouted`.
    Unrouted,
    /// A request admitted under the record's generation at `admitted_us` ended in silence: a put ended `Unknown`, or a get ended by the engine's wait with its first GET frame taken, and the client received no datagram since that admission.
    Silent { admitted_us: u64 },
    /// The client received a datagram.
    Heard,
}

/// What the driver does with the engine's client for one decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::net) enum Action {
    /// Open a session.
    Open,
    /// End the opening in flight.
    Abandon,
}

/// The policy's one decision: the record and the action that follow `record` on `signal` at `now_us`.
///
/// - `Tick` opens from down at the next-open time and from up at the silence deadline, and abandons an opening in flight for twice the opening time, which counts as a failed one.
/// - `Activated` starts the next generation: up, no silence deadline, `k` zero.
/// - `Failed` ends the opening in flight as failed opening `k`: down until `now_us` plus the backoff of `k`, and `k` one more.
/// - `Reopened` takes an opening the record does not hold as the one in flight, begun at `now_us`, so none starts beside it.
/// - `Lost` opens at once from up, and `Unrouted` goes from up to down for the backoff of `k`; neither changes a record that does not read up, so each acts once a generation.
/// - `Silent` sets the silence deadline of a record that reads up to the floor past the admission, or keeps an earlier one; `Heard` clears it.
pub(in crate::net) fn decide(
    bounds: &Bounds,
    record: Record,
    signal: Signal,
    now_us: u64,
) -> (Record, Option<Action>) {
    let stand = |standing| Record { standing, ..record };
    let opening = Standing::Opening { began_us: now_us };
    let backed_off = Standing::Down {
        next_open_us: now_us.saturating_add(bounds.backoff_us(record.failed)),
    };
    // The opening in flight ended without a session: the next one waits the backoff of this one's `k`.
    let failed = Record {
        failed: record.failed.saturating_add(1),
        standing: backed_off,
        ..record
    };
    match (signal, record.standing) {
        (Signal::Tick, Standing::Down { next_open_us }) if now_us >= next_open_us => {
            (stand(opening), Some(Action::Open))
        }
        (Signal::Tick, Standing::Opening { began_us }) if now_us >= bounds.abandon_us(began_us) => {
            (failed, Some(Action::Abandon))
        }
        (
            Signal::Tick,
            Standing::Up {
                silence_us: Some(silence_us),
            },
        ) if now_us >= silence_us => (stand(opening), Some(Action::Open)),
        (Signal::Activated, _) => {
            let activated = Record {
                generation: record.generation + 1,
                failed: 0,
                standing: Standing::Up { silence_us: None },
            };
            #[cfg(test)]
            let activated = Record {
                failed: if planted(Plant::ExponentKept) {
                    record.failed
                } else {
                    0
                },
                ..activated
            };
            (activated, None)
        }
        (Signal::Failed, Standing::Opening { .. }) => (failed, None),
        (Signal::Reopened, Standing::Down { .. } | Standing::Up { .. }) => (stand(opening), None),
        (Signal::Lost, Standing::Up { .. }) => (stand(opening), Some(Action::Open)),
        #[cfg(test)]
        (Signal::Unrouted, Standing::Up { .. }) if planted(Plant::WithheldRowRemoved) => {
            (record, None)
        }
        (Signal::Unrouted, Standing::Up { .. }) => (stand(backed_off), None),
        (Signal::Silent { admitted_us }, Standing::Up { silence_us }) => {
            let set = bounds.silence_us(admitted_us);
            let silence_us = Some(silence_us.map_or(set, |earlier| earlier.min(set)));
            (stand(Standing::Up { silence_us }), None)
        }
        (Signal::Heard, Standing::Up { .. }) => (stand(Standing::Up { silence_us: None }), None),
        _ => (record, None),
    }
}

/// Kani proofs of [`decide`], one decision over every record, signal and time.
///
/// Bounds: the opening time, the ceiling and the floor are symbolic `u64`s with the ceiling at or above the opening time, as [`Bounds::new`] leaves them. The record's generation is any `u64` below the last, its count of failed openings any `u32`, and its standing any of the three with any time and any silence deadline. The signal is any of the eight with any admission time, and the passed time any `u64`. The proofs hold no loop. They cover the decision alone: the driver's gathering of the signals and the engine's handshake are the link cases' to show.
#[cfg(kani)]
mod verification {
    use super::{Action, Bounds, Record, Signal, Standing, decide};

    fn bounds() -> Bounds {
        let bounds = Bounds {
            open_us: kani::any(),
            ceiling_us: kani::any(),
            floor_us: kani::any(),
        };
        kani::assume(bounds.ceiling_us >= bounds.open_us);
        bounds
    }

    fn record() -> Record {
        let time: u64 = kani::any();
        let standing = match kani::any::<u8>() {
            0 => Standing::Down { next_open_us: time },
            1 => Standing::Opening { began_us: time },
            2 => Standing::Up { silence_us: None },
            _ => Standing::Up {
                silence_us: Some(time),
            },
        };
        let record = Record {
            generation: kani::any(),
            failed: kani::any(),
            standing,
        };
        // The count of activations passes its type after 2^64 of them.
        kani::assume(record.generation < u64::MAX);
        record
    }

    fn signal() -> Signal {
        match kani::any::<u8>() {
            0 => Signal::Tick,
            1 => Signal::Activated,
            2 => Signal::Failed,
            3 => Signal::Reopened,
            4 => Signal::Lost,
            5 => Signal::Unrouted,
            6 => Signal::Silent {
                admitted_us: kani::any(),
            },
            _ => Signal::Heard,
        }
    }

    /// The wait behind failed opening `failed`, by the cases of the rule: the opening time doubled `failed` times where 64 bits hold it, capped at the ceiling; else the ceiling, or zero for an opening time of zero.
    fn backoff_us(bounds: &Bounds, failed: u32) -> u64 {
        if failed < u64::BITS && bounds.open_us <= u64::MAX >> failed {
            (bounds.open_us << failed).min(bounds.ceiling_us)
        } else if bounds.open_us == 0 {
            0
        } else {
            bounds.ceiling_us
        }
    }

    /// One decision over every record, signal, time and exponent keeps the policy's bounds.
    ///
    /// - One opening at a time: `Open` is returned only from a record with no opening in flight, and leaves one begun at the passed time.
    /// - The next-open time: from down, `Open` is returned on `Tick` exactly at or after it; from up, only on `Lost`, or on `Tick` at or after a silence deadline.
    /// - The end at twice the opening time: `Abandon` is returned exactly on `Tick` for an opening that old.
    /// - The backoff without overflow: an abandoned opening and one the engine failed leave the record down until the passed time plus the wait of [`backoff_us`], stopped at the end of `u64`, with the count one more, stopped at the end of `u32`; that wait lies between the opening time and the ceiling.
    /// - `Unrouted` into backoff: it returns no action, takes a record that reads up down for that wait with the count kept, and changes no other record.
    /// - The generation: `Activated` gives the next generation, up, with no silence deadline and a count of zero; no other signal changes the generation, and only a failed opening changes the count.
    #[kani::proof]
    fn one_decision_keeps_the_session_policys_bounds_over_every_record_signal_and_time() {
        let (bounds, record, signal) = (bounds(), record(), signal());
        let now_us: u64 = kani::any();
        let (next, action) = decide(&bounds, record, signal, now_us);

        let waits = backoff_us(&bounds, record.failed);
        assert!(bounds.open_us <= waits && waits <= bounds.ceiling_us);
        let backed_off = Standing::Down {
            next_open_us: now_us.saturating_add(waits),
        };
        let (opening, up) = match record.standing {
            Standing::Opening { began_us } => (Some(began_us), false),
            Standing::Up { .. } => (None, true),
            Standing::Down { .. } => (None, false),
        };

        if action == Some(Action::Open) {
            assert!(opening.is_none(), "no opening starts beside one in flight");
            assert!(next.standing == Standing::Opening { began_us: now_us });
            let due = match record.standing {
                Standing::Down { next_open_us } => signal == Signal::Tick && now_us >= next_open_us,
                Standing::Up { silence_us } => {
                    signal == Signal::Lost
                        || (signal == Signal::Tick && silence_us.is_some_and(|at| now_us >= at))
                }
                Standing::Opening { .. } => false,
            };
            assert!(due, "an opening starts at its time or on its trigger alone");
        }
        if let (Standing::Down { next_open_us }, Signal::Tick) = (record.standing, signal) {
            assert!((action == Some(Action::Open)) == (now_us >= next_open_us));
        }

        let old = opening.is_some_and(|began_us| {
            now_us >= began_us.saturating_add(bounds.open_us.saturating_mul(2))
        });
        let abandoned = action == Some(Action::Abandon);
        assert!(abandoned == (signal == Signal::Tick && old));
        let failed = abandoned || (signal == Signal::Failed && opening.is_some());
        if failed {
            let behind = Record {
                failed: record.failed.saturating_add(1),
                standing: backed_off,
                ..record
            };
            assert!(next == behind, "a failed opening backs off by its count");
        }

        if signal == Signal::Unrouted {
            assert!(action.is_none(), "an unrouted refusal opens nothing");
            let stands = Record {
                standing: if up { backed_off } else { record.standing },
                ..record
            };
            assert!(next == stands);
        }

        if signal == Signal::Activated {
            let activated = Record {
                generation: record.generation + 1,
                failed: 0,
                standing: Standing::Up { silence_us: None },
            };
            assert!(next == activated && action.is_none());
        } else {
            assert!(next.generation == record.generation);
            assert!(failed || next.failed == record.failed);
        }

        kani::cover!(action == Some(Action::Open) && !up);
        kani::cover!(action == Some(Action::Open) && signal == Signal::Lost);
        kani::cover!(abandoned && record.failed >= u64::BITS && bounds.open_us > 0);
        kani::cover!(
            failed
                && !abandoned
                && next.standing
                    == Standing::Down {
                        next_open_us: u64::MAX
                    }
        );
        kani::cover!(signal == Signal::Unrouted && up && waits > bounds.open_us);
        kani::cover!(signal == Signal::Activated && record.failed > 0);
    }

    /// The control: the planted decision reads an `Unrouted` refusal as a lost session, which sends it straight into an opening, and so differs from the rule from every record that reads up, where the rule returns no action and backs off. The two agree everywhere else.
    #[kani::proof]
    fn the_planted_decision_that_opens_on_an_unrouted_refusal_differs_from_the_rule() {
        let (bounds, record, signal) = (bounds(), record(), signal());
        let now_us: u64 = kani::any();
        let read = if signal == Signal::Unrouted {
            Signal::Lost
        } else {
            signal
        };
        let rule = decide(&bounds, record, signal, now_us);
        let plant = decide(&bounds, record, read, now_us);
        kani::cover!(plant.1 == Some(Action::Open) && rule.1.is_none());
        let up = matches!(record.standing, Standing::Up { .. });
        assert!((plant != rule) == (signal == Signal::Unrouted && up));
    }
}
