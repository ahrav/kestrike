//! The premise of the cache's fence, put to a shared Multi-Attach io2 volume: a completed Preempt-and-Abort ends
//! every earlier write attempt of the registrations it names. This module holds the writer's side: the case that
//! keeps stamped writes in flight at a fence another host sends, and the record of what became of each write. It
//! delivers a record and its reading, and no verdict on the premise.
//!
//! `holder` is the writer of the other keys' form, on one host of a pair. It takes the reservation under its own
//! pair and keeps stamped writes in flight over the trial's region. It stops at its first refused completion,
//! which is where the fence of the pair's other host meets it, collects every terminal, and takes the
//! reservation back for the next trial, no sooner than the window and five seconds later.
//!
//! The case starts as root, alone in its process, by its exact name, with `KESTRIKE_MAPPINGS` and these
//! variables, the same on both hosts: `KESTRIKE_FENCE_RECORD`, a directory for the side's record;
//! `KESTRIKE_FENCE_REGION`, the first byte of trial 0's region, each later trial's lying two region lengths
//! further; `KESTRIKE_FENCE_SEED`; and, with defaults, `KESTRIKE_FENCE_REGION_BYTES` (1,048,576),
//! `KESTRIKE_FENCE_TRIALS` (1), `KESTRIKE_FENCE_WINDOW_MS` (120,000) and `KESTRIKE_FENCE_INTERVAL_MS` (100).
//!
//! The side says `READY <form> <trial>` behind its first completed write, `TRIAL <form> <trial> <word>` with its
//! counts at each trial's end, `LANDING` for a write the device served behind the first refused completion, and a
//! closing `RESULT` with the four words' counts and the record's SHA-256. Its word speaks for what it recorded,
//! its own writes. It ends at status 0 only with no landing and no failure; at the first of either it starts no
//! further trial. The case sends no clear and removes no file, and a run leaves the volume reserved by its last
//! holder.
//!
//! The holder writes, and keeps every write's row in memory, until the fence meets it or the window and a minute
//! pass. It writes its record's header ahead of its attach, so a record that holds its header alone is a side
//! whose attach failed. The record's header states what a run does not show; `session` holds those limits in
//! words.

mod cases;
mod pace;
mod reading;
mod record;
mod reserve;
mod session;
mod stamp;
mod tests;
mod writer;

/// The other keys' form's writer.
#[test]
#[ignore = "needs a cell: root, a bound Multi-Attach io2 volume shared with the issuer's host, a region no other use touches, and KESTRIKE_MAPPINGS and the KESTRIKE_FENCE_* variables of the module documentation"]
fn holder() {
    cases::holder();
}
