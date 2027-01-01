//! The driver uses a per-endpoint schedule for WHO HOLDS questions.
//!
//! [`Asking::begin`] clears the previous turn's waiting admissions and preserves the endpoint's cooldown. The initial delay runs from the earliest admission recorded by [`Asking::waits`] in the new turn. The initial delay is three times the larger retry interval of the client's fetch and upload, and the cooldown is the capped fetch retry wait. One schedule serves every kind of request. It keeps the earliest admission of an invalidate apart, so that [`Asking::purge_asks`] tells a question that an invalidate makes due from one that only a get or a put does.

use crate::net::client::ClientConfig;
use crate::net::frame::{RETRY_DOUBLINGS, retry_wait};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Asking {
    after_us: u64,
    every_us: u64,
    asked_us: Option<u64>,
    /// The earliest admission among the requests this turn recorded as waiting unheard, in its step or at the offer that sent an invalidate.
    waits_us: Option<u64>,
    /// The earliest admission among the invalidates of those requests.
    purge_us: Option<u64>,
}

impl Asking {
    pub(super) fn new(client: &ClientConfig) -> Self {
        let retry_us = client.fetch.retry_us.max(client.upload.retry_us);
        Self {
            after_us: retry_us.saturating_mul(3),
            every_us: retry_wait(client.fetch.retry_us, RETRY_DOUBLINGS),
            asked_us: None,
            waits_us: None,
            purge_us: None,
        }
    }

    pub(super) fn begin(&mut self) {
        (self.waits_us, self.purge_us) = (None, None);
    }

    /// Records a request admitted at `admitted_us`, an invalidate where `purge`, that waits unheard in this turn.
    pub(super) fn waits(&mut self, admitted_us: u64, purge: bool) {
        let earliest =
            |held: Option<u64>| Some(held.map_or(admitted_us, |earlier| earlier.min(admitted_us)));
        self.waits_us = earliest(self.waits_us);
        if purge {
            self.purge_us = earliest(self.purge_us);
        }
    }

    /// A waiting request makes a question eligible when both the initial delay and any per-endpoint cooldown have elapsed.
    pub(super) fn due_us(&self) -> Option<u64> {
        let first = self.waits_us?.saturating_add(self.after_us);
        let spaced = self
            .asked_us
            .map(|asked| asked.saturating_add(self.every_us));
        Some(spaced.map_or(first, |spaced| spaced.max(first)))
    }

    /// A `true` result starts the endpoint's next cooldown at `now_us`.
    pub(super) fn ask(&mut self, now_us: u64) -> bool {
        let due = self.due_us().is_some_and(|due| now_us >= due);
        if due {
            self.asked_us = Some(now_us);
        }
        due
    }

    /// Whether an invalidate recorded in this turn has waited the initial delay, so that it makes a question of `now_us` due with no get and no put beside it.
    pub(super) fn purge_asks(&self, now_us: u64) -> bool {
        (self.purge_us).is_some_and(|admitted| now_us >= admitted.saturating_add(self.after_us))
    }

    #[cfg(test)]
    pub(super) fn alone(&self, admitted_us: u64, now_us: u64) -> bool {
        let waited = now_us.saturating_sub(admitted_us);
        waited >= self.after_us && (waited - self.after_us).is_multiple_of(self.every_us)
    }
}
