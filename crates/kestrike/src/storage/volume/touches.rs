//! The read count of a volume on a local drive: the 64 KiB blocks its read commands crossed, by slot and by stretch of the device.
//!
//! Across five observations on two NVMe drive types, a sequentially written 16 GiB stretch first slowed after 107–130 million 64 KiB block touches (midpoint: 118 million), or 25.5–31 touches per 4,096-byte page. Rewriting the affected bytes restored read speed. While its rewrite in place is on, the volume counts touches from its own read commands.
//!
//! - COUNT-AT-TERMINAL: When the owner thread applies an arrived, failed, or abandoned terminal for a command sent by a read record or a second read, it counts each 64 KiB device block the command crossed, including repeat touches. A failed command may have read its range. The owner credits the stretch containing the command's first byte and, for an object read, the object's slot. The slot count saturates at [`MOST`], and a slot at [`SPENT`] keeps that count.
//! - BAR: The base bar is [`PAGE_TOUCHES`] times the slot's extent in units, clamped to `1..=MOST`. START-DRAW reduces the first bar.
//! - START-DRAW: After a fill or attach, the slot's first bar equals the base bar minus a draw in `0..bar`. The draw uses the slot number plus the tenure's session, as `drawn_slot` does for warm-load order, to stagger first bars across slots.
//! - EARLIER-UNKNOWN: Enabling in-place rewrites starts the read counts. [`ReadCount::earlier`] reports `None` if the volume installed a warm object or finished a read command before counting began.

use super::super::prefetch::hint_read;

pub(super) const BLOCK: u64 = 65_536;

pub(super) const STRETCH: u64 = 1 << 34;

/// `PAGE_TOUCHES` uses half the slowdown threshold of 28 touches per page; three quarters corresponds to 21 touches per page.
pub(super) const PAGE_TOUCHES: u32 = 14;

pub(super) const MOST: u16 = (1 << 15) - 2;

const COUNT: u16 = (1 << 15) - 1;

/// After a failed or quarantined rewrite, the slot holds `SPENT` until a fill lays it again.
const SPENT: u16 = COUNT;

/// Rewrite eligibility requires a volume's reads to average at least `HIT_BYTES` per block touch. Each read counts every block it crosses, including blocks touched by earlier reads.
pub(super) const HIT_BYTES: u64 = 7_500;

const UNIT: u32 = 4_096;

const FIRST: u16 = 1 << 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadCount {
    /// 64 KiB blocks crossed by the read commands that ended while the table stood, repeats counted.
    pub blocks: u64,
    /// The maximum count across 16 GiB device-address stretches. Each read command contributes to the stretch containing its first byte.
    pub stretch: u64,
    /// `past_bar` counts a read command if its slot's count is at or above the bar when the command ends.
    pub past_bar: u64,
    /// Bytes moved by the same read commands as `blocks`.
    pub bytes: u64,
    /// Whether `bytes` is at least `HIT_BYTES` times `blocks`.
    pub eligible: bool,
    pub due: u64,
    pub begun: u64,
    pub rewrites: u64,
    pub rewritten_bytes: u64,
    pub given_up: u64,
    pub refused: u64,
    pub failed: u64,
    pub rewrites_abandoned: u64,
    pub off: bool,
    /// `earlier` reports `Some(0)` when the volume knows the pre-allocation block count was zero and `None` when the count is unknown.
    pub earlier: Option<u64>,
}

pub(super) struct Touches {
    slots: Box<[u16]>,
    stretches: Box<[u64]>,
    blocks: u64,
    bytes: u64,
    past_bar: u64,
    due: u64,
    begun: u64,
    rewrites: u64,
    rewritten_bytes: u64,
    given_up: u64,
    refused: u64,
    failed: u64,
    abandoned: u64,
    warm: bool,
}

impl Touches {
    pub(super) fn bytes(slots: usize, volume_bytes: u64) -> usize {
        slots
            .saturating_mul(size_of::<u16>())
            .saturating_add(stretches(volume_bytes).saturating_mul(size_of::<u64>()))
    }

    pub(super) fn new(slots: usize, volume_bytes: u64) -> Self {
        Self {
            slots: vec![FIRST; slots].into_boxed_slice(),
            stretches: vec![0; stretches(volume_bytes)].into_boxed_slice(),
            blocks: 0,
            bytes: 0,
            past_bar: 0,
            due: 0,
            begun: 0,
            rewrites: 0,
            rewritten_bytes: 0,
            given_up: 0,
            refused: 0,
            failed: 0,
            abandoned: 0,
            warm: false,
        }
    }

    pub(super) fn read(
        &mut self,
        object: Option<(usize, u32)>,
        session: u64,
        start: u64,
        len: u32,
    ) -> bool {
        let crossed = crossed(start, len);
        self.blocks = self.blocks.saturating_add(crossed);
        self.bytes = self.bytes.saturating_add(u64::from(len));
        if let Some(stretch) = self.stretches.get_mut((start / STRETCH) as usize) {
            *stretch = stretch.saturating_add(crossed);
        }
        let Some((slot, units)) = object else {
            return false;
        };
        let Some(word) = self.slots.get_mut(slot) else {
            return false;
        };
        if *word & COUNT == SPENT {
            self.past_bar += 1;
            return false;
        }
        let count = u64::from(*word & COUNT)
            .saturating_add(crossed)
            .min(u64::from(MOST)) as u16;
        *word = (*word & FIRST) | count;
        let due = count >= first_bar(*word, slot, units, session);
        self.past_bar += u64::from(due);
        due
    }

