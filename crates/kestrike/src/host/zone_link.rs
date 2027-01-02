//! The zone link setting of a lab owner's configuration: the values by which the host agent of a supervisor
//! takes part in its zone, and the detector bounds that agent runs under.
//!
//! A configuration states the setting whole or not at all (`config`). With none, a supervisor's agent hears
//! no other host. With one, it is the agent of host [`ZoneLink::host`] in the zone whose hosts the state
//! directory's peers file lists, it binds the port [`ZoneLink::port`], it reads the zone's shard records from
//! the store directory [`ZoneLink::store`], and its detector runs under [`ZoneLink::watch`]. The host's
//! number and the store's directory are values of the setting only while a lab owner's own store names one
//! host and is read by one: a configuration that states its host and its zone's table brings both, and the
//! two values leave the setting with it.
//!
//! Invariants owned by this module:
//!
//! - RULES-AT-LOAD: [`ZoneLink::new`] returns a setting only where every rule of [`LinkRule`] holds, so a
//!   start that states a setting which breaks one ends at the configuration's load with that rule's name, and
//!   no agent runs under bounds a rule refuses. The rules are the detector's own (`DetectBounds::validate`,
//!   `WatchBounds::validate` and `ArbiterBounds::validate`, which the constructor calls and whose refusals it
//!   names), the agent's bound on its sync gap, and three that no core holds: a window and a jitter of 2 s
//!   together at the most, since an owner counts a peer's store read only while it is at most 10 s old; a
//!   jitter of two turns of the supervisor's loop at the least, since a heartbeat leaves and is admitted on
//!   a turn of that loop; and a zone's silent window above two detector windows and twice the status
//!   staleness bound, the two terms of a standing refusal's age that a host's own setting states. The
//!   silent window is the zone service's, which this host cannot read: the setting states it, and the other
//!   terms of that age, a standby's longest local record read, the longest gap between two turns of an
//!   agent, the report gap and the service's tick, stay with the operator's comparison.
//! - RATIOS-FIXED: every bound the setting does not state follows from the window by a fixed ratio
//!   ([`ZoneLink::watch`]), and the quorum is the arbiter's least, [`QUORUM_MIN`], which no setting lowers.
//!   The hosts of a zone answer each other's asks by their own bounds, so they state one setting.
//!
//! The setting carries no safety: it moves when a nomination appears, and the takeover's compare-and-swap
//! on the shard record decides (DETECTION-CARRIES-NO-SAFETY of `agent`). A window or a count stated short
//! for a run shows a loss sooner than a zone under longer values does.

use std::path::PathBuf;

use super::agent::{RESTART_GRACE_US, SELF_SUSPECT, STALE_US};
use crate::failover::arbiter::{ArbiterBounds, QUORUM_MIN};
use crate::failover::detect::host::{MAX_PROBERS, SyncBounds, WatchBounds, WatchRefusal};
use crate::failover::detect::{DetectBounds, DetectRefusal};
use crate::failover::records::Host;

/// The longest sleep of one turn of the supervisor's loop, 50 ms: the loop gives its agent a turn at least
/// that often while no write of a turn holds it.
pub const TURN_US: u64 = 50_000;

/// The most a window and its jitter come to together, 2 s.
pub const WINDOW_AND_JITTER_US: u64 = 2_000_000;

/// The most hosts the peers file of a linked agent lists, and the size of its detector's peer table.
pub const HOSTS: usize = 256;

/// The most shard records one sync of a linked agent lists.
pub const SHARDS: usize = 128;

/// The rule a zone link setting breaks (RULES-AT-LOAD), in the order [`ZoneLink::new`] holds them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkRule {
    /// The window is above zero.
    Window,
    /// The suspicion's count is 2 or more.
    Threshold,
    /// The count times the window is above the clock-error bound, the jitter and one window together.
    Timing,
    /// The window and the jitter come to [`WINDOW_AND_JITTER_US`] at the most.
    WindowAndJitter,
    /// The jitter is two turns of the supervisor's loop, twice [`TURN_US`], at the least.
    LinkTurn,
    /// The sync period is above zero, and the period and the jitter together stay below the restart grace.
    Sync,
    /// The zone's silent window is above two detector windows and twice the status staleness bound.
    SilentWindow,
    /// A bound the ratios derive is one a core refuses: a window of one microsecond halves to a holder
    /// grace of zero.
    Bounds,
}

