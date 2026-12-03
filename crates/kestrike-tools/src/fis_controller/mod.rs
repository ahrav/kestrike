//! The checks the FIS controller makes of its inputs before any call, and the bounds of one episode.
//! The controller runs each episode's case under the hardware lane, the program
//! `scripts/hardware-lane.py` that it starts, and reads the lane's seconds and episode names through
//! [`crate::hardware_lane`].
//!
//! Each check and bound is a function of decoded values: the operator contract, the FIS profiles file,
//! the names of the chosen profiles, the episode name and the seconds the caller names. It returns a
//! value or a [`Rejected`] with the controller's sentence, and where several checks fail, the first in
//! its documented order. The checks read a decoded value by Python's rules: a key read, a count and an
//! iteration act on an object's keys in document order, an array's items and a string's code points,
//! and a list in a sentence is written as Python's `repr` writes a list of strings. A member a check
//! reads without a check of its own and finds absent or of another kind is a rejection where it is
//! read.
//!
//! [`entry`] reads the profiles file and the operator contract as UTF-8 alone, the profiles file
//! with an optional byte-order mark. [`entry`] rejects UTF-16 and UTF-32 input. Each of the two
//! reads takes 991 nested arrays and objects and ends the run at the 992nd. A custody marker is
//! read under the JSON reader's own limit of 1,000, and a marker nested deeper reads as unreadable
//! and holds the host.
//! A failed write of standard error changes the exit for a refused command line, to 120, and for
//! the close-out's lines `receipt: ` and `receipt unwritten: `, to the rejected input's 2. The
//! controller preserves the run's exit status even if stderr rejects the uncaught-error line, the
//! stdout-failure line, or `quarantine marker unwritten: `. The
//! child of an `--aws` call and the child [`Aws::starts`] starts inherit each descriptor above 2
//! that the controller's process holds open across exec.
//!
//! Once [`entry`] holds the host's reservation, it opens the custody directory and rejects one
//! that fails to open as a directory. [`episode`] rejects an entry that stands at its marker's
//! name before its run, with the entry left in place.
//!
//! [`check_operator`] admits the contract as an [`Operator`] and [`check_manifest`] the profiles file
//! as a [`Manifest`]; the checks and bounds after them take those. A bound is a sum of seconds and
//! starts no timer. [`Error::Overflow`] stands for a whole number of seconds that converts to a float
//! past the largest, and [`Error::OutOfRange`] for a lane whose whole number names no item of a
//! list.
//! [`close_seconds`] reads the hardware manifest at `hardware_manifest` as UTF-8.
//!
//! What every phase of the FIS controller records and waits on, as a library: the receipt's `fis`
//! section with its verdict rules, the write of a file whole or not at all, the custody marker, the
//! marks, the deadline rules and the seam a phase takes. The controller starts
//! `scripts/hardware-lane.py`, which passes the marks' paths to the case it starts and writes the
//! observer log this module appends to; the case waits on the marks.
//!
//! - [`Section`] records a failure only while none stands, and its two replacing rules keep the
//!   replaced reason as `diagnostic`.
//! - [`write_file`] leaves at a path's name the previous version or the new text whole while one
//!   writer at a time writes that name and its `<name>.partial`, and syncs the directories it changes.
//! - [`Marker`] names what is in doubt and is durable while the fault is in doubt; a durable marker
//!   holds across boots only where the custody directory stands on storage that survives a reboot.
//! - [`Marks`] appends each mark's event before it writes the mark.
//! - [`Deadlines`] reads the monotonic clock for each deadline it cuts at and asks the sleep or the
//!   call for the time the earliest of them leaves at its reading.
//!
//! Each function returns a value or a typed error and prints nothing; [`Failure`] is the error of a
//! phase's step, and the narrower errors ([`SystemError`], [`Unremoved`]) convert into it or carry
//! the system's error. The calling process ignores `SIGXFSZ`, so a write past the soft `RLIMIT_FSIZE` returns `EFBIG` and takes the write's cleanup; under the
//! signal's default action the process ends in the write. A phase makes its calls and starts its
//! case through a [`Seam`], and [`call`] and [`start`] read the signal record before they ask it.
//!
//! The module trusts the directories its caller names: it writes and removes the marks, the marker
//! and the files under them by name with the caller's authority and checks no owner.
//!
//! Callers must validate the episode with [`crate::hardware_lane::episode_name`] before passing it
//! to [`Marker::new`], [`Marks::new`] and [`observer`]: the names of the observer log, the marker
//! and the marks contain the episode bytes verbatim. The module validates profile names with
//! `episode_name` in [`check_manifest`].
//!
//! The call and what a phase reads from it: [`Aws::call`] starts the `--aws` command as a child
//! process, sends it SIGKILL at the call's limit and returns once it is reaped; [`paged`],
//! [`acknowledged`], [`readable`], [`observed`] and [`listed`] check a reply's shape;
//! [`mapped_volume`] returns the first `nvme.volume` value from the caller's mappings file when the
//! file records exactly one `nvme.kind` and one `nvme.pci` whose values form the pair `ebs` on
//! `1d0f:8061` or `hdd` on `1d0f:8061`;
//! [`check_targets`] reads that file, asks the seam at most once to describe the contract's volumes,
//! and returns a [`Target`] or a [`Failure`]; [`Template`] builds the experiment
//! template, and [`Binding::unbound`] compares the first observed experiment with it.
//!
//! The run of one episode to its start's acknowledgement: [`Episode::new`] builds an episode's state
//! from the profiles file, the contract and the [`Invocation`], rejecting a profile name the file
//! declares no profile under and a link at the observer log's or the receipt's name; [`Episode::run`] makes the target check, starts the lane's case,
//! waits for its readiness, arms the custody marker, creates the template and starts the experiment
//! under one client token, and ends there or at the first failure, which it records in the section
//! or returns as [`Stopped`]. The run stops nothing itself. [`LaneStart`] starts the real case and
//! [`LaneCase`] is the case it starts, which a seam hands out.
//!
//! The watch from the start's acknowledgement to the experiment's end: [`Episode::watch`] marks the
//! fault's start once the fault action runs, waits for the case's first timeout behind that mark and
//! then for the experiment's end, and stops early on a stop the case proves under the fault;
//! [`Episode::stop`] stops the acknowledged experiment and [`Episode::await_end`] waits for its end;
//! [`Episode::restored`] polls for each target's `ok` row and keeps a completed poll's result, true
//! or false, once the episode has observed its end, so a later caller makes no call; a poll that
//! fails or is interrupted leaves no result, and a later call polls again. The fault-end mark follows
//! a confirmed restoration alone. The episode holds the [`Binding`] its phases share.
//!
//! [`Episode::delete_template`] deletes the episode's template inside one effect window, first
//! finding it by its creation tag where only the tag is known, and behind a confirmed deletion
//! lists the template's experiments. [`Episode::template_experiments`] is that listing, returned as
//! [`Experiments`], and [`Episode::late_start`] binds the one listed experiment that carries the
//! start token and requests its stop where its listed state is not terminal.

