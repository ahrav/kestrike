//! A client at the far end of one owner's wire, on the owner's thread.

use std::cell::RefCell;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::bind::Mappings;
use crate::host::plan::tests::{Upload, put_within};
use crate::host::serve::tests::Wire;
use crate::native::bringup_tests::PEERS;
use crate::native::mock::{Far, MockPort, arrive_on, chain_bytes, inbound};
use crate::native::{StartupReport, Station, stations};
use crate::net::link::{Faults, LinkEnd, Net, network};
use crate::net::owner_tests::{OWNER, client_config, collect, configured_client};
use crate::net::{
    Client, ClientConfig, Datagrams, FRAME_OVERHEAD, Outcome, PacketLease, PacketPool, Received,
    Releases, RequestId, SessionState, ShardRoutes, UploadOutcome, sources,
};
use crate::storage::owner_fixture::arena;
use crate::storage::{BootClock, EngineBudget, PacketLayout, ServingClock};

const ARRIVING: usize = 7;
const WAIT_US: u64 = 600_000_000;

pub(super) struct Errand {
    pub(super) card: Mappings,
    pub(super) key: [u8; 32],
    pub(super) object: Vec<u8>,
    got: Mutex<Got>,
}

#[derive(Debug, Default, Clone)]
pub(super) struct Got {
    pub(super) function: String,
    pub(super) session: bool,
    pub(super) filled: Option<UploadOutcome>,
    pub(super) read: Option<Outcome>,
    pub(super) bytes: Vec<u8>,
}

impl Errand {
    pub(super) fn new(card: Mappings, key: [u8; 32], object: Vec<u8>) -> Self {
        Self {
            card,
            key,
            object,
            got: Mutex::default(),
        }
    }

    pub(super) fn got(&self) -> MutexGuard<'_, Got> {
        self.got.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Caller {
    errands: Arc<[Errand]>,
    owner: usize,
    local: Station,
    peer: Station,
    layout: PacketLayout,
    client: Client<'static, LinkEnd<'static>>,
    net: Rc<RefCell<Net<'static>>>,
    link: LinkEnd<'static>,
    pool: &'static PacketPool<'static>,
    clock: BootClock,
    turn: u64,
    upload: Upload,
    read: Option<RequestId>,
}

fn leaked<T>(value: T) -> &'static T {
    Box::leak(Box::new(value))
}

pub(super) fn far(
    errands: Arc<[Errand]>,
    (owner, port): (usize, u16),
    report: &StartupReport,
    layout: PacketLayout,
) -> Far {
    let errand = &errands[owner];
    errand.got().function.clone_from(&report.bdf);
    let (local, peers) = stations(&errand.card, port, &PEERS).unwrap();
    let pool = || leaked(leaked(Wire::new()).pool());
    let (end, link, net) = network(64, 8400, 90, [Faults::default(); 2]);
    let budget = || EngineBudget::new(1 << 20);
    let releases = leaked(Releases::new(4, &mut budget()).unwrap());
    let slots = sources(leaked(arena(8)), 6, &mut budget()).unwrap();
    let nonce = move |nonce: &mut [u8; 16]| {
        nonce[0] = 1 + owner as u8;
        Ok(())
    };
    let config = ClientConfig {
        endpoint: OWNER.endpoint + owner as u32,
        ..client_config(0)
    };
    let routes = ShardRoutes::new(NonZeroU32::new(8).unwrap(), &mut budget()).unwrap();
    let (kept, routes) = (pool(), Arc::new(routes));
    let mut caller = Caller {
        owner,
        local,
        peer: peers[0],
        layout,
        client: configured_client(0, config, kept, releases, end, slots, nonce, routes),
        net,
        link,
        pool: pool(),
        clock: BootClock::default(),
        turn: 0,
        upload: None,
        read: None,
        errands,
    };
    Box::new(move |port| caller.turn(port))
}

impl Caller {
    fn turn(&mut self, port: &mut MockPort) {
        for head in port.take_accepted() {
            let chain = chain_bytes(head);
            let sent = chain[..6] == self.peer.mac && chain[6..12] == self.local.mac;
            if sent && chain[26..30] == self.local.ip {
                self.net.borrow_mut().inject(0, &chain[FRAME_OVERHEAD..]);
            }
        }
        port.complete();
        self.turn += 1;
        self.net.borrow_mut().advance(self.turn);
        let now = self.clock.now_us().expect("the boot clock");
        self.asks(now);
        let _polled = self.client.poll(now);
        let mut leases: [Option<PacketLease<'_>>; ARRIVING] = Default::default();
        let mut read = [Received::default(); ARRIVING];
        let free = ARRIVING.saturating_sub(port.arriving.len());
        let taken = (self.link).receive(self.pool, &mut leases[..free], &mut read[..free]);
        for lease in leases.iter().take(taken.unwrap()).flatten() {
            let (frame, meta) = inbound(&self.local, &self.peer, lease.bytes());
            let receive = port.receive.expect("the port's receive pool");
            let headroom = spdk_sys::RTE_PKTMBUF_HEADROOM as u16;
            let arrived = arrive_on(receive, self.layout, &frame, meta, headroom);
            port.arriving.push(arrived);
        }
    }

    fn asks(&mut self, now: u64) {
        let errand = &self.errands[self.owner];
        match self.client.state() {
            SessionState::Active => errand.got().session = true,
            SessionState::Opening => return,
            SessionState::Idle | SessionState::Failed => return self.client.session(now),
        }
        let filled = |errand: &Errand| errand.got().filled == Some(UploadOutcome::Published);
        if !filled(errand) {
            let (named, object) = ((errand.key, 0), (&errand.object[..], 60_000, WAIT_US));
            let (outcome, _) = put_within(&mut self.client, &mut self.upload, named, object, now);
            if outcome.is_some() {
                errand.got().filled = outcome;
            }
            return;
        }
        if errand.got().read.is_some() || !self.errands.iter().all(filled) {
            return;
        }
        let Some(id) = self.read else {
            let room = 1 << 20;
            self.read = self.client.get(errand.key, 0, room, now, WAIT_US).ok();
            return;
        };
        let mut got = errand.got();
        collect(&mut self.client, id, &mut got.bytes);
        got.read = self.client.outcome(id);
    }
}
