//! The premise of the cache's fence, put to a shared Multi-Attach io2 volume: a completed Preempt-and-Abort ends
//! every earlier write attempt of the registrations it names. This module holds the writer's side: the case that
//! keeps stamped writes in flight at a fence another host sends, and the record of what became of each write. It
//! delivers a record and its reading, and no verdict on the premise.
//!
//! `holder` is the writer of the other keys' form, on one host of a pair. It takes the reservation under its own
//! pair and keeps stamped writes in flight over the trial's region. It stops at its first refused completion,
//! which is where the fence of the pair's other host meets it, collects every terminal, and takes the
//! reservation back for the next trial, no sooner than the window and five seconds later. Behind a last trial
//! that read `counted` or `apart`, with no line refused, its stop follows the meeting by no less than the window
//! and five seconds as well, on the holder's own clock. The stop writes a controller disable, and a reset of
//! the deposed host inside the fencing side's window would be a second act on the write attempts the fence is
//! to end, so a run with no landing would speak for the fence and the reset together. The wait is counted from
//! the holder's meeting and not from the fence's end, which the fencing side alone sees: it keeps the stop out
//! of that side's window only where the fence ended within five seconds of the meeting, and the holder's record
//! does not show whether it did. The wait is not kept everywhere. A trial that read `landing` or `failure`, a
//! trial whose line the record's file or the side's output refused, and a trial that ended with a command
//! still owed its terminal are each followed by the stop at once, so the disable can fall inside that window.
//! The record shows the wait alone, on the side's one clock: its end line, written ahead of the stop of the
//! driver, holds `end.clocks.monotonic_ns`, and the last trial's line holds the meeting as
//! `writes.fence_met.at`.
//!
//! The case starts as root, alone in its process, by its exact name and with `--test-threads=1`, in a boot of
//! its host in which no attach under another host identifier came first: a host keeps the host identifier of its
//! first attach for a boot, so the two forms run in separate boots. A start that selects no count of test
//! threads, or another count than one, fails at the case's first check with nothing attached: beside more than
//! one test thread libtest writes to descriptor 1 from a thread of its own, which no latch of the side covers.
//! The case reads `KESTRIKE_MAPPINGS` and these variables, the same on both
//! hosts: `KESTRIKE_FENCE_RECORD`, a directory for the side's record; `KESTRIKE_FENCE_REGION`, the first byte of
//! trial 0's region, each later trial's lying two region lengths further; `KESTRIKE_FENCE_SEED`, a whole number
//! that enters each side's nonce; and, with defaults, `KESTRIKE_FENCE_REGION_BYTES` (1,048,576), the bytes of
//! each trial's region, at most 268,435,456, since a scanning side keeps two scans of a region in memory;
//! `KESTRIKE_FENCE_TRIALS` (1); `KESTRIKE_FENCE_WINDOW_MS` (120,000), the time behind a
//! fence through which the fencing side scans, which sets how long the holder waits for its fence, the window
//! and a minute, and how soon its next trial or its stop follows, the window and five seconds behind the fence's
//! meeting;
//! and `KESTRIKE_FENCE_INTERVAL_MS` (100), the time between two planned scans. A trial's window holds at most
//! 65,536 slots, the window over the interval and one. A window that is no multiple of the interval is taken:
//! its last planned slot stands the window over the interval, rounded down, intervals behind the fence's end,
//! ahead of the window's end. A run's trials hold at most 4,194,304 slots together, each trial counted as its
//! own slots and 256 more, so a run has at most 16,320 trials.
//!
//! Those bounds hold a scanning side's history under the 2,147,483,648 bytes they budget a side, and `session`
//! states the inequality in code. A slot kept to the run's end costs at most 128 bytes, a row of 64 bytes in a
//! vector that holds up to twice its rows, and a trial beside its slots at most 32,768 bytes, the 256 slots:
//! its record of scans, its vectors' least capacity and the path of its last image. So 4,194,304 slots are at
//! most 536,870,912 bytes. The two scans of a region at its bound, with their vectors of units, are
//! 537,919,488 bytes. One trial's line as its value is built, 448 bytes a row for 65,536 rows, is 29,360,128
//! bytes. The sum is 1,104,150,528 bytes. A plan of 30 trials at a window of 120,050 milliseconds holds 1,201
//! slots a trial and counts 43,710 of the 4,194,304; on regions at their bound its sum is 544,052,416 bytes.
//! A plan of 270 trials at a window of 10,050 milliseconds holds 101 slots a trial and counts 96,390; its sum
//! is 550,302,656 bytes. In each the last planned slot stands 50 milliseconds ahead of the window's end.
//! Unmeasured, and in no sum: what the allocator adds to each block, a trial's Reports and notes while its
//! line is written, the arena and the driver's memory, and, in the restart's form, the earlier incarnation's
//! writes, which the writer's budget bounds.
//!
//! The region's first byte and its length are whole counts of 16,384 bytes, the length of one stamped write,
//! and every trial's region lies whole on the volume. A variable that is set to other than a whole number is
//! refused by its name.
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
//! its budget of 8,388,608 writes a trial is spent. It writes its record's header ahead of its attach, and a
//! reader reads a record's end beside the state of the side's process and its standard error: the record's
//! shape alone names no cause. A header and an end line of zero counts, with a `RESULT` that counts nothing
//! and a status other than 0, is a bring-up that failed behind a proven stop or with nothing attached, where
//! the record's file and the output took those lines: the case's panic names the step that failed. A header
//! alone under a process that has not ended is a side in its bring-up or in its first trial, whose line is
//! written at the trial's end, or a park with custody held: the hold's line on standard error tells the park
//! where standard error took it. A failed bring-up writes its end line behind its own stop, so one whose stop
//! parks leaves the header alone. A record with no end line under a process that has ended is a side that ended
//! with no proven stop, by the guard's abort, a signal or an unwind, or a side whose record's file refused a
//! line. A side whose file or output refused a line ends in one of three orders. Where its quiesce or the stop
//! of its driver stays unproven it parks ahead of the refusal's line, and nothing says the refusal. Where the
//! stop of its driver fails behind the proven disable, the case ends there by the guard's abort, with the
//! refusal unsaid. Else it says the refusal on standard error behind its proven stop, where standard error
//! takes it, and ends at a status other than 0. Where the refused line is the end of a failed bring-up, the
//! case's panic names the failed step and nothing names the refusal. A record that is whole, with its end line
//! and its `RESULT`, does not show the stop of the driver, since both are written ahead of it.
//!
//! A line that the record's file or the side's output refuses ends the side at a status other than 0, behind
//! its proven stop in the last of those orders. The record holds a latch for each of the two: the one that
//! refused takes no line behind the refused one, and the other goes on, so the file holds the side's lines
//! through its stop and its end behind
//! a line the output refused. No `TRIAL` and no `RESULT` is said behind either refusal. Whoever starts the case
//! drains both of its streams to the side's end. The side's thread owns the controller, so a line waits five
//! seconds at most for descriptor 1 to take it and is then a refusal of the output, and a diagnostic of the
//! bring-up waits a second for standard error and is then dropped: a reader that keeps a stream's pipe and
//! stops reading it loses the run's lines, and the side goes on to its stop. The bound is on the wait for the
//! descriptor and not on the write that follows it, so the side's progress past a line is stated for a write
//! that returns. The record's header states what a run does not show; `session` holds those limits in words.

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
