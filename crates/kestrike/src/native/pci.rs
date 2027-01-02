//! One PCI function's configuration space through its sysfs directory: the
//! bus-master enable, whose clear the function confirms on read-back, the
//! Transactions Pending bit of its PCI Express capability, and
//! function-level reset.
//!
//! The proof rests on the register being the function's own, so both
//! opens take their paths through two judgments. [`Command::open`] takes
//! `config`, which is all a clear and its read-back need, and
//! [`Function::open`] takes `config` and `reset`. The bind module judges
//! the paths under one read of the calling thread's mount table and refuses
//! a mount over one of them, and each descriptor must be a regular file on
//! sysfs before anything is read from it or written to it. Every later
//! write and read-back goes through those descriptors.
//! The two judgments rest on two premises. The mount table is the kernel's
//! own text and lists every mount that stands when the paths are opened.
//! And the file admitted at each path is the function's attribute: the
//! descriptor's read holds the file type that `fstat` reports to a regular
//! file and the file system type that `fstatfs` reports to sysfs, a type
//! that a file system served from outside the kernel, as by a 9P2000.L
//! server, reports as it chooses, and it admits every regular file of that
//! type alike. The proof also assumes that the configuration space behind
//! that `config` attribute is the function's own command register. It assumes as well that the function's Device Status
//! reads through that attribute and that the function keeps Transactions
//! Pending set for as long as a read of its own is unanswered. Both are a
//! device's to show: the cases run over a file and hold the wait's
//! decisions alone.

use std::fmt;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsFd;
#[cfg(any(test, feature = "measure", kestrike_lab))]
use std::os::fd::IntoRawFd;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;
use std::time::Duration;

use crate::bind::{Host, local_fs};

const COMMAND: u64 = 0x04;
/// Memory-space enable: the function decodes its memory registers only while this bit of the command register is set.
pub(crate) const MEMORY: u16 = 1 << 1;
pub(crate) const BUS_MASTER: u16 = 1 << 2;
const STATUS: u64 = 0x06;
const CAPABILITIES_LISTED: u16 = 1 << 4;
const CAPABILITIES: u64 = 0x34;
const PCI_EXPRESS: u8 = 0x10;
/// Device Capabilities, at this offset in the PCI Express capability, and its function-level-reset bit.
const DEVICE_CAPABILITIES: u64 = 4;
const FLR: u32 = 1 << 28;
/// Device Status, at this offset in the PCI Express capability, and its Transactions Pending bit.
const DEVICE_STATUS: u64 = 0x0A;
const TRANSACTIONS_PENDING: u16 = 1 << 5;
/// The reads of Device Status one wait for Transactions Pending makes at most, and the pause between two of them: a wait that never reads the bit clear ends behind about a second.
const PENDING_READS: u32 = 100;
const PENDING_PAUSE: Duration = Duration::from_millis(10);

/// The command register of one PCI function, through the function's `config` alone: the bus-master enable, whose clear the function confirms on read-back, and behind that clear the wait for the function's pending transactions. A clear needs nothing else of the function, so a caller that owes a clear and no reset opens this and not the whole [`Function`].
#[derive(Debug)]
pub(crate) struct Command {
    config: File,
    #[cfg(test)]
    stall: Stall,
    #[cfg(test)]
    pauses: Pauses,
}

/// The configuration space and reset control of one PCI function.
#[derive(Debug)]
pub struct Function {
    command: Command,
    reset: File,
    flr: bool,
}

/// A pause the next bus-master clear takes after its write and before its read-back.
#[cfg(test)]
#[derive(Default)]
struct Stall(std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>);

#[cfg(test)]
impl std::fmt::Debug for Stall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Stall")
    }
}

/// What a wait for Transactions Pending runs in place of each of its pauses, with the count of the pauses it has run. The waiting thread runs it between two reads of Device Status, so a case orders the function's answers by the wait's own reads and takes no time for a pause. The count fails the case at a pause past [`PENDING_READS`], so a wait with no end ends its case in a panic.
#[cfg(test)]
#[derive(Default)]
struct Pauses {
    pause: std::sync::Mutex<Option<Box<dyn FnMut() + Send>>>,
    run: std::sync::atomic::AtomicU32,
}

#[cfg(test)]
impl std::fmt::Debug for Pauses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pauses")
    }
}

