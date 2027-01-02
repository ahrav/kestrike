//! The outgoing owner's walk of its members for the digest that its planned transfer hands over
//! ([`handed`](super::super::cache::handed)).
//!
//! The owner starts the walk once its drain refuses every change of the membership, and each of its turns visits a
//! bounded run of slots, so the tenure answers hits meanwhile. The walk keeps the membership its first visit read: the
//! capture epoch, the insert step and the count of members, which no insertion and no removal leaves as they were. A
//! visit that reads another membership starts the walk again, and [`Volume::handed`] gives the digest only of a whole
//! walk whose membership still stands.

use super::super::cache::handed::Saturated;
use super::super::capture::MembersUnread;
use super::super::device::Disk;
use super::super::os::Platform;
use super::attach::Volume;
use super::next_start::{Counted, MEMBER_VISITS};
use crate::failover::records::Handed;

#[derive(Debug)]
pub(crate) struct Handing {
    pages: Saturated,
    sum: u128,
    over: Option<((u64, u64), usize)>,
    cursor: usize,
    whole: bool,
}

impl Handing {
    /// A walk over the members on `pages`, which has visited no slot.
    pub(crate) fn over(pages: Saturated) -> Self {
        Self {
            pages,
            sum: 0,
            over: None,
            cursor: 0,
            whole: false,
        }
    }
}

impl<'s, 'a, P: Platform, D: Disk> Volume<'s, 'a, P, D> {
    /// Visits the walk's next slots, at most [`MEMBER_VISITS`], and none once it is whole. `Whole` is `current`: a
    /// walk whose membership changed starts again and answers `More`, as a visit that finds a lock busy does.
    pub(crate) fn hand_members(&self, handing: &mut Handing) -> Counted {
        let max = match handing.whole {
            true => 0,
            false => MEMBER_VISITS,
        };
        let (pages, mut sum) = (&handing.pages, handing.sum);
        let visited = self
            .storage
            .visit_identities(handing.cursor, max, |member| {
                sum = sum.wrapping_add(pages.term(member));
            });
        let visited = match visited {
            Ok(visited) => visited,
            Err(MembersUnread::Busy) => return Counted::More,
            Err(MembersUnread::Ended) => return Counted::Ended,
        };
        let over = (visited.stamp, visited.members);
        if *handing.over.get_or_insert(over) != over {
            (handing.sum, handing.over) = (0, None);
            (handing.cursor, handing.whole) = (0, false);
            return Counted::More;
        }
        (handing.sum, handing.cursor) = (sum, visited.end);
        handing.whole = visited.end >= visited.slots;
        match handing.whole {
            true => Counted::Whole { current: true },
            false => Counted::More,
        }
    }

    /// The digest of `handing`, or `None` for a walk short of its end and for one whose membership no longer stands.
    pub(crate) fn handed(&self, handing: &mut Handing) -> Option<Handed> {
        let stands =
            handing.whole && self.hand_members(handing) == Counted::Whole { current: true };
        stands.then(|| handing.pages.handed(handing.sum))
    }
}
