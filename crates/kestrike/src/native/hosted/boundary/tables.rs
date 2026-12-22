//! The boundary's token tables: the runtimes a C caller started, each with the one handle its first handle call makes, under one lock.
//!
//! Invariants owned by this module:
//!
//! - ONE LOCK, HELD FOR A LOOKUP ALONE: every function here takes the lock, reads or changes a slot and returns what it found. No call of a handle, no stop and no copy of a caller's bytes runs under it: the caller acts on what a function returned, with the lock released.
//! - A TOKEN NAMES ONE RUNTIME OR NOTHING: a token is a slot's index and that slot's generation, and a slot is never used again, since a handle a caller was given lives until the process exits. The first generation is 1, so the all-zero token names nothing, and a token that names no slot, or a slot at another generation, is refused.
//! - A RUNTIME IS SPENT ONCE: [`spend`] takes the runtime out of its slot, so a second stop, and a handle asked of a stopped runtime, find none. A handle a caller was given stays: completions, the clock and the counters are read through it behind the stop.
//! - A HANDLE IS KEPT FROM ITS FIRST TOKEN: a slot holds no handle until [`handle`] first gives its token, so a runtime that is stopped with no handle given keeps nothing behind its stop. That first call makes the one handle of the slot, which lives as long as the process, and a lookup copies a reference to it out under the lock.

use std::sync::{Mutex, MutexGuard, PoisonError};

use super::super::{Handle, Runtime};
use super::abi::{HandleToken, RuntimeToken};

/// One admitted runtime.
struct Slot {
    generation: u64,
    /// The runtime, until its stop spends it.
    runtime: Option<Runtime>,
    /// The runtime's one handle, which every handle token of the slot names: none until the first call that gives its token, and kept for the process's life from then.
    handle: Option<&'static Handle>,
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

/// Admits a started runtime into a slot of its own and returns its token.
pub(super) fn admit(runtime: Runtime) -> RuntimeToken {
    let mut slots = lock();
    // The hosted start gives a process one runtime and the crate's own cases a few, so the slots' count fits a token's word.
    let slot = u32::try_from(slots.len()).expect("the runtimes of one process fit a token's slot");
    let generation = u64::from(slot) + 1;
    slots.push(Slot {
        generation,
        runtime: Some(runtime),
        handle: None,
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
    (found.handle).get_or_insert_with(|| Box::leak(Box::new(runtime.handle())));
    Some(HandleToken { slot, generation })
}

/// The handle `token` names, for one call of it behind the lock's release; `None` for a token that names none: a slot whose handle no call was given among them.
pub(super) fn resolve(token: HandleToken) -> Option<&'static Handle> {
    named(&mut lock(), token.slot, token.generation)?.handle
}