impl Function {
    /// Opens the function at `bdf` under `host`'s sysfs and reads whether it supports function-level reset.
    ///
    /// [`Host::function_attributes`] first judges the function's `config` and `reset` under one read of the calling thread's mount table. [`attribute`] then opens each and admits its descriptor as a regular file on sysfs before anything is read from it or written to it. The two descriptors serve every later write and read-back. The first judgment takes the table for the kernel's own text and covers the mounts it lists as read: a mount made behind that read is outside it. The second admits any regular file whose file system reports the type of sysfs.
    ///
    /// # Errors
    ///
    /// The bind module's error where it refuses: `InvalidInput` where `bdf` is no canonical PCI address, and `Other` where its rule does not show `config` or `reset` as the kernel's own or the mount table cannot be read or does not pass that module's check of it. `InvalidInput` as well where either descriptor is no regular file on sysfs. Otherwise the I/O error of opening or reading `config` or opening `reset`.
    pub fn open(host: &Host, bdf: &str) -> io::Result<Self> {
        let (config, reset) = host.function_attributes(bdf)?;
        let config = attribute(Access::ReadWrite, &config)?;
        // sysfs exposes `reset` as write-only; requesting read access causes the open to fail.
        let reset = attribute(Access::Write, &reset)?;
        Self::over(Command::over(config), reset)
    }

    /// Opens the function over the files `config` and `reset` of `dir` by their paths alone: the file-backed function of the unit cases.
    ///
    /// # Errors
    ///
    /// The I/O error of opening or reading `config` or opening `reset`.
    #[cfg(test)]
    pub(crate) fn file_backed(dir: &Path) -> io::Result<Self> {
        let command = Command::file_backed(dir)?;
        let reset = OpenOptions::new().write(true).open(dir.join("reset"))?;
        Self::over(command, reset)
    }

    /// Opens the function over the files of `dir` with its command register opened for reading alone ([`Command::read_only`]): a function whose clear of bus mastering fails at its write, with the system's error.
    ///
    /// # Errors
    ///
    /// The I/O error of opening or reading `config` or opening `reset`.
    #[cfg(test)]
    pub(crate) fn read_only(dir: &Path) -> io::Result<Self> {
        let command = Command::read_only(dir)?;
        let reset = OpenOptions::new().write(true).open(dir.join("reset"))?;
        Self::over(command, reset)
    }

    /// The function over its command register and its `reset`, reading from `config` whether it supports function-level reset. A function that shows no PCI Express capability counts as no support, so a reset of such a function is refused.
    fn over(command: Command, reset: File) -> io::Result<Self> {
        let flr = flr_capable(&command.config)?.unwrap_or(false);
        Ok(Self {
            command,
            reset,
            flr,
        })
    }

    /// Whether the function advertises function-level reset in its PCI Express capability.
    pub fn flr(&self) -> bool {
        self.flr
    }

    pub(crate) fn register(&self) -> &Command {
        &self.command
    }

    /// Reads the command register, as [`Command::command`] reads it, for a case's stop certificate.
    ///
    /// # Errors
    ///
    /// As [`Command::command`].
    #[cfg(test)]
    pub(crate) fn command(&self) -> io::Result<u16> {
        self.command.command()
    }

    /// Whether the function's Transactions Pending reads set at this instant, for the line a case prints ahead of its port's stop: one read of Device Status, reached by [`pci_express`] as the stop's wait reaches it, with nothing written and no pause. `None` where the function shows no PCI Express capability or a read of `config` fails.
    #[cfg(test)]
    pub(crate) fn request_pending(&self) -> Option<bool> {
        let config = &self.command.config;
        let express = pci_express(config).ok()??;
        let status = read_u16(config, express + DEVICE_STATUS).ok()?;
        Some(status & TRANSACTIONS_PENDING != 0)
    }

    /// Sets or clears bus-master enable, as [`Command::set_bus_master`] does: the port and a caller that holds the command register alone make one and the same clear.
    ///
    /// # Errors
    ///
    /// As [`Command::set_bus_master`].
    pub fn set_bus_master(&self, on: bool) -> io::Result<()> {
        self.command.set_bus_master(on)
    }

    /// Makes the next bus-master clear run `stall` after its write and before its read-back.
    #[cfg(test)]
    pub(crate) fn stall_before_readback(&self, stall: impl FnOnce() + Send + 'static) {
        self.command.stall_before_readback(stall);
    }

    /// Makes each wait for Transactions Pending run `pause` in place of its pauses, as [`Command::pause_with`] does.
    #[cfg(test)]
    pub(crate) fn pause_with(&self, pause: impl FnMut() + Send + 'static) {
        self.command.pause_with(pause);
    }

    /// Resets the function through the kernel, which saves and restores its configuration around the reset.
    ///
    /// # Errors
    ///
    /// `Unsupported` without function-level reset, or the I/O error of the write.
    pub fn reset(&self) -> io::Result<()> {
        if !self.flr {
            return Err(io::ErrorKind::Unsupported.into());
        }
        self.reset.write_all_at(b"1", 0)
    }
}

