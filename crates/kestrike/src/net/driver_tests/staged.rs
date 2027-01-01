//! A transport of two endpoints over one link end, for the cases that stage what one receive call does with the frames it draws.
//!
//! Invariants owned by this module:
//!
//! - ONE QUEUE: every receive draws from the link end's one queue, and a datagram is the first endpoint's unless the case staged the call that draws it.
//! - A STAGE LASTS ONE CALL: the receive call behind [`Stage::Refuse`] or [`Stage::Beside`] takes the stage, and the next call passes what it draws.
//! - THE COUNT IS THE LINK END'S: [`Datagrams::rx_drawn`] gives the link end's count, which holds a frame this transport refused, as the seam requires of a transport that wraps another.
//! - NO OWNER STANDS AT THE SECOND ENDPOINT: a send to it is taken whole and carried nowhere, so its client's openings draw no answer.

use std::cell::Cell;
use std::rc::Rc;

use crate::net::datagram::{DatagramError, Datagrams, Outgoing, PeerId, Received};
use crate::net::link::LinkEnd;
use crate::net::packet::{PacketLease, PacketPool};

use super::Carrier;

/// What [`Staged`] does with the frames its next receive call draws.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Stage {
    /// Hands each on as the link end gave it: a datagram of the first endpoint.
    #[default]
    Pass,
    /// Refuses each inside the receive and returns none, as a transport does whose own checks refuse every frame of a call.
    Refuse,
    /// Attributes each to the second endpoint, as a transport of one queue does with another peer's frames.
    Beside,
}

/// The carrier of a scene whose case stages a receive call through `.0`.
pub(super) struct Staging(pub(super) Rc<Cell<Stage>>);

impl Carrier for Staging {
    const ENDPOINTS: usize = 2;
    type Over<'m> = Staged<'m>;

    fn over<'m>(self, end: LinkEnd<'m>) -> Staged<'m> {
        Staged { end, stage: self.0 }
    }
}

/// The transport: the scene's link end behind the stage its case sets.
pub(super) struct Staged<'m> {
    end: LinkEnd<'m>,
    stage: Rc<Cell<Stage>>,
}

impl Staged<'_> {
    /// Whether `batch` goes to the second endpoint, whose datagrams are carried nowhere. A port hands one call the datagrams of one endpoint.
    fn beside(batch: &[Outgoing<'_, '_>]) -> bool {
        batch.first().is_some_and(|first| first.peer != PeerId(0))
    }
}

impl<'m> Datagrams<'m> for Staged<'m> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'m>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        let got = self.end.receive(pool, into, meta)?;
        match self.stage.take() {
            Stage::Pass => Ok(got),
            Stage::Refuse => {
                // Each refused frame's buffer returns to the pool here, so the slots stand empty as the call found them.
                into[..got].fill_with(|| None);
                Ok(0)
            }
            Stage::Beside => {
                for entry in &mut meta[..got] {
                    entry.peer = Some(PeerId(1));
                }
                Ok(got)
            }
        }
    }

    fn rx_ring(&self) -> u32 {
        self.end.rx_ring()
    }

    fn rx_drawn(&self) -> u64 {
        self.end.rx_drawn()
    }

    fn reclaim(&mut self) {
        self.end.reclaim();
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'm>]) -> Result<usize, DatagramError> {
        if Self::beside(batch) {
            return Ok(batch.len());
        }
        self.end.send(batch)
    }

    fn send_counted(
        &mut self,
        batch: &[Outgoing<'_, 'm>],
        resends: &[u8],
    ) -> Result<usize, DatagramError> {
        if Self::beside(batch) {
            return Ok(batch.len());
        }
        self.end.send_counted(batch, resends)
    }
}
