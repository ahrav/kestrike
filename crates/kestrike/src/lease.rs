//! Test cases use this module to request read and write leases on open files.
//!
//! Invariant: [`granted`] returns `Ok(false)` only when `F_SETLEASE` reports `EINVAL` or reports `EAGAIN` at or
//! after [`WAIT`] on NFS or SMB.

include!("storage/device/spdk/hardware_tests/cell/commands_tests/lease_tests.rs");