impl Command {
    /// Opens the `config` of the function at `bdf` under `host`'s sysfs, and no other entry of the function.
    ///
    /// [`Host::function_config`] first judges the function's `config` under one read of the calling thread's mount table, and [`attribute`] then admits its descriptor as a regular file on sysfs before anything is read from it or written to it: the judgments [`Function::open`] holds `config` to. The function's `reset` is neither judged nor opened, so a `reset` that is absent, covered or refused refuses nothing here.
    ///
    /// # Errors
    ///
    /// The bind module's error where it refuses: `InvalidInput` where `bdf` is no canonical PCI address, and `Other` where its rule does not show `config` as the kernel's own or the mount table cannot be read or does not pass that module's check of it. `InvalidInput` as well where the descriptor is no regular file on sysfs. Otherwise the I/O error of opening `config`.
    pub(crate) fn open(host: &Host, bdf: &str) -> io::Result<Self> {
        let config = host.function_config(bdf)?;
        Ok(Self::over(attribute(Access::ReadWrite, &config)?))
    }

    /// Opens the command register over the file `config` of `dir` by its path alone: the file-backed function of the unit cases.
    ///
    /// # Errors
    ///
    /// The I/O error of opening `config`.
    #[cfg(test)]
    pub(crate) fn file_backed(dir: &Path) -> io::Result<Self> {
        let config = OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.join("config"))?;
        Ok(Self::over(config))
    }

    /// Opens the command register over the file `config` of `dir` for reading alone: an access that reads the register and takes no write, for the cases of a clear that fails at its write.
    ///
    /// # Errors
    ///
    /// The I/O error of opening `config`.
    #[cfg(test)]
    pub(crate) fn read_only(dir: &Path) -> io::Result<Self> {
        Ok(Self::over(File::open(dir.join("config"))?))
    }

    fn over(config: File) -> Self {
        Self {
            config,
            #[cfg(test)]
            stall: Stall::default(),
            #[cfg(test)]
            pauses: Pauses::default(),
        }
    }

    /// Whether the function advertises function-level reset in its PCI Express capability, read through `config` alone.
    ///
    /// # Errors
    ///
    /// The I/O error of a read of `config`, or `InvalidData` where the function shows no PCI Express capability, as [`flr_capable`] judges it: the bit stands in that capability alone, so such a function shows neither answer.
    #[cfg(any(test, feature = "measure", kestrike_lab))]
    pub(crate) fn flr(&self) -> io::Result<bool> {
        flr_capable(&self.config)?.ok_or_else(|| io::ErrorKind::InvalidData.into())
    }

    /// Closes `config` and returns the close's own result, as [`closed`] reads it.
    ///
    /// # Errors
    ///
    /// As [`closed`].
    #[cfg(any(test, feature = "measure", kestrike_lab))]
    pub(crate) fn close(self) -> io::Result<()> {
        closed(self.config)
    }

    /// Reads the command register, whose [`BUS_MASTER`] bit a stop
    /// certificate records.
    ///
    /// # Errors
    ///
    /// An I/O error, or `InvalidData` when the register reads all zeroes: a live function decodes memory, so its command register is nonzero, and all zeroes is a read of something else.
    pub(crate) fn command(&self) -> io::Result<u16> {
        let command = read_u16(&self.config, COMMAND)?;
        if command == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(command)
    }

    /// Sets or clears bus-master enable, leaving the command register's other bits as they were. A clear that reads back then waits until the function has no request pending ([`no_request_pending`](Self::no_request_pending)). A set returns once it reads back.
    ///
    /// # Errors
    ///
    /// An I/O error, or `InvalidData` when the command register reads all zeroes, before the write or on the read-back, or does not read back exactly as written. A clear that wrote zero therefore proves nothing: its read-back is the all-zero read [`command`](Self::command) refuses. For a clear that read back, the error of [`no_request_pending`](Self::no_request_pending) as well; the register then stays cleared.
    pub(crate) fn set_bus_master(&self, on: bool) -> io::Result<()> {
        let command = self.command()?;
        let wanted = if on {
            command | BUS_MASTER
        } else {
            command & !BUS_MASTER
        };
        self.config.write_all_at(&wanted.to_le_bytes(), COMMAND)?;
        #[cfg(test)]
        if !on {
            let stall = self
                .stall
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            if let Some(stall) = stall {
                stall();
            }
        }
        if self.command()? != wanted {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if on {
            Ok(())
        } else {
            self.no_request_pending()
        }
    }

    /// Waits until the function has no request pending: reads Device Status of its PCI Express capability until Transactions Pending reads clear, the first read at once and each further one [`PENDING_PAUSE`] behind the last, [`PENDING_READS`] reads at most. The bound counts reads, so a read follows every pause: a thread the host held back reads the bit once more before it gives up. A stop asks this behind the read that shows bus mastering off.
    ///
    /// # Errors
    ///
    /// `TimedOut` where the bit read set at every read. `Unsupported` where the function shows no PCI Express capability, each case of which the doc of [`flr_capable`] names, so that its pending transactions cannot be read. The error of a pause that the host turned down ([`pause`](Self::pause)), with which the wait ends ahead of its bound and no further read is made. Otherwise the I/O error of a read, as of a `config` that ends ahead of the capability.
    pub(crate) fn no_request_pending(&self) -> io::Result<()> {
        let Some(express) = pci_express(&self.config)? else {
            return Err(io::ErrorKind::Unsupported.into());
        };
        self.pending_awaited(express)
    }

    /// The wait of [`no_request_pending`](Self::no_request_pending) on the PCI Express capability at `express`: its reads of Device Status there, its pauses between them and its `TimedOut`. It reads nothing else of `config`, so which capability it waits on is its caller's to have found.
    fn pending_awaited(&self, express: u64) -> io::Result<()> {
        for read in 0..PENDING_READS {
            if read > 0 {
                self.pause()?;
            }
            if read_u16(&self.config, express + DEVICE_STATUS)? & TRANSACTIONS_PENDING == 0 {
                return Ok(());
            }
        }
        Err(io::ErrorKind::TimedOut.into())
    }

    /// One pause of the wait for Transactions Pending: [`PENDING_PAUSE`] of the calling thread in [`slept`], or, in a case that set one, its closure in the pause's place. The pause hands the answer of its system call back and panics on none (NO PAUSE OF A STOP PANICS).
    ///
    /// # Errors
    ///
    /// The error of the pause's sleep, as [`slept`] gives it.
    fn pause(&self) -> io::Result<()> {
        #[cfg(test)]
        if let Some(pause) = self
            .pauses
            .pause
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            let run = 1 + self
                .pauses
                .run
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            assert!(
                run <= PENDING_READS,
                "the wait for Transactions Pending paused {run} times, past its bound of reads"
            );
            pause();
            return Ok(());
        }
        slept(PENDING_PAUSE)
    }

    /// Makes the next bus-master clear run `stall` after its write and before its read-back.
    #[cfg(test)]
    pub(crate) fn stall_before_readback(&self, stall: impl FnOnce() + Send + 'static) {
        *self.stall.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(stall));
    }

    /// Makes each wait for Transactions Pending run `pause` in place of its pauses, on the waiting thread, and counts them from zero: a pause past [`PENDING_READS`] panics.
    #[cfg(test)]
    pub(crate) fn pause_with(&self, pause: impl FnMut() + Send + 'static) {
        *self.pauses.pause.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(pause));
        self.pauses
            .run
            .store(0, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Why a function is not shown quiet or its reset is not shown: what a check of the command register, of Transactions Pending or of a device register found. A value of fixed size that makes no storage of its own, so a check that fails makes its reason with no call of the allocator, and the reason is written out where its reader's line is made. [`fmt::Display`] writes each I/O error as the standard library does, which makes the text of a system's code in a `String`, and [`Unallocated`] writes the reason with no call of the allocator.
#[derive(Debug)]
pub(crate) enum Why {
    /// The reason's whole words.
    Words(&'static str),
    /// An I/O error alone.
    Io(io::Error),
    /// What failed and its I/O error, written `{what}: {error}`.
    Failed(&'static str, io::Error),
    /// A register that reads all ones, by its name.
    AllOnes(&'static str),
    /// A register's name, its value and what the value states, written `{name} {value:#010x} {states}`.
    States(&'static str, u32, &'static str),
    /// A register's name and the value it reads, written `{name} reads {value:#010x}`.
    Reads(&'static str, u32),
    /// `CAPS` as read, and the address width it states, in bits.
    Width(u32, u32),
    /// What reset in progress stayed in `DEV_STS`, `set` or `clear`, and for how long.
    Stayed(&'static str, Duration),
}

impl Why {
    /// Writes the reason to `f`, each I/O error of it through `error`.
    fn written(
        &self,
        f: &mut fmt::Formatter<'_>,
        error: fn(&io::Error, &mut fmt::Formatter<'_>) -> fmt::Result,
    ) -> fmt::Result {
        match self {
            Self::Words(words) => f.write_str(words),
            Self::Io(failed) => error(failed, f),
            Self::Failed(what, failed) => {
                write!(f, "{what}: ")?;
                error(failed, f)
            }
            Self::AllOnes(name) => write!(f, "{name} reads all ones"),
            Self::States(name, value, states) => write!(f, "{name} {value:#010x} {states}"),
            Self::Reads(name, value) => write!(f, "{name} reads {value:#010x}"),
            Self::Width(caps, width) => {
                write!(
                    f,
                    "CAPS {caps:#010x} states an address width of {width} bits"
                )
            }
            Self::Stayed(stayed, timeout) => {
                write!(
                    f,
                    "reset in progress stayed {stayed} in DEV_STS for {timeout:?}"
                )
            }
        }
    }
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn library(error: &io::Error, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            fmt::Display::fmt(error, f)
        }
        self.written(f, library)
    }
}

/// Sleeps `interval` out on the monotonic clock, by one `clock_nanosleep` for a relative time, as the standard library's sleep does. The kernel writes the rest back where a signal interrupts the call, and the call is made again for that rest, so the sleep reads no clock and a signal ends it no earlier: it ends where the rest is slept, and a stream of signals lengthens it by no more than each wake costs. An `interval` of zero makes no call. The sleep `paused` of `kept-threads`' child launch makes the same call and does not serve here: it answers yes or no, so the number is lost, and it takes an interruption for a finished sleep.
///
/// NO PAUSE OF A STOP PANICS: the wait for Transactions Pending and the two resets of a port's stop pause here. The standard library's sleep panics on each answer of the call but an interruption, as a host's system call policy can give one, and a panic there ends a stop ahead of the port's loss and its request. This sleep hands the answer back as a value that takes no memory, and the stop that cannot wait ends as not shown.
///
/// # Errors
///
/// The error number that the call answered, where it is one of the kernel's. `InvalidData`, with no number and no text, for any other answer than 0.
pub(crate) fn slept(interval: Duration) -> io::Result<()> {
    /// The greatest error number of the kernel.
    const ERRNO_MAX: libc::c_int = 4095;
    let mut rest = libc::timespec {
        tv_sec: libc::time_t::try_from(interval.as_secs()).unwrap_or(libc::time_t::MAX),
        tv_nsec: libc::c_long::from(interval.subsec_nanos()),
    };
    while rest.tv_sec > 0 || rest.tv_nsec > 0 {
        let asked = rest;
        // SAFETY: `asked` is a `timespec` that outlives the call, which reads it, and `rest` is writable storage for one, which the call writes where a signal interrupts it. The clock and the flags pass by value.
        let answer = unsafe {
            libc::clock_nanosleep(libc::CLOCK_MONOTONIC, 0, &raw const asked, &raw mut rest)
        };
        match answer {
            0 => return Ok(()),
            libc::EINTR => {}
            number @ 1..=ERRNO_MAX => return Err(io::Error::from_raw_os_error(number)),
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
    }
    Ok(())
}

/// The text of an I/O error, or of a reason that holds one ([`Why`]), written with no call of the allocator. The standard library makes the text of a system's code in a `String`, so such an error is written here by its kind's words and its code's number. Every other error is written as the library writes it, from where its text stands: a kind by its words and a custom error by its own.
pub(crate) struct Unallocated<'a, T>(pub(crate) &'a T);

impl fmt::Display for Unallocated<'_, io::Error> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.raw_os_error() {
            Some(code) => write!(f, "{} (os error {code})", self.0.kind()),
            None => fmt::Display::fmt(self.0, f),
        }
    }
}

impl fmt::Display for Unallocated<'_, Why> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn unallocated(error: &io::Error, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            fmt::Display::fmt(&Unallocated(error), f)
        }
        self.0.written(f, unallocated)
    }
}

