//! The record of a zone's acting loop: the one item of the store's table, under the key `acting#<zone>`, that names
//! the host whose reconciler loop carries plans out for the zone.
//!
//! ONE-ACTING-LOOP: a loop that acts writes this record at the exact version it holds, ahead of each round's first
//! act, so the store's conditional write parts two loops: the loop whose write loses its condition carries nothing
//! out. The record holds no time, and no reader takes a holder for gone because time has passed. This module is the
//! record's codec alone. The store client has no key of the record and reads and writes none, so no default build
//! reads or writes it: its one writer is the lab build of the zone reconciler service, through the table's own
//! exchange, and `kestrike-record` decodes it.
//!
//! The value is 16 bytes, big-endian as the census is: the magic `ACTG`, the format, the zone and the holder's
//! host number, which is never zero.

use crate::failover::records::{CodecError, Host};
use crate::failover::standbys::Zone;

/// The record's one format.
pub const ACTING_VERSION: u16 = 1;
/// The record's encoded length.
pub const ACTING_LEN: usize = 4 + 2 + 2 + 8;
const MAGIC: &[u8; 4] = b"ACTG";

/// The zone and the host whose loop acts for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActingLoop {
    pub zone: Zone,
    pub holder: Host,
}

impl ActingLoop {
    /// The record's key of `zone` in the store's table, `acting#<zone>`.
    pub fn key(zone: Zone) -> String {
        format!("acting#{}", zone.0)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(ACTING_LEN);
        out.extend(MAGIC);
        out.extend(ACTING_VERSION.to_be_bytes());
        out.extend(self.zone.0.to_be_bytes());
        out.extend(self.holder.get().to_be_bytes());
        out
    }

    /// # Errors
    ///
    /// The first failing check in the order length, magic, version, then `Field` for a zero holder.
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        let bytes: &[u8; ACTING_LEN] = bytes.try_into().map_err(|_| CodecError::Length)?;
        let (magic, rest) = bytes.split_at(4);
        if magic != MAGIC {
            return Err(CodecError::Magic);
        }
        let (version, rest) = rest.split_at(2);
        if version != ACTING_VERSION.to_be_bytes() {
            return Err(CodecError::Version);
        }
        let (zone, holder) = rest.split_at(2);
        let zone = Zone(u16::from_be_bytes([zone[0], zone[1]]));
        let holder = u64::from_be_bytes(holder.try_into().map_err(|_| CodecError::Length)?);
        let holder = Host::new(holder).ok_or(CodecError::Field)?;
        Ok(Self { zone, holder })
    }
}

#[cfg(test)]
#[path = "acting_loop_tests.rs"]
mod tests;
