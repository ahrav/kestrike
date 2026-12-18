//! The premise of the cache's fence, put to a shared Multi-Attach io2 volume: a completed Preempt-and-Abort ends
//! every earlier write attempt of the registrations it names. This module holds the writer's side: the case that
//! keeps stamped writes in flight at a fence another host sends, and the record of what became of each write. It
//! delivers a record and its reading, and no verdict on the premise.
//!
//! `holder` is the writer of the other keys' form, on one host of a pair. It takes the reservation under its own
//! pair and keeps stamped writes in flight over the trial's region. It stops at its first refused completion,
//! which is where the fence of the pair's other host meets it, collects every terminal, and takes the
//! reservation back for the next trial, no sooner than the window and five seconds later. Its stop follows its
//! last meeting by no less than the window and five seconds as well. The stop writes a controller disable, and
//! a reset of the deposed host inside the fencing side's window would be a second act on the write attempts the
//! fence is to end, so a run with no landing would speak for the fence and the reset together. The record alone
//! shows the wait, on the side's one clock: its end line, written ahead of the stop of the driver, holds
//! `end.clocks.monotonic_ns`, and the last trial's line holds the meeting as `writes.fence_met.at`.
//!
//! The case starts as root, alone in its process, by its exact name, in a boot of its host in which no attach
//! under another host identifier came first: a host keeps the host identifier of its first attach for a boot, so
//! the two forms run in separate boots. It reads `KESTRIKE_MAPPINGS` and these variables, the same on both
//! hosts: `KESTRIKE_FENCE_RECORD`, a directory for the side's record; `KESTRIKE_FENCE_REGION`, the first byte of
//! trial 0's region, each later trial's lying two region lengths further; `KESTRIKE_FENCE_SEED`, a whole number
//! that enters each side's nonce; and, with defaults, `KESTRIKE_FENCE_REGION_BYTES` (1,048,576), the bytes of
//! each trial's region, at most 268,435,456, since a scanning side keeps two scans of a region in memory;
//! `KESTRIKE_FENCE_TRIALS` (1); `KESTRIKE_FENCE_WINDOW_MS` (120,000), the time behind a
//! fence through which the fencing side scans, which sets how long the holder waits for its fence, the window
//! and a minute, and how soon its next trial or its stop follows, the window and five seconds behind the fence's
//! meeting;
//! and `KESTRIKE_FENCE_INTERVAL_MS` (100), the time between two planned scans. A trial's window holds at most
//! 65,536 slots, the window over the interval and one, and a run's trials at most 4,194,304 together. A
//! scanning side keeps a row of 64 bytes for each slot of each trial to its end: 4,194,304 rows are 268,435,456
//! bytes, at most 536,870,912 in vectors that hold up to twice their rows. With the two scans of a region at
//! its bound, 536,870,912 bytes, and one trial's rows as its line is written, at most 16,777,216 bytes, that is
//! 1,090,519,040 bytes, under the 2,147,483,648 bytes the bounds budget a side. The region's first byte and its
//! length are whole counts of 16,384 bytes, the length of one stamped write, and every trial's region lies
//! whole on the volume. A variable that is set to other than a whole number is refused by its name.
//!
//! The side says `READY <form> <trial>` behind its first completed write, `TRIAL <form> <trial> <word>` with its
//! counts at each trial's end, `LANDING` for a write the device served behind the first refused completion, and a
//! closing `RESULT` with the four words' counts and the record's SHA-256. Its word speaks for what it recorded,
//! its own writes. It ends at status 0 only with no landing and no failure; at the first of either it starts no
//! further trial. A trial that ends with a command still owed its terminal, a write silent past the collection's
//! thirty seconds among them, is written into the record as it stands under `ahead_of_stop`. The case's stop then
//! ends that command within its own thirty seconds, and the trial's line, its `TRIAL` line and `RESULT` hold
//! what the stop returned: a write set up behind the first refused completion that the device served only there
//! reads as a landing, and a stop the controller's reset proves gives a write no end. The case sends no clear and
//! removes no file, and a run leaves the volume reserved by its last holder.
//!
//! The holder writes, and keeps every write in memory, until the fence meets it, the window and a minute pass, or
//! its budget of 8,388,608 writes a trial is spent. It writes its record's header ahead of its attach,
//! so a record that holds its header alone is a side that ended ahead of its first trial's end, a failed attach
//! among the causes. A line that the record's file or the side's output refuses ends the side at a status other
//! than 0 behind its proven stop, with no line behind the refused one. The record's header states what a run
//! does not show; `session` holds those limits in words.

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