/// The command register of a quiet function, memory decoding on and bus mastering off, or why `read` does not show one, as a value ([`Why`]).
pub(crate) fn quiet_command_why(read: io::Result<u16>) -> Result<u16, Why> {
    let command = match read {
        Ok(command) => command,
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            return Err(Why::Words("the command register reads all zeroes"));
        }
        Err(error) => return Err(Why::Failed("the command register", error)),
    };
    let why = if command == u16::MAX {
        "the command register reads all ones"
    } else if command & MEMORY == 0 {
        "memory decoding reads clear"
    } else if command & BUS_MASTER != 0 {
        "bus mastering reads set"
    } else {
        return Ok(command);
    };
    Err(Why::Words(why))
}

/// [`quiet_command_why`], with the reason written out.
#[cfg(any(test, feature = "measure", kestrike_lab))]
pub(crate) fn quiet_command(read: io::Result<u16>) -> Result<u16, String> {
    quiet_command_why(read).map_err(|why| why.to_string())
}

/// Why `read`, a wait for Transactions Pending, does not show the function with no request pending, as a value ([`Why`]).
pub(crate) fn nothing_pending_why(read: io::Result<()>) -> Result<(), Why> {
    read.map_err(|error| match error.kind() {
        io::ErrorKind::TimedOut => Why::Words("Transactions Pending stayed set through its wait"),
        _ => Why::Failed("Transactions Pending", error),
    })
}

