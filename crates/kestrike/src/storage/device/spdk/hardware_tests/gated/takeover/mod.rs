//! The exercise "a takeover" on the gated owner: a former keeps writes of known bytes out up to its end, and a
//! successor preempts its registration. `KESTRIKE_CELL_TAKEOVER` arms it for every start of a cycle.
//!
//! Invariants:
//!
//! - ARMED-ONLY: the word names the form of the takeover. With the word unset a tenure runs over the shape it
//!   would have without this module, and leaves no record of it.
//! - SAME-FORM: every start of a cycle takes the word of the cycle's first accepted start, or no word where that
//!   start took none. A start of another word is refused ahead of its launch, and its owner ahead of its
//!   tenure: a tenure over the longer shape could place an object in the named extents.
//! - APART: the named extents are the four units directly below the owner's byte bound. An armed tenure's
//!   shape ends below them, so no extent of the cache's layout names one.

mod form;
mod form_tests;

pub(super) use form::{Form, TAKEOVER, lodged, next, same, shortened};
