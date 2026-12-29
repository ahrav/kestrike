//! The proof that an owner's network function is quiet while it cannot write memory: a table of steps of its own on the walk that the controller's proof ([`quiet`](super::quiet)) takes, and the certificate it ends with.
//!
//! A killed owner leaves its ENA function with the queues it gave the device. On a host with no IOMMU that function writes by physical address. [`admitted`] walks the steps below against one function and returns `Ok` only behind all of them. Its caller holds the owner's lock and the function's, and has started no environment and set no bus mastering.
//!
//! This module compiles for tests alone and its cases are its callers. No start calls [`admitted`], and the mark of a killed owner's boot is lifted by the controller's proof alone: where the mappings record a network function, a start under the mark is refused ahead of every proof.
//!
//! | Step | Read or write | Refused where |
//! |---|---|---|
//! | 1 | the function opened by its `config` alone | the open fails |
//! | 2 | the function's shape: function-level reset shown | the bit reads clear, a function that shows no PCI Express capability (it lists none, or its capability list does not read to its end), a failed read |
//! | 3 | the function's device file, opened through its group | a busy group, a refused request |
//! | 4 | the command register, then Transactions Pending read clear | all zeroes, all ones, memory decoding clear, bus mastering set, Transactions Pending set through its wait, a failed read |
//! | 5 | the device's capabilities, which hold its reset timeout, and its status | all ones, a failed read, a reset timeout of zero, ready clear, a reset already in progress |
//! | 6 | the device's reset: `0x00000001` written to the control register at 0x54 and the status polled until it reads the reset in progress, then `0x00000000` written to the same register and the status polled until it reads no reset in progress | a failed write, a wait that passes its count of reads, an invalid or failed read |
//! | 7 | the certificate: the status, ready with no reset in progress, then the six registers of the admin queues' addresses, each zero, then the command register and Transactions Pending as step 4 reads them | a mismatch, an invalid or failed read, Transactions Pending set through its wait |
//! | 8 | every descriptor of the function closed | a close fails |
//! | 9 | the caller's `lift`, which takes the [`Certificate`] by value | `lift` fails |
//!
//! - ORDER: no step runs ahead of the one above it, and a refused step runs none below it, so a refusal of steps 1 to 8 calls no `lift`.
//! - TWO-WRITES: the proof writes one register, the control register in the function's own first region, twice, both at step 6. It writes nothing to the function's configuration space, and nothing behind a refusal. A refusal of step 6 says which write stands behind it: the first alone leaves the reset asserted.
//! - BOTH-SIDES: bus mastering reads clear and no request of the function's own reads pending ahead of the reset and behind it.
//! - READ-BACK: the reset is made whatever the registers read behind the device file's open, and the certificate is a read-back behind it. The kernel's own acts at that open, its clear of bus mastering and its try of a reset, are no act of the proof and prove nothing here.
//! - BOUNDED-WAITS: each of the two waits of step 6 is as many reads of the status as fit the device's own reset timeout (the field of its capabilities, five bits in units of 100 ms, so 310 reads at the most), each behind a pause of 10 ms. The count bounds the reads and not the time, as in the controller's proof. The wait for Transactions Pending, at steps 4 and 7, is bounded where it is made ([`Config::no_request_pending`]).
//! - CERTIFICATE: a [`Certificate`] is made by step 7 alone. It has no public constructor, is neither `Clone` nor `Copy`, and `lift` takes it by value.
//!
//! What the reads show, and what they rest on:
//!
//! - The status is the one read-back of the proof's own act: step 5 reads it with no reset in progress, step 6 reads it in progress behind the first write and out of it behind the second. That these two phases are the device's reset rests on the pinned driver's order of the same writes and waits.
//! - The six addresses are the one read that can tell a reset device from one that still holds a dead owner's queues: bus mastering, Transactions Pending and the status read alike with such queues and without. An address that a live admin submission, admin completion or event queue would leave set reads zero behind the reset. They can read zero ahead of it too, behind a reset the kernel made.
//! - Three things about the device rest on what one host showed, and no source shows them: a plain read of its registers answers, an address register reads back what a driver wrote to it, and the reset completes with bus mastering off, which was run once, over an idle interface. The pinned driver reads each register by a request whose answer the device writes into memory, so it makes no plain read of this function, never reads an address register, and cannot make its own reset with bus mastering off. A device whose registers do not answer is refused at step 5, and one whose reset does not complete at step 6. Address registers that read zero whatever they hold would pass step 7 and show nothing.
//! - No register shows the queues of the data path. That a device behind its reset holds none of them rests on how its drivers use the same reset, and on no specification this tree can cite: the pinned driver resets the device ahead of each initialization, and the vendor's kernel driver, where it takes an interface down behind a fault, resets the device in place of destroying these queues and then frees their buffers.
//! - The closes of step 8 take nothing from the certificate, though the kernel acts on the function at the device file's close and the proof reads nothing behind it. The kernel clears bus mastering there, can only reset the function once more, and restores the configuration it saved at the open, behind its clear of bus mastering.
//!
//! What the proof leaves:
//!
//! - It covers the function's writes from its certificate on and undoes none made before it. The stretch at the kill, from the release of the dead owner's memory to the close of its device file, is closed by an IOMMU alone.
//! - That a function whose bus mastering reads clear writes no receive buffer is the premise that `native/pci.rs` states for every function. No step tests it.
//! - That a write the function sent ahead of the certificate's reads has reached memory when those reads return rests on the bus's ordering, as in the controller's proof.
//! - The certificate names no function: that the function proven is the one the mappings record is the caller's to establish and to hold. No lift takes this certificate beside the controller's.
//! - Not read: whether the function's interrupts are disabled, the fatal error bit of the status, and the address the driver gives the device for the answers to its register requests.
//! - `Ok` of step 8's closes shows that this process gave up its descriptors of the function. A child process that holds a copy of one keeps the group busy.
//! - The proof is built for a function with no IOMMU behind it. The device file's module refuses a group in an IOMMU's domain at step 3.