/// [`nothing_pending_why`], with the reason written out.
#[cfg(any(test, feature = "measure", kestrike_lab))]
pub(crate) fn nothing_pending(read: io::Result<()>) -> Result<(), String> {
    nothing_pending_why(read).map_err(|why| why.to_string())
}

fn read_u16(config: &File, at: u64) -> io::Result<u16> {
    let mut bytes = [0; 2];
    config.read_exact_at(&mut bytes, at)?;
    Ok(u16::from_le_bytes(bytes))
}

/// Closes `file` and returns the close's own result, which a drop of the descriptor discards: a proof that ends with every descriptor of a function closed reads each close.
///
/// # Errors
///
/// The error `close` reports. The descriptor is released either way: Linux frees the number before it reports a failed close.
#[cfg(any(test, feature = "measure", kestrike_lab))]
pub(super) fn closed(file: File) -> io::Result<()> {
    let descriptor = file.into_raw_fd();
    // SAFETY: `descriptor` is the number `file` owned alone and gave up, so nothing else closes it.
    match unsafe { libc::close(descriptor) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// How [`attribute`] opens a path: the whole of what its caller chooses of the open.
#[derive(Debug, Clone, Copy)]
pub(super) enum Access {
    /// For reading alone, as a case reads a real attribute.
    #[cfg(test)]
    Read,
    /// For writing alone, as sysfs exposes `reset`.
    Write,
    /// For reading and writing, as the port uses `config`.
    ReadWrite,
}

/// Opens `path` for `access` and returns the descriptor only as an attribute the kernel shows in sysfs: a regular file, by the file type `fstat` reports for the descriptor, on sysfs, by the file system type `fstatfs` reports for it. Sysfs makes a regular file for an attribute and for a binary attribute alike, so a function's `reset` and its `config` both pass. A directory, a device node, a FIFO and a file of a file system that reports another type are refused, whatever path led to them.
///
/// The function builds the open's options itself from `access`, so the open creates, truncates and appends nothing and its flags are these two alone. `O_NONBLOCK` ends the wait for a FIFO's other end, so the open of a FIFO at `reset` fails where it would wait for a reader, and `O_NOCTTY` keeps a terminal from becoming the process's controlling terminal; neither bounds the lookup of the path or the file system's own open. The function judges the descriptor and leaves the path to its caller: [`Function::open`] hands it paths the bind module judged.
///
/// # Errors
///
/// The I/O error of the open, or `InvalidInput`, a kind distinct from that of the bind module's refusal of a covered path, where either read of the descriptor fails or answers otherwise.
pub(super) fn attribute(access: Access, path: &Path) -> io::Result<File> {
    let (read, write) = match access {
        #[cfg(test)]
        Access::Read => (true, false),
        Access::Write => (false, true),
        Access::ReadWrite => (true, true),
    };
    let file = OpenOptions::new()
        .read(read)
        .write(write)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    let regular = file.metadata().is_ok_and(|metadata| metadata.is_file());
    if regular && local_fs::type_of(file.as_fd()).is_ok_and(|kind| kind == libc::SYSFS_MAGIC) {
        Ok(file)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the descriptor is no regular file on sysfs",
        ))
    }
}

