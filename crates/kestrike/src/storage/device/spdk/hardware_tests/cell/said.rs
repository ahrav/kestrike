//! Cell commands can defer stderr output on a per-thread basis.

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
        if self.outer || std::thread::panicking() {
            let lines = match self.outer {
                true => QUEUED.take(),
                false => QUEUED.with_borrow_mut(|queued| queued.as_mut().map(std::mem::take)),
            };
            for line in lines.unwrap_or_default() {
                written(&line);
            }
        }
    }
}