/// One zone link setting that passed every rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneLink {
    host: Host,
    port: u16,
    store: PathBuf,
    window_us: u64,
    jitter_us: u64,
    suspicion: u32,
    sync_us: u64,
    silent_us: u64,
    clock_error_us: u64,
}

/// The values a configuration states for its zone link, as the loader read them, with the clock-error bound
/// of the same file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stated {
    pub host: Host,
    pub port: u16,
    pub store: PathBuf,
    pub window_us: u64,
    pub jitter_us: u64,
    pub suspicion: u32,
    pub sync_us: u64,
    pub silent_us: u64,
    pub clock_error_us: u64,
}

impl ZoneLink {
    /// The setting `stated` gives, where it keeps every rule.
    ///
    /// # Errors
    ///
    /// The first rule of [`LinkRule`] the values break, in that enum's order.
    pub fn new(stated: Stated) -> Result<Self, LinkRule> {
        let Stated {
            host,
            port,
            store,
            window_us,
            jitter_us,
            suspicion,
            sync_us,
            silent_us,
            clock_error_us,
        } = stated;
        let link = Self {
            host,
            port,
            store,
            window_us,
            jitter_us,
            suspicion,
            sync_us,
            silent_us,
            clock_error_us,
        };
        let watch = link.watch();
        match watch.detect.validate() {
            Err(DetectRefusal::Window) => return Err(LinkRule::Window),
            Err(DetectRefusal::Threshold) => return Err(LinkRule::Threshold),
            Err(DetectRefusal::Timing) => return Err(LinkRule::Timing),
            Err(_) => return Err(LinkRule::Bounds),
            Ok(_) => {}
        }
        if window_us.saturating_add(jitter_us) > WINDOW_AND_JITTER_US {
            return Err(LinkRule::WindowAndJitter);
        }
        if jitter_us < 2 * TURN_US {
            return Err(LinkRule::LinkTurn);
        }
        // The agent's own bound on a sync gap, which its constructor holds behind the detector's.
        let gap = watch.sync.as_ref().map(SyncBounds::gap);
        if sync_us == 0 || gap.is_none_or(|gap_us| gap_us >= RESTART_GRACE_US) {
            return Err(LinkRule::Sync);
        }
        let standing = (2 * window_us).saturating_add(2 * STALE_US);
        if silent_us <= standing {
            return Err(LinkRule::SilentWindow);
        }
        match watch.validate() {
            Err(WatchRefusal::Sync) => Err(LinkRule::Sync),
            Err(_) => Err(LinkRule::Bounds),
            Ok(_) => Ok(link),
        }
    }

    /// This host's number in the zone's directory.
    pub fn host(&self) -> Host {
        self.host
    }

    /// The port of this host's agent, which its line of the peers file states as well.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The directory of the zone's store, in the file store's record format.
    pub fn store(&self) -> &std::path::Path {
        &self.store
    }

    /// The period of the agent's record syncs, in microseconds.
    pub fn sync_us(&self) -> u64 {
        self.sync_us
    }

    /// The zone's silent window as the setting states it, in microseconds.
    pub fn silent_us(&self) -> u64 {
        self.silent_us
    }

    /// The detector bounds of the setting (RATIOS-FIXED): the stated window, jitter, count and clock-error
    /// bound; a new-peer grace of two windows, two recovery windows and a dwell of three windows; at the
    /// arbiter a holder grace of half a window, the least quorum, three probe rounds, a clock sample at most
    /// one window old, a self-suspicion dwell of two windows and [`MAX_PROBERS`] votes; [`SHARDS`] shard
    /// records a sync and four nominations a tick; the agent's own self-suspicion threshold; and a sync that
    /// is due each stated period and late by the jitter at the most.
    pub fn watch(&self) -> WatchBounds {
        let h = self.window_us;
        WatchBounds {
            detect: DetectBounds {
                h,
                d: self.suspicion,
                tau: self.clock_error_us,
                jitter: self.jitter_us,
                peer_grace: h.saturating_mul(2),
                exit_windows: 2,
                dwell: h.saturating_mul(3),
                hosts: HOSTS,
            },
            arbiter: ArbiterBounds {
                h,
                holder_grace: h / 2,
                k: QUORUM_MIN,
                rounds: 3,
                clock_age: h,
                dwell: h.saturating_mul(2),
                hosts: MAX_PROBERS,
            },
            shards: SHARDS,
            per_tick: 4,
            self_suspect: SELF_SUSPECT,
            sync: Some(SyncBounds {
                period: self.sync_us,
                late: self.jitter_us,
            }),
        }
    }
}
