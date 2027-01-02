use std::fmt;
use std::io;
use std::time::Duration;

use super::quiet::{Config, OnHost};
use crate::bind::{InstanceMark, Kernel};
use crate::native::{
    At, Command, DEV_CTL, DeviceFile, DeviceRegisters, Register, Unopened, nothing_pending,
    quiet_command, reset_awaited, reset_shown,
};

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
}

impl Certificate {
    pub(crate) fn names(&self, address: &str, mark: InstanceMark) -> bool {
        self.address == address && self.mark == mark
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

pub(crate) trait Registers: DeviceRegisters {
    fn reset_flag(&self) -> io::Result<bool>;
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
    reset(&config, &registers, &mut pause)?;
    let certificate = Certificate {
        address: port.address().to_owned(),
        mark: bound,
    };
    let closes = [registers.close(), config.close()];
    (closes.into_iter().collect::<io::Result<()>>())
        .map_err(|error| Refusal::at(Step::Close, error))?;
    lift(certificate).map_err(|error| Refusal::at(Step::Mark, error))
}

fn reset(
    config: &impl Config,
    registers: &impl Registers,
    pause: &mut dyn FnMut(Duration),
) -> Result<(), Refusal> {
    let ahead =
        quiet_command(config.command()).and_then(|_| nothing_pending(config.no_request_pending()));
    ahead.map_err(|why| Refusal::at(Step::Command, why))?;
    // The walk takes a pause that answers: this one is the caller's and always made.
    let walked = |pause: &mut dyn FnMut(Duration)| {
        reset_shown(
            || config.command(),
            || config.no_request_pending(),
            registers,
            |interval| {
                pause(interval);
                Ok(())
            },
        )
    };
    let mut shown = walked(pause);
    if let Err((At::Standing(timeout), _)) = shown {
        standing_ended(registers, timeout, pause)?;
        shown = walked(pause);
    }
    shown.map_err(|(at, why)| {
        let step = match at {
            At::Command => Step::Command,
            At::Registers | At::Standing(_) => Step::Registers,
            At::Reset => Step::Reset,
            At::ReadBack => Step::Certificate,
        };
        Refusal::at(step, why)
    })
}

fn standing_ended(
    registers: &impl Registers,
    timeout: Duration,
    pause: &mut dyn FnMut(Duration),
) -> Result<(), Refusal> {
    let refused = |why| Refusal::at(Step::Reset, format!("the reset that stood on entry: {why}"));
    (registers.control(0)).map_err(|error| refused(format!("the write of DEV_CTL 0: {error}")))?;
    let made = |interval| {
        pause(interval);
        Ok(())
    };
    reset_awaited(registers, timeout, false, made).map_err(|why| refused(why.to_string()))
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

impl DeviceRegisters for DeviceFile {
    fn read(&self, register: Register) -> io::Result<u32> {
        self.read_u32(register.offset())
    }

    fn control(&self, value: u32) -> io::Result<()> {
        self.write_u32(DEV_CTL, value)
    }
}

impl Registers for DeviceFile {
    fn reset_flag(&self) -> io::Result<bool> {
        DeviceFile::reset_flag(self)
    }

    fn close(self) -> io::Result<()> {
        DeviceFile::close(self)
    }
}

#[cfg(test)]
#[path = "quiet_port_tests.rs"]
pub(crate) mod tests;
