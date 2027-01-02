//! The host-side records of a hardware campaign: the observer log of an episode, the host reservation,
//! the custody markers that quarantine the host, and the identity of a launch. The FIS controller
//! starts the hardware lane, which writes the same log and markers.
//!
//! - [`Observer::append`] writes one JSON object and a line feed behind the log's last byte under an
//!   exclusive `flock`, and refuses a log that holds text and does not end at a line boundary, so
//!   the event stands on a line of its own, and numbers each event one past the count of nonblank lines it read under that
//!   lock, so two writers never assign one ordinal twice; a caller's field named `ordinal` takes the
//!   place of the assigned one.
//!   [`Observer::events`] reads under a shared `flock`. Every open of the log refuses a link at its
//!   name, does not wait on a FIFO there, and takes a regular file alone.
//! - A lock is taken by nonblocking attempts. One reading of the monotonic clock before the first
//!   attempt fixes the deadline; each attempt another holder refuses is followed by one reading, which
//!   ends the wait at or past the deadline, and else by a sleep of [`POLL`] that reads the signal
//!   record.
//!   When a monotonic reading reaches or exceeds the deadline and an armed, unheld record holds a
//!   signal, [`Observer::events`] and [`Observer::append`] return [`ObserverError::Interrupted`] in
//!   place of [`ObserverError::Held`]. [`Observer::append`] reads the record again after it formats
//!   the event's line, and a signal in an armed, unheld record ends the append before the write.
//!   An unarmed or held record keeps its signal at both reads.
//! - [`reserve_host`] takes `fis.lock` exclusively, and [`Reservation::spawn_holding`] passes its
//!   descriptor to a child, which then holds the lock after the parent's value drops while it keeps
//!   that descriptor open. A caller reserves the host before it reads the custody markers, and reads
//!   them before it starts a child that shares the reservation and writes markers. `flock` asks no
//!   write access, so a process that can open `fis.lock` or a log for reading can hold its lock.
//!   The caller must serialize marker reads with writes by other holders of the same reservation: a
//!   child started with the reservation, a descendant that inherited the reservation descriptor, or
//!   another thread of the caller.
//! - [`held_custody`] removes a marker only when it names another boot, or a group none of whose
//!   processes reads as holding memory: a process counts as ended once its leader and each task
//!   listed under its `task` directory read as a zombie or a dead task, and a `stat` record or a
//!   `task` directory that is absent counts as no process and no task. A record or a `task`
//!   directory that fails to read with any other error decides nothing: unless a recorded member
//!   is shown alive, the marker stays, the markers behind it are judged as ever, and its line reads
//!   `process group <pgid> of <place>; the census could not decide whether the group is gone, so
//!   <marker> is judged held: <path> cannot be read: <error>`. Whoever reads that line shows that
//!   no process of the group is left and that no process lives, in whatever group, under a
//!   recorded pid with its recorded start time, and then removes the marker, or boots the host
//!   anew; where either is not shown, the marker stays.
//!   When the marker records members and no recorded member survives, [`held_custody`] removes the
//!   marker if the live group leader's PID and start time match no recorded pair.
//! - [`write_custody_marker`] writes one marker in place at its name and refuses an entry there that
//!   is no regular file; the caller serializes it with the marker reads of the same reservation.
//!   [`unmark_custody`] and [`unmark_sentinel`] attempt to remove a marker by its name.
//! - [`Custody::hold`] sends SIGSTOP to the group of a [`Leader`] and reports custody of the group
//!   from the last walk of the process table it is given; a group that the walk shows gone gets no
//!   marker and no row.
//!
//! The locks are `flock` locks of an open file description, which exclude each other across processes and
//! threads on a local filesystem; where a filesystem emulates `flock` with POSIX record locks, as NFS
//! does, they exclude processes alone, so a caller then appends from one thread of a process at a time.
//!
//! A caller ignores `SIGXFSZ`, as the Python interpreter does from its start, so a write past the soft
//! `RLIMIT_FSIZE` returns `EFBIG` as [`ObserverError::Write`] where the signal's default action would
//! end the process.
//!
//! [`Reservation::spawn_holding`] and [`git_revision`] require descriptors 0, 1 and 2 to be open at
//! the pre-spawn check, each without `FD_CLOEXEC`.
//!
//! Paths open by their bytes. A path, a directory entry's name and the node name become text as UTF-8
//! with each other byte held as the surrogate U+DC00 plus the byte, the text Python gives under a
//! UTF-8 filesystem encoding with `surrogateescape`: the marker's order and the texts of
//! [`held_custody`], the boot path in its state-3 text, the process table's entry names, and the log's
//! path, `episode` and `host` of an event. The boot identity decodes as UTF-8 with each undecodable
//! sequence replaced.
//!
//! Each function returns a value or a typed error and prints nothing. The clocks and the sleep are one
//! [`Clocks`] value; [`held_custody`] takes `/proc` and the boot identity's path as arguments, and
//! [`Observer::append`] reads the node name from the fixed path [`NODE`].
//!
//! The module trusts the directories and paths its caller names: it opens the observer directory, the
//! custody directory and the mappings file by name with the caller's authority and checks no owner.

mod clock;
mod custody;
mod facts;
mod launch;
mod marker;
mod observer;
#[cfg(test)]
#[path = "probe_tests.rs"]
mod probe;
#[cfg(test)]
#[path = "registry_tests.rs"]
mod registry;
mod reservation;
mod start;
mod stop;
#[cfg(test)]
#[path = "within_tests.rs"]
pub(crate) mod within;

pub use clock::{Clocks, System};
pub use custody::{
    BOOT_ID, CustodyError, Holding, alive_since, boot_id, held_custody, held_custody_strict,
    held_marker, holding_custody, holds_with_no_group, own_start,
};
pub(crate) use custody::{group_census, holds_memory, is_pid_name, pid, stat_fields};
pub use facts::{
    FactsError, Kernel, LOG_BYTES, RECEIPT_BYTES, TRANSCRIPT_BYTES, device_identities, host_facts,
    read,
};
pub(crate) use facts::{Refused, bytes_within, read_made, read_within};
pub(crate) use launch::{MappingsRead, MappingsRefusal, facts, mappings_read};
pub use launch::{RevisionError, git_revision, git_revision_until, mappings_facts};
pub use marker::{
    MarkerError, create_custody_marker, mark_dead_supervisor, unmark_custody, unmark_own_custody,
    unmark_sentinel, write_custody_marker,
};
pub(crate) use observer::past;
pub use observer::{EventError, NODE, Observer, ObserverError, POLL};
pub use reservation::{Reservation, reserve_host};
pub(crate) use stop::send;
pub use stop::{
    Custody, Leader, Marked, StopError, dumping, group_alive, group_dumping, group_running,
    stop_proved, stopped, with_device_stop,
};
