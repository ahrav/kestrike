//! The closed loop of the load phase, the read-back and the saturation phase: a request starts
//! while fewer than `concurrency` are in flight, so the loop never holds more, and holds that many
//! wherever the client admits every request.

use std::io::Write;

use super::client::Client;
use super::driver::{Flight, Flights, Run, Stop};
use super::samples::{Op, Phase, Row};
use super::tape::Request;

impl<C: Client, W: Write> Run<'_, C, W> {
    /// Runs the requests `next(at, now_us)` for `at` from 0, in that order, until `next` gives
    /// none and no request is in flight. The load puts each request's content and the other loops
    /// GET it. A request the client answers `busy` is offered again on the next turn, a fill with
    /// the content it was first offered with. Row `at` of `rows` is request `at`, with
    /// `intended_us` and `attempted_us` equal to its `start_us`. A fill's `start_us` is read
    /// behind the generation of its content.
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
        // The content of the fill the client answered `busy`, kept for that fill's next offer.
        let mut kept = None;
        loop {
            while flights.len() < concurrency {
                let mut start_us = self.now();
                let Some(request) = next(at, start_us) else {
                    break;
                };
                let token = match op {
                    Op::Get => self.get(request),
                    Op::Fill => {
                        let content = kept.take().unwrap_or_else(|| self.content(request));
                        start_us = self.now();
                        let token = self.put(request, &content);
                        match token {
                            Some(_) => self.spare(content),
                            None => kept = Some(content),
                        }
                        token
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
            if flights.is_empty() && next(at, self.now()).is_none() {
                return Ok(());
            }
            self.turn(phase, &mut flights, rows)?;
        }
    }
}
