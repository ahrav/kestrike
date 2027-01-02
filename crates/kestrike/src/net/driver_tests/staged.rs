//! A transport of two endpoints over one link end, for the cases that stage what each receive call of a turn does with the frames it draws and that count a turn's receive calls.
//!
//! Invariants owned by this module:
//!
//! - ONE QUEUE: every receive draws from the link end's one queue, and a datagram is the first endpoint's unless the case staged the call that draws it.
//! - A STAGE LASTS ONE CALL: each receive call takes the first stage of [`Staging::stages`] on its entry, ahead of its draw, so the next call takes the next one also behind a draw that failed and behind a call that a latched reset kept from drawing, and a call that finds no stage passes what it draws.
//! - A REFUSAL WRITES NO SLOT OF ITS CALLER: the refused frames are drawn into slots of the call's own, and the caller's leases and their metadata stand as the call found them.
//! - EVERY CALL LEAVES ITS REPORT: [`Staging::gave`] holds, in call order, what each receive call whose draw succeeded drew and returned, a call that passed its frames among them, so its length is the count of those calls since a case last took it.
//! - THE COUNT IS THE LINK END'S: [`Datagrams::rx_drawn`] gives the link end's count, which holds a frame this transport refused, as the seam requires of a transport that wraps another.
//! - NO OWNER STANDS AT THE SECOND ENDPOINT: a send to it is taken whole and carried nowhere, so its client's openings draw no answer.
//! - EVERY RECEIVE IS COUNTED AT ITS START: [`Staging::windows`] gains, at each reclaim, the count of the receive calls entered since the reclaim before it, a call that failed or drew nothing among them. A turn makes one reclaim for each endpoint behind its one receive, a further turn of a call as its first, so the list reads the receive calls turn by turn.
//! - A RESET THAT A RECLAIM READ STANDS UNTIL ITS RECOVERY: once a case arms [`Staging::reset`], the next reclaim reads the reset and makes no reclaim of the link end, and from there each receive draws nothing, each send of either endpoint is answered [`DatagramError::RecoveryDue`] with nothing offered to the link end, and [`Datagrams::recovery_due`] answers true, until the case runs [`Staging::recover`] behind the driver's call. These are the answers of the hardware transport's burst between a reset that its cleanup half read and the recovery that its caller runs behind the turn.
//! - A RECLAIM THAT RECOVERS SAYS SO UNTIL THE NEXT: where a case sets [`Reset::Recovers`], the next reclaim makes the link end's reclaim and answers [`Datagrams::recovered`] true from its return to the head of the reclaim behind it, as a transport does whose whole reclaim runs its recovery inside its caller's call.
//! - EVERY SEND IS LISTED: [`Staging::sent`] holds, in order, the kind of each datagram a send call was offered for the first endpoint and whether the link end took it.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use crate::net::datagram::{DatagramError, Datagrams, Outgoing, PeerId, Received};
use crate::net::frame::KIND_AT;
use crate::net::link::LinkEnd;
use crate::net::packet::{PacketLease, PacketPool};

use super::Carrier;

/// The slots a refusing call draws into, which bound the batch of a scene over [`Staged`].
const OWN_SLOTS: usize = 64;

/// What [`Staged`] does with the frames one receive call draws.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Stage {
    /// Hands each on as the link end gave it: a datagram of the first endpoint.
    #[default]
    Pass,
    /// Refuses each inside the receive and returns none, as a transport does whose own checks refuse every frame of a call.
    Refuse,
    /// Attributes each to the second endpoint, as a transport of one queue does with another peer's frames.
    Beside,
    /// Draws into half of the slots its caller offers and hands those on, as a transport does whose own batch is half its caller's, while more stands ready.
    Half,
}

/// Where a scripted reset of the transport's port stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Reset {
    /// The port runs.
    #[default]
    Running,
    /// The next reclaim reads a reset.
    Armed,
    /// A reclaim read the reset, and no recovery has answered it.
    Read,
    /// The next reclaim recovers the port inside its own call, as a transport does whose reclaim is whole.
    Recovers,
}

/// What one receive call gave: the frames it drew from the link end, by the rise of the link end's count across its draw, the datagrams it returned to its caller, and how many of those it attributed to the second endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Gave {
    pub(super) drawn: u64,
    pub(super) returned: usize,
    pub(super) second: usize,
}

/// What a case shares with the transport of its scene.
#[derive(Default)]
pub(super) struct Staging {
    /// What the next receive calls do with the frames they draw, the next call's stage first.
    pub(super) stages: RefCell<VecDeque<Stage>>,
    /// What each receive call gave, in call order, since a case last took the list.
    pub(super) gave: RefCell<Vec<Gave>>,
    /// The receive calls entered since the last reclaim, counted at each call's start.
    entered: Cell<u32>,
    /// At each reclaim, the receive calls entered since the reclaim before it.
    pub(super) windows: RefCell<Vec<u32>>,
    /// The scripted reset of the port.
    pub(super) reset: Cell<Reset>,
    /// Whether the latest reclaim recovered the port inside its call.
    recovered: Cell<bool>,
    /// The kind byte of each datagram a send call was offered for the first endpoint, in order, and whether the link end took it.
    pub(super) sent: RefCell<Vec<(Option<u8>, bool)>>,
}