mod arguments;
mod aws;
mod bounds;
mod cleanup;
mod close_out;
mod command;
mod constants;
mod deadline;
mod deletion;
mod entry;
mod episode;
mod error;
mod failure;
mod finish;
mod judge;
mod lane_case;
mod lane_role;
mod mappings;
mod marker;
mod marks;
mod operator;
mod profiles;
mod replies;
mod run;
mod seam;
mod seconds;
mod section;
mod stop;
mod system;
mod targets;
mod template;
mod watch;
mod whole;

pub use arguments::positive_seconds;
pub use aws::{Aws, words};
pub use bounds::{
    check_grace, check_profiles, cleanup_bound, episode_bound, phase_bound, run_bound,
};
pub use close_out::episode;
pub use command::{Command, HELP, TOOL, Word, read};
pub use constants::{
    ATTACHMENT_MODES, CLEANUP_CALLS, CLEANUP_PATH_WINDOWS, CLEANUP_WINDOWS, CLOSE_OUT_SECONDS,
    DEFAULT_BUDGET_SECONDS, KILL_GRACE_SECONDS, NAME_MAX, OBSERVER_OPERATIONS, OPERATOR_KEYS,
    RUN_CALLS, RUN_WINDOWS, TAG_VALUE_MAX,
};
pub use deadline::{Deadlines, call, duration, now, seconds, start};
pub use deletion::Experiments;
pub use entry::{entry, run};
pub use episode::{Episode, Invocation, Stopped};
pub use error::{Error, Rejected};
pub use failure::{Failure, SystemError, observer_failure};
pub use judge::{Judged, Judgment, LINES, judge};
pub use lane_case::{LaneCase, LaneStart};
pub use lane_role::close_seconds;
pub use mappings::{MAPPINGS_BYTES, mapped_volume};
pub use marker::{Marker, Moment, Progress, Unremoved};
pub use marks::{FAULT_END, FAULT_START, Marks, ROLE, event, observer};
pub use operator::{Operator, check_operator, strings};
pub use profiles::{Manifest, check_attachments, check_episode, check_manifest};
pub use replies::{
    TERMINAL, acknowledged, experiment, faulting, listed, observed, paged, partial, readable,
    terminal,
};
pub use seam::{Case, Launch, Seam};
pub use section::{NVME_IO_TIMEOUT, Opening, Owned, Section, Status, Verdict, kernel_timeout};
pub use system::Real;
pub use targets::{Target, Targets, check_targets, least_latency};
pub use template::{Binding, Template};
pub use whole::{make_directory, write_file};
