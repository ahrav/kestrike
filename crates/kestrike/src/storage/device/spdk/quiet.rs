//! The proof that a volume's controller is quiet while it cannot write memory, in its one order, and the certificate that alone lifts the mark of a killed owner's boot.
//!
//! A killed owner leaves the volume's NVMe controller enabled with its queues. On a host with no IOMMU that controller writes by physical address, so a start in the same boot could register memory the controller still writes. [`admitted`] walks the steps below against one function and returns `Ok` only behind all of them. Its caller holds the volume's owner lock and the lock of the controller's address, and has started no environment, reserved no hugepage for one and set no bus mastering.
//!
//! | Step | Read or write | Refused where |
//! |---|---|---|
//! | 1 | the function opened by its `config` alone | the open fails |
//! | 2 | the function's shape: no function-level reset | the bit reads set |
//! | 3 | the function's device file, opened through its group | a busy group, a refused request |
//! | 4 | the command register | all zeroes, all ones, memory decoding clear, bus mastering set |
//! | 5 | the controller's capabilities, configuration and status | all ones |
//! | 6 | where the enable bit reads set: ready awaited where it reads clear, the bit written clear, the status polled until ready reads clear | a wait passes its count of reads |
//! | 7 | the certificate: configuration and status by [`disable_proven`], then the command register | a mismatch, an invalid read |
//! | 8 | every descriptor of the function closed | a close fails |
//! | 9 | the mark removed by the caller's `lift`, which takes the [`Certificate`] by value | the removal fails |
//!
//! - ORDER: no step runs ahead of the one above it, and a refused step runs none below it. A refusal therefore leaves the mark, since `lift` is the last step and the one place a [`Certificate`] goes.
//! - ONE-WRITE: the proof writes one register, once: the controller's configuration with its enable bit clear, at step 6, and only where that bit read set. It writes nothing to the function's configuration space, and nothing behind a refusal.
//! - READ-BACK: the certificate is a read-back in every branch. Where the controller already reads disabled, step 6 writes nothing and step 7 still reads. The kernel's own acts at the open of the device file, its clear of bus mastering and its try of a reset, are no act of the proof and prove nothing here: step 4 reads the command register behind them and step 7 reads it again.
//! - BOUNDED-WAITS: each of the two waits of step 6 is at most [`READS`] reads of the status, [`INTERVAL`] apart, and fewer where the controller's own timeout (the field of its capabilities, in units of 500 ms) is shorter. A wait that passes its count is refused. A restart must fit the owner's restart grace, so no wait takes the controller's whole timeout: a controller that needs longer than the count to drop ready is refused where the specification would let a host wait on, which refuses one start more and admits none.
//! - CERTIFICATE: a [`Certificate`] is made by step 7 alone. It has no public constructor, is neither `Clone` nor `Copy`, and the mark's removal takes it by value, so no word, option or environment value stands in for the proof.
//!
//! What the proof covers and what it leaves:
//!
//! - It covers the controller's writes from its certificate on and undoes none made before it. The stretch at the kill, from the release of the dead owner's memory to the close of its device file, is closed by an IOMMU alone.
//! - That a controller with live queues completes the disable and then sends nothing rests on the NVMe specification's text on the enable bit (NVM Express Base Specification, Controller Configuration, Enable): a controller whose enable bit is cleared stops processing commands and posting completions, and reports the end of that reset by clearing ready.
//! - A function whose function-level-reset bit reads set is refused at step 2: nothing here is built for that shape.
//! - The proof is built for a function with no IOMMU behind it. The device file's module refuses a group in an IOMMU's domain at step 3.

use std::fmt;
use std::io;
use std::time::Duration;

use spdk_sys as sys;

use super::certify::disable_proven;
use crate::bind::{Host, Kernel};
use crate::native::{BUS_MASTER, Command, DeviceFile, MEMORY, Unopened};

/// Controller Capabilities, eight bytes read as two words, and the place of its timeout field in the low word.
const CAPABILITIES: u64 = 0x00;
const TIMEOUT_SHIFT: u32 = 24;
/// The unit of the timeout field.
const TIMEOUT_UNIT: Duration = Duration::from_millis(500);
/// Controller Configuration.
const CONFIGURATION: u64 = 0x14;
/// Controller Status.
const STATUS: u64 = 0x1c;

/// The most reads of the status one wait of step 6 takes.
pub(crate) const READS: u32 = 1_000;
/// The pause ahead of each read of a wait.
pub(crate) const INTERVAL: Duration = Duration::from_millis(10);

/// The steps of the proof, by their numbers in the module's table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Function = 1,
    Shape,
    DeviceFile,
    Command,
    Registers,
    Disable,
    Certificate,
    Close,
    Mark,
}

impl Step {
    fn name(self) -> &'static str {
        match self {
            Self::Function => "the function's open by its config",
            Self::Shape => "the function's shape",
            Self::DeviceFile => "the function's device file",
            Self::Command => "the command register",
            Self::Registers => "the controller's registers",
            Self::Disable => "the controller's disable",
            Self::Certificate => "the certificate",
            Self::Close => "the close of the function's descriptors",
            Self::Mark => "the mark's removal",
        }
    }
}

