//! The steady phase: an open loop over the first `rate * steady_s` rows of the tape's open
//! section. Request `i` is intended at the phase's begin plus its row's offset, whatever the client
//! has in flight, and a request the client answers `busy` keeps that intended time.
//!
//! Each turn the driver offers, in the tape's order, every call whose time has come: the GET of a
//! row from its intended time on, and behind a GET that missed the PUT of the same key with the
//! key's content. A call answered `busy` keeps its place and is offered again on the next turn. A
//! fill's row holds its GET's `intended_us`, the first offer of the PUT as `attempted_us`, the
//! admission of the PUT as `start_us` and the turn that reads it published as `end_us`. A fill's
//! content is generated once, behind the turn that read its miss, and kept until the client admits
//! the PUT: an offer of it generates nothing, whatever hits the driver compares meanwhile, and
//! both stamps of an offer are read behind the generation.

use std::collections::BTreeMap;
use std::io::Write;
use std::mem;

use super::client::Client;
use super::driver::{Flight, Flights, Run, Stop};
use super::samples::{Op, Outcome, Phase, Row};
use super::tape::Request;

impl<C: Client, W: Write> Run<'_, C, W> {
    /// Runs `requests` from `begin_us` until every request and every fill has ended, sets row
    /// `2 * i` for request `i` and row `2 * i + 1` for its fill, so a fill stands directly behind
    /// its miss, and returns the requests whose fills the client acknowledged, in the tape's order.
    ///
    /// # Errors
    ///
    /// The stop of [`Run::turn`].
    pub(super) fn steady<'t>(
        &mut self,
        requests: &'t [Request],
        begin_us: u64,
        rows: &mut Vec<Option<Row>>,
    ) -> Result<Vec<&'t Request>, Stop> {
        // The rows whose calls wait for admission, each with the sample clock of its first offer
        // once it has one and, for a fill, its content. An even row is a GET and the odd row
        // behind it its fill.
        let mut waiting: BTreeMap<usize, (Option<u64>, Vec<u8>)> = BTreeMap::new();
        let mut flights = Flights::new();
        let mut due = 0;
        loop {
            let now_us = self.now();
            let come = |request: &Request| begin_us + request.offset_us <= now_us;
            while requests.get(due).is_some_and(come) {
                waiting.insert(2 * due, (None, Vec::new()));
                due += 1;
            }
            waiting.retain(|&at, (attempted_us, content)| {
                let request = &requests[at / 2];
                let op = if at % 2 == 0 { Op::Get } else { Op::Fill };
                let start_us = self.now();
                let attempted_us = *attempted_us.get_or_insert(start_us);
                let token = match op {
                    Op::Get => self.get(request),
                    Op::Fill => self.put(request, content),
                };
                let Some(token) = token else {
                    return true;
                };
                if op == Op::Fill {
                    self.spare(mem::take(content));
                }
                let flight = Flight {
                    at,
                    op,
                    request,
                    intended_us: begin_us + request.offset_us,
                    attempted_us,
                    start_us,
                };
                flights.insert(token, flight);
                false
            });
            if due == requests.len() && waiting.is_empty() && flights.is_empty() {
                break;
            }
            for missed in self.turn(Phase::Steady, &mut flights, rows)? {
                let content = self.content(&requests[missed / 2]);
                waiting.insert(missed + 1, (None, content));
            }
        }
        let acked = |(at, row): (usize, &Option<Row>)| {
            let acked = row.as_ref()?.outcome == Outcome::Acked;
            acked.then(|| &requests[at / 2])
        };
        Ok(rows.iter().enumerate().filter_map(acked).collect())
    }
}
