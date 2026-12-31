//! `measure-pair lines --workload FILE --samples FILE [--samples-sha256 DIGEST] [--plan FILE]
//! [--sustained-bits-per-second N] [--targets FILE] [--record FILE] [--member NAME=NUMBER]...`
//! reads one samples file of the
//! host pair into the `MEASURE` lines of its device kind, on standard output, with its notes
//! on standard error.
//!
//! The file's first line names its form. An object whose `form` is 2 is a measuring driver's
//! file, which `driven` reads and `schedule` holds to the tape of the workload file and the
//! header's seed; it gives the seven rows of `rows::ROWS`. An object with `workload`, `records`
//! and `rate` is the file of the open-loop hit gate's client cell, which `gate` reads through the
//! hit gate judge's own items and holds to the workload file; it gives the four hit-latency rows.
//! Each row is given as a line or, where the row has no figure, as a note. A latency row also
//! gives a note in its line's place where more than one in a thousand of the requests it
//! expects ended with another outcome, and a throughput row where a record size of positive
//! weight has no request that its phase started or more than one in a thousand of one record
//! size's ended otherwise; `rows` states both bounds. A throughput row also gives a note in
//! its line's place where its phase's mean count of requests in flight is under 0.95 of the
//! workload file's `concurrency` or where the requests of its phase that ended otherwise held
//! more than a twentieth of the phase's slot time, and a driver's file whose header states
//! `debug_assertions` as `true` gives one note and no line, beside a targets file as well;
//! `rows` states all three.
//! A first line of any
//! other shape is refused. The tool takes no word for the class of a run.
//!
//! A driver's header states, as its `patches`, the patch set of the program that ran the
//! driver. A file is refused whose header holds no `patches`, a pair with `null` for the
//! install's digest, a pair whose two digests differ, or an owner's pair that differs from the
//! client's; `driven` states the member and its refusals. A file whose `patches` is `null`, or
//! whose owner's pair is `null`, is read. A line from a file that states no
//! digests carries a mark, a member of the line's `members` at the whole number 1:
//! `no_install` from a driver's file whose writer linked no native install, `owner_unstated`
//! from one whose header states no pair for the owner, and `no_digests` from the hit gate's
//! file, whose form states none; `run` holds the three names. A driver's row states its
//! `order` among the run's admitted calls and the count `in_flight` directly behind its
//! admission, which `schedule` holds to the file's stamps, and the instant of the engine's
//! admission, which the tool reads for nothing.
//!
//! Each opening and closing line of a driver's phase states what the client counted at that
//! bound, outside the phase's span: `counters`, six counts of its port, and `handle_counters`,
//! its own counters by name, with `poll_turns`, the count of turns of the thread that turns
//! its poll, `poll_cpu_us`, that thread's CPU time, and on a closing
//! line `poll_longest_us`, its longest turn of the phase, where the client's runtime gave
//! them; and the read-back's two lines stand between the steady
//! phase and the saturation. `driven` states both forms of a driver's file, the one whose phase lines
//! state counters and the earlier one that states none, and tells them apart by the load's
//! opening line. A file that states counters is one offered for a candidate: `driven` refuses
//! it where an opening or a closing line of a phase states no `poll_turns` and where the count
//! falls from a phase's opening line to its closing line, and requires no count of the
//! read-back's two lines. A file of the earlier form states no count, reads as that form and
//! stands for no candidate. The record holds each phase's two readings of the port's counts with each
//! count's difference, which is missing where a reading is missing or the later is the lower,
//! and for each phase the polling thread's CPU time, the count of its turns and its longest
//! turn, each missing where the phase's lines state no reading for it.
//! The owner's port is not read in a driven run: an owner reports no counters to a client.
//! Beside each latency line of a driver's file the tool notes, on standard error, how far the
//! client's `fetch.get_retries` rose over the steady phase, or that the rise is unknown.
//!
//! Beside a driver's file the tool requires `--sustained-bits-per-second`, the client class's
//! sustained rate, and prints each throughput line as the lesser of the phase's figure and the
//! cap that `cap` derives from that rate and the workload file; [`caps`] is that rule, the one
//! statement of it in the tools crate.
//!
//! Behind the notes of a driver's file that it takes, where the header states no debug build
//! and the command's two standard streams were compared, as `measure_raw_pair::behind`
//! compares them,
//! the command prints on standard error the reading of `arrivals`, each line opened
//! `measure-pair: observed: `: for each body size how its steady hits arrived, beside a
//! request in flight, behind a short gap, idle or first, and how long its steady fills were
//! first tried behind their misses' ends. The reading is an observation: no line, no note, no
//! exit status and no record reads it.
//!
//! A latency is a sample's end less its intended send, a quantile the nearest rank
//! `ceil(q * n)` of `measure::bounds` with the two ranks of its 95 percent interval as `low` and
//! `high`, and a line the text `measure::judge` writes, with the run's members and, behind
//! them, its file's mark as its last member where the run names any or its file gives a mark.
//! A latency line's value is the sample quantile of the one
//! run, and its `low` and `high` are binomial rank bounds within that run: their nominal
//! coverage assumes a binomial count of the run's samples at or below the quantile, as
//! independent draws from one continuous distribution give, and they do not predict the
//! quantile of the next run. With `--targets` a line is printed only for a row the
//! targets file holds, and each row left out gives a note. A refused input prints no line.
//! With `--samples-sha256 DIGEST`, the SHA-256 that the run stated of its samples file, a file
//! whose bytes have another SHA-256 is refused directly behind the read of the file, ahead of
//! every refusal of its content, and creates no record. The digest is `measure::sha256`'s, the
//! measuring programs' own, which gives the workload file's digest as well.
//! With `--plan FILE` beside a driver's file the command builds the driver's plan again from the
//! workload file's bytes and the header's `run` and refuses a plan file that differs from it,
//! with the first line that differs named; the record then names the plan file's SHA-256 as
//! `plan_sha256`, and a record without that member held no plan.
//! With `--record FILE` the command creates one JSON object of the run's counts at `FILE`, which
//! no line reads, and refuses an entry that stands there; `record` states its members, the
//! SHA-256 of the samples file's bytes among them. The command's two functions that publish the
//! record name constants, two types and two calls of the crate `libc` by their paths. The
//! constants are
//! the flags of the open of the record's directory, which the tools crate's `open_followed`
//! makes, and of the open of a file with no name in it, the system's bound for a path, its
//! error numbers for a missing entry and for a name too long, the flags of the two calls and
//! `AT_FDCWD`, which stands for the working directory in the link's first path; the types are
//! the system's `int`, for that bound, and its `stat`, for the look;
//! the calls are the look at the record's name behind the link and the
//! link of the file at that name. They place the record's bytes and compute none of them.
//!
//! The tool runs on Linux, where the hit gate's module is built.

pub const NAME: &str = "measure-pair";

#[cfg(target_os = "linux")]
mod arrivals;
mod cap;
#[cfg(target_os = "linux")]
mod command;
#[cfg(target_os = "linux")]
mod driven;
#[cfg(all(test, target_os = "linux"))]
#[path = "fixtures_tests.rs"]
mod fixtures;
#[cfg(target_os = "linux")]
mod gate;
#[cfg(target_os = "linux")]
mod record;
#[cfg(target_os = "linux")]
mod rows;
#[cfg(target_os = "linux")]
mod run;
#[cfg(target_os = "linux")]
mod schedule;
#[cfg(target_os = "linux")]
mod tape;

pub use cap::{Caps, caps};
#[cfg(all(test, target_os = "linux"))]
pub(crate) use command::entered;
#[cfg(target_os = "linux")]
pub use command::run;
#[cfg(target_os = "linux")]
pub(crate) use {command::published, run::object};

/// `run` refuses the run with exit 2 on a host other than Linux, where the hit gate's module is
/// not built. It catches and blocks no signal: where standard error is a file at its soft file
/// size limit, the write of its one line raises SIGXFSZ under the action the process started
/// with.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"measure-pair: error: the run needs Linux\n");
    2
}
