//! The boundary's token tables: the runtimes a C caller started, each with its loans and the completions a caller took and has not released, under one lock, and beside them the one handle each runtime's first handle call makes, in a place of its own that a lookup reads with no lock.
//!
//! Invariants owned by this module:
//!
//! - ONE LOCK, HELD FOR A LOOKUP ALONE: every function here but [`resolve`] takes the lock, reads or changes a slot, or reserves the room of one, and returns what it found. No call of a handle, no stop, no drop of a loan or of a completion and no copy of a caller's bytes runs under it: the caller acts on what a function returned, with the lock released, and a value a function cannot place is handed back for its drop there. So a call whose result is placed behind its work takes the lock twice: a write whose loan stands in its place (the loan out, then back) and a start that comes up (the room of its slot, then the slot). A call that places or takes one thing takes it once: a lend that the handle gives a loan, a write whose token names no loan in its place, a put, a loan's release, a take or a wait that finds a completion, a completion's release, the handle's call, a stop and a start refused behind its preparation. A call that reads its handle and places nothing takes it not at all: a get, an invalidate, a cancel, the clock, the counters, a lend that the handle refuses, as busy or stopped, and a take or a wait that finds no completion. Neither does a call refused ahead of its lookup, for its out-parameter or another argument, a start refused ahead of its preparation, or the version's call.
//! - A TOKEN NAMES ONE RUNTIME OR NOTHING: a token is a slot's index and that slot's generation, and a slot is never used again, since a handle a caller was given lives until the process exits. A slot's generation is its index plus one, so the first generation is 1 and the all-zero token names nothing, and a token that names no slot, or a slot at another generation, is refused.
//! - A RUNTIME IS SPENT ONCE: [`spend`] takes the runtime out of its slot, so a second stop, and a handle asked of a stopped runtime, find none. A handle a caller was given stays: completions, the clock and the counters are read through it behind the stop.
//! - A HANDLE IS KEPT FROM ITS FIRST TOKEN: a slot has no handle until [`handle`] first gives its token, so a runtime that is stopped with no handle given keeps no handle behind its stop: its shell goes with the runtime, and the slot's places stand empty. That first call makes the one handle of the slot, which lives as long as the process.
//! - A GIVEN HANDLE IS READ WITH NO LOCK: [`handle`] writes a slot's handle once, under the lock, into the place of the slot's index among the segments of [`GIVEN`], and [`resolve`] reads that place through two cells that are each written once, and takes no lock. A place is never cleared and a segment stands as long as the process, so a lookup finds no handle or the slot's one handle, whole. A lookup holds the token's generation to the slot's index, which A TOKEN NAMES ONE RUNTIME OR NOTHING makes the slot's own generation.
//! - BOUNDED BY THE ENTRIES: a runtime's loans and its kept completions each have one place for each entry of its configuration, prepared at its start. A loan and a taken completion each hold one entry of the handle's table, so neither can outnumber its places, and no call allocates for one. [`prepare`] reserves and fills the places, and reserves the room of the runtime's slot, ahead of the start's native bring-up and under the start's reservation, behind the hosted start's checks, which alone judge the count of entries. On aarch64 Linux `size_of` gives 68 bytes for a loan's place, a record of 64 and its place in the free list of 4, and 128 bytes for a kept completion's place: 196 bytes an entry, beside the entry's own buffer. They are process heap outside the runtime's budget: `dataplane.engine_bytes` limits what the hosted start charges, and these places are the boundary's own, prepared ahead of that start's table and charged to nothing. A preparation the allocator refuses keeps nothing, and its start is refused with no port started. [`admit`] then moves the places into the slot and allocates nothing: under the start's reservation no other preparation and no other admission runs between a start's preparation and its admission, so the slot's room stands as it was reserved. The boundary's own construction so leaves the interval in which the port is up; the hosted start's own allocations for each entry behind the port's start remain. A loan's place holds one loan at each generation of its record, 0 through 2^64 - 2, so it retires only behind 2^64 - 1 loans of its own, which no run reaches, and the loans' places stay as many as the entries. A runtime that came up keeps its places allocated, empty or not, until the process ends, also behind a stop with no handle asked; a start that returns a refusal behind its preparation drops them as it returns, and a start that holds its caller keeps them with the process.
//! - A LOAN'S TOKEN NAMES ONE LOAN OR NOTHING: [`Loans`] numbers a loan by its place and the count of the loans that place held before it, from 1, so the all-zero token names nothing and a spent token names nothing again, also once its place holds a later loan. A loan that one call works on stands out of its place for that call, and no second call takes it meanwhile.
//! - A COMPLETION IS KEPT UNDER ITS TICKET: [`Kept`] holds a taken completion in the place of its ticket's entry, under that ticket's generation, until that ticket releases it, once.

