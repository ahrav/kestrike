//! The closed loop of the load phase, the read-back and the saturation phase: a request starts
//! while fewer than `concurrency` are in flight, so the loop never holds more, and holds that many
//! wherever the client admits every request.

use std::io::Write;

use super::client::Client;
use super::driver::{Fill, Flight, Flights, Run, Stop};
use super::samples::{Op, Phase, Row};
use super::tape::Request;

impl<C: Client, W: Write> Run<'_, C, W> {
    /// Runs the requests `next(at, now_us)` for `at` from 0, in that order, and ends at the first
    /// answer of none that `next` gives while no request is in flight and no fill is kept; an
    /// answer of none with a request in flight is asked again behind the next turn. The load puts
    /// each request's content and the other loops GET it. A request the client answers `busy` is
    /// offered again on the next turn; a fill is kept with its content and offered again as it
    /// stands, so `next` is not asked for it a second time. Row `at` of `rows` is request `at`,
    /// with `intended_us` and `attempted_us` equal to its `start_us`; a read-back sets no row. A
    /// fill's `start_us` is read behind the generation of its content.
    /// In the saturation `next` gives no request once the phase's span has passed or the phase
    /// has admitted its row budget, so a GET the
    /// client answered `busy` in the span's last turn is not offered again: with no request in
    /// flight, the loop asks `next` for the place of that GET once more ahead of the turn and ends
    /// where it gives none.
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
            // Whether the offers of this pass ended at an answer of none.
            let mut ended = false;
            while flights.len() < concurrency {
                // A kept fill is offered again as it stands, and the selector is asked for a
                // place that holds none. A fill's stamps are read behind the generation of its
                // content.
                let (request, fill, start_us) = match kept.take() {
                    Some(fill) => (fill.request(), Some(fill), self.now()),
                    None => {
                        let asked_us = self.now();
                        let Some(request) = next(at, asked_us) else {
                            ended = true;
                            break;
                        };
                        match op {
                            Op::Get => (request, None, asked_us),
                            Op::Fill => (request, Some(self.fill(request)), self.now()),
                        }
                    }
                };
                let token = match fill {
                    None => self.get(request),
                    Some(fill) => match self.put(fill) {
                        Ok(token) => Some(token),
                        Err(fill) => {
                            kept = Some(fill);
                            None
                        }
                    },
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
                    in_flight: flights.len() as u64 + 1,
                };
                flights.insert(token, flight);
                at += 1;
            }
            // With no request in flight and no fill kept, the offers ended at an answer of none
            // or at a GET the client answered `busy`, whose place `next` is asked for once more.
            let idle = flights.is_empty() && kept.is_none();
            if idle && (ended || next(at, self.now()).is_none()) {
                return Ok(());
            }
            self.turn(phase, &mut flights, rows)?;
        }
    }
}
