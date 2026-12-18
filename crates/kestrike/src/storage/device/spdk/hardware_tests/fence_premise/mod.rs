//! The premise of the cache's fence, put to a shared Multi-Attach io2 volume: a completed Preempt-and-Abort ends
//! every earlier write attempt of the registrations it names. Each case keeps stamped writes in flight at a fence
//! and reads the region behind it for a landing, a block that differs between two ordered scans behind the
//! fence's end. The cases deliver a record and its reading, and no verdict on the premise.
//!
//! `holder` and `issuer` are the other keys' form, on the two hosts of a pair. The holder takes the reservation
//! under its own pair and keeps stamped writes in flight over the trial's region. The issuer waits a seeded 1.0
//! to 3.0 seconds from the first Report that shows the holder holding, registers, sends the Preempt-and-Abort of
//! the holder's key, and scans the region through the window behind a Report that shows it as the one holder.
//! The holder stops at its first refused completion, collects every terminal, and takes the reservation back for
//! the next trial, no sooner than the window and five seconds later. Its stop follows its last meeting by no
//! less than the window and five seconds as well. The stop writes a controller disable, and a reset of the
//! deposed host inside the issuer's window would be a second act on the write attempts the fence is to end, so
//! a run with no landing would speak for the fence and the reset together. The holder's record alone shows the
//! wait, on that side's one clock: its end line, written ahead of the stop of the driver, holds
//! `end.clocks.monotonic_ns`, and the last trial's line holds the meeting as `writes.fence_met.at`.
//!
//! `restart` is the restart's form, in one process on one host, behind the production attach case on the same
//! binding, with the pair's other host idle and unregistered. An earlier incarnation writes as the holder does
//! and ends by a proven controller disable with its writes outstanding; its successor runs the same-host restart
//! through the host's fencer, whose self Preempt-and-Abort is the fence, and scans through the released driver.
//! The cache has no barrier inside a tenure, so this form is a fence the owner sends against its own key: it
//! sends its self-preempt with the writes its earlier incarnation left outstanding at its disable, and the run
//! does not observe whether any of them was still pending at the provider at the self-preempt.
//!
//! Each case starts as root, alone in its process, by its exact name, in a boot of its host in which no attach
//! under another host identifier came first: a host keeps the host identifier of its first attach for a boot, so
//! the two forms run in separate boots. It reads `KESTRIKE_MAPPINGS` and these variables, the same on both
//! hosts: `KESTRIKE_FENCE_RECORD`, a directory for the side's record; `KESTRIKE_FENCE_REGION`, the first byte of
//! trial 0's region, each later trial's lying two region lengths further; `KESTRIKE_FENCE_SEED`, a whole number
//! that enters each side's nonce and the issuer's wait; and, with defaults, `KESTRIKE_FENCE_REGION_BYTES`
//! (1,048,576), the bytes of each trial's region, at most 268,435,456, since a scanning side keeps two scans of
//! a region in memory; `KESTRIKE_FENCE_TRIALS` (1); `KESTRIKE_FENCE_WINDOW_MS`
//! (120,000), the time behind a fence through which the fencing side scans, which sets how long the holder waits
//! for its fence, the window and a minute, and how soon its next trial or its stop follows, the window and five
//! seconds behind the fence's meeting; and `KESTRIKE_FENCE_INTERVAL_MS` (100), the time between two planned
//! scans. A trial's window holds at most 65,536 slots, the window over the interval and one, and a run's trials
//! at most 4,194,304 together. A scanning side keeps a row of 64 bytes for each slot of each trial to its end:
//! 4,194,304 rows are 268,435,456 bytes, at most 536,870,912 in vectors that hold up to twice their rows. With
//! the two scans of a region at its bound, 536,870,912 bytes, and one trial's rows as its line is written, at
//! most 16,777,216 bytes, that is 1,090,519,040 bytes, under the 2,147,483,648 bytes the bounds budget a side.
//! The region's first byte and its length are whole counts of 16,384 bytes, the length of one stamped write,
//! and every trial's region lies whole on the volume. A variable that is set to other than a whole number is
//! refused by its name.
//!
//! A side says `READY <form> <trial>` behind its first completed write, `TRIAL <form> <trial> <word>` with its
//! counts at each trial's end, a `LANDING` line for each landing, and a closing `RESULT` with the four words'
//! counts and the record's SHA-256. A fencing side's `LANDING` holds the block, its stamp and both scans, each
//! with its times and the name of its image's file, which stands beside the record; a writer's holds the block
//! and the sequence number of a write the device
//! served behind the first refused completion. A side's word speaks for what that side recorded, the holder's for
//! its writes and the issuer's for its fence and its scans: the cell joins the two sides' lines by trial. A side
//! ends at status 0 only with no landing and no failure; at the first of either it starts no further trial. A
//! holder's trial that ends with a command still owed its terminal, a write silent past the collection's thirty
//! seconds among them, is written into the record as it stands under `ahead_of_stop`. The holder's stop then
//! ends that command within its own thirty seconds, and the trial's line, its `TRIAL` line and `RESULT` hold
//! what the stop returned: a write set up behind the first refused completion that the device served only there
//! reads as a landing, and a stop the controller's reset proves gives a write no end. No
//! case sends a clear, removes a file, joins two hosts' lines or compares their clocks, and a run leaves the
//! volume reserved by its last holder: behind a run the cell releases both bindings, clears the reservation
//! through the kernel's driver and reads both hosts' Reports with no registrant.
//!
//! The issuer starts first: it waits the window and a minute for the holder's pair to hold. The holder writes,
//! and keeps every write in memory, until the fence meets it, the window and a minute pass, or its budget of
//! 8,388,608 writes a trial is spent. A side writes its record's header ahead of its attach, so a record that
//! holds its header alone is a side that ended ahead of its first trial's end, a failed attach among the causes.
//! A line that the record's file or the side's output refuses ends the side at a status other than 0 behind its
//! proven stop, with no line behind the refused one. The issuer takes its closing scans only while it holds the
//! reservation, behind a last trial that took its scans, and the restart's form only through a successor's
//! driver; a record's end line counts the closing scans its side took and names the trials left unclosed. A
//! trial that read `counted` or `apart` and had no closing scan keeps its word and its line, and `RESULT` counts
//! it under no word but in a count of its own, `unclosed`, which a side that scans says behind the four words'
//! counts. A closing scan compares the region with
//! the trial's last image as its file holds it, and takes the file only where its SHA-256 is the last scan's:
//! the record directory is the side's own, and an image that changed in it during a run reads as a closing
//! failure and never as a landing. The record's header states what a run does not show; `session` holds those
//! limits in words.

mod cases;
mod issue;
mod pace;
mod reading;
mod record;
mod reserve;
mod scan;
mod session;
mod stamp;
pub(super) mod tap;
mod tests;
mod writer;

/// The other keys' form's writer.
#[test]
#[ignore = "needs a cell: root, a bound Multi-Attach io2 volume shared with the issuer's host, a region no other use touches, and KESTRIKE_MAPPINGS and the KESTRIKE_FENCE_* variables of the module documentation"]
fn holder() {
    cases::holder();
}

/// The other keys' form's fencer, which scans the region behind its fence.
#[test]
#[ignore = "needs a cell: root, a bound Multi-Attach io2 volume shared with the holder's host, a region no other use touches, and KESTRIKE_MAPPINGS and the KESTRIKE_FENCE_* variables of the module documentation"]
fn issuer() {
    cases::issuer();
}

/// The restart's form: both incarnations, the fence and the scans in one process.
#[test]
#[ignore = "needs a cell: root, a bound Multi-Attach io2 volume whose own pair holds the reservation behind the production attach case, a region no other use touches, and KESTRIKE_MAPPINGS and the KESTRIKE_FENCE_* variables of the module documentation"]
fn restart() {
    cases::restart();
}
