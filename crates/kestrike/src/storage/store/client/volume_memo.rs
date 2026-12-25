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
//! - BOUNDED: the memo holds one record, whatever volume the reads name: the buffer the store class returned for
//!   bytes that decoded, at most [`VOLUME_MAX`](crate::failover::records::VOLUME_MAX) of them, and one value. A
//!   changed record's value is copied into the two vectors of the value it replaces, which grow to hold the longest
//!   record kept and live as long as the memo.
//!
//! The memo is empty when its client opens, so a restarted process decodes at its first read. It holds bytes and a
//! value alone: each read takes its version from the store's reply, and the client checks the kept value against the
//! read's own key as it checks a decoded one.
//!
//! [`Client::read_volume`]: super::Client::read_volume

use crate::failover::records::{CodecError, Record, VolumeRecord};

/// The stored bytes of one volume record and the value they decode to (KEPT-IS-DECODED).
#[cfg_attr(test, derive(Clone))]
struct Kept {
    bytes: Vec<u8>,
    value: VolumeRecord,
}

/// A client's volume memo; the default is empty.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct VolumeMemo(Option<Box<Kept>>);

impl VolumeMemo {
    /// `VolumeRecord::decode(&bytes)`, taken from the kept value where `bytes` equal the kept bytes and decoded
    /// otherwise (SAME-AS-DECODE). A decode that succeeds replaces the kept bytes with `bytes`, by move, and the kept
    /// value with a copy of the decoded one.
    ///
    /// # Errors
    ///
    /// The error [`Record::decode`] returns for `bytes`.
    pub(super) fn decoded(&mut self, bytes: Vec<u8>) -> Result<VolumeRecord, CodecError> {
        if let Some(kept) = &self.0
            && kept.bytes == bytes
        {
            return Ok(kept.value.clone());
        }
        #[cfg(test)]
        super::probe::decoded_volume();
        let value = VolumeRecord::decode(&bytes)?;
        match &mut self.0 {
            Some(kept) => {
                let mut pairs = std::mem::take(&mut kept.value.pairs);
                let mut events = std::mem::take(&mut kept.value.events);
                pairs.clone_from(&value.pairs);
                events.clone_from(&value.events);
                // Every other field is `Copy`, so the update leaves `value` whole for the caller.
                kept.value = VolumeRecord {
                    pairs,
                    events,
                    ..value
                };
                kept.bytes = bytes;
            }
            None => {
                let value = value.clone();
                self.0 = Some(Box::new(Kept { bytes, value }));
            }
        }
        Ok(value)
    }

    /// The kept bytes and the kept value.
    #[cfg(test)]
    pub(super) fn kept(&self) -> Option<(&[u8], &VolumeRecord)> {
        let kept = self.0.as_deref()?;
        Some((&kept.bytes, &kept.value))
    }
}
