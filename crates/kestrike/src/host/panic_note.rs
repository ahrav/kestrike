//! [`bounded`] runs `body` within one unwind boundary on the calling thread. A process-wide panic hook,
//! installed once, records the calling thread's first panic in its innermost `bounded` call and then calls
//! the hook it replaced.
//!
//! A [`PanicNote`] pairs the calling thread's recorded panic with the `owner` passed to [`bounded`].

use std::cell::Cell;
use std::sync::Once;

use crate::storage::contain;

thread_local! {
    /// `None` marks an inactive thread. In the innermost `bounded` call, `Some(None)` awaits the first panic
    /// and `Some(Some(text))` retains its hook text.
    static STRUCK: Cell<Option<Option<String>>> = const { Cell::new(None) };
}

static HOOKED: Once = Once::new();

/// The first panic inside one call of [`bounded`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanicNote {
    pub owner: String,
    /// The panic hook's display text gives the source location followed by the message.
    pub text: String,
}

/// Runs `body` and returns its value, or `None` if it unwound, with the note of the first panic of this thread
/// during the call. A panic caught inside `body` can produce both a return value and a note. The note records
/// only panics observed by the hook, which `resume_unwind` bypasses. An inner call's panics stay in its own
/// note.
pub fn bounded<T>(owner: &str, body: impl FnOnce() -> T) -> (Option<T>, Option<PanicNote>) {
    HOOKED.call_once(|| {
        let earlier = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |information| {
            let _ = STRUCK.try_with(|struck| {
                struck.set(match struck.take() {
                    Some(None) => Some(Some(information.to_string())),
                    kept => kept,
                });
            });
            earlier(information);
        }));
    });
    let outer = STRUCK.replace(Some(None));
    let returned = contain(body).ok();
    let text = STRUCK.replace(outer).flatten();
    let note = text.map(|text| PanicNote {
        owner: owner.to_owned(),
        text,
    });
    (returned, note)
}
