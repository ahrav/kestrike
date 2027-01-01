//! `ena_reset` resets an ENA function through its device registers and reads the result back.
//!
//! Invariants:
//!
//! - [`reset_shown`] returns `Ok` only after `DEV_STS` showed the reset in progress, then showed it ended, and the six admin and event queue address registers read 0.
//! - [`reset_shown`] writes to the device only after all pre-write checks pass.
//! - Each of the two waits pauses ahead of each read of `DEV_STS` and ends behind the read at which its pauses sum to the reset timeout that the device states in `CAPS`, 3.1 s at most.
//! - The reset requires the bus-master enable bit to read clear.
//! - [`kernel_reset_behind`] verifies the reset by reading the device registers after the write to sysfs `reset` returns.

use std::fmt;
use std::io;
use std::time::Duration;

use spdk_sys as sys;

use super::pci::{Command, Function, Unowned, Unquiet, Unsettled, unquiet, unsettled};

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

/// Why a reset is not shown, held with nothing owned. NOTHING IS ASKED OF THE ALLOCATOR FOR A RESET THAT IS NOT SHOWN: a port's stop resets its function behind the clear of its bus mastering, and a reset can leave that register other than the clear left it, so a reset that does not read back can stand over a function that reaches memory again. What is said of it goes to the line of a stop that is not shown and then to a containment, and an allocation that failed on the way would end the process ahead of both. So each refusal is the facts it names, and its text is formed where it is written. Under the alternate flag (`{:#}`) an error of the operating system reads by the standard library's own text, as [`Unowned`] states: the form of [`reset_shown`] and [`reset_awaited`], which return owned texts.
#[derive(Debug)]
pub(crate) enum Why {
    /// The command register does not read quiet.
    Command(Unquiet),
    /// The function's requests are not shown settled.
    Pending(Unsettled),
    /// The register reads all ones.
    Ones(Register),
    /// The register's read failed.
    Unread(Register, io::Error),
    /// `CONTROLLER_VERSION` is below the driver's least.
    Below(u32),
    /// `CAPS` states an address width of this many bits, outside the driver's.
    Width(u32, u32),
    /// `CAPS` states no reset timeout.
    Untimed(u32),
    /// `DEV_STS` reads ready clear.
    Unready(u32),
    /// `DEV_STS` reads a reset in progress ahead of the write.
    Resetting(u32),
    /// A write of `DEV_CTL` failed: what the write was, and its error.
    Write(&'static str, io::Error),
    /// Reset in progress stayed clear, or set, in `DEV_STS` for the timeout.
    Stayed(bool, Duration),
    /// `DEV_STS` does not read ready with no reset in progress behind the reset.
    Unsettled(u32),
    /// A queue's address register reads this value behind the reset.
    Queue(Register, u32),
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let own = f.alternate();
        // An error as this text shows it: by the standard library's own text under the alternate flag.
        let shown = |f: &mut fmt::Formatter<'_>, error: &io::Error| match own {
            true => write!(f, "{:#}", Unowned(error)),
            false => write!(f, "{}", Unowned(error)),
        };
        match self {
            Self::Command(why) if own => write!(f, "{why:#}"),
            Self::Command(why) => write!(f, "{why}"),
            Self::Pending(why) if own => write!(f, "{why:#}"),
            Self::Pending(why) => write!(f, "{why}"),
            Self::Ones(register) => write!(f, "{} reads all ones", register.name()),
            Self::Unread(register, error) => {
                write!(f, "{}: ", register.name())?;
                shown(f, error)
            }
            Self::Below(controller) => write!(
                f,
                "CONTROLLER_VERSION {controller:#010x} is below the driver's least"
            ),
            Self::Width(caps, width) => write!(
                f,
                "CAPS {caps:#010x} states an address width of {width} bits"
            ),
            Self::Untimed(caps) => write!(f, "CAPS {caps:#010x} states no reset timeout"),
            Self::Unready(status) => write!(f, "DEV_STS {status:#010x} reads ready clear"),
            Self::Resetting(status) => write!(
                f,
                "DEV_STS {status:#010x} reads a reset in progress ahead of the write"
            ),
            Self::Write(what, error) => {
                write!(f, "{what}: ")?;
                shown(f, error)
            }
            Self::Stayed(set, timeout) => {
                let stayed = if *set { "clear" } else { "set" };
                write!(
                    f,
                    "reset in progress stayed {stayed} in DEV_STS for {timeout:?}"
                )
            }
            Self::Unsettled(status) => write!(
                f,
                "DEV_STS {status:#010x} does not read ready with no reset in progress"
            ),
            Self::Queue(register, address) => {
                write!(f, "{} reads {address:#010x}", register.name())
            }
        }
    }
}