use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use super::super::{Completion, Handle, Lent, Runtime, Ticket};
use super::abi::{HandleToken, LoanToken, RuntimeToken};
use crate::records::Records;

/// The loans of one runtime, each in a record of its own: `Some` while it stands there, `None` while one call works on it with the lock released.
pub(super) struct Loans<T> {
    records: Records<Option<T>>,
}

impl<T> Loans<T> {
    /// Places for `entries` loans, or `None`, with nothing kept, where the allocator refuses them. A token's generation is its record's plus one, so a record's last generation leaves room for it.
    pub(super) fn try_new(entries: u32) -> Option<Self> {
        let records = Records::try_with_generation_limit(entries, u64::MAX - 1).ok()?;
        Some(Self { records })
    }

    /// Holds `loan` and returns its token's slot and generation, or hands the loan back where no place is free.
    pub(super) fn hold(&mut self, loan: T) -> Result<(u32, u64), T> {
        if !self.records.has_free() {
            return Err(loan);
        }
        let Ok((slot, generation)) = self.records.insert(Some(loan)) else {
            unreachable!("a free place takes the record")
        };
        Ok((slot, generation + 1))
    }

    /// Takes the loan a token names out of its place, for one call that works on it; `None` for a token that names no loan, a spent one among them, and for a loan that is out.
    pub(super) fn out(&mut self, slot: u32, generation: u64) -> Option<T> {
        (self.records)
            .get_mut(slot, generation.checked_sub(1)?)?
            .take()
    }

    /// Puts `loan` back into the place [`out`](Self::out) took it from, or hands it back where the token names no place whose loan is out.
    pub(super) fn back(&mut self, slot: u32, generation: u64, loan: T) -> Result<(), T> {
        let place = generation.checked_sub(1);
        match place.and_then(|generation| self.records.get_mut(slot, generation)) {
            Some(place @ None) => {
                *place = Some(loan);
                Ok(())
            }
            Some(Some(_)) | None => Err(loan),
        }
    }

    /// Spends a token: removes the loan it names from its place, which a later loan may take under another generation. `None`, with nothing changed, for a token that names no loan and for a loan that is out.
    pub(super) fn spend(&mut self, slot: u32, generation: u64) -> Option<T> {
        let generation = generation.checked_sub(1)?;
        self.records.get(slot, generation)?.as_ref()?;
        self.records.take(slot, generation)?
    }
}

/// The completions of one runtime that a caller took and has not released, each in the place of its ticket's entry.
pub(super) struct Kept<T> {
    places: Box<[Option<(u64, T)>]>,
}

impl<T> Kept<T> {
    /// A place for each of `entries` entries, each empty, or `None`, with nothing kept, where the allocator refuses them. The one reservation asks room for exactly the places, which become the table's boxed slice as they stand.
    pub(super) fn try_new(entries: u32) -> Option<Self> {
        let mut places = Vec::new();
        places
            .try_reserve_exact(usize::try_from(entries).ok()?)
            .ok()?;
        places.extend((0..entries).map(|_| None));
        Some(Self {
            places: places.into_boxed_slice(),
        })
    }

    /// Keeps `value` under the ticket of `entry` at `generation` and returns it where it now stands, or hands it back where the table has no such entry or the entry's place holds a value.
    pub(super) fn keep(&mut self, entry: u32, generation: u64, value: T) -> Result<&T, T> {
        let place = usize::try_from(entry).ok();
        match place.and_then(|entry| self.places.get_mut(entry)) {
            Some(place @ None) => Ok(&place.insert((generation, value)).1),
            Some(Some(_)) | None => Err(value),
        }
    }

    /// Takes the value kept under the ticket of `entry` at `generation` out of its place; `None` for a ticket that keeps none, a released one among them.
    pub(super) fn release(&mut self, entry: u32, generation: u64) -> Option<T> {
        let place = self.places.get_mut(usize::try_from(entry).ok()?)?;
        let kept = place.take_if(|(kept, _)| *kept == generation)?;
        Some(kept.1)
    }
}

/// One admitted runtime.
struct Slot {
    generation: u64,
    /// The runtime, until its stop spends it.
    runtime: Option<Runtime>,
    loans: Loans<Lent>,
    kept: Kept<Completion>,
}

static SLOTS: Mutex<Vec<Slot>> = Mutex::new(Vec::new());

