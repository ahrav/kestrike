//! The steady phase: an open loop over the first `rate * steady_s` rows of the tape's open
//! section. Request `i` is intended at the phase's begin plus its row's offset, whatever the client
//! has in flight, and a request the client answers `busy` keeps that intended time.
//!
//! Each turn the driver offers, in the tape's order, every call whose time has come: the GET of a
//! row from its intended time on, and behind a GET that missed the PUT of the same key with the
//! key's content. A call answered `busy` keeps its place and is offered again on the next turn.
//! Behind those offers the driver reads the clock a second time and offers, ahead of the turn,
//! the GET of each row that came due while it made them, in the tape's order: the content of a
//! fill takes time to generate, and a row that comes due meanwhile waits for no turn. A call is
//! offered once between two turns, so the second reading offers no call a second time, and the
//! first offers of the phase's GETs stand in the tape's order. A
//! fill's row holds its GET's `intended_us`, the first offer of the PUT as `attempted_us`, the
//! admission of the PUT as `start_us` and the turn that hands its decision over as `end_us`,
//! whether the PUT ended published, refused or failed. A fill's
//! content is generated once, at the fill's first offer and ahead of that offer's stamps, and
//! kept with the fill until the client admits the PUT: a later offer of it generates nothing,
//! whatever hits the driver compares meanwhile, and a client that admits each PUT at its first
//! offer is served from one buffer. The phase holds the content of each fill that waits for
//! admission, at the most one object for each miss.
//!
//! Each turn offers every call that waits, also one the client answered `busy` the turn before,
//! so under a backlog the driver's own turn grows with the queue: the time between two client
//! turns holds one offer for each waiting call. The largest lateness of a steady GET's first
//! offer behind its intended send, which the reader of a driver's file states as `lag_us`,
//! measures that lateness alone: it is no measure of a turn's time, of the offers a call took
//! or of a call's wait for a slot.

use std::collections::BTreeMap;
use std::io::Write;

use super::client::Client;
use super::driver::{Fill, Flight, Flights, Run, Stop};
use super::samples::{Op, Phase, Row};
use super::tape::Request;

impl<C: Client, W: Write> Run<'_, C, W> {
    /// Runs `requests` from `begin_us` until every request and every fill has ended, and sets row
    /// `2 * i` for request `i` and row `2 * i + 1` for its fill, so a fill stands directly behind
    /// its miss. The caller has seen that the clock leaves room for the last request's offset.
    ///
    /// # Errors
    ///
    /// The stop of [`Run::turn`].
    pub(super) fn steady(
        &mut self,
        requests: &[Request],
        begin_us: u64,
        rows: &mut Vec<Option<Row>>,
    ) -> Result<(), Stop> {
        // The rows whose calls wait for admission, each with the sample clock of its first offer
        // once it has one and, for a fill the client has answered `busy`, the fill with its
        // content. An even row is a GET and the odd row behind it its fill.
        let mut waiting: BTreeMap<usize, (Option<u64>, Option<Fill<'_>>)> = BTreeMap::new();
        let mut flights = Flights::new();
        let mut due = 0;
        loop {
            // The first row the scans of this pass have yet to offer. The first scan offers
            // every call that waits, and the second the rows that came due while it ran.
            let mut fresh = 0;
            for _ in 0..2 {
                let now_us = self.now();
                let come = |request: &Request| begin_us + request.offset_us <= now_us;
                while requests.get(due).is_some_and(come) {
                    waiting.insert(2 * due, (None, None));
                    due += 1;
                }
                // A scan with no row to offer makes no pass over the waiting calls.
                if waiting.last_key_value().is_none_or(|(at, _)| *at < fresh) {
                    continue;
                }
                waiting.retain(|&at, (attempted_us, kept)| {
                    if at < fresh {
                        return true;
                    }
                    let request = &requests[at / 2];
                    let op = if at % 2 == 0 { Op::Get } else { Op::Fill };
                    // A fill's content is generated at its first offer, ahead of the offer's
                    // stamps.
                    let fill =
                        (op == Op::Fill).then(|| kept.take().unwrap_or_else(|| self.fill(request)));
                    let start_us = self.now();
                    let attempted_us = *attempted_us.get_or_insert(start_us);
                    let token = match fill {
                        None => self.get(request),
                        Some(fill) => match self.put(fill) {
                            Ok(token) => Some(token),
                            Err(fill) => {
                                *kept = Some(fill);
                                None
                            }
                        },
                    };
                    let Some(token) = token else {
                        return true;
                    };
                    let flight = Flight {
                        at,
                        op,
                        request,
                        intended_us: begin_us + request.offset_us,
                        attempted_us,
                        start_us,
                        in_flight: flights.len() as u64 + 1,
                    };
                    flights.insert(token, flight);
                    false
                });
                fresh = 2 * due;
            }
            if due == requests.len() && waiting.is_empty() && flights.is_empty() {
                break;
            }
            for missed in self.turn(Phase::Steady, &mut flights, rows)? {
                waiting.insert(missed + 1, (None, None));
            }
        }
        Ok(())
    }
}
