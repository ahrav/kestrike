//! VOLUME-MEMO: the bytes and the value of the volume record a client's last [`Client::read_volume`] decoded, kept so
//! that a read of equal stored bytes returns the kept value in place of a decode.
//!
//! Invariants owned here:
//!
//! - KEPT-IS-DECODED: whenever [`VolumeMemo::decoded`] returns, the memo is empty or its kept value is the value
//!   [`Record::decode`] returns for its kept bytes.
//! - SAME-AS-DECODE: `decoded(bytes)` returns what `VolumeRecord::decode(&bytes)` returns. The comparison covers the
//!   whole of `bytes`, which is the decode's whole input, and the decode reads its argument and constants alone, so
//!   bytes equal to the kept ones decode to the kept value, whichever writer encoded them. Every other input is
//!   decoded. The one encoding `failover::records` gives a record makes an unchanged record read equal bytes; the
//!   returned value is the decode's under any encoding, since bytes that differ from the kept ones are decoded.
//! - REFUSAL-KEEPS: bytes the decode refuses leave the memo as it was.
//! - SHARED-IS-FIXED: a value `decoded` returned reads the same for as long as its holder keeps it. The memo and
//!   the holders of a kept value share one allocation, which gives each holder shared borrows alone, and the memo
//!   writes a changed record into that allocation only while it is the allocation's one holder. Otherwise it keeps
//!   the changed record in a new allocation and the holders keep the record they read.
//! - BOUNDED: the memo holds one record, whatever volume the reads name: the bytes that decoded, at most
//!   [`VOLUME_MAX`](crate::failover::records::VOLUME_MAX) of them in a buffer of exactly their length, and one
//!   value. A value a holder keeps past the read that replaced it lives until that holder drops it. The client
//!   holds the memo as one pointer, so a client's size does not grow with what the memo keeps.
//!
//! The memo is empty when its client opens, so a restarted process decodes at its first read. It holds bytes and a
//! value alone: each read takes its version from the store's reply, and the client checks the kept value against the
//! read's own key as it checks a decoded one.
//!
//! [`Client::read_volume`]: super::Client::read_volume

use crate::failover::records::{CodecError, Record, VolumeRecord};

/// The pointer a kept record is shared through. The Loom lane builds it as loom's, so that the memo's model runs
/// every order of the count's steps: a holder's drop on one thread against the memo's question and its copy on
/// another.
#[cfg(all(test, loom))]
pub(super) use loom::sync::Arc;
#[cfg(not(all(test, loom)))]
pub(super) use std::sync::Arc;

#[cfg(all(test, loom))]
mod volume_memo_model;

/// The stored bytes of one volume record and the value they decode to (KEPT-IS-DECODED).
struct Kept {
    bytes: Box<[u8]>,
    value: Arc<VolumeRecord>,
}

/// A client's volume memo; the default is empty. The memo is one pointer of its client.
#[derive(Default)]
pub(super) struct VolumeMemo(Option<Box<Kept>>);

impl VolumeMemo {
    /// `VolumeRecord::decode(&bytes)`, taken from the kept value where `bytes` equal the kept bytes and decoded
    /// otherwise (SAME-AS-DECODE). A hit returns the kept allocation. A decode that succeeds replaces the kept
    /// bytes with `bytes` and the kept value with the decoded one, which it returns in the allocation the memo
    /// then keeps (SHARED-IS-FIXED).
    ///
    /// # Errors
    ///
    /// The error [`Record::decode`] returns for `bytes`.
    pub(super) fn decoded(&mut self, bytes: Vec<u8>) -> Result<Arc<VolumeRecord>, CodecError> {
        if let Some(kept) = &self.0
            && *kept.bytes == *bytes
        {
            return Ok(Arc::clone(&kept.value));
        }
        #[cfg(test)]
        super::probe::decoded_volume();
        let value = VolumeRecord::decode(&bytes)?;
        let bytes = bytes.into_boxed_slice();
        match &mut self.0 {
            Some(kept) => {
                // SHARED-IS-FIXED: an allocation a read's holder still reads keeps its record.
                match Arc::get_mut(&mut kept.value) {
                    Some(sole) => *sole = value,
                    None => kept.value = Arc::new(value),
                }
                kept.bytes = bytes;
                Ok(Arc::clone(&kept.value))
            }
            None => {
                let value = Arc::new(value);
                let shared = Arc::clone(&value);
                self.0 = Some(Box::new(Kept { bytes, value }));
                Ok(shared)
            }
        }
    }

    /// The kept bytes and the kept value.
    #[cfg(test)]
    pub(super) fn kept(&self) -> Option<(&[u8], &VolumeRecord)> {
        let kept = self.0.as_deref()?;
        Some((&*kept.bytes, &*kept.value))
    }
}
