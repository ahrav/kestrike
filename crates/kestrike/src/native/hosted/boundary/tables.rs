//! The boundary's token tables: the runtimes a C caller started, each with its one handle, under one lock.
//!
//! Invariants owned by this module:
//!
//! - ONE LOCK, HELD FOR A LOOKUP ALONE: every function here takes the lock, reads or changes a slot and returns what it found. No call of a handle, no stop and no copy of a caller's bytes runs under it: the caller acts on what a function returned, with the lock released.
//! - A TOKEN NAMES ONE RUNTIME OR NOTHING: a token is a slot's index and that slot's generation, and a slot is never used again, since a handle lives until the process exits. The first generation is 1, so the all-zero token names nothing, and a token that names no slot, or a slot at another generation, is refused.
//! - A RUNTIME IS SPENT ONCE: [`spend`] takes the runtime out of its slot, so a second stop, and a handle asked of a stopped runtime, find none. The slot's handle stays: completions, the clock and the counters are read through it behind the stop.

use std::sync::{Mutex, MutexGuard, PoisonError};

use super::super::{Handle, Runtime};
use super::abi::{HandleToken, RuntimeToken};

/// One admitted runtime.
struct Slot {
    generation: u64,
    /// The runtime, until its stop spends it.
    runtime: Option<Runtime>,
    /// The runtime's one handle, which every handle token of the slot names.
    handle: Handle,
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
    let handle = runtime.handle();
    slots.push(Slot {
        generation,
        runtime: Some(runtime),
        handle,
    });
    RuntimeToken { slot, generation }
}

/// Takes the runtime `token` names out of its slot, for its stop; `None` for a token that names none, a spent one among them.
pub(super) fn spend(token: RuntimeToken) -> Option<Runtime> {
    named(&mut lock(), token.slot, token.generation)?
        .runtime
        .take()
}

/// The token of the handle of the runtime `token` names; `None` for a token that names no runtime, a stopped one among them.
pub(super) fn handle(token: RuntimeToken) -> Option<HandleToken> {
    let RuntimeToken { slot, generation } = token;
    let live = named(&mut lock(), slot, generation)?.runtime.is_some();
    live.then_some(HandleToken { slot, generation })
}

/// A clone of the handle `token` names, for one call of it behind the lock's release; `None` for a token that names none.
pub(super) fn resolve(token: HandleToken) -> Option<Handle> {
    named(&mut lock(), token.slot, token.generation).map(|slot| slot.handle.clone())
}
