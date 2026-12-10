//! Cell commands can defer stderr output on a per-thread basis.
//!
//! [`said`] queues the line while the calling thread has an active queue. Dropping a [`Deferred`] that opened a
//! queue calls [`flushed`].

use std::cell::RefCell;
use std::io::Write;
use std::marker::PhantomData;

thread_local! {
    static QUEUED: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

pub(crate) fn said(line: std::fmt::Arguments<'_>) {
    let queued = QUEUED.with_borrow_mut(|queued| {
        let lines = queued.as_mut()?;
        lines.push(line.to_string());
        Some(())
    });
    if queued.is_none() {
        written(&line);
    }
}

fn written(line: &dyn std::fmt::Display) {
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "{line}").and_then(|()| err.flush());
}

/// `flushed` writes the calling thread's queued lines in order and removes the thread's queue.
pub(crate) fn flushed() {
    for line in QUEUED.take().unwrap_or_default() {
        written(&line);
    }
}

/// `Deferred::begin` opens the calling thread's queue where none is active. Nested `Deferred` scopes share the
/// outer scope's queue, which holds its lines in memory until `flushed` runs.
pub(crate) struct Deferred {
    outer: bool,
    _thread: PhantomData<*const ()>,
}

impl Deferred {
    pub(crate) fn begin() -> Self {
        let outer = QUEUED.with_borrow_mut(|queued| match queued {
            Some(_) => false,
            None => {
                *queued = Some(Vec::new());
                true
            }
        });
        Self {
            outer,
            _thread: PhantomData,
        }
    }
}

impl Drop for Deferred {
    fn drop(&mut self) {
        if self.outer {
            flushed();
        }
    }
}
