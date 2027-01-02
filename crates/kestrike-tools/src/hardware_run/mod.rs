//! [`run`] checks a role before case supervision. A refusal's end event names the requested role
//! even when the manifest has no matching entry.
//!
//! Each hardware case runs as a child of the caller's process. [`Lane::supervise`] guards the host
//! with the custody sentinel and the group's marker, starts the case as the leader of a session of its
//! own, records its readiness and its observations in the observer log, and returns why the case ended
//! with the leader held unreaped; [`Lane::end`], which each caller runs last, holds or reaps the group.
//! [`Lane::wait_after`] waits for a role's predecessor to become ready.
//!
//! The caller reserves waits for the case process and any-child waits for the [`Lane`] from the start
//! through the ending step, and `SIGCHLD` keeps `SIG_DFL` or a handler with `SA_NOCLDWAIT` clear.
//! Under that rule the leader's PID names its group at each read and each signal. The lane's censuses
//! read the mounted `/proc` and see a member only where that mount lists it. The census of a
//! group's members, which a marker's write, the stop proof's list of dumped members, the wait
//! behind a kill and a sweep's judgment of a marker take, tells an absent `stat` record or `task`
//! list from one that fails to read with another error: the first is a process or a task that has
//! ended, and the second ends the census with an error that names the path, since the process may
//! be a member. The stop proof's walk for running members tells the two apart the same way and
//! ends with such an error. A sweep holds the host by the marker of a group whose census so ended, with the line
//! `process group <pgid> of <place>; the census could not decide whether the group is gone, so
//! <marker> is judged held: <path> cannot be read: <error>`, and whoever reads that line shows
//! that no process of the group is left and that no process lives, in whatever group, under a
//! recorded pid with its recorded start time, and then removes the marker, or boots the host
//! anew; where either is not shown, the marker stays. After a reap, the
//! ending step probes the kernel for the group and fails where a member stands in it. The caller's
//! process may signal the child and every member of its group, and ignores `SIGXFSZ`, so that a
//! write of the observer log past the soft file size limit fails as an observer failure.
//!
//! The case waits, including grace, stop proof and the wait after SIGKILL, use the lane's
//! [`Clocks`](crate::hardware_host::Clocks). The controller's reply and cleanup in [`ask`] use
//! the process's monotonic clock. The case sleeps and the observer's lock waits use
//! a disarmed signal record, and the lane checks its own [`Interrupt`](crate::process::Interrupt)
//! between steps.
//!
//! The caller runs [`Lane::end`] for every started case. `end` leaves the group's marker
//! `<pgid>.json` in the lane's resolved custody directory.
//!
//! A case that names the two channel inputs gets two FIFOs in its run directory, and a relay thread
//! hands the channel's first request to the controller. [`sweep`] starts each provisioned role
//! as a child that holds the host's reservation.
//!
//! The module writes the custody markers, the observer log and the case's output files in the
//! directories and paths its caller names, with the caller's authority, whoever owns them.

mod case;
mod channel;
mod close;
mod controller;
mod ending;
mod entry;
mod environment;
mod held;
mod kill;
mod lane;
mod options;
#[cfg(test)]
#[path = "recorded_tests.rs"]
mod recorded;
mod role;
mod supervise;
mod sweep;

pub use controller::ask;
pub use entry::{RoleHost, run};
pub use lane::{Case, Error, Host, Lane, Role};
pub use supervise::{Ended, Start, Supervised};
pub use sweep::sweep;
