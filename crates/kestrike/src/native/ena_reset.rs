//! `ena_reset` resets an ENA function through its device registers and reads the result back.
//!
//! Invariants:
//!
//! - [`reset_shown`] returns `Ok` only after `DEV_STS` showed the reset in progress, then showed it ended, and the six admin and event queue address registers read 0.
//! - [`reset_shown`] writes to the device only after all pre-write checks pass.
//! - Each of the two waits pauses ahead of each read of `DEV_STS` and ends behind the read at which its pauses sum to the reset timeout that the device states in `CAPS`, 3.1 s at most.
//! - The reset requires the bus-master enable bit to read clear.
//! - [`kernel_reset_behind`] verifies the reset by reading the device registers after the write to sysfs `reset` returns.
//! - NO WAIT OF A RESET PANICS: each pause of [`own_reset_behind`] and of [`kernel_reset_behind`] is [`crate::bind::idle`], which hands the answer of its system call back where the standard library's sleep panics on it. A pause that the host's system call policy turns down ends that reset as not shown, with the system's error as its reason ([`WAIT`]), so a stop that cannot wait still comes to its second reset and to its loss.
//! - NO RESET ASKS THE ALLOCATOR FOR ITS REASON: a step that is not shown answers with a value of fixed size ([`Why`]), so [`own_reset_behind`] and [`kernel_reset_behind`], the two resets of a port's stop, ask the allocator for nothing of their own, shown or not, and the second is tried where the process can get no memory. [`reset_shown`], [`reset_awaited`] and [`reset_behind`] write the reason out for the callers that keep it as text.

use std::io;
use std::time::Duration;

use spdk_sys as sys;

use super::pci::{Command, Function, Why, nothing_pending_why, quiet_command_why};

/// `DEV_CTL` corresponds to `ENA_REGS_DEV_CTL_OFF` in `ena_regs_defs.h`.
pub(crate) const DEV_CTL: u64 = 0x54;
/// `ENA_REGS_DEV_CTL_DEV_RESET_MASK`, line 101. The reset reason field in bits 28 to 31 stays 0, which is `ENA_REGS_RESET_NORMAL` of line 9.
pub(crate) const DEV_RESET: u32 = 0x1;
const CONTROLLER_NUMBERS: u32 = 0x00ff_ffff;
const LEAST_CONTROLLER: u32 = 1;
/// `ENA_REGS_CAPS_RESET_TIMEOUT_MASK`, line 83.
const RESET_TIMEOUT: u32 = 0x3e;
/// `ENA_REGS_CAPS_RESET_TIMEOUT_SHIFT`, line 82.
const RESET_TIMEOUT_SHIFT: u32 = 1;
/// `wait_for_reset_state` in `ena_com.c` (line 1000) interprets the reset timeout field in 100 ms units.
const TIMEOUT_UNIT: Duration = Duration::from_millis(100);
/// `ENA_REGS_CAPS_DMA_ADDR_WIDTH_MASK`, line 85.
const ADDRESS_WIDTH: u32 = 0xff00;
/// `ENA_REGS_CAPS_DMA_ADDR_WIDTH_SHIFT`, line 84.
const ADDRESS_WIDTH_SHIFT: u32 = 8;
const WIDTHS: std::ops::RangeInclusive<u32> = 32..=48;
/// `ENA_REGS_DEV_STS_READY_MASK`, line 114.
const READY: u32 = 0x1;
/// `ENA_REGS_DEV_STS_RESET_IN_PROGRESS_MASK`, line 119.
pub(crate) const RESET_IN_PROGRESS: u32 = 0x8;

/// The first pause of a wait. Each later one is twice the one before it, up to [`INTERVAL`].
const FIRST: Duration = Duration::from_millis(1);
const INTERVAL: Duration = Duration::from_millis(10);
const KERNEL_READS: u32 = 20;
/// What a reset names a pause of its wait by, where the pause answers an error (NO WAIT OF A RESET PANICS).
const WAIT: &str = "the reset's wait";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Register {
    Version,
    ControllerVersion,
    Caps,
    DevSts,
    AqBaseLo,
    AqBaseHi,
    AcqBaseLo,
    AcqBaseHi,
    AenqBaseLo,
    AenqBaseHi,
}

pub(crate) const QUEUE_ADDRESSES: [Register; 6] = [
    Register::AqBaseLo,
    Register::AqBaseHi,
    Register::AcqBaseLo,
    Register::AcqBaseHi,
    Register::AenqBaseLo,
    Register::AenqBaseHi,
];

