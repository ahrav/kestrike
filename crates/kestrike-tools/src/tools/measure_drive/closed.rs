//! The closed loop of the load phase, the read-back and the saturation phase: a request starts
//! while fewer than `concurrency` are in flight, so the loop never holds more, and holds that many
//! wherever the client admits every request.

use std::io::Write;

use super::client::Client;
use super::driver::{Fill, Flight, Flights, Run, Stop};
use super::samples::{Op, Phase, Row};
use super::tape::Request;

impl<C: Client, W: Write> Run<'_, C, W> {
    /// Runs the requests `next(at, now_us)` for `at` from 0, in that order, until `next` gives
    /// none and no request is in flight. The load puts each request's content and the other loops
    /// GET it. A request the client answers `busy` is offered again on the next turn; a fill is
    /// kept with its content and offered again as it stands, so `next` is not asked for it a
    /// second time. Row `at` of `rows` is request `at`, with `intended_us` and `attempted_us`
    /// equal to its `start_us`; a read-back sets no row. A fill's `start_us` is read behind the
    /// generation of its content.
    /// In the saturation `next` gives no request once the phase's span has passed, so a GET the
    /// client answered `busy` in the span's last turn is not offered again.
    ///
    /// # Errors
    ///
    /// The stop of [`Run::turn`].
    pub(super) fn closed<'t>(
        &mut self,
        phase: Phase,
        concurrency: usize,
        next: impl Fn(usize, u64) -> Option<&'t Request>,
        rows: &mut Vec<Option<Row>>,
    ) -> Result<(), Stop> {
        let op = match phase {
            Phase::Load => Op::Fill,
            Phase::Steady | Phase::ReadBack | Phase::Saturation => Op::Get,
        };
        let mut flights = Flights::new();
        let mut at = 0;
        // The fill the client answered `busy`, kept with its content for its next offer.
        let mut kept: Option<Fill<'t>> = None;
        loop {
            while flights.len() < concurrency {
                let mut start_us = self.now();
                let waiting = kept.take();
                let again = waiting.as_ref().map(|fill| fill.request);
                let Some(request) = again.or_else(|| next(at, start_us)) else {
                    break;
                };
                let token = match op {
                    Op::Get => self.get(request),
                    Op::Fill => {
                        let fill = waiting.unwrap_or_else(|| self.fill(request));
                        start_us = self.now();
                        match self.put(fill) {
                            Ok(token) => Some(token),
                            Err(fill) => {
                                kept = Some(fill);
                                None
                            }
                        }
                    }
                };
                let Some(token) = token else {
                    break;
                };
                let flight = Flight {
                    at,
                    op,
                    request,
                    intended_us: start_us,
                    attempted_us: start_us,
                    start_us,
                };
                flights.insert(token, flight);
                at += 1;
            }
            if flights.is_empty() && kept.is_none() && next(at, self.now()).is_none() {
                return Ok(());
            }
            self.turn(phase, &mut flights, rows)?;
        }
    }
}