    pub(super) fn due_now(
        &self,
        (slot, units): (usize, u32),
        session: u64,
        whole: bool,
        len: u32,
    ) -> bool {
        let at_bar = |word: &u16| {
            let count = word & COUNT;
            count != SPENT && count >= first_bar(*word, slot, units, session)
        };
        whole
            && len > UNIT
            && self.eligible()
            && self.unbroken()
            && self.slots.get(slot).is_some_and(at_bar)
    }

    pub(super) fn overdue(&self, (slot, units): (usize, u32), session: u64) -> bool {
        self.slots.get(slot).is_some_and(|word| {
            let bound = first_bar(*word, slot, units, session) + bar(units) / 8;
            word & COUNT >= bound.min(MOST)
        })
    }

    pub(super) fn hint(&self, slot: usize) {
        hint_read(self.slots.as_ptr().wrapping_add(slot).cast());
    }

    pub(super) fn laid(&mut self, slot: usize) {
        if let Some(word) = self.slots.get_mut(slot) {
            *word = FIRST;
        }
    }

    pub(super) fn eligible(&self) -> bool {
        self.bytes >= self.blocks.saturating_mul(HIT_BYTES)
    }

    pub(super) fn unbroken(&self) -> bool {
        self.failed == 0 && self.abandoned == 0
    }

    pub(super) fn source(&mut self, at_bar: bool, whole: bool, len: u32) -> bool {
        let due = at_bar && whole && len > UNIT && self.eligible() && self.unbroken();
        self.due += u64::from(due);
        due
    }

    pub(super) fn rewritten(&mut self, slot: usize, len: u32) {
        if let Some(word) = self
            .slots
            .get_mut(slot)
            .filter(|word| **word & COUNT != SPENT)
        {
            *word = 0;
        }
        self.rewrites += 1;
        self.rewritten_bytes = self.rewritten_bytes.saturating_add(u64::from(len));
    }

    pub(super) fn begun(&mut self) {
        self.begun += 1;
    }

    pub(super) fn gave_up(&mut self) {
        self.given_up += 1;
    }

    pub(super) fn refused(&mut self) {
        self.refused += 1;
        self.gave_up();
    }

    pub(super) fn failed(&mut self, slot: usize) {
        self.failed += 1;
        self.spend(slot);
    }

    pub(super) fn abandoned(&mut self, slot: usize) {
        self.abandoned += 1;
        self.spend(slot);
    }

    fn spend(&mut self, slot: usize) {
        if let Some(word) = self.slots.get_mut(slot) {
            *word = (*word & FIRST) | SPENT;
        }
    }

    pub(super) fn set_back(&mut self, slot: usize, units: u32, session: u64) {
        let Some(word) = self
            .slots
            .get_mut(slot)
            .filter(|word| **word & COUNT != SPENT)
        else {
            return;
        };
        let back = first_bar(*word, slot, units, session).saturating_sub((bar(units) / 8).max(1));
        *word = (*word & FIRST) | (*word & COUNT).min(back);
    }

    pub(super) fn loaded(&mut self) {
        self.warm = true;
    }

    #[cfg(test)]
    pub(super) fn count(&self, slot: usize) -> u16 {
        self.slots[slot] & COUNT
    }

    pub(super) fn report(&self) -> ReadCount {
        ReadCount {
            blocks: self.blocks,
            stretch: self.stretches.iter().copied().max().unwrap_or(0),
            past_bar: self.past_bar,
            bytes: self.bytes,
            eligible: self.eligible(),
            due: self.due,
            begun: self.begun,
            rewrites: self.rewrites,
            rewritten_bytes: self.rewritten_bytes,
            given_up: self.given_up,
            refused: self.refused,
            failed: self.failed,
            rewrites_abandoned: self.abandoned,
            off: !self.unbroken(),
            earlier: (!self.warm).then_some(0),
        }
    }
}

fn stretches(volume_bytes: u64) -> usize {
    volume_bytes.div_ceil(STRETCH).max(1) as usize
}

pub(super) fn crossed(start: u64, len: u32) -> u64 {
    match len {
        0 => 0,
        _ => (start.saturating_add(u64::from(len) - 1)) / BLOCK - start / BLOCK + 1,
    }
}

pub(super) fn bar(units: u32) -> u16 {
    units
        .max(1)
        .saturating_mul(PAGE_TOUCHES)
        .min(u32::from(MOST)) as u16
}

fn first_bar(word: u16, slot: usize, units: u32, session: u64) -> u16 {
    let bar = bar(units);
    match word & FIRST {
        0 => bar,
        _ => bar - drawn(session, slot, bar),
    }
}

fn drawn(session: u64, slot: usize, bar: u16) -> u16 {
    let fraction = session
        .wrapping_add(slot as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        >> 32;
    ((fraction * u64::from(bar)) >> 32) as u16
}
