//! The client of a tenure's owner: the product's wire client over the client's end of the owner's memory link. It lives
//! on the owner's thread, where the tenure's watch turns it.

use std::num::NonZeroU32;
use std::sync::Arc;

use super::super::cell::owner::Cut;
use crate::net::link::LinkEnd;
use crate::net::owner_tests::{PRINCIPALS, configured_client, packet_arena};
use crate::net::{
    Client, ClientConfig, FetchConfig, OwnerConfig, PacketPool, Releases, SessionState,
    ShardRoutes, UploadConfig,
};
use crate::storage::owner_fixture::{TestPlatform, arena};
use crate::storage::{BufferArena, EngineBudget, PoolKind, contain};

/// Datagrams that one poll of the client receives at most, and request frames that it stages at most.
const BATCH: u32 = 8;
const PACKET_LEN: u32 = 16_384;

/// The configuration of a client that fills the session which `owner` admits: its slots and its window are the owner's.
/// Its receive boxes back a whole window for each of those slots, so a get of an admitted slot never waits for one.
fn config(owner: &OwnerConfig) -> ClientConfig {
    ClientConfig {
        endpoint: owner.endpoint,
        principal: PRINCIPALS[0],
        caps: owner.caps,
        fetch: FetchConfig {
            retry_us: 3_000,
            attempts: 30,
            window: owner.caps.window,
            boxes: owner.caps.slots * owner.caps.window,
        },
        upload: UploadConfig {
            retry_us: 3_000,
            attempts: 20,
        },
        bootstrap_retry_us: 20_000,
        bootstrap_attempts: 50,
        batch: BATCH,
    }
}

/// What a client borrows for its life.
pub(super) struct Memory {
    config: ClientConfig,
    packets: BufferArena<TestPlatform>,
    /// One source buffer for each fragment that the owner grants a PUT ahead of its receipt, for all PUTs that it admits.
    sources: BufferArena<TestPlatform>,
    releases: Releases,
}

impl Memory {
    /// The memory of a client of the owner that `owner` configures.
    ///
    /// # Errors
    ///
    /// The cut names an arena that does not map, or the refused release board.
    pub(super) fn new(owner: &OwnerConfig) -> Result<Self, Cut> {
        let config = config(owner);
        let releases = Releases::new(config.caps.slots, &mut EngineBudget::unlimited())
            .map_err(|error| Cut::new(format!("client: releases {error:?}")))?;
        // The fixtures' arenas panic where they do not map.
        contain(|| Self {
            packets: packet_arena(config.fetch.boxes + BATCH, PACKET_LEN),
            sources: arena(owner.put.puts * owner.put.window),
            releases,
            config,
        })
        .map_err(|_| Cut::new("client: an arena does not map"))
    }

    /// The client's receive pool, which keeps one batch from its data.
    pub(super) fn pool(&self) -> Result<PacketPool<'_>, Cut> {
        PacketPool::new(&self.packets, PoolKind::PacketReceive, BATCH)
            .map_err(|error| Cut::new(format!("client: packets {error:?}")))
    }
}

/// The product's client with one session to the owner at the far end of its link.
pub(super) struct TapeClient<'m> {
    client: Client<'m, LinkEnd<'m>>,
}

impl<'m> TapeClient<'m> {
    /// A client over `link`, idle until its first [`turn`](Self::turn).
    ///
    /// # Errors
    ///
    /// The cut names the refused routes or sources, or an initialization that panicked, as the fixture's does where the
    /// product's client refuses it.
    pub(super) fn new(
        (memory, pool): (&'m Memory, &'m PacketPool<'m>),
        link: LinkEnd<'m>,
    ) -> Result<Self, Cut> {
        let mut budget = EngineBudget::unlimited();
        let routes = ShardRoutes::new(NonZeroU32::MIN, &mut budget)
            .map_err(|error| Cut::new(format!("client: routes {error:?}")))?;
        let count = memory.sources.config().pool(PoolKind::ReadResponse).count;
        let sources = crate::net::sources(&memory.sources, count, &mut budget)
            .map_err(|error| Cut::new(format!("client: sources {error:?}")))?;
        let nonce = |bytes: &mut [u8; 16]| {
            *bytes = crate::net::boot_nonce()?;
            Ok(())
        };
        let (config, releases, routes) = (memory.config, &memory.releases, Arc::new(routes));
        contain(|| configured_client(0, config, pool, releases, link, sources, nonce, routes))
            .map(|client| Self { client })
            .map_err(|_| Cut::new("client: the initialization panicked"))
    }

    /// Whether the client's session stands, so that the owner takes its requests.
    pub(super) fn ready(&self) -> bool {
        self.client.state() == SessionState::Active
    }

    /// One turn of the client at `now_us`, a reading of one clock that never goes back over the client's life. The first
    /// turn asks for the session.
    ///
    /// # Errors
    ///
    /// The cut names a link that failed, or a session that the owner did not open.
    pub(super) fn turn(&mut self, now_us: u64) -> Result<(), Cut> {
        if self.client.state() == SessionState::Idle {
            self.client.session(now_us);
        }
        if let Some(error) = self.client.poll(now_us).failed {
            return Err(Cut::new(format!("client: the link failed, {error:?}")));
        }
        match self.client.state() {
            SessionState::Failed => Err(Cut::new("client: no session")),
            _ => Ok(()),
        }
    }
}