/// The slots. A poisoned lock is taken as it stands: no section of this module panics between two changes of a slot.
fn lock() -> MutexGuard<'static, Vec<Slot>> {
    SLOTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The slot that `slot` and `generation` name, if they name one.
fn named(slots: &mut [Slot], slot: u32, generation: u64) -> Option<&mut Slot> {
    let slot = slots.get_mut(usize::try_from(slot).ok()?)?;
    (slot.generation == generation).then_some(slot)
}

/// The count of [`GIVEN`]'s segments. Segment `k` holds `2^k` places, those of the slots `2^k - 1` through `2^(k + 1) - 2`, so the segments hold a place for every slot but `u32::MAX`, which is given no handle.
const SEGMENTS: usize = 32;

/// One segment of [`GIVEN`]: a place for each of its slots, written once, with that slot's handle.
type Segment = Box<[OnceLock<&'static Handle>]>;

/// The handles given, each in the place of its slot's index. A GIVEN HANDLE IS READ WITH NO LOCK: [`handle`] makes a segment with the first handle of its slots and writes each place once, both under the lock, and [`resolve`] reads with none.
static GIVEN: [OnceLock<Segment>; SEGMENTS] = [const { OnceLock::new() }; SEGMENTS];

/// The generation of the slot at index `slot`, as A TOKEN NAMES ONE RUNTIME OR NOTHING states it.
fn slot_generation(slot: u32) -> u64 {
    u64::from(slot) + 1
}

/// The segment of `slot` among [`GIVEN`]'s and the slot's place in it; `None` for the slot `u32::MAX` alone, whose segment would be a thirty-third.
fn place(slot: u32) -> Option<(usize, usize)> {
    let segment = (u64::from(slot) + 1).ilog2();
    // The segment's first slot, which is the count of the places in the segments ahead of it.
    let first = 1_u32.checked_shl(segment)? - 1;
    let within = slot.checked_sub(first)?;
    Some((
        usize::try_from(segment).ok()?,
        usize::try_from(within).ok()?,
    ))
}

/// The places of one runtime's loans and kept completions, prepared ahead of its start's native bring-up: what [`prepare`] makes and [`admit`] moves into the runtime's slot.
pub(super) struct Places {
    loans: Loans<Lent>,
    kept: Kept<Completion>,
}

/// Prepares the places of a runtime of `entries` entries, and the room of its slot among the slots; `None` where the allocator refuses one of the three, with what was made before it dropped and the lock released.
///
/// BOUNDED BY THE ENTRIES: a start calls this under its reservation, behind the hosted start's checks and ahead of every native step.
pub(super) fn prepare(entries: u32) -> Option<Places> {
    let places = Places {
        loans: Loans::try_new(entries)?,
        kept: Kept::try_new(entries)?,
    };
    let roomy = lock().try_reserve(1).is_ok();
    roomy.then_some(places)
}

/// Admits a started runtime, with the places its start prepared, into a slot of its own and returns its token. The push stands in the room [`prepare`] reserved, under the start's reservation.
pub(super) fn admit(runtime: Runtime, places: Places) -> RuntimeToken {
    let Places { loans, kept } = places;
    let mut slots = lock();
    // The hosted start gives a process one runtime and the crate's own cases a few, so the slots' count fits a token's word.
    let slot = u32::try_from(slots.len()).expect("the runtimes of one process fit a token's slot");
    let generation = slot_generation(slot);
    slots.push(Slot {
        generation,
        runtime: Some(runtime),
        loans,
        kept,
    });
    RuntimeToken { slot, generation }
}

/// Takes the runtime `token` names out of its slot, for its stop; `None` for a token that names none, a spent one among them.
pub(super) fn spend(token: RuntimeToken) -> Option<Runtime> {
    named(&mut lock(), token.slot, token.generation)?
        .runtime
        .take()
}

/// The token of the handle of the runtime `token` names; `None` for a token that names no runtime, a stopped one among them, and for the slot `u32::MAX`, which has no place. The first call for a runtime makes its one handle and writes it into the slot's place, which keeps it from then on; the first handle of a segment's slots makes that segment.
pub(super) fn handle(token: RuntimeToken) -> Option<HandleToken> {
    let RuntimeToken { slot, generation } = token;
    let mut slots = lock();
    let found = named(&mut slots, slot, generation)?;
    let runtime = found.runtime.as_ref()?;
    let (segment, within) = place(slot)?;
    let places = (GIVEN.get(segment)?)
        .get_or_init(|| (0..1_usize << segment).map(|_| OnceLock::new()).collect());
    (places.get(within)?).get_or_init(|| Box::leak(Box::new(runtime.handle())));
    Some(HandleToken { slot, generation })
}

/// The handle `token` names, for one call of it; `None` for a token that names none: a slot whose handle no call was given among them. A GIVEN HANDLE IS READ WITH NO LOCK: the call reads the slot's place alone.
pub(super) fn resolve(token: HandleToken) -> Option<&'static Handle> {
    let HandleToken { slot, generation } = token;
    if generation != slot_generation(slot) {
        return None;
    }
    let (segment, within) = place(slot)?;
    (GIVEN.get(segment)?.get()?.get(within)?.get()).copied()
}