/// Walks the capability list to the PCI Express capability and reads its function-level-reset bit, which stands in that capability alone: `Some` of the bit where the walk reaches the capability. `None` wherever it does not, so the function shows neither answer: where the status word lists no capabilities, where the list ends, at a next pointer of zero, with no PCI Express capability, and where the list does not read to its end, at a pointer or an entry that reads all ones, as a failed read of the configuration space reaches its reader, at a pointer into the header, or behind 48 entries. A list of 48 entries with no PCI Express capability among them answers `None` whether it ends behind the last of them or goes on.
fn flr_capable(config: &File) -> io::Result<Option<bool>> {
    let Some(express) = pci_express(config)? else {
        return Ok(None);
    };
    let mut caps = [0; 4];
    config.read_exact_at(&mut caps, express + DEVICE_CAPABILITIES)?;
    Ok(Some(u32::from_le_bytes(caps) & FLR != 0))
}

/// Walks the capability list to the PCI Express capability and gives its offset in `config`: `None` wherever the walk reaches no such capability, each case of which the doc of [`flr_capable`] names.
fn pci_express(config: &File) -> io::Result<Option<u64>> {
    if read_u16(config, STATUS)? & CAPABILITIES_LISTED == 0 {
        return Ok(None);
    }
    let mut byte = [0; 1];
    config.read_exact_at(&mut byte, CAPABILITIES)?;
    let mut pointer = byte[0];
    // The 48 dwords past the header bound a well-formed list.
    for _ in 0..48 {
        let Link::Entry { at, id, next } = link(config, pointer)? else {
            return Ok(None);
        };
        if id == PCI_EXPRESS {
            return Ok(Some(u64::from(at)));
        }
        pointer = next;
    }
    Ok(None)
}

