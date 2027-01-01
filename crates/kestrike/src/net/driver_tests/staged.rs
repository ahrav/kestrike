//! A transport of two endpoints over one link end, for the cases that stage what one receive call does with the frames it draws.
//!
//! Invariants owned by this module:
//!
//! - ONE QUEUE: every receive draws from the link end's one queue, and a datagram is the first endpoint's unless the case staged the call that draws it.
//! - A STAGE LASTS ONE CALL: the receive call behind [`Stage::Refuse`] or [`Stage::Beside`] takes the stage on its entry, ahead of its draw, so the next call passes what it draws also behind a draw that failed.
//! - A REFUSAL WRITES NO SLOT OF ITS CALLER: the refused frames are drawn into slots of the call's own, and the caller's leases and their metadata stand as the call found them.
//! - A STAGED CALL LEAVES ITS REPORT: [`Staging::gave`] holds what the latest call behind a stage other than [`Stage::Pass`] drew and returned, where its draw succeeded, which a case holds its stage to.
//! - THE COUNT IS THE LINK END'S: [`Datagrams::rx_drawn`] gives the link end's count, which holds a frame this transport refused, as the seam requires of a transport that wraps another.
//! - NO OWNER STANDS AT THE SECOND ENDPOINT: a send to it is taken whole and carried nowhere, so its client's openings draw no answer.

use std::cell::Cell;
use std::rc::Rc;

use crate::net::datagram::{DatagramError, Datagrams, Outgoing, PeerId, Received};
use crate::net::link::LinkEnd;
use crate::net::packet::{PacketLease, PacketPool};

use super::Carrier;

/// The slots a refusing call draws into, which bound the batch of a scene over [`Staged`].
const OWN_SLOTS: usize = 64;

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

/// What one staged receive call gave: the frames it drew from the link end, by the rise of the link end's count across its draw, the datagrams it returned to its caller, and how many of those it attributed to the second endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Gave {
    pub(super) drawn: u64,
    pub(super) returned: usize,
    pub(super) second: usize,
}

/// What a case shares with the transport of its scene.
#[derive(Default)]
pub(super) struct Staging {
    /// What the next receive call does with the frames it draws.
    pub(super) stage: Cell<Stage>,
    /// What the latest staged call gave; `None` until one ran.
    pub(super) gave: Cell<Option<Gave>>,
}

impl Carrier for Rc<Staging> {
    const ENDPOINTS: usize = 2;
    type Over<'m> = Staged<'m>;

    fn over<'m>(self, end: LinkEnd<'m>) -> Staged<'m> {
        Staged { end, staging: self }
    }
}

/// The transport: the scene's link end behind the stage its case sets.
pub(super) struct Staged<'m> {
    end: LinkEnd<'m>,
    staging: Rc<Staging>,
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
        let stage = self.staging.stage.take();
        let before = self.end.rx_drawn();
        let returned = match stage {
            Stage::Pass => return self.end.receive(pool, into, meta),
            Stage::Refuse => {
                // The call's own slots, on its stack, as many as the caller's: each refused frame's buffer returns to the pool where they drop.
                let room = into.len().min(meta.len());
                let mut leases: [Option<PacketLease<'p>>; OWN_SLOTS] = [const { None }; OWN_SLOTS];
                let mut refused = [Received::default(); OWN_SLOTS];
                self.end
                    .receive(pool, &mut leases[..room], &mut refused[..room])?;
                0
            }
            Stage::Beside => {
                let got = self.end.receive(pool, into, meta)?;
                for entry in &mut meta[..got] {
                    entry.peer = Some(PeerId(1));
                }
                got
            }
        };
        let second = |entry: &&Received| entry.peer == Some(PeerId(1));
        self.staging.gave.set(Some(Gave {
            drawn: self.end.rx_drawn() - before,
            returned,
            second: meta[..returned].iter().filter(second).count(),
        }));
        Ok(returned)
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