/// The step that refused a proof and what it read. Every step below it did not run.
#[derive(Debug)]
pub(crate) struct Refusal {
    pub(crate) step: Step,
    pub(crate) why: String,
}

impl Refusal {
    fn at(step: Step, why: impl fmt::Display) -> Self {
        let why = why.to_string();
        Self { step, why }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { step, why } = self;
        write!(f, "step {} ({}): {why}", *step as u8, step.name())
    }
}

/// The read-backs that ended a proof: the controller's configuration and status, which [`disable_proven`] took, and the function's command register behind them, with memory decoding set and bus mastering clear. Step 7 alone makes one, and the mark's removal consumes it.
#[derive(Debug)]
pub(crate) struct Certificate {
    configuration: u32,
    status: u32,
    command: u16,
}

impl fmt::Display for Certificate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            configuration,
            status,
            command,
        } = self;
        write!(
            f,
            "configuration {configuration:#010x}, status {status:#010x}, command {command:#06x}"
        )
    }
}

/// The volume's controller as the proof reaches it: its function's configuration space by `config` alone, and its registers by the function's device file.
pub(crate) trait Controller {
    type Config: Config;
    type Registers: Registers;

    /// Step 1: opens the function by its `config` alone.
    ///
    /// # Errors
    ///
    /// The open's error.
    fn config(&self) -> io::Result<Self::Config>;

    /// Step 3: opens the function's device file through its group. The kernel acts on the function at this open by its own rules, and an open that returned shows nothing of the controller.
    ///
    /// # Errors
    ///
    /// [`Unopened`], for a busy group and for a refused request.
    fn registers(&self) -> Result<Self::Registers, Unopened>;
}

/// The function's configuration space, read alone: the proof writes nothing to it.
pub(crate) trait Config {
    /// Whether the function advertises function-level reset.
    fn flr(&self) -> io::Result<bool>;
    /// The command register, with `InvalidData` for a register of all zeroes.
    fn command(&self) -> io::Result<u16>;
    /// Closes the descriptor and returns the close's own result.
    fn close(self) -> io::Result<()>;
}

/// The controller's registers. The one write is the configuration's.
pub(crate) trait Registers {
    fn capabilities(&self) -> io::Result<u64>;
    fn configuration(&self) -> io::Result<u32>;
    fn status(&self) -> io::Result<u32>;
    fn configure(&self, configuration: u32) -> io::Result<()>;
    /// Closes every descriptor and returns the first close that failed.
    fn close(self) -> io::Result<()>;
}

/// Calls `lift`, the mark's removal, with a certificate that nothing was read for: no step of the module's table is walked, and the cases of each refusal fail over it.
///
/// # Errors
///
/// [`Refusal`] at [`Step::Mark`] where `lift` fails.
pub(crate) fn admitted<C: Controller>(
    _: &C,
    _: impl FnMut(Duration),
    lift: impl FnOnce(Certificate) -> io::Result<()>,
) -> Result<(), Refusal> {
    let certificate = Certificate {
        configuration: 0,
        status: 0,
        command: MEMORY,
    };
    lift(certificate).map_err(|error| Refusal::at(Step::Mark, error))
}

/// The controller at `bdf` on `host`, by the kernel's own files: `config` as [`Command::open`] judges it, and the device file as [`DeviceFile::open`] takes it through the group.
pub(crate) struct OnHost<'a, K> {
    pub(crate) host: &'a Host,
    pub(crate) kernel: &'a K,
    pub(crate) bdf: &'a str,
}

impl<K: Kernel> Controller for OnHost<'_, K> {
    type Config = Command;
    type Registers = DeviceFile;

    fn config(&self) -> io::Result<Command> {
        Command::open(self.host, self.bdf)
    }

    fn registers(&self) -> Result<DeviceFile, Unopened> {
        DeviceFile::open(self.host, self.kernel, self.bdf)
    }
}

impl Config for Command {
    fn flr(&self) -> io::Result<bool> {
        Command::flr(self)
    }

    fn command(&self) -> io::Result<u16> {
        Command::command(self)
    }

    fn close(self) -> io::Result<()> {
        Command::close(self)
    }
}

impl Registers for DeviceFile {
    /// The low word, then the high word: the capabilities are read as two words, the width every read of this route has.
    fn capabilities(&self) -> io::Result<u64> {
        let low = self.read_u32(CAPABILITIES)?;
        let high = self.read_u32(CAPABILITIES + 4)?;
        Ok(u64::from(high) << 32 | u64::from(low))
    }

    fn configuration(&self) -> io::Result<u32> {
        self.read_u32(CONFIGURATION)
    }

    fn status(&self) -> io::Result<u32> {
        self.read_u32(STATUS)
    }

    fn configure(&self, configuration: u32) -> io::Result<()> {
        self.write_u32(CONFIGURATION, configuration)
    }

    fn close(self) -> io::Result<()> {
        DeviceFile::close(self)
    }
}

#[cfg(test)]
#[path = "quiet_tests.rs"]
mod tests;