/// Holds `lent` among the loans of the handle `token` names and returns its token, or hands it back where the token names no handle or no place is free.
pub(super) fn lend(token: HandleToken, lent: Lent) -> Result<LoanToken, Lent> {
    let mut slots = lock();
    let Some(slot) = named(&mut slots, token.slot, token.generation) else {
        return Err(lent);
    };
    let (slot, generation) = slot.loans.hold(lent)?;
    Ok(LoanToken { slot, generation })
}

/// Takes the loan `loan` names out of its place, for one write behind the lock's release, as [`Loans::out`] does.
pub(super) fn loan_out(token: HandleToken, loan: LoanToken) -> Option<Lent> {
    let mut slots = lock();
    let loans = &mut named(&mut slots, token.slot, token.generation)?.loans;
    loans.out(loan.slot, loan.generation)
}

/// Puts `lent` back into the place [`loan_out`] took it from, as [`Loans::back`] does.
pub(super) fn loan_back(token: HandleToken, loan: LoanToken, lent: Lent) -> Result<(), Lent> {
    let mut slots = lock();
    let Some(slot) = named(&mut slots, token.slot, token.generation) else {
        return Err(lent);
    };
    slot.loans.back(loan.slot, loan.generation, lent)
}

/// Spends `loan`, for its put or its release behind the lock's release, as [`Loans::spend`] does.
pub(super) fn loan_spend(token: HandleToken, loan: LoanToken) -> Option<Lent> {
    let mut slots = lock();
    let loans = &mut named(&mut slots, token.slot, token.generation)?.loans;
    loans.spend(loan.slot, loan.generation)
}

/// Keeps `completion` under `ticket` among the kept completions of the handle `token` names and returns what `read` reads of it where it stands, so a pointer `read` takes into it holds until the release. Hands the completion back where the token names no handle or [`Kept::keep`] has no place for it. `read` runs under the lock and calls nothing of the handle.
pub(super) fn keep<R>(
    token: HandleToken,
    ticket: Ticket,
    completion: Completion,
    read: impl FnOnce(&Completion) -> R,
) -> Result<R, Completion> {
    let mut slots = lock();
    let Some(slot) = named(&mut slots, token.slot, token.generation) else {
        return Err(completion);
    };
    let kept = (slot.kept).keep(ticket.entry, ticket.generation, completion)?;
    Ok(read(kept))
}

/// Takes the completion kept under `ticket` out of its place, for its drop behind the lock's release, as [`Kept::release`] does.
pub(super) fn release(token: HandleToken, ticket: Ticket) -> Option<Completion> {
    let mut slots = lock();
    let kept = &mut named(&mut slots, token.slot, token.generation)?.kept;
    kept.release(ticket.entry, ticket.generation)
}

#[cfg(test)]
mod tests {
    use super::{SEGMENTS, place};

    /// The places are the slots in order: segment `k` starts at the slot `2^k - 1` and holds `2^k` places, so a slot's place lies within its segment and no two slots share one. The slot `u32::MAX` alone has none.
    #[test]
    fn each_slot_but_the_last_has_a_place_of_its_own_within_its_segment() {
        let segments = u32::try_from(SEGMENTS).expect("the segments' count fits a word");
        let borders = (0..segments).flat_map(|segment| {
            let first = (1_u32 << segment) - 1;
            [first.saturating_sub(1), first, first + 1]
        });
        for slot in (0..4_096).chain(borders).chain([u32::MAX - 1]) {
            let (segment, within) = place(slot).expect("a slot below the last has a place");
            assert!(segment < SEGMENTS, "slot {slot}");
            assert!(within < 1_usize << segment, "slot {slot}");
            let within = u64::try_from(within).expect("a place's index fits a word");
            assert_eq!((1_u64 << segment) - 1 + within, u64::from(slot));
        }
        assert_eq!(place(u32::MAX), None);
    }
}
