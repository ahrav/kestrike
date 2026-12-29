//! [`bounded`] runs `body` within one unwind boundary on the calling thread. A process-wide panic hook,
//! installed once, records the calling thread's first panic in its innermost `bounded` call, counts the
//! panic under the thread's adopted owner if its index is below [`OWNERS`], or under `UNNAMED` otherwise,
//! then calls the previous hook.
//!
//! A [`PanicNote`] pairs the calling thread's recorded panic with the `owner` passed to [`bounded`].

use std::cell::Cell;
use std::sync::Once;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::storage::contain;

pub const OWNERS: usize = crate::failover::identity::Split::MOST as usize;

thread_local! {
    /// `None` marks an inactive thread. In the innermost `bounded` call, `Some(None)` awaits the first panic
    /// and `Some(Some(text))` retains its hook text.
    static STRUCK: Cell<Option<Option<String>>> = const { Cell::new(None) };
    static OWNER: Cell<Option<usize>> = const { Cell::new(None) };
}

static HOOKED: Once = Once::new();
static OWNED: [AtomicU64; OWNERS] = [const { AtomicU64::new(0) }; OWNERS];
static UNNAMED: AtomicU64 = AtomicU64::new(0);

/// The first panic inside one call of [`bounded`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanicNote {
    pub owner: String,
    /// The panic hook's display text gives the source location followed by the message.
    pub text: String,
}

fn hooked() {
    HOOKED.call_once(|| {
        let earlier = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |information| {
            let _ = STRUCK.try_with(|struck| {
                struck.set(match struck.take() {
                    Some(None) => Some(Some(information.to_string())),
                    kept => kept,
                });
            });
            let owner = OWNER.try_with(Cell::get).ok().flatten();
            counter(owner).fetch_add(1, Ordering::AcqRel);
            earlier(information);
        }));
    });
}

fn counter(owner: Option<usize>) -> &'static AtomicU64 {
    owner.and_then(|owner| OWNED.get(owner)).unwrap_or(&UNNAMED)
}

pub fn strike(owner: usize) {
    counter(Some(owner)).fetch_add(1, Ordering::AcqRel);
}

pub fn adopt(owner: Option<usize>) {
    hooked();
    OWNER.set(owner);
}

pub fn owner() -> Option<usize> {
    OWNER.get()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    owner: usize,
    owned: u64,
    unnamed: u64,
}

fn counts(owner: usize) -> (u64, u64) {
    let owned = OWNED.get(owner).map(|count| count.load(Ordering::Acquire));
    (owned.unwrap_or(0), UNNAMED.load(Ordering::Acquire))
}

pub fn mark(owner: usize) -> Mark {
    hooked();
    let (owned, unnamed) = counts(owner);
    Mark {
        owner,
        owned,
        unnamed,
    }
}

impl Mark {
    pub fn struck(&self) -> bool {
        counts(self.owner) != (self.owned, self.unnamed)
    }
}

/// Runs `body` and returns its value, or `None` if it unwound, with the note of the first panic of this thread
/// during the call. A panic caught inside `body` can produce both a return value and a note. The note records
/// only panics observed by the hook, which `resume_unwind` bypasses. An inner call's panics stay in its own
/// note.
pub fn bounded<T>(owner: &str, body: impl FnOnce() -> T) -> (Option<T>, Option<PanicNote>) {
    hooked();
    let outer = STRUCK.replace(Some(None));
    let returned = contain(body).ok();
    let text = STRUCK.replace(outer).flatten();
    let note = text.map(|text| PanicNote {
        owner: owner.to_owned(),
        text,
    });
    (returned, note)
}

#[cfg(test)]
#[path = "panic_note_tests.rs"]
mod tests;
