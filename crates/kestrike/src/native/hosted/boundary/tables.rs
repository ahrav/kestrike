//! The boundary's token tables: the runtimes a C caller started, each with its loans and the completions a caller took and has not released, under one lock, and beside the lock the one handle a runtime's first handle call makes, which a lookup reads with no lock.
//!
//! Invariants owned by this module:
//!
//! - ONE LOCK, HELD FOR A LOOKUP ALONE: every function here but [`resolve`] takes the lock, reads or changes a slot, or reserves the room of one, and returns what it found. No call of a handle, no stop, no drop of a loan or of a completion and no copy of a caller's bytes runs under it: the caller acts on what a function returned, with the lock released, and a value a function cannot place is handed back for its drop there. Two calls take the lock twice: a write whose loan stands in its place (the loan out, then back) and a start that comes up (the room of its slot, then the slot). A call that places, moves or spends one thing takes it once: a lend that the handle gives a loan, a write whose token names no loan in its place, a loan's put or release, a take or a wait that finds a completion, a completion's release, a start refused behind its preparation, a stop and the handle's call. A call that reaches a handle's lookup alone takes it not at all: the clock, the counters, a get, an invalidate, a cancel, a lend that the handle refuses, as busy or stopped, and a take or a wait that finds no completion. Neither does a call refused ahead of its lookup, for its out-parameter or another argument, a start refused ahead of its preparation, or the version's call.
//! - A TOKEN NAMES ONE RUNTIME OR NOTHING: a token is a slot's index and that slot's generation, and a slot is never used again, since a handle a caller was given lives until the process exits. The first generation is 1, so the all-zero token names nothing, and a token that names no slot, or a slot at another generation, is refused.
//! - A RUNTIME IS SPENT ONCE: [`spend`] takes the runtime out of its slot, so a second stop, and a handle asked of a stopped runtime, find none. A handle a caller was given stays: completions, the clock and the counters are read through it behind the stop.
//! - A HANDLE IS KEPT FROM ITS FIRST TOKEN: a slot has no handle until [`handle`] first gives its token, so a runtime that is stopped with no handle given keeps no handle behind its stop: its shell goes with the runtime, and the slot's places stand empty. That first call makes the one handle of the slot, which lives as long as the process, and gives it its place among the given handles.
//! - A HANDLE'S LOOKUP TAKES NO LOCK: [`resolve`] reads the handle a token names from [`GIVEN`], where a place is written once, by the first [`handle`] call of its slot under the lock, with the slot's generation beside the handle, and is never changed or moved: the groups of places are made one by one and none is made again. So a lookup is a read of a written place or of an empty one, and it answers as it would under the lock at the instant of that read: nothing ahead of the place's write, and the slot's one handle from then until the process exits. A lookup waits for no other call, a stop and a start among them.
//! - BOUNDED BY THE ENTRIES: a runtime's loans and its kept completions each have one place for each entry of its configuration, prepared at its start. A loan and a taken completion each hold one entry of the handle's table, so neither can outnumber its places, and no call allocates for one. [`prepare`] reserves and fills the places, and reserves the room of the runtime's slot, ahead of the start's native bring-up and under the start's reservation, behind the hosted start's checks, which alone judge the count of entries: a few machine words an entry beside the entry's own buffer. A preparation the allocator refuses keeps nothing, and its start is refused with no port started. [`admit`] then moves the places into the slot and allocates nothing: under the start's reservation no other preparation and no other admission runs between a start's preparation and its admission, so the slot's room stands as it was reserved. The boundary's own construction so leaves the interval in which the port is up; the hosted start's own allocations for each entry behind the port's start remain. A loan's place holds one loan at each generation of its record, 0 through 2^64 - 2, so it retires only behind 2^64 - 1 loans of its own, which no run reaches, and the loans' places stay as many as the entries. The places stay allocated, empty or not, until the process ends, also behind a stop with no handle asked.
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

/// The handle a slot's first handle call made, with the slot's generation: what a handle's token is held against.
struct Given {
    generation: u64,
    handle: &'static Handle,
}

/// The count of the groups of [`GIVEN`]: together they hold a place for every slot but the last a token's word can name, which no start reaches.
const GROUPS: usize = 32;

/// The handles given, by slot. Group `n` holds the `2^n` slots from slot `2^n - 1` on, so a group is made whole by the first handle call of one of its slots and a place never moves. A place is empty until its slot's first handle call writes it, once.
static GIVEN: [OnceLock<Box<[OnceLock<Given>]>>; GROUPS] = [const { OnceLock::new() }; GROUPS];

/// The group of `slot` among the given handles and its place in that group; `None` for the one slot that stands past the last group.
fn place(slot: u32) -> Option<(usize, usize)> {
    let ordinal = slot.checked_add(1)?;
    let group = ordinal.ilog2();
    Some((group as usize, (ordinal - (1 << group)) as usize))
}