impl Staging {
    /// The recovery that the transport's caller runs behind the driver's call: the port runs again.
    pub(super) fn recover(&self) {
        self.reset.set(Reset::Running);
    }

    /// Lists each datagram of `batch`, a send call's for the first endpoint, with whether `answer` says the link end took it, and gives `answer` back.
    fn list(
        &self,
        batch: &[Outgoing<'_, '_>],
        answer: Result<usize, DatagramError>,
    ) -> Result<usize, DatagramError> {
        let took = answer.unwrap_or(0);
        let kinds = (batch.iter()).map(|datagram| datagram.header.get(KIND_AT).copied());
        // The list is the case's own and grows outside what a scene counts as the driver's allocations.
        crate::instrument::unmeasured(|| {
            let mut sent = self.sent.borrow_mut();
            sent.extend(kinds.enumerate().map(|(at, kind)| (kind, at < took)));
        });
        answer
    }
}

impl Carrier for Rc<Staging> {
    const ENDPOINTS: usize = 2;
    type Over<'m> = Staged<'m>;

    fn over<'m>(self, end: LinkEnd<'m>) -> Staged<'m> {
        Staged { end, staging: self }
    }
}

/// The transport: the scene's link end behind the stages its case sets.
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
        self.staging.entered.set(self.staging.entered.get() + 1);
        let stage = (self.staging.stages.borrow_mut().pop_front()).unwrap_or_default();
        if self.staging.reset.get() == Reset::Read {
            return Ok(0);
        }
        let before = self.end.rx_drawn();
        let returned = match stage {
            Stage::Pass => self.end.receive(pool, into, meta)?,
            Stage::Refuse => {
                // The call's own slots, on its stack, as many as the caller's: each refused frame's buffer returns to the pool where they drop.
                let room = into.len().min(meta.len());
                let mut leases: [Option<PacketLease<'p>>; OWN_SLOTS] = [const { None }; OWN_SLOTS];
                let mut refused = [Received::default(); OWN_SLOTS];
                self.end
                    .receive(pool, &mut leases[..room], &mut refused[..room])?;
                0
            }
            Stage::Half => {
                let half = into.len().min(meta.len()) / 2;
                self.end
                    .receive(pool, &mut into[..half], &mut meta[..half])?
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
        let gave = Gave {
            drawn: self.end.rx_drawn() - before,
            returned,
            second: meta[..returned].iter().filter(second).count(),
        };
        // The list is the case's own and grows outside what a scene counts as the driver's allocations, as the link's own records do.
        crate::instrument::unmeasured(|| self.staging.gave.borrow_mut().push(gave));
        Ok(returned)
    }

    fn rx_ring(&self) -> u32 {
        self.end.rx_ring()
    }

    fn rx_drawn(&self) -> u64 {
        self.end.rx_drawn()
    }

    fn reclaim(&mut self) {
        let entered = self.staging.entered.replace(0);
        crate::instrument::unmeasured(|| self.staging.windows.borrow_mut().push(entered));
        self.staging.recovered.set(false);
        match self.staging.reset.get() {
            Reset::Running => self.end.reclaim(),
            Reset::Armed => self.staging.reset.set(Reset::Read),
            Reset::Read => {}
            Reset::Recovers => {
                self.end.reclaim();
                self.staging.recovered.set(true);
                self.staging.reset.set(Reset::Running);
            }
        }
    }

    fn recovered(&self) -> bool {
        self.staging.recovered.get()
    }

    fn recovery_due(&self) -> bool {
        self.staging.reset.get() == Reset::Read
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'm>]) -> Result<usize, DatagramError> {
        // The reset stands ahead of the endpoint: the port takes no datagram of either while its recovery is due.
        if self.staging.reset.get() == Reset::Read {
            let due = Err(DatagramError::RecoveryDue);
            return match Self::beside(batch) {
                true => due,
                false => self.staging.list(batch, due),
            };
        }
        if Self::beside(batch) {
            return Ok(batch.len());
        }
        let answer = self.end.send(batch);
        self.staging.list(batch, answer)
    }

    fn send_counted(
        &mut self,
        batch: &[Outgoing<'_, 'm>],
        resends: &[u8],
    ) -> Result<usize, DatagramError> {
        if self.staging.reset.get() == Reset::Read {
            let due = Err(DatagramError::RecoveryDue);
            return match Self::beside(batch) {
                true => due,
                false => self.staging.list(batch, due),
            };
        }
        if Self::beside(batch) {
            return Ok(batch.len());
        }
        let answer = self.end.send_counted(batch, resends);
        self.staging.list(batch, answer)
    }
}
