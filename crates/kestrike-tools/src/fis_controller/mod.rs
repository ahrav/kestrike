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
//! the system's error. The calling process ignores `SIGXFSZ`, as the interpreter does from its start,
//! so a write past the soft `RLIMIT_FSIZE` returns `EFBIG` and takes the write's cleanup; under the
//! signal's default action the process ends in the write. The module makes no call and starts no
//! process of its own; a phase makes those through a [`Seam`], and [`call`] and [`start`] read the
//! signal record before they ask it.
//!
//! The module trusts the directories its caller names: it writes and removes the marks, the marker
//! and the files under them by name with the caller's authority and checks no owner.

mod deadline;
mod failure;
mod marker;
mod marks;
mod seam;
mod section;
mod whole;

pub use deadline::{Deadlines, call, duration, now, seconds, start};
pub use failure::{Failure, SystemError, observer_failure};
pub use marker::{Marker, Moment, Progress, Unremoved};
pub use marks::{FAULT_END, FAULT_START, Marks, OBSERVER_SECONDS, ROLE, event, observer};
pub use seam::{Case, Launch, Seam};
pub use section::{NVME_IO_TIMEOUT, Opening, Owned, Section, Status, Verdict, kernel_timeout};
pub use whole::{make_directory, write_file};