/// What the first handle call of `slot` gave, read with no lock; `None` where no call has.
fn given(slot: u32) -> Option<&'static Given> {
    let (group, place) = place(slot)?;
    GIVEN[group].get()?[place].get()
}

/// Gives `slot` its place among the given handles where it has none: the handle `make` makes, beside `generation`. Makes the place's group where no earlier slot did. `None`, with `make` not called, where no group holds the slot. The caller holds the lock, so one call makes a group and one writes a place.
fn give(slot: u32, generation: u64, make: impl FnOnce() -> &'static Handle) -> Option<()> {
    let (group, place) = place(slot)?;
    let places =
        GIVEN[group].get_or_init(|| (0..1_usize << group).map(|_| OnceLock::new()).collect());
    places[place].get_or_init(|| Given {
        generation,
        handle: make(),
    });
    Some(())
}

/// The slots. A poisoned lock is taken as it stands: no section of this module panics between two changes of a slot.
fn lock() -> MutexGuard<'static, Vec<Slot>> {
    SLOTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The slot that `slot` and `generation` name, if they name one.
fn named(slots: &mut [Slot], slot: u32, generation: u64) -> Option<&mut Slot> {
    let slot = slots.get_mut(usize::try_from(slot).ok()?)?;
    (slot.generation == generation).then_some(slot)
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
    let generation = u64::from(slot) + 1;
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

/// The token of the handle of the runtime `token` names; `None` for a token that names no runtime, a stopped one among them. The first call for a runtime makes its one handle, which is kept from then on.
pub(super) fn handle(token: RuntimeToken) -> Option<HandleToken> {
    let RuntimeToken { slot, generation } = token;
    let mut slots = lock();
    let found = named(&mut slots, slot, generation)?;
    let runtime = found.runtime.as_ref()?;
    give(slot, generation, || Box::leak(Box::new(runtime.handle())))?;
    Some(HandleToken { slot, generation })
}

/// The handle `token` names, for one call of it; `None` for a token that names none: a slot whose handle no call was given among them.
///
/// A HANDLE'S LOOKUP TAKES NO LOCK: the read of the slot's place among the given handles is the whole lookup.
pub(super) fn resolve(token: HandleToken) -> Option<&'static Handle> {
    let given = given(token.slot)?;
    (given.generation == token.generation).then_some(given.handle)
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

#[cfg(all(test, not(loom)))]
mod tests {
    //! The places of the given handles, and a lookup beside a held lock.

    use std::collections::BTreeSet;
    use std::sync::mpsc;
    use std::thread;

    use super::super::super::config_tests::config;
    use super::super::abi::{OK, StopReport};
    use super::super::calls_tests::{PROMPT, handle_of, proven, sentinel, started_over, stop};
    use super::{lock, place, resolve};

    /// Group `n` opens at slot `2^n - 1` and holds `2^n` places, so the slots count through the groups in order: slot 0 alone in group 0, slots 1 and 2 in group 1, slots 3 through 6 in group 2, and the last group ends one slot short of the last a token's word names.
    #[test]
    fn a_slot_s_place_is_its_own_in_the_group_its_ordinal_opens() {
        let stated = [
            (0, Some((0, 0))),
            (1, Some((1, 0))),
            (2, Some((1, 1))),
            (3, Some((2, 0))),
            (6, Some((2, 3))),
            (7, Some((3, 0))),
            (1_022, Some((9, 511))),
            (1_023, Some((10, 0))),
            (u32::MAX - 1, Some((31, (1 << 31) - 1))),
            (u32::MAX, None),
        ];
        for (slot, at) in stated {
            assert_eq!(place(slot), at, "slot {slot}");
        }
        let places: BTreeSet<_> = (0..4_095).map(place).collect();
        assert_eq!(places.len(), 4_095, "no two slots share a place");
        let fitting =
            |at: &Option<(usize, usize)>| at.is_some_and(|(group, place)| place < 1 << group);
        assert!(
            places.iter().all(fitting),
            "a place stands inside its group"
        );
    }

    /// A handle's lookup takes no lock: it answers on another thread while this one holds the tables' lock. A lookup that took the lock would answer only behind the hold, past the case's patience.
    #[test]
    fn a_handle_s_lookup_answers_while_another_thread_holds_the_tables_lock() {
        let runtime = started_over(&config(), proven(), |_, _, _| {}, || {});
        let token = handle_of(runtime);
        let held = lock();
        let (answer, answered) = mpsc::channel();
        let looking = thread::spawn(move || {
            let _ = answer.send(resolve(token).is_some());
        });
        let found = answered.recv_timeout(PROMPT);
        drop(held);
        assert_eq!(found, Ok(true), "the lookup answered beside the held lock");
        looking.join().expect("the looking thread ends");
        assert_eq!(stop(runtime, &mut sentinel::<StopReport>()), OK);
    }
}
