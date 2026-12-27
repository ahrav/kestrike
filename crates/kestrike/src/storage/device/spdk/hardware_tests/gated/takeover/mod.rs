//! The exercise "a takeover" on the gated owner: the former keeps writes of known bytes in flight, a successor
//! preempts it, overwrites them with verified bytes and reads them back later.
//!
//! Invariants:
//!
//! - ARMED-ONLY: `KESTRIKE_CELL_TAKEOVER` names the form of the takeover. With the word unset the tenure runs
//!   the adapter it would run without this module, over the shape and the queue depth it would have.
//! - SAME-FORM: every start of a cycle takes the word of the cycle's first accepted start, or no word where that
//!   start took none. A start of another word is refused ahead of its launch, and its owner ahead of its
//!   tenure: a tenure over the longer shape could place an object in the named extents.
//! - APART: the named extents are the four units directly below the owner's byte bound. An armed tenure's
//!   shape ends below them, so no extent of the cache's layout names one.
//! - PASS-THROUGH: the recording disk hands each command of the cache to the driver, and each terminal of one
//!   to the cache, unchanged and in the driver's order. It keeps the terminals of its own commands, which
//!   carry tokens that no command table issues. An armed driver starts with a queue slot for each of its own
//!   commands beside the cache's table, and an armed arena holds a buffer for each beside the cache's fills.
//! - BEHIND-OPEN: the disk writes a record only for a command that asks, and a command asks only behind the
//!   start's accepted open record. So a record of the disk stands beside that open record.

mod adapter;
mod commands;

mod disk;
mod disk_tests;

mod form;

mod records;

pub(super) use adapter::tenured;
pub(super) use commands::{overwrite_command, pending_command, readback_command};
pub(super) use disk::{Armed, PATIENCE_US};
pub(super) use form::{EXTENTS, Form, TAKEOVER, lodged, next, same, shortened};