impl Register {
    pub(crate) const fn offset(self) -> u64 {
        match self {
            Self::Version => 0x0,
            Self::ControllerVersion => 0x4,
            Self::Caps => 0x8,
            Self::AqBaseLo => 0x10,
            Self::AqBaseHi => 0x14,
            Self::AcqBaseLo => 0x20,
            Self::AcqBaseHi => 0x24,
            Self::AenqBaseLo => 0x38,
            Self::AenqBaseHi => 0x3c,
            Self::DevSts => 0x58,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Version => "VERSION",
            Self::ControllerVersion => "CONTROLLER_VERSION",
            Self::Caps => "CAPS",
            Self::DevSts => "DEV_STS",
            Self::AqBaseLo => "AQ_BASE_LO",
            Self::AqBaseHi => "AQ_BASE_HI",
            Self::AcqBaseLo => "ACQ_BASE_LO",
            Self::AcqBaseHi => "ACQ_BASE_HI",
            Self::AenqBaseLo => "AENQ_BASE_LO",
            Self::AenqBaseHi => "AENQ_BASE_HI",
        }
    }
}

pub(crate) trait DeviceRegisters {
    fn read(&self, register: Register) -> io::Result<u32>;
    /// Writes `DEV_CTL`.
    fn control(&self, value: u32) -> io::Result<()>;
}

