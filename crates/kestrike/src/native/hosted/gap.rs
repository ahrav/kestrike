//! The reply gap: the time the polling thread learned to expect from a request's last event to the owner's next datagram, and the part of a held request's wait in which the thread turns with no sleep.
//!
//! The method is hybrid polling, which the Linux block layer brought to its polled queues in 2016: a poller that knows about how long a completion takes sleeps through the first half of that time and polls from there on, where a fixed sleep makes each completion wait for the sleep's end and a poll from the start holds a core.
//!
//! Invariants owned by this module:
//!
//! - NEVER LATER THAN THE PERIOD: [`ReplyGap::within`] returns a time from `now_us` to `now_us + period_us`, so the thread's own period bounds its wait whatever the gap reads. The gap brings a turn forward and puts none off.
//! - AN EVENT STANDS ONLY WHILE AN ANSWER IS AWAITED: an event is a turn that started a request or a turn whose polls accepted a datagram of an owner, and the last one is kept from the turn it happened in to the turn that leaves no request without its terminal. With no event kept, `within` returns the period's end alone.
//! - THE GAP IS LEARNED FROM ONE REQUEST'S ANSWERS: a sample is the time from the kept event to the next turn whose polls accepted a datagram, taken where the turn before left one request awaited, so the datagram is read as the answer to that event. The first sample is the gap and each later one moves it an eighth of the way, as a smoothed round-trip time is kept (Jacobson, *Congestion Avoidance and Control*, 1988). A sample above [`GAP_CAP_US`] teaches nothing, so an owner that answers slower than that leaves the gap, and with it the window, as they stood.
//! - THE WINDOW: with the gap `g` and the last event at `e`, the window runs from `e + g / 2` to `e + max(2 g, g / 2 + OUTSTANDING_PERIOD_US)`, and with nothing learned from `e` for one outstanding period. `within` returns `now_us` from one outstanding period ahead of the window's start, since the sleep it would ask for in that place can last such a period, to the window's end; ahead of that and behind the window's end it returns the period's end. A window is at most `2 × GAP_CAP_US` long, which bounds the turns one event costs with no answer.
//! - SEVERAL AWAITED OPEN THE WINDOW AT THE EVENT: the one figure places the answer to one request. Where a turn leaves more than one request awaited, an answer to another of them can come at any time behind the event, so `within` returns `now_us` from the event itself to the window's end.
//! - PURE: the module reads no clock and no driver. The polling side passes each turn's time, whether the turn started a request, the driver's count of accepted datagrams and the count of requests the turn leaves with no terminal.

use super::runtime::OUTSTANDING_PERIOD_US;

/// The longest sample the gap learns from, in microseconds: an answer that takes longer is taken at the thread's period, which then adds at most a tenth to its time beside the timed wait's own slack.
pub(super) const GAP_CAP_US: u64 = 1_000;

/// What the polling side holds of the owner's answer times: the last event of the requests it awaits an answer to, whether they are more than one, the count of accepted datagrams it last read, and the learned gap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ReplyGap {
    event_us: Option<u64>,
    several: bool,
    accepted: u64,
    gap_us: u64,
}

impl ReplyGap {
    /// A gap that learned nothing and keeps no event.
    pub(super) const fn new() -> Self {
        Self {
            event_us: None,
            several: false,
            accepted: 0,
            gap_us: 0,
        }
    }

    /// Records the turn at `now_us`: `started` says the turn handed the driver a request it took, `accepted` is the driver's count of accepted datagrams behind the turn, and `awaited` counts the requests the turn leaves with no terminal. A count of datagrams that moved since the last call is an answer: it gives a sample as THE GAP IS LEARNED FROM ONE REQUEST'S ANSWERS states, and it is the next event, as a started request is.
    pub(super) fn turned(&mut self, now_us: u64, started: bool, accepted: u64, awaited: usize) {
        let heard = accepted != self.accepted;
        self.accepted = accepted;
        if heard
            && !self.several
            && let Some(event_us) = self.event_us
        {
            let sample = now_us.saturating_sub(event_us);
            if sample <= GAP_CAP_US {
                self.gap_us = match self.gap_us {
                    0 => sample,
                    gap_us => (7 * gap_us + sample + 4) / 8,
                };
            }
        }
        if awaited == 0 {
            self.event_us = None;
        } else if heard || started {
            self.event_us = Some(now_us);
        }
        self.several = awaited > 1;
    }

    /// The time the thread waits to at the latest behind its turn at `now_us`, whose own period is `period_us`: `now_us` inside THE WINDOW and for one outstanding period ahead of it, or from the event on where several requests are awaited, and the period's end elsewhere.
    pub(super) fn within(&self, now_us: u64, period_us: u64) -> u64 {
        let within = now_us.saturating_add(period_us);
        let Some(event_us) = self.event_us else {
            return within;
        };
        let half = self.gap_us / 2;
        let ahead = match self.several {
            true => 0,
            false => half.saturating_sub(OUTSTANDING_PERIOD_US),
        };
        let from = event_us.saturating_add(ahead);
        let length = (2 * self.gap_us).max(half + OUTSTANDING_PERIOD_US);
        let to = event_us.saturating_add(length);
        if (from..to).contains(&now_us) {
            now_us
        } else {
            within
        }
    }
}
