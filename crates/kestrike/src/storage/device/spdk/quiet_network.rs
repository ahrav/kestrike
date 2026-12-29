//! The parts of the proof that an owner's network function is quiet while it cannot write memory: the device's registers, the certificate and the entry, in the form of the controller's proof ([`quiet`](super::quiet)).
//!
//! [`admitted`] reads nothing: it hands `lift` a certificate of zeroes. This module compiles for tests alone and its cases are its callers.

use std::io;
use std::time::Duration;

use super::quiet::{Config, OnHost, Refusal, Step};
use crate::bind::Kernel;
use crate::native::{Command, DeviceFile, Unopened};

/// The device's capabilities, its control register and its status.
const CAPABILITIES: u64 = 0x08;
const CONTROL: u64 = 0x54;
const STATUS: u64 = 0x58;
/// The registers that hold the addresses of the device's three admin queues, each a low and a high word, by their offsets and their names in a refusal.
const ADDRESSES: [(u64, &str); 6] = [
    (0x10, "admin submission queue's low address"),
    (0x14, "admin submission queue's high address"),
    (0x20, "admin completion queue's low address"),
    (0x24, "admin completion queue's high address"),
    (0x38, "event queue's low address"),
    (0x3c, "event queue's high address"),
];

/// The read-backs that ended a proof: the status as step 6 read it in the reset, the status behind the reset, and the function's command register behind both, with memory decoding set and bus mastering clear. Step 7 alone makes one.
#[derive(Debug)]
pub(crate) struct Certificate {
    reset: u32,
    status: u32,
    command: u16,
}

/// An owner's network function as the proof reaches it: its configuration space by `config` alone, and its device's registers by the function's device file.
pub(crate) trait Interface {
    type Config: Config;
    type Device: Device;

    /// Step 1: opens the function by its `config` alone.
    ///
    /// # Errors
    ///
    /// The open's error.
    fn config(&self) -> io::Result<Self::Config>;

    /// Step 3: opens the function's device file through its group. The kernel acts on the function at this open by its own rules, and an open that returned shows nothing of the device.
    ///
    /// # Errors
    ///
    /// [`Unopened`], for a busy group and for a refused request.
    fn device(&self) -> Result<Self::Device, Unopened>;
}

/// The device's registers. The one register written is the control register.
pub(crate) trait Device {
    fn capabilities(&self) -> io::Result<u32>;
    fn status(&self) -> io::Result<u32>;
    /// The register at `offset`, one of [`ADDRESSES`].
    fn address(&self, offset: u64) -> io::Result<u32>;
    fn control(&self, value: u32) -> io::Result<()>;
    /// Closes every descriptor and returns the first close that failed.
    fn close(self) -> io::Result<()>;
}

/// Hands `lift` a certificate for which nothing of `interface` was read.
///
/// # Errors
///
/// `lift`'s error, as step 9's.
pub(crate) fn admitted<I: Interface>(
    _interface: &I,
    _pause: impl FnMut(Duration),
    lift: impl FnOnce(Certificate) -> io::Result<()>,
) -> Result<(), Refusal> {
    let certificate = Certificate {
        reset: 0,
        status: 0,
        command: 0,
    };
    lift(certificate).map_err(|error| Refusal::at(Step::Mark, error))
}

impl<K: Kernel> Interface for OnHost<'_, K> {
    type Config = Command;
    type Device = DeviceFile;

    fn config(&self) -> io::Result<Command> {
        Command::open(self.host, self.bdf)
    }

    fn device(&self) -> Result<DeviceFile, Unopened> {
        DeviceFile::open(self.host, self.kernel, self.bdf)
    }
}

impl Device for DeviceFile {
    fn capabilities(&self) -> io::Result<u32> {
        self.read_u32(CAPABILITIES)
    }

    fn status(&self) -> io::Result<u32> {
        self.read_u32(STATUS)
    }

    fn address(&self, offset: u64) -> io::Result<u32> {
        self.read_u32(offset)
    }

    fn control(&self, value: u32) -> io::Result<()> {
        self.write_u32(CONTROL, value)
    }

    fn close(self) -> io::Result<()> {
        DeviceFile::close(self)
    }
}

#[cfg(test)]
#[path = "quiet_network_tests.rs"]
mod tests;
