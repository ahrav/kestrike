//! The planned handoff of the gated owner on the host pair.

mod acts;
mod acts_tests;

use std::cell::Cell;

use crate::net::Handoff;

thread_local! {
    static VIEWS: Cell<u64> = const { Cell::new(0) };
}

pub(super) fn turned(views: u64, _transfer: Option<Handoff>) {
    VIEWS.set(views);
}
