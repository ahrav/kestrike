//! The exercise "a takeover" on the gated owner: a former keeps writes of known bytes in flight up to its end, and a
//! successor preempts its registration. `KESTRIKE_CELL_TAKEOVER` arms it for every start of a cycle.
//!
//! Invariants:
//!
//! - ARMED-ONLY: the word names the form of the takeover. With the word unset a tenure runs over the shape it
//!   would have without this module, and leaves no record of it.
//! - SAME-FORM: every start of a cycle takes the word of each earlier start whose owner entered a tenure, or no word
//!   where those took none. A start of another word is refused ahead of its launch, and its owner ahead of its
//!   tenure: a tenure over the longer shape could place an object in the named extents. A start reads the history that
//!   stands ahead of its launch, and its owner reads it again. The rule compares the records of one state directory.
//!   The start of a returned host reads that history as one of no form, and its owner does not read it again: behind an
//!   armed start that overtakes it there that owner runs a tenure of no form, each later start of the cycle is refused,
//!   and the cycle counts for no result.
//! - OWN-RECORD: the owner that enters a start writes the record of its form, under the owner lock and ahead of its
//!   tenure record, or refuses a record of a form that it was not given. So the record beside a tenure states that
//!   tenure's form, and shows by itself no entered tenure. The owner of a returned host takes no form and does not look
//!   at the record's name.
//! - APART: the named extents are the four units directly below the owner's byte bound. An armed tenure's
//!   shape ends below them, so no extent of the cache's layout names one. The driver's cap stays at the byte bound.

mod form;
mod form_tests;

pub(super) use form::{Form, TAKEOVER, lodged, next, same, shortened};
