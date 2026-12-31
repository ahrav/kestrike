//! The exercise "a takeover" on the gated owner: a former runs a stream of writes of known bytes, and a successor preempts
//! its registration. The stream aims at writes in flight up to the former's end, and no record shows that it kept them so.
//! `KESTRIKE_CELL_TAKEOVER` arms the exercise for every start of a cycle.
//!
//! Invariants:
//!
//! - ARMED-ONLY: the word names the form of the takeover. With the word unset a tenure runs the adapter it would
//!   run without this module, over the shape and the queue depth it would have, starts no worker and leaves no record
//!   of it.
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
//! - PASS-THROUGH: the recording disk hands each command of the cache to the driver, and each terminal of one
//!   to the cache, unchanged and in the driver's order. It keeps the terminals of its own commands, which
//!   carry tokens that no command table issues. An armed driver starts with a queue slot for each of its own
//!   commands beside the cache's table, and an armed arena holds a buffer for each beside the cache's fills. The driver
//!   of a kind that one host alone reaches gets no such slots: a start and an owner of that kind refuse the word.
//! - BEHIND-OPEN: the disk writes a record only for an ask that it takes, and it takes one only where the look for it
//!   reads the start's accepted open record beside the ask, with the ask's session. A command asks only behind that
//!   record as well. So a record of the disk stands beside that open record. The late record answers no ask: the disk
//!   leaves one only in a tenure in which it took an ask, and the record repeats the last of those.
//! - OWN-START: each ask and each answer states the digest of its start's record. The disk's side takes the digest of its
//!   own once, at the tenure's entry, and takes no ask of another. So an ask that an earlier launch left under the same
//!   ordinal and session has no block written.
//! - MADE-MARK: in the forms `foreign` and `refused` the second host takes over from a former that stays attached and
//!   serves, on a mark that the exercise makes: no detach stands behind it. The start's word alone arms that
//!   ([`Form::made`]), and the record of such a start says so by two sentences and a member that no other record holds. So
//!   a cycle of these forms is read for the device's answer to the preempt and for no step of the product's takeover.
//! - STORE-LISTED: nothing holds the former's store quiet in those two forms, and the successor reads a copy of it. So
//!   each record of the former's stream states that store, at the answer to an ask and at the stream's end, beside the
//!   listing of the copy in the successor's record. Three equal listings show one content at those three readings
//!   alone, each of which takes one file behind the other.
//! - PREEMPT-BOUND: in those two forms the former's acknowledgments are bounded by the length of its ledger at the line of
//!   `pending`, behind which the second host starts. `mark` and `probe` on the former's host write that boundary, and the
//!   check on the second host reads it beside the fence that the device granted there ([`pairing`]). No instant of the two
//!   hosts is compared.
//! - KILLED-FORMER: in the form `joined` the former was killed at a held instant and its host was detached by the provider,
//!   so its successor starts from the provider's own readings and its record states a played mark. The former's records
//!   stand in the second host's directory, and nothing of the form is a result without the record of that hold ([`joined`]).

mod adapter;
mod adapter_tests;

mod block;
mod block_tests;

mod checks_tests;
mod commands;
mod commands_tests;

mod desk;
mod desk_tests;

mod disk;
mod disk_tests;

mod fence;
mod fence_tests;

mod form;
mod form_tests;

mod hosts_tests;

mod joined;
mod joined_tests;

mod late;
mod late_tests;

mod marked;

mod pairing;
mod pairing_tests;

mod records;

mod store;
mod store_tests;

mod stream;
mod stream_tests;

mod verdict;

mod worker;

pub(super) use adapter::tenured;
pub(super) use commands::{
    late_command, overwrite_command, pending_command, readback_command, successor_command, unarmed,
};
pub(super) use desk::{Armed, PATIENCE_US, turned};
pub(super) use form::{EXTENTS, Form, TAKEOVER, judges, lodged, matched, next, same, shortened};
pub(super) use joined::{admits, kills, witnessed};
pub(super) use marked::mark;
pub(super) use verdict::{Taken, Taking};
