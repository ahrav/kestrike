//! The syncs of a linked agent: one thread beside the supervisor's loop that reads the peers file of the state
//! directory and the shard records of the zone's store each sync period and leaves what it read for the loop,
//! which hands it to its agent as that turn's sync.
//!
//! Invariants owned by this module:
//!
//! - OFF-LOOP: every read of the peers file and of the store runs on the one worker of this module's set of
//!   helper threads, which the shell starts at the supervision's start, ahead of its first child. The loop's
//!   thread makes none of them. The two threads share one place, under a lock that each holds for one
//!   exchange of the place's value and under which neither calls anything, so the loop waits for no read,
//!   however long one takes: a read that never returns leaves the place as it stood, and the agent goes on
//!   by its last sync under its own rule on a sync gap (`Gaps` of `host::agent`).
//! - LATEST-WHOLE: the place holds one reading, the newest: a reading replaces one that the loop did not
//!   take. A reading is a sync only where the peers file passed its loader whole (WHOLE-OR-NOT of `peers`)
//!   and the zone's records read ([`ZoneRecords`]); every other reading is a failure with its class, and
//!   hands the agent no sync. A sync carries no safety: it moves which hosts the detector tracks and which
//!   targets it can nominate, and the takeover's compare-and-swap decides (DETECTION-CARRIES-NO-SAFETY of
//!   `host::agent`).
//! - ONE-READER-OF-RECORDS: the worker reads the zone's shard records through [`ZoneRecords`] and through
//!   nothing else. [`StoreDirectory`] is the trait's one implementation: a directory in the file store's
//!   record format, read with no lock of the store and no write (`soak::store::shard_records`), so a sync can
//!   hold the record that a write of the store's owner is replacing. It stands while a lab owner's
//!   configuration names no table of its zone, and the reader of that table takes its place.
//! - PACED: the worker reads once each sync period of the setting, counted from the end of the read before
//!   it, so two readings are at least a period apart and a slow store lengthens the gap by its own time.

use std::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use kept_threads::Workers;

use super::super::held_directory::HeldDirectory;
use super::peers::{Peers, Unadmitted};
use crate::failover::records::{Host, ShardRecord};
use crate::host::zone_link::{SHARDS, ZoneLink};
use crate::soak::store::shard_records;

/// The zone's shard records as a linked agent's syncs read them (ONE-READER-OF-RECORDS).
pub trait ZoneRecords: Send {
    /// Every shard record of the zone at one reading.
    ///
    /// # Errors
    ///
    /// The error of a read that returned no whole listing. The agent is then handed no sync.
    fn read(&mut self) -> io::Result<Vec<ShardRecord>>;
}

/// The zone's records in a directory of the file store's record format (ONE-READER-OF-RECORDS).
#[derive(Debug)]
pub struct StoreDirectory(PathBuf);

impl StoreDirectory {
    /// The store directory the zone link `link` names.
    pub fn of(link: &ZoneLink) -> Self {
        Self(link.store().to_owned())
    }
}

impl ZoneRecords for StoreDirectory {
    fn read(&mut self) -> io::Result<Vec<ShardRecord>> {
        shard_records(&self.0, SHARDS)
    }
}

/// One reading that is a sync (LATEST-WHOLE): the listing of the peers file and the zone's shard records.
#[derive(Debug, Clone)]
pub(super) struct Sync {
    pub(super) peers: Peers,
    pub(super) records: Vec<ShardRecord>,
}

/// Why a reading is no sync (LATEST-WHOLE). The text names the class and holds no byte of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Unsynced {
    /// The peers file was refused.
    Peers(Unadmitted),
    /// The zone's records did not read.
    Store(io::ErrorKind),
}

impl fmt::Display for Unsynced {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Peers(refused) => write!(f, "the peers file is refused: {refused:?}"),
            Self::Store(kind) => write!(f, "the zone's records did not read: {kind}"),
        }
    }
}

/// One reading of the peers file of `state` for the host `own` and of the zone's records through `records`.
pub(super) fn reading(
    state: &HeldDirectory,
    own: Host,
    records: &mut dyn ZoneRecords,
) -> Result<Sync, Unsynced> {
    let peers = Peers::read(state, own).map_err(Unsynced::Peers)?;
    let records = (records.read()).map_err(|error| Unsynced::Store(error.kind()))?;
    Ok(Sync { peers, records })
}

type Place = Arc<Mutex<Option<Result<Sync, Unsynced>>>>;

/// The loop's side of the syncs: the place, and the worker that fills it (OFF-LOOP).
pub(super) struct Syncs {
    place: Place,
    /// Set at the drop, which ends the worker's job at its next look.
    ended: Arc<AtomicBool>,
    _worker: Workers,
}

impl Syncs {
    /// Starts the worker over the state directory `state`, for the host `own`, and the reader `records`,
    /// which reads each `period` (PACED).
    ///
    /// # Errors
    ///
    /// The error of the worker's start. No reading is made then, and the agent is handed no sync.
    pub(super) fn start(
        state: HeldDirectory,
        own: Host,
        mut records: Box<dyn ZoneRecords>,
        period: Duration,
    ) -> io::Result<Self> {
        let place = Place::default();
        let ended = Arc::new(AtomicBool::new(false));
        let worker = Workers::new("supervisor-zone", 1);
        let (filled, looks) = (Arc::clone(&place), Arc::clone(&ended));
        worker.run(move || {
            while !looks.load(Ordering::Acquire) {
                let read = reading(&state, own, records.as_mut());
                *filled.lock().unwrap_or_else(PoisonError::into_inner) = Some(read);
                std::thread::sleep(period);
            }
        })?;
        Ok(Self {
            place,
            ended,
            _worker: worker,
        })
    }

    /// Takes the newest reading the loop has not taken, and `None` where none came since the last take
    /// (LATEST-WHOLE).
    pub(super) fn take(&self) -> Option<Result<Sync, Unsynced>> {
        self.place
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

impl Drop for Syncs {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::Release);
    }
}