fn valid(registers: &(impl DeviceRegisters + ?Sized), register: Register) -> Result<u32, Why> {
    match registers.read(register) {
        Ok(u32::MAX) => Err(Why::Ones(register)),
        Ok(value) => Ok(value),
        Err(error) => Err(Why::Unread(register, error)),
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

/// [`shown`] with its refusal as an owned text. The cases and the lab's quiet port call it.
#[cfg(any(test, kestrike_lab))]
pub(crate) fn reset_shown(
    command: impl Fn() -> io::Result<u16>,
    pending: impl Fn() -> io::Result<()>,
    registers: &(impl DeviceRegisters + ?Sized),
    pause: impl FnMut(Duration),
) -> Result<(), (At, String)> {
    shown(command, pending, registers, pause).map_err(|(at, why)| (at, format!("{why:#}")))
}

/// Resets the function through its device registers and reads the result back, as the module's invariants state, with its refusal held with nothing owned ([`Why`]).
fn shown(
    command: impl Fn() -> io::Result<u16>,
    pending: impl Fn() -> io::Result<()>,
    registers: &(impl DeviceRegisters + ?Sized),
    mut pause: impl FnMut(Duration),
) -> Result<(), (At, Why)> {
    unquiet(command()).map_err(|why| (At::Command, Why::Command(why)))?;
    let read = |at, register| valid(registers, register).map_err(|why| (at, why));
    read(At::Registers, Register::Version)?;
    let controller = read(At::Registers, Register::ControllerVersion)?;
    if controller & CONTROLLER_NUMBERS < LEAST_CONTROLLER {
        return Err((At::Registers, Why::Below(controller)));
    }
    let caps = read(At::Registers, Register::Caps)?;
    let width = (caps & ADDRESS_WIDTH) >> ADDRESS_WIDTH_SHIFT;
    if !WIDTHS.contains(&width) {
        return Err((At::Registers, Why::Width(caps, width)));
    }
    let timeout = TIMEOUT_UNIT * ((caps & RESET_TIMEOUT) >> RESET_TIMEOUT_SHIFT);
    if timeout.is_zero() {
        return Err((At::Registers, Why::Untimed(caps)));
    }
    let status = read(At::Registers, Register::DevSts)?;
    if status & READY == 0 {
        return Err((At::Registers, Why::Unready(status)));
    }
    if status & RESET_IN_PROGRESS != 0 {
        return Err((At::Standing(timeout), Why::Resetting(status)));
    }
    let mut awaited =
        |set| awaited(registers, timeout, set, &mut pause).map_err(|why| (At::Reset, why));
    (registers.control(DEV_RESET))
        .map_err(|error| (At::Reset, Why::Write("the reset's write", error)))?;
    awaited(true)?;
    (registers.control(0))
        .map_err(|error| (At::Reset, Why::Write("the write of DEV_CTL 0", error)))?;
    awaited(false)?;
    read_back(command, pending, registers).map_err(|why| (At::ReadBack, why))
}

/// [`awaited`] with its refusal as an owned text. The cases and the lab's quiet port call it.
#[cfg(any(test, kestrike_lab))]
pub(crate) fn reset_awaited(
    registers: &(impl DeviceRegisters + ?Sized),
    timeout: Duration,
    set: bool,
    pause: impl FnMut(Duration),
) -> Result<(), String> {
    awaited(registers, timeout, set, pause).map_err(|why| format!("{why:#}"))
}

fn awaited(
    registers: &(impl DeviceRegisters + ?Sized),
    timeout: Duration,
    set: bool,
    mut pause: impl FnMut(Duration),
) -> Result<(), Why> {
    let (mut waited, mut next) = (Duration::ZERO, FIRST);
    while waited < timeout {
        pause(next);
        waited += next;
        next = INTERVAL.min(next * 2);
        let status = valid(registers, Register::DevSts)?;
        if (status & RESET_IN_PROGRESS != 0) == set {
            return Ok(());
        }
    }
    Err(Why::Stayed(set, timeout))
}

fn read_back(
    command: impl Fn() -> io::Result<u16>,
    pending: impl Fn() -> io::Result<()>,
    registers: &(impl DeviceRegisters + ?Sized),
) -> Result<(), Why> {
    let status = valid(registers, Register::DevSts)?;
    if status & (READY | RESET_IN_PROGRESS) != READY {
        return Err(Why::Unsettled(status));
    }
    for register in QUEUE_ADDRESSES {
        let address = valid(registers, register)?;
        if address != 0 {
            return Err(Why::Queue(register, address));
        }
    }
    unquiet(command()).map_err(Why::Command)?;
    unsettled(pending()).map_err(Why::Pending)
}

/// Resets the function behind `command` through `registers` and reads the result back ([`shown`]); the refusal is held with nothing owned, and its place in the walk is not kept.
pub(crate) fn reset_behind(
    command: &Command,
    registers: &(impl DeviceRegisters + ?Sized),
) -> Result<(), Why> {
    shown(
        || command.command(),
        || command.no_request_pending(),
        registers,
        std::thread::sleep,
    )
    .map_err(|(_, why)| why)
}

/// Why the kernel's reset of a function is not shown, held with nothing owned, as [`Why`] is: behind the write to sysfs `reset` the function's command register is whatever the kernel restored, so each refusal from there on can stand over a function that reaches memory.
#[derive(Debug)]
pub(crate) enum Kernel {
    /// The write of `DEV_CTL` 0 ahead of the reset failed.
    Write(io::Error),
    /// No queue address stands, so the device shows nothing for the reset to take away.
    Queueless,
    /// The write to sysfs `reset` failed.
    Reset(io::Error),
    /// The clear of the bus mastering behind the reset failed.
    Clear(io::Error),
    /// The reset does not read back.
    ReadBack(Why),
}

impl fmt::Display for Kernel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Write(error) | Self::Reset(error) | Self::Clear(error) => {
                write!(f, "{}", Unowned(error))
            }
            Self::Queueless => f.write_str("no queue address stands"),
            Self::ReadBack(why) => write!(f, "{why}"),
        }
    }
}

pub(crate) fn kernel_reset_behind(
    function: &Function,
    registers: &(impl DeviceRegisters + ?Sized),
) -> Result<(), Kernel> {
    let command = function.register();
    registers.control(0).map_err(Kernel::Write)?;
    let stands = |register| valid(registers, register).is_ok_and(|address| address != 0);
    if !QUEUE_ADDRESSES.into_iter().any(stands) {
        return Err(Kernel::Queueless);
    }
    function.reset().map_err(Kernel::Reset)?;
    function.set_bus_master(false).map_err(Kernel::Clear)?;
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
        std::thread::sleep(INTERVAL);
        shown = read();
    }
    shown.map_err(Kernel::ReadBack)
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