/// What a pointer of the capability list leads to: the first capability pointer, or the next pointer of an entry.
enum Link {
    /// The list's end: the pointer names offset zero once its low two bits are clear.
    End,
    /// Neither an end nor an entry: the pointer reads all ones, as a failed read of the configuration space reaches its reader, or it points into the header, or the entry it names has an id that reads all ones.
    Unread,
    /// The entry at the offset `at`, with its id and its own next pointer.
    Entry { at: u8, id: u8, next: u8 },
}

/// Follows `pointer` by one link of the capability list, with one read of `config` where the pointer names an entry and none where it does not. Both walks of the list take their links from here, [`pci_express`] and the strict reading of the proof of a quiet controller, so a pointer or an entry that is unread for one of them is unread for the other.
fn link(config: &File, pointer: u8) -> io::Result<Link> {
    // A pointer of all ones is judged as it reads. Any other names the place at the pointer with its low two bits clear.
    if pointer == u8::MAX {
        return Ok(Link::Unread);
    }
    let at = pointer & !3;
    // A pointer of zero ends the list, and any other pointer below 0x40 points into the header.
    if at == 0 {
        return Ok(Link::End);
    }
    if at < 0x40 {
        return Ok(Link::Unread);
    }
    let mut entry = [0; 2];
    config.read_exact_at(&mut entry, u64::from(at))?;
    let [id, next] = entry;
    if id == u8::MAX {
        return Ok(Link::Unread);
    }
    Ok(Link::Entry { at, id, next })
}

/// The place of the PCI Express capability in a function's configuration space, as one reading of [`Command::flr_shown`] judged it. That reading alone makes one: the capability stood there in a list that read to its end, with its Device Capabilities and its Device Status whole below `0x100` and no other entry of the list beginning in the span that holds them, from the capability's offset plus 2 to plus `0x0b`.
#[cfg(any(test, feature = "measure", kestrike_lab))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Express(u64);

/// The place as an offset in `config`, as the words of a refusal name it.
#[cfg(any(test, feature = "measure", kestrike_lab))]
impl std::fmt::Display for Express {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#04x}", self.0)
    }
}

