//! The certified ends that one attachment's load raises, as the value a suffix opening takes.
//!
//! - ENDS-OF-THE-LOAD: a [`LoadedEnds`] ties the predecessor suffix ends certified by the load to the loading
//!   session's tenure and active volume.

use crate::failover::records::{ShardRecord, VolumeId};
use crate::net::ownership::Shard;

use super::super::recovery::Session;

/// `LoadedEnds` binds the predecessor suffix ends an attachment certified to its tenure and active volume. Callers use
/// the value supplied by the volume:
///
/// ```compile_fail,E0451
/// use kestrike::storage::LoadedEnds;
/// fn none_raised(of: LoadedEnds) -> LoadedEnds {
///     LoadedEnds { ends: Vec::new(), ..of }
/// }
/// ```
///
/// ```compile_fail,E0277
/// let _ = <kestrike::storage::LoadedEnds as Default>::default();
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedEnds {
    tenure: (Shard, u64),
    volume: VolumeId,
    ends: Vec<(u64, u64)>,
}

impl LoadedEnds {
    pub(super) fn of(session: &Session, ends: Vec<(u64, u64)>) -> Self {
        Self {
            tenure: (session.shard(), session.get()),
            volume: session.active(),
            ends,
        }
    }

    #[cfg(test)]
    pub(crate) fn assumed(tenure: (Shard, u64), volume: VolumeId, ends: &[(u64, u64)]) -> Self {
        Self {
            tenure,
            volume,
            ends: ends.to_vec(),
        }
    }

    pub(crate) fn loaded_by(&self, tenure: (Shard, u64), record: &ShardRecord) -> bool {
        (self.tenure, self.volume) == (tenure, record.active)
    }

    /// Each `(session, certified end)` the load raised, in the order of the ancestry it read.
    pub fn as_slice(&self) -> &[(u64, u64)] {
        &self.ends
    }

    pub(crate) fn owed(&self, record: &ShardRecord) -> Vec<(u64, u64)> {
        let chain = record.ancestry.as_slice();
        (self.ends.iter().copied())
            .filter(|&(session, end)| {
                (chain.iter()).any(|suffix| suffix.session == session && suffix.certified < end)
            })
            .collect()
    }
}
