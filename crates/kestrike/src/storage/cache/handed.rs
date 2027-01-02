//! The digest of the members a tenure holds on its saturated coverage pages, which a planned transfer hands to the
//! next tenure.
//!
//! A saturated page names no key, so a load cannot tell from it a member that an INVALIDATE covered from one that
//! none did, and [`Coverage::excludes`](super::coverage::Coverage::excludes) leaves every member of the page out. The
//! outgoing owner can tell: a member it still holds is one that no acknowledged INVALIDATE covers.
//!
//! - HELD-UNCOVERED: no acknowledged INVALIDATE covers a member that a serving tenure holds. The owner removes the
//!   member before it writes the page or acknowledges, FILL admission refuses what the coverage excludes, and a load
//!   restores only what the coverage admits or what the tenure before handed over under this same invariant.
//! - TAKEN-REMOVED: no INVALIDATE that the outgoing tenure held and left unanswered covers a digested member. An
//!   INVALIDATE whose removal waits for the journal's open leaves its object a member. Where the owner ends it
//!   unacknowledged, by the stop of mutations or by a removal that fails, its client never learns an outcome, and the
//!   tenure hands no digest over. A digest can stand for the object of an INVALIDATE that the owner declined, as for
//!   that of one that never reached it.
//! - HANDED-AT-REST: the outgoing owner adds up its members once its drain refuses INVALIDATEs, fills, evictions and
//!   expiry, and hands the digest over only where no member joined or left between the start of that walk and its
//!   withdrawal. It acknowledges no INVALIDATE behind the withdrawal, so HELD-UNCOVERED holds for the digested set
//!   from then on.
//! - SAME-SET: the digest is the sum, modulo `2^128`, of one term for each saturated page and one for each member on
//!   such a page: a fixed hash of the page, or of the member's allocation, session and version and of the 64 bits of
//!   its key that give its page. A session writes one record under an allocation, so those four words name the member's
//!   whole [`Identity`]. Two different sets of pages and members agree with a chance of about `2^-128`. A load whose
//!   own entries add up to the digest therefore holds exactly the members the outgoing owner held there, whichever
//!   checkpoint the record named, whatever an earlier load left out and whatever record of the journal was lost; any
//!   other load leaves the members of every saturated page out. The outgoing owner held the units of each member that
//!   the load so keeps, so no fill had taken one, as it can a unit of an entry that an earlier load left out.
//! - Only the first tenure behind the transfer finds the digest (HANDED-ONCE in
//!   [`flip`](crate::failover::flip)). That tenure acknowledges INVALIDATEs from its own saturated page with no page
//!   write, so a load behind it could hold a member that it removed and whose record was lost.

use std::num::NonZeroU16;

use super::coverage::page_word;
use crate::failover::records::Handed;
use crate::index::FixedPass;
use crate::storage::record::RecordIdentity as Identity;

#[cfg(test)]
mod tests;

/// The key pairs of a term's low and high 64 bits: `kestrikehandedlo` and `kestrikehandedhi`, each read as two
/// little-endian words.
const TERM: [FixedPass; 2] = [
    FixedPass::new(0x656b_6972_7473_656b, 0x6f6c_6465_646e_6168),
    FixedPass::new(0x656b_6972_7473_656b, 0x6968_6465_646e_6168),
];

/// SipHash-1-3 over `words`, little-endian, under each pair of [`TERM`].
fn term(words: [u64; 4]) -> u128 {
    let mut message = [0; 32];
    for (bytes, word) in message.as_chunks_mut::<8>().0.iter_mut().zip(words) {
        *bytes = word.to_le_bytes();
    }
    let [low, high] = TERM.each_ref().map(|pass| u128::from(pass.word(&message)));
    high << 64 | low
}

/// Which of a shard's coverage pages are saturated, at least one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Saturated {
    pages: NonZeroU16,
    saturated: Box<[bool]>,
}

impl Saturated {
    /// The pages `saturated` marks, in page order, or `None` where it marks none or holds no page of a shard.
    pub(crate) fn of(saturated: impl IntoIterator<Item = bool>) -> Option<Self> {
        let saturated: Box<[bool]> = saturated.into_iter().collect();
        let pages = NonZeroU16::new(u16::try_from(saturated.len()).ok()?)?;
        saturated
            .contains(&true)
            .then_some(Self { pages, saturated })
    }

    /// What `member` adds to the sum of a walk or a load: its term, or 0 where its page is not saturated.
    #[inline]
    pub(crate) fn term(&self, member: &Identity) -> u128 {
        let word = page_word(&member.key);
        match self.saturated[(word % u64::from(self.pages.get())) as usize] {
            true => term([word, member.allocation, member.session, member.version]),
            false => 0,
        }
    }

    /// The digest of these pages with members whose terms add up to `sum`. A page's term carries `u64::MAX` where a
    /// member's carries its session, which no session is.
    pub(crate) fn handed(&self, sum: u128) -> Handed {
        let pages = u64::from(self.pages.get());
        let marked = (0u64..)
            .zip(&self.saturated)
            .filter(|(_, saturated)| **saturated);
        let sum = marked.fold(sum, |sum, (page, _)| {
            sum.wrapping_add(term([page, pages, u64::MAX, u64::MAX]))
        });
        Handed::new(sum.to_le_bytes())
    }
}