/// The shape of a function as the proof of a quiet controller reads it, which opens the function's device file only behind a function-level-reset bit that reads clear, and that proof's wait for Transactions Pending in the capability the shape was read in: reads of its own beside [`Command::flr`] and [`Command::no_request_pending`], so that every other reader of the list makes the reads it makes.
#[cfg(any(test, feature = "measure", kestrike_lab))]
impl Command {
    /// Whether the function advertises function-level reset, with the place of the PCI Express capability the bit was read in: the answer of [`Command::flr`], held to one strict reading of the function's whole capability list. `false` stands behind these reads alone, each of which succeeded: one sample of the status word that does not read all ones and has its capabilities bit set; the first pointer and then each entry's id and next pointer, to the list's end at a pointer that names offset zero; one entry with the id of PCI Express among them, and no second; that capability at an offset that leaves the two registers the proof reads of it whole below `0x100`, Device Capabilities at its offset plus 4 to 7 and Device Status at plus `0x0a` to `0x0b`; no other entry of the list, ahead of the capability or behind it, beginning in the span from the capability's offset plus 2, behind its two header bytes, to plus `0x0b`; and Device Capabilities with bit 28 clear. The list is followed on that one sample: the status word is not read again. A word of all ones sets the capabilities bit and is refused all the same, since it is the value a read returns that did not reach the function. The list does not read to its end, and the function then shows no capability, at a pointer that reads all ones, which is judged as it reads and ahead of any mask, at a pointer into the header, at an entry whose id reads all ones, and at a pointer to a place the reading has read already: each place is read once, so a list holds 48 entries at the most, one at each dword behind the header, and a 49th would stand at a place read already. A second entry with the id of PCI Express is refused, since nothing says which of the two is the function's. A capability at `0xf4`, whose Device Status lies at `0xfe` to `0xff`, is the last that is read. One at `0xf8` is refused since its Device Status would lie at `0x102`, and one at `0xfc` since its Device Capabilities would begin at `0x100`: both past the 256 bytes that a capability list spans, where a word or a dword is no field of the capability. An entry that begins inside the span would lie over the capability's own registers, so the list does not show them as the capability's. An entry apart from the span is no reason to refuse, also where a link leads backwards to it. The reads show these values at these offsets, each at the time of its read: nothing here shows that a read reached the function, and a list that changes and changes back between two readings is seen by neither.
    ///
    /// # Errors
    ///
    /// The I/O error of a read of `config` that fails. `InvalidData` where each read made succeeded and the function shows no PCI Express capability, and so neither answer: its capabilities bit reads clear, its list ends with no such capability, or its list does not read to its end. An error of kind `Other` that says in its own words what was read, where each read made succeeded and the shape is refused for another reason: the status word reads all ones; the list holds a second PCI Express capability, with both places; the capability's Device Capabilities or its Device Status would not lie whole below `0x100`, with the capability's place; or another entry of the list begins inside the span, with both places.
    pub(crate) fn flr_shown(&self) -> io::Result<(Express, bool)> {
        /// The end of the configuration space that a capability list spans.
        const LISTED: u64 = 0x100;
        let unshown = || io::Error::from(io::ErrorKind::InvalidData);
        let status = read_u16(&self.config, STATUS)?;
        if status == u16::MAX {
            return Err(io::Error::other("the status word reads all ones"));
        }
        if status & CAPABILITIES_LISTED == 0 {
            return Err(unshown());
        }
        let mut byte = [0; 1];
        (self.config).read_exact_at(&mut byte, CAPABILITIES)?;
        let mut pointer = byte[0];
        // The offsets of the entries read so far, in the list's order, and the one among them that holds the id of PCI Express.
        let (mut places, mut express) = (Vec::new(), None);
        loop {
            let (at, id, next) = match link(&self.config, pointer)? {
                Link::End => break,
                Link::Unread => return Err(unshown()),
                Link::Entry { at, id, next } => (at, id, next),
            };
            // A list that leads to a place it has read runs in a circle. Each place is read once, so the 48 dwords past the header bound the list.
            if places.contains(&at) {
                return Err(unshown());
            }
            if id == PCI_EXPRESS {
                if let Some(first) = express {
                    let why = format!(
                        "the capability list holds a second PCI Express capability at {at:#04x}, beside the one at {first:#04x}"
                    );
                    return Err(io::Error::other(why));
                }
                express = Some(at);
            }
            places.push(at);
            pointer = next;
        }
        let Some(express) = express.map(u64::from) else {
            return Err(unshown());
        };
        // The span in which no other entry may begin: from behind the capability's two header bytes to the end of Device Status. Device Status ends behind Device Capabilities, so the span's end bounds both registers.
        let span = express + 2..express + DEVICE_STATUS + 2;
        if span.end > LISTED {
            let why = format!(
                "the PCI Express capability at {express:#04x} does not hold Device Capabilities and Device Status whole below {LISTED:#x}"
            );
            return Err(io::Error::other(why));
        }
        let inside = |at: &u8| span.contains(&u64::from(*at));
        if let Some(other) = places.into_iter().find(inside) {
            let why = format!(
                "another entry of the capability list begins at {other:#04x}, inside the registers of the PCI Express capability at {express:#04x}"
            );
            return Err(io::Error::other(why));
        }
        let mut caps = [0; 4];
        (self.config).read_exact_at(&mut caps, express + DEVICE_CAPABILITIES)?;
        Ok((Express(express), u32::from_le_bytes(caps) & FLR != 0))
    }

    /// The wait of [`Command::no_request_pending`] on Device Status of the capability at `express`, with no walk of the list and no read but the wait's own. Whether the function's list leads to that place is its caller's to read, ahead of the wait and behind it.
    ///
    /// # Errors
    ///
    /// `TimedOut` where the bit read set at every read of the wait, and the I/O error of a read that fails, as [`Command::no_request_pending`] gives them.
    pub(crate) fn no_request_pending_in(&self, express: Express) -> io::Result<()> {
        let Express(express) = express;
        self.pending_awaited(express)
    }
}
