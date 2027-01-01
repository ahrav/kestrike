//! A set of read slots: one bit per slot of the read-operation array, with a constant-time emptiness check and slot-order iteration from a cursor.

pub(super) struct SlotSet {
    words: Box<[u64]>,
    /// The number of set bits in `words`, so [`any`](Self::any) answers in constant time at any read capacity.
    members: u32,
}

impl SlotSet {
    /// Bytes a set over `count` slots allocates.
    pub(super) fn metadata_bytes(count: u32) -> usize {
        count.div_ceil(64) as usize * size_of::<u64>()
    }

    pub(super) fn new(count: u32) -> Self {
        Self {
            words: vec![0; count.div_ceil(64) as usize].into_boxed_slice(),
            members: 0,
        }
    }

    #[inline]
    pub(super) fn set(&mut self, slot: u32, member: bool) {
        let (word, shift) = (&mut self.words[slot as usize / 64], slot % 64);
        let was = (*word >> shift) & 1;
        *word = (*word & !(1 << shift)) | (u64::from(member) << shift);
        // `members` includes the old bit, which guarantees `members >= was` before the subtraction.
        self.members = self.members - was as u32 + u32::from(member);
    }

    /// Whether any slot is a member.
    #[inline]
    pub(super) fn any(&self) -> bool {
        self.members != 0
    }

    /// Whether `slot` is a member; `slot` is below the count the set was built with.
    #[inline]
    fn contains(&self, slot: u32) -> bool {
        (self.words[slot as usize / 64] >> (slot % 64)) & 1 != 0
    }

    #[cfg(test)]
    pub(super) fn members(&self) -> u32 {
        self.members
    }

    /// The lowest member in `from..end`; `end` is at most the slot count the set was built with.
    /// The `members` check makes an empty set's lookup cost independent of the slot count.
    #[inline]
    pub(super) fn next(&self, from: u32, end: u32) -> Option<u32> {
        if self.members == 0 {
            return None;
        }
        let mut index = from as usize / 64;
        let mut word = *self.words.get(index)? & (!0 << (from % 64));
        loop {
            if word != 0 {
                let slot = (index * 64) as u32 + word.trailing_zeros();
                return (slot < end).then_some(slot);
            }
            index += 1;
            if index * 64 >= end as usize {
                return None;
            }
            word = self.words[index];
        }
    }
}

/// The waiting set: the reads that hold a kept grant for a command still to submit, with the subset that waits for a command of the read share.
/// The subset tracks reads waiting for a read-share command. A read enters the subset if its submit encounters `share_full` or waits behind a subset member. A read also enters if it joins the set during a tick that skips its submission. If a tick finds the share full, or a terminals call finds it full just before taking terminals, every read in the set joins the subset. If a tick finds a free command and skips a read's submission, the read retains its membership status. A read leaves the subset when it leaves the set or its next submit finds a free command.
/// The other members' last submit found the share with room and waits for their sequence locator, a response buffer, the table or the device queue; a read's first submit and a grant's submit, and in the tick's scan a kept grant's next command and a hand-off's command ahead, wait behind the subset alone.
pub(super) struct WaitingSet {
    members: SlotSet,
    share: SlotSet,
}

impl WaitingSet {
    /// Bytes a set over `count` slots allocates.
    pub(super) fn metadata_bytes(count: u32) -> usize {
        2usize.saturating_mul(SlotSet::metadata_bytes(count))
    }

    pub(super) fn new(count: u32) -> Self {
        Self {
            members: SlotSet::new(count),
            share: SlotSet::new(count),
        }
    }

    /// Adds `slot`, in the share subset when it joins and with its mark unchanged when it is a member already, or removes it and its mark; a removal from an empty set returns at once.
    #[inline]
    pub(super) fn set(&mut self, slot: u32, member: bool) {
        if member {
            if !self.members.contains(slot) {
                self.members.set(slot, true);
                self.share.set(slot, true);
            }
        } else if self.members.any() {
            self.members.set(slot, false);
            if self.share.any() {
                self.share.set(slot, false);
            }
        }
    }

    /// Adds `slot`, in the share subset when `share` is true and outside it otherwise.
    #[inline]
    pub(super) fn wait(&mut self, slot: u32, share: bool) {
        self.members.set(slot, true);
        self.share.set(slot, share);
    }

    /// Moves `slot` out of the share subset, leaving its membership unchanged.
    #[inline]
    pub(super) fn unshare(&mut self, slot: u32) {
        if self.share.any() {
            self.share.set(slot, false);
        }
    }

    /// Moves every member into the share subset; a set whose members are all in it is left as it is.
    #[inline]
    pub(super) fn share_all(&mut self) {
        if self.share.members != self.members.members {
            self.share.words.copy_from_slice(&self.members.words);
            self.share.members = self.members.members;
        }
    }

    /// Whether any slot is a member.
    #[inline]
    pub(super) fn any(&self) -> bool {
        self.members.any()
    }

    /// Whether a member waits for a command of the read share.
    #[inline]
    pub(super) fn share(&self) -> bool {
        self.share.any()
    }

    /// Whether a member other than `slot` waits for a command of the read share; `slot` is below the count the set was built with.
    #[inline]
    pub(super) fn share_other(&self, slot: u32) -> bool {
        self.share.any() && self.share.members > u32::from(self.share.contains(slot))
    }

    /// The lowest member in `from..end`, as [`SlotSet::next`] finds it.
    #[inline]
    pub(super) fn next(&self, from: u32, end: u32) -> Option<u32> {
        self.members.next(from, end)
    }

    /// A set bit at `slot % 64` in word `slot / 64` marks a read waiting for its next command.
    #[inline]
    pub(super) fn words(&self) -> &[u64] {
        &self.members.words
    }

    /// Whether `slot`, below the count the set was built with, is a member.
    #[inline]
    pub(super) fn contains(&self, slot: u32) -> bool {
        self.members.contains(slot)
    }

    #[cfg(test)]
    pub(super) fn members(&self) -> u32 {
        self.members.members
    }

    /// Whether `slot` is a member that waits for a command of the read share.
    #[cfg(test)]
    pub(super) fn shares(&self, slot: u32) -> bool {
        self.share.contains(slot)
    }
}
