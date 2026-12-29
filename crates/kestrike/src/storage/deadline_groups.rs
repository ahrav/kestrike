//! One least-deadline bound for each group of [`GROUP`] consecutive slots. The expiry sweep reads a group's bound
//! and passes the group in one visit when the sample has not reached it, so a sweep over a table with few expired
//! residents visits the groups that can hold one and no slot of the others.
//!
//! The bounds are the group words of the pool's place lists, four bytes for each 64 slots, which the volume's
//! attach allocates zeroed with the lists; construction and a load's ticks allocate nothing.
//!
//! Invariants owned by this module:
//!
//! - GROUP-BOUND: no resident's deadline, in whole seconds, lies below the bound [`Groups::bound`] reads for its
//!   slot's group. A storage with no words allocated reads zero for every group, and so does a word no hand wrote:
//!   every sample has reached zero, so the sweep walks such a group. The bound is a lower bound and may lie below
//!   every deadline of its group: a removal leaves it, and the next walk of the group states the least deadline
//!   again.
//! - WHOLE-WALK: a bound rises at the end of a walk that began at its group's first slot and passed every slot of
//!   the group with the cursor never moved by another hand, to the least deadline the walk passed or
//!   [`Groups::lower`] folded into the group since the walk began. A resident of the group at the walk's end was
//!   passed by the walk or made resident during it, so the stored value is at or below its deadline.
//! - STATED-AT-LOAD: [`Groups::state`] gives every group the volume's bound, which lies at or below every
//!   resident's deadline. A warm load's installs make residents without [`Groups::lower`], so from the hold that
//!   precedes the first install to the load's commit every group reads zero, and the commit states the bounds.
//!
//! Every method is called under the pool gate, which orders the loads and stores; the words are atomics so that the
//! pool's shared handle can hold them.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

/// Slots of one group: the span of one level-0 word of the free-slot set.
pub(crate) const GROUP: usize = 64;

/// The value of `resume` while no walk is open.
const NO_WALK: usize = usize::MAX;

/// The state of the sweep's open walk and of a warm load, beside the bounds.
#[derive(Debug)]
pub(super) struct GroupWalk {
    /// The slot the open walk's cursor rests on, inside the walk's group; [`NO_WALK`] while none is open.
    resume: AtomicUsize,
    /// The least deadline the open walk passed or `lower` folded into its group since the walk began.
    least: AtomicU32,
    /// Whether a warm load is installing (STATED-AT-LOAD).
    suspended: AtomicBool,
}

impl GroupWalk {
    /// The bytes of the state in the pool's handle.
    pub(super) const HANDLE: usize = size_of::<Self>();

    pub(super) const fn new() -> Self {
        Self {
            resume: AtomicUsize::new(NO_WALK),
            least: AtomicU32::new(u32::MAX),
            suspended: AtomicBool::new(false),
        }
    }
}

/// The group bounds of one volume as a holder of the pool gate reaches them: the words, where the place lists are
/// allocated, and the walk state.
#[derive(Clone, Copy)]
pub(super) struct Groups<'a> {
    pub(super) words: Option<&'a [AtomicU32]>,
    pub(super) walk: &'a GroupWalk,
}