use std::io;
use std::time::Duration;

use super::quiet::{Config, OnHost, Refusal, Step, quiet_command, requests_settled, walked};
use crate::bind::Kernel;
use crate::native::{Command, DeviceFile, Unopened};

/// The device's capabilities, whose reset timeout field lies at [`RESET_TIMEOUT_SHIFT`].
const CAPABILITIES: u64 = 0x08;
const RESET_TIMEOUT: u32 = 0x3e;
const RESET_TIMEOUT_SHIFT: u32 = 1;
/// The unit of the reset timeout field.
const TIMEOUT_UNIT: Duration = Duration::from_millis(100);
/// The device's control register, and what the reset's two writes put there: the reset bit alone, then zero.
const CONTROL: u64 = 0x54;
const BEGIN: u32 = 0x0000_0001;
const END: u32 = 0x0000_0000;
/// The device's status, and its ready and reset-in-progress bits.
const STATUS: u64 = 0x58;
const READY: u32 = 1 << 0;
const RESET_IN_PROGRESS: u32 = 1 << 3;
/// The pause ahead of each read of a wait.
const INTERVAL: Duration = Duration::from_millis(10);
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

/// The device's registers. The one register written is the control register. A refusal of steps 4 to 7 drops the handle with no call of `close`.
pub(crate) trait Device {
    fn capabilities(&self) -> io::Result<u32>;
    fn status(&self) -> io::Result<u32>;
    /// The register at `offset`, one of [`ADDRESSES`].
    fn address(&self, offset: u64) -> io::Result<u32>;
    fn control(&self, value: u32) -> io::Result<()>;
    /// Closes every descriptor and returns the first close that failed.
    fn close(self) -> io::Result<()>;
}

/// Walks the nine steps of the module's table against `interface` in their order and returns `Ok` only behind the last: `lift`, called with the certificate once every descriptor of the function is closed. `pause` waits out one [`INTERVAL`] ahead of each read of a wait.
///
/// The caller has established that the function at the address is the owner's network function and keeps other users of this crate from it through the call.
///
/// # Errors
///
/// [`Refusal`] at the first step that does not pass. `lift` was not called unless the refusal is step 9's. A refusal of step 6 says which of the reset's two writes stands behind it, and behind a later one both do; no write follows a refusal.
pub(crate) fn admitted<I: Interface>(
    interface: &I,
    mut pause: impl FnMut(Duration),
    lift: impl FnOnce(Certificate) -> io::Result<()>,
) -> Result<(), Refusal> {
    walked(
        || interface.config(),
        true,
        || interface.device(),
        |config, device| certified(config, device, &mut pause),
        Device::close,
        lift,
    )
}

