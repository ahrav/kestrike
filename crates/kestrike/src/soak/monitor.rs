//! Evidence scoped to one read identity or one publication incarnation.
//! Per-read deadlines and cancellation requests stay attached to the live
//! operation. Publication residency follows its exact allocation and its
//! key's fingerprint, so a reused slot names a distinct obligation.

use crate::storage::{AllocationId, ControlRefusal, ReadOp};

fn seed(n: u8, generation: u32) -> u64 {
    (u64::from(n) << 32 | u64::from(generation)) ^ 0x9E37_79B9_7F4A_7C15
}

fn next_byte(state: &mut u64) -> u8 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state as u8
}

/// Generation `generation` of key `n`, `len` bytes: a function of the three only.
pub fn content(n: u8, generation: u32, len: usize) -> Vec<u8> {
    let mut state = seed(n, generation);
    (0..len).map(|_| next_byte(&mut state)).collect()
}

/// `remaining` counts bytes still owed after a matching prefix. A wrong or excess byte sets it
/// to `None` for the rest of the read. Only a Complete terminal judges the accumulated comparison.
pub(super) struct ExpectedBody {
    state: u64,
    pub(super) remaining: Option<usize>,
}

impl ExpectedBody {
    pub(super) fn new(n: u8, generation: u32, len: usize) -> Self {
        Self {
            state: seed(n, generation),
            remaining: Some(len),
        }
    }

    pub(super) fn observe(&mut self, chunk: &[u8]) {
        self.remaining = self.remaining.and_then(|left| {
            let rest = left.checked_sub(chunk.len())?;
            chunk
                .iter()
                .all(|&b| b == next_byte(&mut self.state))
                .then_some(rest)
        });
    }
}

/// The bytes expected for one publication, bound to its allocation. With
/// the key's fingerprint, which `Soak` holds per key, the allocation forms
/// the publication's index identity.
#[derive(Debug, Clone, Copy)]
pub(super) struct Publication {
    pub(super) generation: u32,
    pub(super) len: usize,
    pub(super) allocation: AllocationId,
    pub(super) resident: bool,
}

/// Logical evidence lives until an observed terminal retires this exact read.
/// An overdue verdict leaves its command custody with the volume.
pub(crate) struct Read {
    pub(crate) id: u64,
    pub(super) run: u64,
    pub(super) op: ReadOp,
    pub(super) admitted_at: u64,
    pub(super) deadline: u64,
    pub(super) cancellation: Option<Result<(), ControlRefusal>>,
    pub(super) stalled: bool,
    pub(super) key: u8,
    pub(super) generation: u32,
    pub(super) body: ExpectedBody,
    /// `closures` records the soak's record-window closure count at read admission.
    pub(super) closures: u64,
}