impl Groups<'_> {
    /// The bound of `group`: zero with no words and while a warm load installs.
    #[inline(always)]
    pub(super) fn bound(&self, group: usize) -> u32 {
        match self.words {
            Some(words) if !self.walk.suspended.load(Ordering::Relaxed) => {
                words[group].load(Ordering::Relaxed)
            }
            _ => 0,
        }
    }

    /// Gives every group `bound`, the volume's bound, closes any open walk and ends a warm load's suspension.
    pub(super) fn state(&self, bound: u32) {
        for word in self.words.unwrap_or_default() {
            word.store(bound, Ordering::Relaxed);
        }
        self.walk.resume.store(NO_WALK, Ordering::Relaxed);
        self.walk.suspended.store(false, Ordering::Relaxed);
    }

    /// Begins a warm load's installs: until [`state`](Self::state) every group reads a bound of zero.
    pub(super) fn suspend(&self) {
        self.walk.suspended.store(true, Ordering::Relaxed);
    }

    /// Folds the deadline of a resident that a bind is making in `slot` into its group's bound, and into the open
    /// walk's least when the walk is in that group, so the walk's end cannot raise the bound above it.
    #[inline(always)]
    pub(super) fn lower(&self, slot: usize, deadline: u32) {
        let Some(words) = self.words else {
            return;
        };
        let group = slot / GROUP;
        if deadline < words[group].load(Ordering::Relaxed) {
            words[group].store(deadline, Ordering::Relaxed);
        }
        let resume = self.walk.resume.load(Ordering::Relaxed);
        if resume != NO_WALK
            && resume / GROUP == group
            && deadline < self.walk.least.load(Ordering::Relaxed)
        {
            self.walk.least.store(deadline, Ordering::Relaxed);
        }
    }

    /// Whether an open walk rests on `cursor`: the walk began at its group's first slot and passed every slot up to
    /// `cursor`, which no other hand moved since.
    #[inline(always)]
    pub(super) fn resumes_at(&self, cursor: usize) -> bool {
        self.walk.resume.load(Ordering::Relaxed) == cursor
    }

    /// Opens a walk at `first`, a group's first slot, and closes any other.
    #[inline(always)]
    pub(super) fn begin(&self, first: usize) {
        debug_assert!(first.is_multiple_of(GROUP));
        self.walk.least.store(u32::MAX, Ordering::Relaxed);
        self.walk.resume.store(first, Ordering::Relaxed);
    }

    /// Records that the open walk passed the slots up to `resume`, whose residents' least deadline is `least`.
    /// With `resume` at `end`, the group's end, the walk is whole: it closes, and its least becomes the stored
    /// bound of `group`.
    #[inline(always)]
    pub(super) fn walked(&self, group: usize, least: u32, resume: usize, end: usize) {
        let least = least.min(self.walk.least.load(Ordering::Relaxed));
        if resume != end {
            self.walk.least.store(least, Ordering::Relaxed);
            self.walk.resume.store(resume, Ordering::Relaxed);
            return;
        }
        if let Some(words) = self.words {
            words[group].store(least, Ordering::Relaxed);
        }
        self.walk.resume.store(NO_WALK, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU32;

    use super::{GROUP, GroupWalk, Groups};

    /// The zeroed words of `groups` groups, as the attach allocates them.
    fn zeroed(groups: usize) -> Vec<AtomicU32> {
        (0..groups).map(|_| AtomicU32::new(0)).collect()
    }

    /// With no words, and with words no hand wrote, every group reads zero, whatever a bind lowers, and the
    /// statement gives every group the volume's bound. A sweep that read `u32::MAX` for such a group would pass
    /// residents no bound covers.
    #[test]
    fn unwritten_bounds_read_as_reached_and_the_statement_gives_each_group_the_volumes() {
        let walk = GroupWalk::new();
        let none = Groups {
            words: None,
            walk: &walk,
        };
        none.lower(GROUP, 50);
        none.state(50);
        assert_eq!([0, 1, 2].map(|group| none.bound(group)), [0; 3]);
        let words = zeroed(3);
        let bounds = Groups {
            words: Some(&words),
            walk: &walk,
        };
        bounds.lower(GROUP, 50);
        assert_eq!([0, 1, 2].map(|group| bounds.bound(group)), [0; 3]);
        bounds.state(50);
        assert_eq!([0, 1, 2].map(|group| bounds.bound(group)), [50; 3]);
    }

    /// A lower deadline lowers a bound, a higher one leaves it, and a slot's deadline reaches the bound of its own
    /// group alone.
    #[test]
    fn a_deadline_lowers_the_bound_of_its_slots_group_alone() {
        let (walk, words) = (GroupWalk::new(), zeroed(4));
        let bounds = Groups {
            words: Some(&words),
            walk: &walk,
        };
        bounds.state(u32::MAX);
        bounds.lower(GROUP, 50);
        bounds.lower(2 * GROUP - 1, 70);
        bounds.lower(3 * GROUP, 9);
        assert_eq!(
            [0, 1, 2, 3].map(|group| bounds.bound(group)),
            [u32::MAX, 50, u32::MAX, 9]
        );
        bounds.lower(GROUP + 1, 40);
        assert_eq!(bounds.bound(1), 40);
    }

    /// A whole walk stores the least deadline it passed, above the bound it found. A deadline lowered into the
    /// walk's group while the walk rests stays under the stored bound, where a walk that stored only what it
    /// passed would raise the bound to 90 over a resident of deadline 30.
    #[test]
    fn a_whole_walk_states_the_least_it_passed_and_the_least_lowered_meanwhile() {
        let (walk, words) = (GroupWalk::new(), zeroed(2));
        let bounds = Groups {
            words: Some(&words),
            walk: &walk,
        };
        bounds.state(u32::MAX);
        bounds.lower(GROUP + 3, 10);
        bounds.begin(GROUP);
        assert!(bounds.resumes_at(GROUP));
        bounds.walked(1, 90, GROUP + 8, 2 * GROUP);
        assert!(bounds.resumes_at(GROUP + 8) && !bounds.resumes_at(GROUP + 9));
        assert_eq!(bounds.bound(1), 10, "an open walk leaves the bound");
        // A bind behind the cursor, and one in the other group, which the walk's least does not take.
        bounds.lower(GROUP + 1, 30);
        bounds.lower(1, 5);
        bounds.walked(1, 95, 2 * GROUP, 2 * GROUP);
        assert_eq!((bounds.bound(0), bounds.bound(1)), (5, 30));
        assert!(!bounds.resumes_at(2 * GROUP), "the walk closed");
        // With no walk open a lowered deadline reaches the bound alone, and the next walk starts from nothing.
        bounds.lower(GROUP + 2, 20);
        bounds.begin(GROUP);
        bounds.walked(1, 60, 2 * GROUP, 2 * GROUP);
        assert_eq!(bounds.bound(1), 60);
    }

    /// From a warm load's first install to its commit every group reads zero, whatever a bind or a walk stores
    /// meanwhile, and the commit gives every group the volume's bound and closes the walk that rested. A commit
    /// that kept the stored bounds would leave 80 and 90 over a resident the load installed with a deadline of 40.
    #[test]
    fn a_warm_load_suspends_the_bounds_and_its_commit_gives_each_group_the_volumes() {
        let (walk, words) = (GroupWalk::new(), zeroed(2));
        let bounds = Groups {
            words: Some(&words),
            walk: &walk,
        };
        bounds.state(u32::MAX);
        bounds.lower(0, 80);
        bounds.suspend();
        assert_eq!((bounds.bound(0), bounds.bound(1)), (0, 0));
        bounds.begin(0);
        bounds.walked(0, 90, GROUP, GROUP);
        bounds.begin(GROUP);
        bounds.walked(1, 90, GROUP + 8, 2 * GROUP);
        assert_eq!(
            bounds.bound(0),
            0,
            "a whole walk during the load leaves the reading"
        );
        bounds.state(40);
        assert_eq!((bounds.bound(0), bounds.bound(1)), (40, 40));
        assert!(!bounds.resumes_at(GROUP + 8), "the commit closed the walk");
    }
}