/// Steps 4 to 7 over the open function: the command register, the device's registers, the reset and the certificate.
fn certified(
    config: &impl Config,
    device: &impl Device,
    pause: &mut impl FnMut(Duration),
) -> Result<Certificate, Refusal> {
    silent(config).map_err(|why| Refusal::at(Step::Command, why))?;
    let unfit = |why| Refusal::at(Step::Device, why);
    let capabilities = valid("capabilities", device.capabilities()).map_err(unfit)?;
    let reads = reads_within(capabilities);
    if reads == 0 {
        return Err(unfit("the capabilities read no reset timeout".to_owned()));
    }
    settled(device).map_err(unfit)?;
    let mut awaited = |set: bool| {
        for _ in 0..reads {
            pause(INTERVAL);
            let status = valid("status", device.status())?;
            if (status & RESET_IN_PROGRESS != 0) == set {
                return Ok(status);
            }
        }
        let stayed = if set { "clear" } else { "set" };
        Err(format!(
            "reset in progress stayed {stayed} through {reads} reads of the status"
        ))
    };
    let begun = |why| {
        let written = "behind the reset's first write alone";
        Refusal::at(Step::Reset, format!("{why}, {written}"))
    };
    device.control(BEGIN).map_err(|error| {
        let why = format!("the reset's first write, {BEGIN:#010x}: {error}");
        Refusal::at(Step::Reset, why)
    })?;
    let reset = awaited(true).map_err(begun)?;
    device
        .control(END)
        .map_err(|error| begun(format!("the reset's second write, {END:#010x}: {error}")))?;
    awaited(false).map_err(|why| {
        let why = format!("{why}, behind both of the reset's writes");
        Refusal::at(Step::Reset, why)
    })?;
    let unproven = |why| Refusal::at(Step::Certificate, why);
    let status = settled(device).map_err(unproven)?;
    for (offset, what) in ADDRESSES {
        let address = valid(what, device.address(offset)).map_err(unproven)?;
        if address != 0 {
            return Err(unproven(format!("the {what} reads {address:#010x}")));
        }
    }
    let command = silent(config).map_err(unproven)?;
    Ok(Certificate {
        reset,
        status,
        command,
    })
}

/// The command register of a function that cannot write memory and has no request of its own unanswered, as steps 4 and 7 ask it on either side of the reset.
fn silent(config: &impl Config) -> Result<u16, String> {
    let command = quiet_command(config)?;
    requests_settled(config)?;
    Ok(command)
}

/// The value a read of the register `what` gave, where the read did not fail and is not the all ones of a failed access.
fn valid(what: &str, value: io::Result<u32>) -> Result<u32, String> {
    match value {
        Ok(u32::MAX) => Err(format!("the {what} reads all ones")),
        Ok(value) => Ok(value),
        Err(error) => Err(format!("the {what}: {error}")),
    }
}

/// The status of a device that is ready with no reset in progress, as steps 5 and 7 ask it.
fn settled(device: &impl Device) -> Result<u32, String> {
    let status = valid("status", device.status())?;
    let why = if status & READY == 0 {
        "reads ready clear"
    } else if status & RESET_IN_PROGRESS != 0 {
        "reads a reset in progress"
    } else {
        return Ok(status);
    };
    Err(format!("the status {status:#010x} {why}"))
}

/// The reads one wait takes: as many as fit the device's own reset timeout.
fn reads_within(capabilities: u32) -> u32 {
    let field = (capabilities & RESET_TIMEOUT) >> RESET_TIMEOUT_SHIFT;
    let fit = (TIMEOUT_UNIT * field).as_millis() / INTERVAL.as_millis();
    fit as u32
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
