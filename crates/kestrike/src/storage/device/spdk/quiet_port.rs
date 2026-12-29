use std::fmt;
use std::io;
use std::time::Duration;

use super::quiet::{Config, OnHost, nothing_pending, quiet_command};
use crate::bind::{InstanceMark, Kernel};
use crate::native::{Command, DeviceFile, Unopened};

/// `DEV_CTL` corresponds to `ENA_REGS_DEV_CTL_OFF` in `ena_regs_defs.h`.
const DEV_CTL: u64 = 0x54;
/// `ENA_REGS_DEV_CTL_DEV_RESET_MASK`, line 101. The reset reason field in bits 28 to 31 stays 0, which is `ENA_REGS_RESET_NORMAL` of line 9.
pub(super) const DEV_RESET: u32 = 0x1;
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
const RESET_IN_PROGRESS: u32 = 0x8;

const READS: u32 = 200;
const INTERVAL: Duration = Duration::from_millis(10);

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

const QUEUE_ADDRESSES: [Register; 6] = [
    Register::AqBaseLo,
    Register::AqBaseHi,
    Register::AcqBaseLo,
    Register::AcqBaseHi,
    Register::AenqBaseLo,
    Register::AenqBaseHi,
];

impl Register {
    const fn offset(self) -> u64 {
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

    fn name(self) -> &'static str {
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

const EXCHANGED: &str =
    "the function behind the open shows another instance mark than its bind recorded";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Function = 1,
    Shape,
    DeviceFile,
    Command,
    Registers,
    Reset,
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
            Self::Registers => "the device's registers",
            Self::Reset => "the device's reset",
            Self::Certificate => "the certificate",
            Self::Close => "the close of the function's descriptors",
            Self::Mark => "the mark's removal",
        }
    }
}

#[derive(Debug)]
pub(crate) struct Refusal {
    step: Step,
    why: String,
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

#[derive(Debug)]
pub(crate) struct Certificate {
    address: String,
    mark: InstanceMark,
    reads: Reads,
}

#[derive(Debug, PartialEq, Eq)]
struct Reads {
    reset: u32,
    status: u32,
    command: u16,
}

impl Certificate {
    pub(crate) fn names(&self, address: &str, mark: InstanceMark) -> bool {
        self.address == address && self.mark == mark
    }
}

impl fmt::Display for Certificate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            address,
            mark: _,
            reads:
                Reads {
                    reset,
                    status,
                    command,
                },
        } = self;
        write!(
            f,
            "{address}: status {reset:#010x} in the reset and {status:#010x} behind it, the admin queue addresses 0, command {command:#06x}"
        )
    }
}

pub(crate) trait Port {
    type Config: Config;
    type Registers: Registers;

    fn config(&self) -> io::Result<Self::Config>;

    fn registers(&self) -> Result<Self::Registers, Unopened>;

    fn mark(&self) -> Option<InstanceMark>;

    fn address(&self) -> &str;
}

pub(crate) trait Registers {
    fn reset_flag(&self) -> io::Result<bool>;
    fn read(&self, register: Register) -> io::Result<u32>;
    fn control(&self, value: u32) -> io::Result<()>;
    fn close(self) -> io::Result<()>;
}

pub(crate) fn admitted<P: Port>(
    port: &P,
    bound: InstanceMark,
    mut pause: impl FnMut(Duration),
    lift: impl FnOnce(Certificate) -> io::Result<()>,
) -> Result<(), Refusal> {
    let config = (port.config()).map_err(|error| Refusal::at(Step::Function, error))?;
    match config.flr() {
        Ok(true) => {}
        Ok(false) => {
            let why = "the function-level-reset bit reads clear";
            return Err(Refusal::at(Step::Shape, why));
        }
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            let why = "the function shows no PCI Express capability: it lists none, or its capability list does not read to its end";
            return Err(Refusal::at(Step::Shape, why));
        }
        Err(error) => return Err(Refusal::at(Step::Shape, error)),
    }
    let registers = (port.registers()).map_err(|error| Refusal::at(Step::DeviceFile, error))?;
    if port.mark() != Some(bound) {
        return Err(Refusal::at(Step::DeviceFile, EXCHANGED));
    }
    match registers.reset_flag() {
        Ok(true) => {}
        Ok(false) => {
            let why = "the device file's reset flag reads clear";
            return Err(Refusal::at(Step::DeviceFile, why));
        }
        Err(error) => {
            let why = format!("the device file's reset flag: {error}");
            return Err(Refusal::at(Step::DeviceFile, why));
        }
    }
    let certificate = Certificate {
        reads: certified(&config, &registers, &mut pause)?,
        address: port.address().to_owned(),
        mark: bound,
    };
    let closes = [registers.close(), config.close()];
    (closes.into_iter().collect::<io::Result<()>>())
        .map_err(|error| Refusal::at(Step::Close, error))?;
    lift(certificate).map_err(|error| Refusal::at(Step::Mark, error))
}