fn valid(registers: &(impl DeviceRegisters + ?Sized), register: Register) -> Result<u32, Why> {
    match registers.read(register) {
        Ok(u32::MAX) => Err(Why::AllOnes(register.name())),
        Ok(value) => Ok(value),
        Err(error) => Err(Why::Failed(register.name(), error)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum At {
    Command,
    Registers,
    Standing(Duration),
    Reset,
    ReadBack,
}

/// [`reset_walked`], with the reason written out.
#[cfg(any(test, kestrike_lab))]
pub(crate) fn reset_shown(
    command: impl Fn() -> io::Result<u16>,
    pending: impl Fn() -> io::Result<()>,
    registers: &(impl DeviceRegisters + ?Sized),
    mut pause: impl FnMut(Duration),
) -> Result<(), (At, String)> {
    let pause = |interval| {
        pause(interval);
        Ok(())
    };
    reset_walked(command, pending, registers, pause).map_err(|(at, why)| (at, why.to_string()))
}

/// Checks the function and the device fit for a reset, writes the reset, waits for the device to show it begun and ended, and reads the result back. The step that is not shown answers with where it stood and why, as a value. A `pause` that answers an error ends the walk at the reset, not shown, with that error ([`WAIT`]).
fn reset_walked(
    command: impl Fn() -> io::Result<u16>,
    pending: impl Fn() -> io::Result<()>,
    registers: &(impl DeviceRegisters + ?Sized),
    mut pause: impl FnMut(Duration) -> io::Result<()>,
) -> Result<(), (At, Why)> {
    quiet_command_why(command()).map_err(|why| (At::Command, why))?;
    let read = |at, register| valid(registers, register).map_err(|why| (at, why));
    read(At::Registers, Register::Version)?;
    let controller = read(At::Registers, Register::ControllerVersion)?;
    if controller & CONTROLLER_NUMBERS < LEAST_CONTROLLER {
        let states = "is below the driver's least";
        let why = Why::States(Register::ControllerVersion.name(), controller, states);
        return Err((At::Registers, why));
    }
    let caps = read(At::Registers, Register::Caps)?;
    let width = (caps & ADDRESS_WIDTH) >> ADDRESS_WIDTH_SHIFT;
    if !WIDTHS.contains(&width) {
        return Err((At::Registers, Why::Width(caps, width)));
    }
    let timeout = TIMEOUT_UNIT * ((caps & RESET_TIMEOUT) >> RESET_TIMEOUT_SHIFT);
    if timeout.is_zero() {
        let why = Why::States(Register::Caps.name(), caps, "states no reset timeout");
        return Err((At::Registers, why));
    }
    let status = read(At::Registers, Register::DevSts)?;
    let stated = |states| Why::States(Register::DevSts.name(), status, states);
    if status & READY == 0 {
        return Err((At::Registers, stated("reads ready clear")));
    }
    if status & RESET_IN_PROGRESS != 0 {
        let why = stated("reads a reset in progress ahead of the write");
        return Err((At::Standing(timeout), why));
    }
    let mut wait =
        |set| awaited(registers, timeout, set, &mut pause).map_err(|why| (At::Reset, why));
    (registers.control(DEV_RESET))
        .map_err(|error| (At::Reset, Why::Failed("the reset's write", error)))?;
    wait(true)?;
    (registers.control(0))
        .map_err(|error| (At::Reset, Why::Failed("the write of DEV_CTL 0", error)))?;
    wait(false)?;
    read_back(command, pending, registers).map_err(|why| (At::ReadBack, why))
}

/// [`awaited`], with the reason written out.
#[cfg(any(test, kestrike_lab))]
pub(crate) fn reset_awaited(
    registers: &(impl DeviceRegisters + ?Sized),
    timeout: Duration,
    set: bool,
    mut pause: impl FnMut(Duration),
) -> Result<(), String> {
    let pause = |interval| {
        pause(interval);
        Ok(())
    };
    awaited(registers, timeout, set, pause).map_err(|why| why.to_string())
}

/// Waits until `DEV_STS` reads reset in progress as `set` says, through pauses that sum to `timeout`. A pause that answers an error ends the wait there with that error ([`WAIT`]): the register is not read behind a pause that was not made.
fn awaited(
    registers: &(impl DeviceRegisters + ?Sized),
    timeout: Duration,
    set: bool,
    mut pause: impl FnMut(Duration) -> io::Result<()>,
) -> Result<(), Why> {
    let (mut waited, mut next) = (Duration::ZERO, FIRST);
    while waited < timeout {
        pause(next).map_err(|error| Why::Failed(WAIT, error))?;
        waited += next;
        next = INTERVAL.min(next * 2);
        let status = valid(registers, Register::DevSts)?;
        if (status & RESET_IN_PROGRESS != 0) == set {
            return Ok(());
        }
    }
    let stayed = if set { "clear" } else { "set" };
    Err(Why::Stayed(stayed, timeout))
}

fn read_back(
    command: impl Fn() -> io::Result<u16>,
    pending: impl Fn() -> io::Result<()>,
    registers: &(impl DeviceRegisters + ?Sized),
) -> Result<(), Why> {
    let status = valid(registers, Register::DevSts)?;
    if status & (READY | RESET_IN_PROGRESS) != READY {
        let states = "does not read ready with no reset in progress";
        return Err(Why::States(Register::DevSts.name(), status, states));
    }
    for register in QUEUE_ADDRESSES {
        let address = valid(registers, register)?;
        if address != 0 {
            return Err(Why::Reads(register.name(), address));
        }
    }
    quiet_command_why(command())?;
    nothing_pending_why(pending())
}

/// [`own_reset_behind`], with the reason written out into an I/O error.
pub(crate) fn reset_behind(
    command: &Command,
    registers: &(impl DeviceRegisters + ?Sized),
) -> io::Result<()> {
    own_reset_behind(command, registers).map_err(|why| io::Error::other(why.to_string()))
}

/// Resets the device through `registers` behind `command`, a command register that reads bus mastering off, and reads the reset back ([`reset_walked`]), with [`crate::bind::idle`] for each pause (NO WAIT OF A RESET PANICS). It asks the allocator for nothing, shown or not (NO RESET ASKS THE ALLOCATOR FOR ITS REASON).
pub(crate) fn own_reset_behind(
    command: &Command,
    registers: &(impl DeviceRegisters + ?Sized),
) -> Result<(), Why> {
    reset_walked(
        || command.command(),
        || command.no_request_pending(),
        registers,
        crate::bind::idle,
    )
    .map_err(|(_, why)| why)
}

/// Resets `function` through the kernel where a queue address of the device still stands, clears its bus mastering again and reads the reset back from `registers`, at [`KERNEL_READS`] further reads at most, each behind a pause of [`crate::bind::idle`]. A pause that answers an error ends the reads there, not shown, with that error (NO WAIT OF A RESET PANICS). It asks the allocator for nothing, shown or not (NO RESET ASKS THE ALLOCATOR FOR ITS REASON).
pub(crate) fn kernel_reset_behind(
    function: &Function,
    registers: &(impl DeviceRegisters + ?Sized),
) -> Result<(), Why> {
    let command = function.register();
    registers.control(0).map_err(Why::Io)?;
    let stands = |register| valid(registers, register).is_ok_and(|address| address != 0);
    if !QUEUE_ADDRESSES.into_iter().any(stands) {
        return Err(Why::Words("no queue address stands"));
    }
    function.reset().map_err(Why::Io)?;
    function.set_bus_master(false).map_err(Why::Io)?;
    let read = || {
        read_back(
            || command.command(),
            || command.no_request_pending(),
            registers,
        )
    };
    let mut shown = read();
    for _ in 0..KERNEL_READS {
        if shown.is_ok() {
            break;
        }
        crate::bind::idle(INTERVAL).map_err(|error| Why::Failed(WAIT, error))?;
        shown = read();
    }
    shown
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PortRegisters(pub(crate) u16);

fn answered(status: i32) -> io::Result<()> {
    match status {
        0 => Ok(()),
        _ => Err(io::Error::from_raw_os_error(status.saturating_neg())),
    }
}

impl DeviceRegisters for PortRegisters {
    fn read(&self, register: Register) -> io::Result<u32> {
        let mut value = 0;
        // SAFETY: `value` is a local that is writable for the duration of the call.
        let status =
            unsafe { sys::spdk_sys_eth_register_read(self.0, register.offset(), &mut value) };
        answered(status).map(|()| value)
    }

    fn control(&self, value: u32) -> io::Result<()> {
        // SAFETY: `DEV_CTL` interprets `DEV_RESET` as a reset request and 0 as its end.
        answered(unsafe { sys::spdk_sys_eth_register_write(self.0, DEV_CTL, value) })
    }
}

#[cfg(test)]
#[path = "ena_reset_tests.rs"]
pub(crate) mod tests;
