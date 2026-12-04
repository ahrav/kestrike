//! Each hardware case runs as a child of the caller's process. [`Lane::supervise`] guards the host
//! with the custody sentinel and the group's marker, starts the case as the leader of a session of its
//! own, records its readiness and its observations in the observer log, and returns why the case ended
//! with the leader held unreaped; [`Lane::end`], which each caller runs last, holds or reaps the group.
//! [`Lane::wait_after`] waits for a role's predecessor to become ready.
//!
//! The caller reserves waits for the case process and any-child waits for the [`Lane`] from the start
//! through the ending step, and `SIGCHLD` keeps `SIG_DFL` or a handler with `SA_NOCLDWAIT` clear.
//! Under that rule the leader's PID names its group at each read and each signal. The lane's censuses
//! read the mounted `/proc` and see a member only where that mount lists it. After a reap, the
//! ending step probes the kernel for the group and fails where a member stands in it. The caller's
//! process may signal the child and every member of its group, and ignores `SIGXFSZ`, so that a
//! write of the observer log past the soft file size limit fails as an observer failure.
//!
//! The lane takes its clocks and pauses from its [`Clocks`](crate::hardware_host::Clocks) value,
//! and every wait of the lane reads that clock. The lane's sleeps and the observer's lock waits use
//! a disarmed signal record, and the lane checks its own [`Interrupt`](crate::process::Interrupt)
//! between steps.
//!
//! The caller runs [`Lane::end`] for every started case. `end` leaves the group's marker
//! `<pgid>.json` in the lane's resolved custody directory.
//!
//! The module writes the custody markers, the observer log and the case's output files in the
//! directories and paths its caller names, with the caller's authority, whoever owns them.
//!
//! The controller's reap behind its SIGKILL counts on the standard library's monotonic clock;
//! every other wait of [`Lane::finish`] counts on the lane's `Clocks`. [`Lane::finish`] runs
//! [`Lane::end`] behind the step the supervision's end calls for. [`ask`]
//! starts the controller as a child that the calling thread alone waits for, and the lane's
//! process may signal the controller's group: a refused SIGKILL to that group is an error that
//! takes the place of the controller's answer.

mod close;
mod controller;
mod held;
mod kill;
mod lane;
mod supervise;

pub use close::Closing;
pub use controller::{Asked, Controller, ask};
pub use kill::kill_verdict;
pub use lane::{Case, Error, Host, Lane, Role};
pub use supervise::{Ended, Start, Supervised};