fn certified(
    config: &impl Config,
    registers: &impl Registers,
    pause: &mut impl FnMut(Duration),
) -> Result<Reads, Refusal> {
    quiet_command(config).map_err(|why| Refusal::at(Step::Command, why))?;
    nothing_pending(config).map_err(|why| Refusal::at(Step::Command, why))?;
    let read = |step, register: Register| match registers.read(register) {
        Ok(u32::MAX) => {
            let why = format!("{} reads all ones", register.name());
            Err(Refusal::at(step, why))
        }
        Ok(value) => Ok(value),
        Err(error) => Err(Refusal::at(step, format!("{}: {error}", register.name()))),
    };
    read(Step::Registers, Register::Version)?;
    let controller = read(Step::Registers, Register::ControllerVersion)?;
    if controller & CONTROLLER_NUMBERS < LEAST_CONTROLLER {
        let why = format!("CONTROLLER_VERSION {controller:#010x} is below the driver's least");
        return Err(Refusal::at(Step::Registers, why));
    }
    let caps = read(Step::Registers, Register::Caps)?;
    let width = (caps & ADDRESS_WIDTH) >> ADDRESS_WIDTH_SHIFT;
    if !WIDTHS.contains(&width) {
        let why = format!("CAPS {caps:#010x} states an address width of {width} bits");
        return Err(Refusal::at(Step::Registers, why));
    }
    let reads = reads_within(caps);
    if reads == 0 {
        let why = format!("CAPS {caps:#010x} states no reset timeout");
        return Err(Refusal::at(Step::Registers, why));
    }
    let status = read(Step::Registers, Register::DevSts)?;
    if status & READY == 0 {
        let why = format!("DEV_STS {status:#010x} reads ready clear");
        return Err(Refusal::at(Step::Registers, why));
    }
    if status & RESET_IN_PROGRESS != 0 {
        let why = format!("DEV_STS {status:#010x} reads a reset in progress ahead of the write");
        return Err(Refusal::at(Step::Registers, why));
    }
    let mut awaited = |set: bool| {
        for _ in 0..reads {
            pause(INTERVAL);
            let status = read(Step::Reset, Register::DevSts)?;
            if (status & RESET_IN_PROGRESS != 0) == set {
                return Ok(status);
            }
        }
        let stayed = if set { "clear" } else { "set" };
        let why = format!("reset in progress stayed {stayed} through {reads} reads of DEV_STS");
        Err(Refusal::at(Step::Reset, why))
    };
    (registers.control(DEV_RESET))
        .map_err(|error| Refusal::at(Step::Reset, format!("the reset's write: {error}")))?;
    let reset = awaited(true)?;
    (registers.control(0))
        .map_err(|error| Refusal::at(Step::Reset, format!("the write of DEV_CTL 0: {error}")))?;
    awaited(false)?;
    let status = read(Step::Certificate, Register::DevSts)?;
    if status & (READY | RESET_IN_PROGRESS) != READY {
        let why = format!("DEV_STS {status:#010x} does not read ready with no reset in progress");
        return Err(Refusal::at(Step::Certificate, why));
    }
    for register in QUEUE_ADDRESSES {
        let address = read(Step::Certificate, register)?;
        if address != 0 {
            let why = format!("{} reads {address:#010x}", register.name());
            return Err(Refusal::at(Step::Certificate, why));
        }
    }
    let command = quiet_command(config).map_err(|why| Refusal::at(Step::Certificate, why))?;
    nothing_pending(config).map_err(|why| Refusal::at(Step::Certificate, why))?;
    Ok(Reads {
        reset,
        status,
        command,
    })
}

fn reads_within(caps: u32) -> u32 {
    let field = (caps & RESET_TIMEOUT) >> RESET_TIMEOUT_SHIFT;
    let timeout = TIMEOUT_UNIT * field;
    let fit = timeout.as_millis() / INTERVAL.as_millis();
    READS.min(fit as u32)
}

impl<K: Kernel> Port for OnHost<'_, K> {
    type Config = Command;
    type Registers = DeviceFile;

    fn config(&self) -> io::Result<Command> {
        Command::open(self.host, self.bdf)
    }

    fn registers(&self) -> Result<DeviceFile, Unopened> {
        DeviceFile::open(self.host, self.kernel, self.bdf)
    }

    fn mark(&self) -> Option<InstanceMark> {
        self.host.instance_mark(self.bdf)
    }

    fn address(&self) -> &str {
        self.bdf
    }
}

impl Registers for DeviceFile {
    fn reset_flag(&self) -> io::Result<bool> {
        DeviceFile::reset_flag(self)
    }

    fn read(&self, register: Register) -> io::Result<u32> {
        self.read_u32(register.offset())
    }

    fn control(&self, value: u32) -> io::Result<()> {
        self.write_u32(DEV_CTL, value)
    }

    fn close(self) -> io::Result<()> {
        DeviceFile::close(self)
    }
}

#[cfg(test)]
#[path = "quiet_port_tests.rs"]
pub(crate) mod tests;
