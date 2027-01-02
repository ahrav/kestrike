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

use std::cell::Cell;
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
/// The ids of the two capabilities that declare their own length in the list, the vendor-specific capability and Advanced Features, the offset of the byte that declares it, behind the id and the next pointer, and the least it can declare: the three bytes that hold the id, the pointer and the length itself.
const VENDOR_SPECIFIC: u8 = 0x09;
const ADVANCED_FEATURES: u8 = 0x13;
const DECLARED_LENGTH: u64 = 2;
const DECLARED_LEAST: u8 = 3;
/// The ids of the capabilities whose layout gives their length: power management, 8 bytes, and MSI-X, 12.
const POWER_MANAGEMENT: (u8, u8) = (0x01, 8);
const MSI_X: (u8, u8) = (0x11, 12);
/// The id of MSI, the offset of its Message Control word, and the two bits of that word that give its length: 10 bytes, 4 more where it addresses 64 bits and 10 more where it masks its vectors.
const MSI: u8 = 0x05;
const MSI_CONTROL: u64 = 2;
const MSI_64_BIT: u16 = 1 << 7;
const MSI_MASKING: u16 = 1 << 8;
/// Device Capabilities, at this offset in the PCI Express capability, and its function-level-reset bit.
const DEVICE_CAPABILITIES: u64 = 4;
const FLR: u32 = 1 << 28;
/// Device Status, at this offset in the PCI Express capability, and its Transactions Pending bit.
const DEVICE_STATUS: u64 = 0x0A;
const TRANSACTIONS_PENDING: u16 = 1 << 5;
/// The reads of Device Status one wait for Transactions Pending makes at most, and the pause between two of them: a wait that never reads the bit clear ends behind about a second.
const PENDING_READS: u32 = 100;
const PENDING_PAUSE: Duration = Duration::from_millis(10);

/// What a refusal says of a function that shows no PCI Express capability: its status word lists no capability, its list ends with no such capability, or its list does not read to its end. Both proofs say it at their shape step, and a wait for Transactions Pending says it of a reading that came to it.
pub(crate) const UNSHOWN: &str = "the function shows no PCI Express capability: it lists none, or its capability list does not read to its end";

/// What a refusal says where a reader's last read of Device Status shows Transactions Pending set, behind a wait that read it clear.
pub(crate) const PENDING_AGAIN: &str =
    "set again at the last read, behind a wait that read it clear";

/// What a refusal says of a function-level-reset bit that reads `set` where its reader asked for the other value: each proof's words at its shape step, and a wait's words for a reading whose bit is not the one judged ahead of it.
pub(crate) fn reset_bit_reads(set: bool) -> &'static str {
    match set {
        true => "the function-level-reset bit reads set",
        false => "the function-level-reset bit reads clear",
    }
}

/// The command register of one PCI function, through the function's `config` alone: the bus-master enable, whose clear the function confirms on read-back, and behind that clear the wait for the function's pending transactions. A clear needs nothing else of the function, so a caller that owes a clear and no reset opens this and not the whole [`Function`].
#[derive(Debug)]
pub(crate) struct Command {
    config: Space,
    /// What passes between the caller of the older act and that act's wait ([`Command::older`]).
    polled: Cell<Polled>,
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
    /// Whether the readings of the function's capability list at its open gave function-level reset ([`Command::reset_bit`]). The open keeps this bit and no place of the capability: [`reset`](Self::reset) writes the kernel's `reset` file, which names no place, so nothing acts on an old one, and each later wait for Transactions Pending walks the list itself.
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

/// What passes between the one caller of the older act ([`Command::older`]) and that act's wait, which takes no argument and gives no value ([`Command::no_request_pending`] stands as it stood). It lies in a `Cell`, so a [`Command`] is shared between no two threads and no two waits of one function write it at once.
#[derive(Debug, Clone, Copy, Default)]
struct Polled {
    /// The place that a proof's shape step judged, where a proof is the caller: the older walk has to give it ahead of its first poll.
    judged: Option<u64>,
    /// The place at which the last wait polled Device Status.
    at: Option<u64>,
}

impl Polled {
    /// This, with the place `express` at which a wait is about to poll.
    ///
    /// # Errors
    ///
    /// `Unsupported`, in words that name both places, where a proof judged another place than `express`.
    fn at(self, express: u64) -> io::Result<Self> {
        match self.judged {
            Some(judged) if judged != express => {
                let why = elsewhere(Express(express), Express(judged));
                Err(io::Error::new(io::ErrorKind::Unsupported, why))
            }
            _ => Ok(Self {
                at: Some(express),
                ..self
            }),
        }
    }
}

/// How a proof's reads of a function's capability list began on `main` ahead of this order, and so what each of its readers makes first: its shape step and each of its waits.
#[cfg(any(test, feature = "measure", kestrike_lab))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Began {
    /// With the walk that ends at the first PCI Express entry: the reset bit read behind it at the shape step, and Device Status polled behind it in a wait. The proof that resets a network function began so, and so did a port's open. That proof is built where the cases or the lab are, and the variant with it.
    #[cfg(any(test, kestrike_lab))]
    Walk,
    /// With the reading of the whole list: that reading at the shape step, and in a wait the reading, the wait at the judged place and the reading again. The proof of a quiet controller began so.
    Reading,
}

/// The answer of a proof's shape step, which each of the proof's waits holds its readings to, with how the proof began.
#[cfg(any(test, feature = "measure", kestrike_lab))]
#[derive(Debug, Clone, Copy)]
pub(crate) struct Judged {
    /// The place of the PCI Express capability.
    pub(crate) express: Express,
    /// The function-level-reset bit read there.
    pub(crate) flr: bool,
    pub(crate) began: Began,
}

/// A positioned read of `config` that failed: the offset it read at, and the error of the read. The error that carries it keeps the kind of the read's own, so a caller that asks the kind reads what it read before, and [`nothing_pending`] tells a read that timed out from a wait whose polls ran out.
#[derive(Debug)]
struct Unread {
    at: u64,
    source: io::Error,
}

impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { at, source } = self;
        write!(
            f,
            "the read of the configuration space at {at:#04x}: {source}"
        )
    }
}

impl std::error::Error for Unread {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// The function's `config` as this module reads it: every positioned read goes through [`read_exact_at`](Self::read_exact_at), so a case can run a closure of its own ahead of each of them. A product build holds the file and nothing else.
#[derive(Debug)]
struct Space {
    file: File,
    #[cfg(test)]
    reads: Reads,
}

impl Space {
    fn over(file: File) -> Self {
        Self {
            file,
            #[cfg(test)]
            reads: Reads::default(),
        }
    }

    /// Reads `bytes` at the offset `at` of `config`, behind the closure of a case that set one. A read that fails, by the file or by a case's closure, says which read it was and keeps its kind ([`Unread`]).
    fn read_exact_at(&self, bytes: &mut [u8], at: u64) -> io::Result<()> {
        let unread = |source: io::Error| io::Error::new(source.kind(), Unread { at, source });
        #[cfg(test)]
        self.reads.ahead(at).map_err(unread)?;
        self.file.read_exact_at(bytes, at).map_err(unread)
    }
}

/// What a case runs ahead of each positioned read of `config`, with the read's number, from 1, and its offset. The reading thread runs it ahead of the read, so a case rewrites the function's image at any boundary between two reads, holds the order and the count of a reader's reads, and fails a read by the error it returns, which the read then gives in the place of its own.
#[cfg(test)]
#[derive(Default)]
struct Reads {
    ahead: std::sync::Mutex<Option<Ahead>>,
    made: std::sync::atomic::AtomicU32,
}

/// The closure of [`Reads`].
#[cfg(test)]
type Ahead = Box<dyn FnMut(u32, u64) -> io::Result<()> + Send>;

#[cfg(test)]
impl std::fmt::Debug for Reads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reads")
    }
}

#[cfg(test)]
impl Reads {
    /// Runs the case's closure, where it set one, ahead of the read at `at`.
    fn ahead(&self, at: u64) -> io::Result<()> {
        let mut ahead = self.ahead.lock().unwrap_or_else(|e| e.into_inner());
        let Some(ahead) = ahead.as_mut() else {
            return Ok(());
        };
        let read = 1 + (self.made).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        ahead(read, at)
    }
}

#[cfg(test)]
impl Command {
    /// Makes each positioned read of `config` run `ahead` first, on the reading thread, with the read's number, counted from 1 again, and its offset. An error `ahead` returns is the read's.
    pub(crate) fn read_with(&self, ahead: impl FnMut(u32, u64) -> io::Result<()> + Send + 'static) {
        let reads = &self.config.reads;
        *reads.ahead.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(ahead));
        reads.made.store(0, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(test)]
impl Function {
    /// Makes each positioned read of `config` run `ahead` first, as [`Command::read_with`] does.
    pub(crate) fn read_with(&self, ahead: impl FnMut(u32, u64) -> io::Result<()> + Send + 'static) {
        self.command.read_with(ahead);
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
        Self::file_backed_over(Command::file_backed(dir)?, dir)
    }

    /// The file-backed function of `dir` over `command`, a command register that a case opened over the same `dir` and put its closures on, so that the reads of the open run behind them.
    ///
    /// # Errors
    ///
    /// The I/O error of reading `config` or opening `reset`.
    #[cfg(test)]
    pub(crate) fn file_backed_over(command: Command, dir: &Path) -> io::Result<Self> {
        let reset = OpenOptions::new().write(true).open(dir.join("reset"))?;
        Self::over(command, reset)
    }

    /// The function over its command register and its `reset`, reading from `config` whether it supports function-level reset ([`Command::reset_bit`]): the older reading of the bit first, then the reading of the whole capability list twice, all three with one place and one bit. A function that shows no bit so counts as no support, and a reset of it is refused: one that shows no PCI Express capability, one whose reading is malformed, as behind a status word or Device Capabilities that read all ones, or a capability whose registers would lie past the first 256 bytes, and one whose readings differ.
    fn over(command: Command, reset: File) -> io::Result<Self> {
        let flr = command.reset_bit()?.is_ok_and(|(_, flr)| flr);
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

    /// Whether the function's Transactions Pending reads set at this instant, for the line a case prints ahead of its port's stop, with nothing written and no pause. What this reader made ahead of the strict reading comes first and stands as it stood: the walk that ends at the first PCI Express entry ([`pci_express`]) and one read of Device Status there. Behind it one reading of the function's whole list ([`Command::shape`]) has to give that place, and Device Status is read there once more: the bit counts as set where either read shows it set. `None` where the walk reaches no capability, where the reading turns the function away or gives another place, or where a read of `config` fails. It is built for the cases alone and is the one reader of Device Status that does not go through [`Command::older`], whose wait would make up to a hundred reads of its one.
    #[cfg(test)]
    pub(crate) fn request_pending(&self) -> Option<bool> {
        let config = &self.command.config;
        let express = pci_express(config).ok()??;
        let status = read_u16(config, express + DEVICE_STATUS).ok()?;
        let (shown, _) = self.command.shape().ok()?.ok()?;
        let last = (shown == Express(express)).then(|| pending(config, express).ok())??;
        Some(status & TRANSACTIONS_PENDING != 0 || last)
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
            config: Space::over(config),
            polled: Cell::default(),
            #[cfg(test)]
            stall: Stall::default(),
            #[cfg(test)]
            pauses: Pauses::default(),
        }
    }

    /// Closes `config` and returns the close's own result, as [`closed`] reads it.
    ///
    /// # Errors
    ///
    /// As [`closed`].
    #[cfg(any(test, feature = "measure", kestrike_lab))]
    pub(crate) fn close(self) -> io::Result<()> {
        closed(self.config.file)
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

    /// Sets or clears bus-master enable, leaving the command register's other bits as they were. A clear that reads back then waits until the function has no request pending ([`no_request_pending_shown`](Self::no_request_pending_shown)). A set returns once it reads back.
    ///
    /// # Errors
    ///
    /// An I/O error, or `InvalidData` when the command register reads all zeroes, before the write or on the read-back, or does not read back exactly as written. A clear that wrote zero therefore proves nothing: its read-back is the all-zero read [`command`](Self::command) refuses. For a clear that read back, the error of [`no_request_pending_shown`](Self::no_request_pending_shown) as well; the register then stays cleared.
    pub(crate) fn set_bus_master(&self, on: bool) -> io::Result<()> {
        let command = self.command()?;
        let wanted = if on {
            command | BUS_MASTER
        } else {
            command & !BUS_MASTER
        };
        self.config
            .file
            .write_all_at(&wanted.to_le_bytes(), COMMAND)?;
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
            self.no_request_pending_shown()
        }
    }

    /// The older act of every reader of Device Status, as it stood ahead of the strict reading: the walk of the capability list that ends at the first PCI Express entry ([`pci_express`]) and, at once behind it, the wait on Device Status there ([`pending_awaited`](Self::pending_awaited)), whose first read stands at once and each further one [`PENDING_PAUSE`] behind the last, [`PENDING_READS`] reads at most. Its body stands as it stood, so that a reader that makes it first makes those reads at the moments at which they were made before. [`older`](Self::older) alone calls it, and every reader goes through that one caller: `Ok` here says only that a word read the bit clear at the place this walk gave, and no reader takes that for its answer.
    ///
    /// # Errors
    ///
    /// `TimedOut` where the bit read set at every read. `Unsupported` where the walk reaches no PCI Express capability, each case of which the doc of [`pci_express`] names, and, in words that name both places, where a proof handed in the place its shape step judged and the walk gave another. Otherwise the I/O error of a read, as of a `config` that ends ahead of the capability.
    pub(crate) fn no_request_pending(&self) -> io::Result<()> {
        let Some(express) = pci_express(&self.config)? else {
            return Err(io::ErrorKind::Unsupported.into());
        };
        self.pending_awaited(express)
    }

    /// The one caller of the older act ([`no_request_pending`](Self::no_request_pending)), and the place at which that act polled. The act takes no argument and gives no value, so the place passes through [`Polled`]: `judged`, where a proof hands in the place its shape step judged, goes in ahead of the act, and the place of the act's polls comes back behind it. A function that the older walk shows no capability of is refused in the words of [`UNSHOWN`], with the act's own kind.
    ///
    /// # Errors
    ///
    /// As [`no_request_pending`](Self::no_request_pending).
    fn older(&self, judged: Option<Express>) -> io::Result<u64> {
        let judged = judged.map(|Express(at)| at);
        self.polled.set(Polled { judged, at: None });
        let waited = self.no_request_pending();
        let Polled { at, .. } = self.polled.take();
        match waited {
            Ok(()) => at.ok_or_else(|| io::Error::other("the older wait kept no place")),
            Err(error)
                if error.kind() == io::ErrorKind::Unsupported && error.get_ref().is_none() =>
            {
                Err(io::Error::new(io::ErrorKind::Unsupported, UNSHOWN))
            }
            Err(error) => Err(error),
        }
    }

    /// Waits until the function is shown to have no request pending, as each reader that judged no shape asks it: a clear of bus mastering, a stop that only reads, and a reset's read-back. What stood at that place on `main` is made first, unchanged and at its own moment, and every read of this function stands behind it and can only refuse: the older act ([`older`](Self::older)) comes first; behind its `Ok` one reading of the function's whole list ([`shape`](Self::shape)) has to give the place at which that act polled; and behind the reading one more read of Device Status there has to show Transactions Pending clear.
    ///
    /// `Ok` says that each of these read as asked, each at the time of its read. A list that leads elsewhere and back between two of them is not seen: `docs/decisions/2027-01-02-1028-one-reading-of-a-function-s-capability-list.md` counts, for each reader, the moves of the list that a wrong `Ok` takes.
    ///
    /// # Errors
    ///
    /// `TimedOut`, bare, where the older wait's polls ran out over a bit that read set at each; nothing is read behind it. `Unsupported`, which says that nothing was shown and never that nothing is pending, in words that say what was read: where the older walk reaches no capability; where the reading turns the function away, each case of which the doc of [`shape`](Self::shape) names; and where the reading leads elsewhere than the wait polled, with both places. An error of kind `Other` in the words of [`PENDING_AGAIN`] where the last read shows the bit set. Otherwise the error of a read of `config` that failed, which keeps its kind and says which read it was ([`Unread`]).
    pub(crate) fn no_request_pending_shown(&self) -> io::Result<()> {
        let polled = self.older(None)?;
        let (shown, _) = self.shown()?;
        if shown != Express(polled) {
            let why = format!(
                "the capability list leads to a PCI Express capability at {shown}, where the wait read Device Status in the one at {polled:#04x}"
            );
            return Err(io::Error::new(io::ErrorKind::Unsupported, why));
        }
        self.last(polled)
    }

    /// The last read of a reader: Device Status of the capability at `express`, once, behind everything else the reader read.
    ///
    /// # Errors
    ///
    /// An error of kind `Other` in the words of [`PENDING_AGAIN`] where Transactions Pending reads set, and the error of the read where it fails.
    fn last(&self, express: u64) -> io::Result<()> {
        match pending(&self.config, express)? {
            true => Err(io::Error::other(PENDING_AGAIN)),
            false => Ok(()),
        }
    }

    /// [`shape`](Self::shape) as a reader of Device Status asks it: `Unsupported` where the reading turns the function away, in the words of [`UNSHOWN`] for a function that shows no PCI Express capability and in the reading's own for a malformed read.
    fn shown(&self) -> io::Result<(Express, bool)> {
        let unsupported = |unshown| {
            let why = match unshown {
                Unshown::Unlisted => UNSHOWN.to_owned(),
                Unshown::Malformed(why) => why,
            };
            io::Error::new(io::ErrorKind::Unsupported, why)
        };
        self.shape()?.map_err(unsupported)
    }

    /// A wait on Device Status of the PCI Express capability at `express`: its reads of the register there, its pauses between them and its `TimedOut`, as they stood. Ahead of its first read, with no read of `config`, it keeps the place for the caller of the older act and ends where a proof judged another ([`Polled`]). It reads nothing else of `config`, so which capability it waits on is its caller's to have read.
    fn pending_awaited(&self, express: u64) -> io::Result<()> {
        self.polled.set(self.polled.get().at(express)?);
        for read in 0..PENDING_READS {
            if read > 0 {
                self.pause();
            }
            if read_u16(&self.config, express + DEVICE_STATUS)? & TRANSACTIONS_PENDING == 0 {
                return Ok(());
            }
        }
        Err(io::ErrorKind::TimedOut.into())
    }

    /// One pause of the wait for Transactions Pending: [`PENDING_PAUSE`] of the calling thread, or, in a case that set one, its closure in the pause's place.
    fn pause(&self) {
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
            return;
        }
        std::thread::sleep(PENDING_PAUSE);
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

pub(crate) fn quiet_command(read: io::Result<u16>) -> Result<u16, String> {
    let command = match read {
        Ok(command) => command,
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            return Err("the command register reads all zeroes".to_owned());
        }
        Err(error) => return Err(format!("the command register: {error}")),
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
    Err(why.to_owned())
}

/// The words both proofs have for a wait for Transactions Pending that did not end `Ok`. Only a wait whose polls ran out is said to have left the bit set through it: that is the `TimedOut` the wait itself makes, which carries no read. A read of `config` that timed out is an error of the same kind that carries the read ([`Unread`]), and it is worded as every other refusal is, in its own words.
pub(crate) fn nothing_pending(read: io::Result<()>) -> Result<(), String> {
    read.map_err(|error| {
        let unread = (error.get_ref()).is_some_and(|carried| carried.is::<Unread>());
        match error.kind() {
            io::ErrorKind::TimedOut if !unread => {
                "Transactions Pending stayed set through its wait".to_owned()
            }
            _ => format!("Transactions Pending: {error}"),
        }
    })
}

/// Whether Transactions Pending reads set in Device Status of the PCI Express capability at `express`, by one read: the read that a reader makes last, behind everything else it read.
fn pending(config: &Space, express: u64) -> io::Result<bool> {
    Ok(read_u16(config, express + DEVICE_STATUS)? & TRANSACTIONS_PENDING != 0)
}

fn read_u16(config: &Space, at: u64) -> io::Result<u16> {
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

/// The older reading of the reset bit, as a port's open and the shape step of the proof that resets a network function made it ahead of the strict reading: the walk of [`pci_express`] to the first PCI Express entry and, at once behind it, the read of Device Capabilities there. It gives the place the walk led to and the function-level-reset bit read there, and `None` wherever the walk reaches no such capability. A reader of the reset bit that began so makes this first, at its own moment, and holds two readings of the whole list to it ([`Command::reset_bit`]).
fn flr_capable(config: &Space) -> io::Result<Option<(u64, bool)>> {
    let Some(express) = pci_express(config)? else {
        return Ok(None);
    };
    let mut caps = [0; 4];
    config.read_exact_at(&mut caps, express + DEVICE_CAPABILITIES)?;
    Ok(Some((express, u32::from_le_bytes(caps) & FLR != 0)))
}

/// Walks the capability list to the PCI Express capability and gives its offset in `config`: `None` wherever the walk reaches no such capability. It reaches none where the status word lists no capabilities, where the list ends, at a next pointer of zero, with no PCI Express capability, and where the list does not read to its end, at a pointer or an entry that reads all ones, as a failed read of the configuration space reaches its reader, at a pointer into the header, or behind 48 entries. It ends at the first entry with the id of PCI Express and reads nothing behind it. This is the walk of the older act ([`Command::no_request_pending`]) and of the older reading of the reset bit ([`flr_capable`]), which stand as they stood; no reader takes its answer alone.
fn pci_express(config: &Space) -> io::Result<Option<u64>> {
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

/// Follows `pointer` by one link of the capability list, with one read of `config` where the pointer names an entry and none where it does not. Both walks of the list take their links from here, the older walk ([`pci_express`]) and the reading of the whole list ([`Command::shape`]), so a pointer or an entry that is unread for one of them is unread for the other.
fn link(config: &Space, pointer: u8) -> io::Result<Link> {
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

/// The place of the PCI Express capability in a function's configuration space, as one reading of the function's whole capability list ([`Command::shape`]) judged it: the capability stood there in a list that read to its end, with its Device Capabilities and its Device Status whole below `0x100`, no other entry of the list beginning in the span that holds them, from the capability's offset plus 2 to plus `0x0b`, and no entry ahead of it reaching into it. The place that an older walk led to takes this type only where it is held against such a reading's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Express(u64);

/// The place as an offset in `config`, as the words of a refusal name it.
impl std::fmt::Display for Express {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#04x}", self.0)
    }
}

/// Why one reading of a function's capability list gave no PCI Express capability to read a register in. Each read the reading made succeeded.
enum Unshown {
    /// The function shows no such capability: its status word lists no capability, its list ends with none of that id, or its list does not read to its end.
    Unlisted,
    /// A malformed read, in words that say what was read.
    Malformed(String),
}

/// What a refusal says where the capability list leads to the capability at `read` and an earlier reading, a proof's shape step or the first reading of the reset bit, gave it at `judged`.
fn elsewhere(read: Express, judged: Express) -> String {
    format!(
        "the capability list leads to a PCI Express capability at {read}, where the function's shape read it at {judged}"
    )
}

/// What the reading `read` of a function's shape differs in from the answer `judged` of an earlier one, in the words of a refusal: the capability at another place, with both places, or another reset bit, with what the bit reads now. `None` where the two give one place and one bit.
fn differs(judged: (Express, bool), read: (Express, bool)) -> Option<String> {
    if read.0 != judged.0 {
        Some(elsewhere(read.0, judged.0))
    } else if read.1 != judged.1 {
        Some(reset_bit_reads(read.1).to_owned())
    } else {
        None
    }
}

/// Holds the reading `read` of a function's shape to the answer `judged` of an earlier one: the capability at the same place, with the same reset bit.
///
/// # Errors
///
/// `Unsupported` where the two differ, in the words of [`differs`].
#[cfg(any(test, feature = "measure", kestrike_lab))]
fn same(judged: (Express, bool), read: (Express, bool)) -> io::Result<()> {
    match differs(judged, read) {
        Some(why) => Err(io::Error::new(io::ErrorKind::Unsupported, why)),
        None => Ok(()),
    }
}

/// The strict reading of a function's capability list, and the reset bit as a port's open takes it. Every reader of the list holds what it read first to an answer from here: [`Function::over`], the waits for Transactions Pending, and both proofs at their shape steps.
impl Command {
    /// Whether the function advertises function-level reset, with the place of the PCI Express capability the bit was read in, by one strict reading of the function's whole capability list. An answer stands behind these reads alone, each of which succeeded: one sample of the status word that does not read all ones and has its capabilities bit set; the first pointer and then each entry's id and next pointer, to the list's end at a pointer that names offset zero; one entry with the id of PCI Express among them, and no second; that capability at an offset that leaves its two registers whole below `0x100`, Device Capabilities at its offset plus 4 to 7 and Device Status at plus `0x0a` to `0x0b`; no other entry of the list, ahead of the capability or behind it, beginning in the span from the capability's offset plus 2, behind its two header bytes, to plus `0x0b`; no entry ahead of the capability reaching any of its bytes, from its first on; no declared length of fewer than three bytes; and Device Capabilities that do not read all ones. The list is followed on that one sample: the status word is not read again. A word of all ones sets the capabilities bit and is refused all the same, since it is the value a read returns that did not reach the function, and Device Capabilities of all ones, which set bit 28, are refused so as well, ahead of the bit. The list does not read to its end, and the function then shows no capability, at a pointer that reads all ones, which is judged as it reads and ahead of any mask, at a pointer into the header, at an entry whose id reads all ones, and at a pointer to a place the reading has read already, which is asked ahead of the read of that place's header: each place is read once, so a list holds 48 entries at the most, one at each dword behind the header, and a 49th would stand at a place read already. A second entry with the id of PCI Express is refused, since nothing says which of the two is the function's. A capability at `0xf4`, whose Device Status lies at `0xfe` to `0xff`, is the last that is read. One at `0xf8` is refused since its Device Status would lie at `0x102`, and one at `0xfc` since its Device Capabilities would begin at `0x100`: both past the 256 bytes that a capability list spans, where a word or a dword is no field of the capability. An entry that begins inside the span would lie over the capability's own registers, so the list does not show them as the capability's. An entry ahead of the capability may reach none of the capability's bytes, from its first on: the capability's header and its pointer are what leads a reader to its registers, and an entry that owns them shows no capability there. How far an entry runs is known where the list declares its length or its id gives it. A vendor-specific capability and Advanced Features declare it in the byte behind their header, and a declared length of fewer than the three bytes that hold the id, the pointer and that length is refused as it reads. Power management is 8 bytes long and MSI-X 12; MSI is 10, and 4 more where its Message Control word shows 64-bit addresses and 10 more where it shows masking, which the reading reads behind the entry's header. An entry of any other id gives no length here, and how far it runs is not judged. An entry apart from the span is no reason to refuse, also where a link leads backwards to it. The reads show these values at these offsets, each at the time of its read: nothing here shows that a read reached the function, and a list that is rewritten while the reading walks it can lead it over an entry that the list no longer holds.
    ///
    /// The inner `Err` is a function that the reading turns away, with each read made having succeeded: [`Unshown::Unlisted`] where its capabilities bit reads clear, its list ends with no PCI Express capability, or its list does not read to its end; [`Unshown::Malformed`], in words that say what was read, where the status word reads all ones, the list holds a second PCI Express capability, with both places, the capability's Device Capabilities or its Device Status would not lie whole below `0x100`, with the capability's place, another entry of the list begins inside the span, with both places, an entry ahead of the capability reaches into it, with both places and the length, an entry declares a length of fewer than three bytes, with its place, or Device Capabilities read all ones, with the capability's place.
    ///
    /// # Errors
    ///
    /// The I/O error of a read of `config` that fails.
    fn shape(&self) -> io::Result<Result<(Express, bool), Unshown>> {
        /// The end of the configuration space that a capability list spans.
        const LISTED: u64 = 0x100;
        let malformed = |why: String| Ok(Err(Unshown::Malformed(why)));
        let status = read_u16(&self.config, STATUS)?;
        if status == u16::MAX {
            return malformed("the status word reads all ones".to_owned());
        }
        if status & CAPABILITIES_LISTED == 0 {
            return Ok(Err(Unshown::Unlisted));
        }
        let mut byte = [0; 1];
        (self.config).read_exact_at(&mut byte, CAPABILITIES)?;
        let mut pointer = byte[0];
        // The entries read so far, in the list's order, each by its offset and its length where the list declares one or the entry's id gives one, and the offset of the one among them that holds the id of PCI Express.
        let (mut entries, mut express) = (Vec::new(), None);
        loop {
            // A list that leads to a place it has read runs in a circle. The place a pointer names is asked ahead of the read of its header, so each place is read once and the 48 dwords past the header bound the list. A pointer of all ones names no place and is judged by `link`, to the same end.
            if entries.iter().any(|(read, _)| *read == pointer & !3) {
                return Ok(Err(Unshown::Unlisted));
            }
            let (at, id, next) = match link(&self.config, pointer)? {
                Link::End => break,
                Link::Unread => return Ok(Err(Unshown::Unlisted)),
                Link::Entry { at, id, next } => (at, id, next),
            };
            if id == PCI_EXPRESS {
                if let Some(first) = express {
                    return malformed(format!(
                        "the capability list holds a second PCI Express capability at {at:#04x}, beside the one at {first:#04x}"
                    ));
                }
                express = Some(at);
            }
            let length = match id {
                VENDOR_SPECIFIC | ADVANCED_FEATURES => {
                    (self.config).read_exact_at(&mut byte, u64::from(at) + DECLARED_LENGTH)?;
                    Some(Length::Declared(byte[0]))
                }
                MSI => {
                    let control = read_u16(&self.config, u64::from(at) + MSI_CONTROL)?;
                    let wide = if control & MSI_64_BIT != 0 { 4 } else { 0 };
                    let masked = if control & MSI_MASKING != 0 { 10 } else { 0 };
                    Some(Length::Laid(10 + wide + masked))
                }
                id if id == POWER_MANAGEMENT.0 => Some(Length::Laid(POWER_MANAGEMENT.1)),
                id if id == MSI_X.0 => Some(Length::Laid(MSI_X.1)),
                _ => None,
            };
            entries.push((at, length));
            pointer = next;
        }
        let Some(express) = express.map(u64::from) else {
            return Ok(Err(Unshown::Unlisted));
        };
        // The span in which no other entry may begin: from behind the capability's two header bytes to the end of Device Status. Device Status ends behind Device Capabilities, so the span's end bounds both registers.
        let span = express + 2..express + DEVICE_STATUS + 2;
        if span.end > LISTED {
            return malformed(format!(
                "the PCI Express capability at {express:#04x} does not hold Device Capabilities and Device Status whole below {LISTED:#x}"
            ));
        }
        for (other, length) in entries {
            let other = u64::from(other);
            if span.contains(&other) {
                return malformed(format!(
                    "another entry of the capability list begins at {other:#04x}, inside the registers of the PCI Express capability at {express:#04x}"
                ));
            }
            // An entry ahead of the capability may reach none of its bytes, from its first on: its header and its pointer are what leads a reader to its registers.
            let (bytes, how) = match length {
                None => continue,
                Some(Length::Declared(bytes)) if bytes < DECLARED_LEAST => {
                    return malformed(format!(
                        "the entry at {other:#04x} of the capability list declares a length of {bytes} bytes, fewer than the three that hold its id, its pointer and that length"
                    ));
                }
                Some(Length::Declared(bytes)) => {
                    (bytes, format!("declares a length of {bytes} bytes"))
                }
                Some(Length::Laid(bytes)) => (bytes, format!("is {bytes} bytes long by its id")),
            };
            if other < express && other + u64::from(bytes) > express {
                return malformed(format!(
                    "the entry at {other:#04x} of the capability list {how}, which reaches into the PCI Express capability at {express:#04x}"
                ));
            }
        }
        let mut caps = [0; 4];
        (self.config).read_exact_at(&mut caps, express + DEVICE_CAPABILITIES)?;
        let caps = u32::from_le_bytes(caps);
        if caps == u32::MAX {
            return malformed(format!(
                "Device Capabilities of the PCI Express capability at {express:#04x} read all ones"
            ));
        }
        Ok(Ok((Express(express), caps & FLR != 0)))
    }

    /// The reset bit as a port's open keeps it, and as the shape step of a proof that began with the walk judges it: the function-level-reset bit with the place of the PCI Express capability it was read in. The answer admits a reset, or an open of the function's device file, so it stands behind three readings that have to give one place and one bit. What the reader made on `main` comes first, at its own moment: the older reading of the bit ([`flr_capable`]). The reading of the whole list stands behind it twice ([`twice`](Self::twice)). A list that leaves the capability between the older walk and the read of its dword, and stays away, gives two places and no answer.
    ///
    /// The inner `Err` is [`Unshown::Unlisted`] where the older walk reaches no capability, and otherwise as [`twice`](Self::twice) gives it.
    ///
    /// # Errors
    ///
    /// The I/O error of a read of `config` that fails.
    fn reset_bit(&self) -> io::Result<Result<(Express, bool), Unshown>> {
        match flr_capable(&self.config)? {
            Some((express, flr)) => self.twice(Some((Express(express), flr))),
            None => Ok(Err(Unshown::Unlisted)),
        }
    }

    /// The reading of the whole list ([`shape`](Self::shape)), made twice, one behind the other: the two have to give one place and one bit, and the first has to give what `older` gave, an older reading of the bit, where the reader made one ahead of them.
    ///
    /// The inner `Err` is a function that a reading turns away, as [`shape`](Self::shape) gives it, and [`Unshown::Malformed`], in the words of [`differs`], where two of the readings differ.
    ///
    /// # Errors
    ///
    /// The I/O error of a read of `config` that fails.
    fn twice(
        &self,
        older: Option<(Express, bool)>,
    ) -> io::Result<Result<(Express, bool), Unshown>> {
        let first = match self.shape()? {
            Ok(first) => first,
            Err(unshown) => return Ok(Err(unshown)),
        };
        if let Some(why) = older.and_then(|older| differs(older, first)) {
            return Ok(Err(Unshown::Malformed(why)));
        }
        let second = match self.shape()? {
            Ok(second) => second,
            Err(unshown) => return Ok(Err(unshown)),
        };
        Ok(match differs(first, second) {
            Some(why) => Err(Unshown::Malformed(why)),
            None => Ok(first),
        })
    }
}

/// How long an entry of the capability list is, where the reading can tell: by the length the entry declares in the list, or by the layout its id gives.
enum Length {
    Declared(u8),
    Laid(u8),
}

/// The shape step and the waits as the two proofs ask them, each of which judges the function's shape at a step of its own and opens the function's device file behind it.
#[cfg(any(test, feature = "measure", kestrike_lab))]
impl Command {
    /// The answer of a proof's shape step: whether the function advertises function-level reset, with the place of the PCI Express capability the bit was read in. What the proof made on `main` comes first, at its own moment ([`Began`]): a proof that began with the walk makes the older reading of the bit and the reading of the whole list twice behind it ([`reset_bit`](Self::reset_bit)); a proof that began with the reading makes that reading, and the reading once more ([`twice`](Self::twice)). All of them have to give one place and one bit.
    ///
    /// # Errors
    ///
    /// The I/O error of a read of `config` that fails. `InvalidData` where each read made succeeded and the function shows no PCI Express capability, and so neither answer: its capabilities bit reads clear, its list ends with no such capability, or its list does not read to its end. An error of kind `Other` that says in its own words what was read, where each read made succeeded and a reading is malformed, each case of which the doc of [`shape`](Self::shape) names, or two of the readings differ, in the words of [`differs`].
    pub(crate) fn flr_shown(&self, began: Began) -> io::Result<(Express, bool)> {
        let shown = match began {
            #[cfg(any(test, kestrike_lab))]
            Began::Walk => self.reset_bit()?,
            Began::Reading => self.twice(None)?,
        };
        shown.map_err(|unshown| match unshown {
            Unshown::Unlisted => io::ErrorKind::InvalidData.into(),
            Unshown::Malformed(why) => io::Error::other(why),
        })
    }

    /// Waits until the function is shown to have no request pending, as each wait of a proof asks it, with `judged`, the answer of the proof's shape step. What stood at that place on `main` is made first, unchanged and at its own moment, and every read of this function stands behind it and can only refuse, in the proof's own order ([`Began`]). A proof that began with the walk makes the older act ([`older`](Self::older)), whose walk has to give the judged place ahead of its first poll; then the reading of the whole list, which has to give the judged answer, the wait at the judged place and the reading again ([`three`](Self::three)); then one read of Device Status more, which has to show Transactions Pending clear. A proof that began with the reading makes those three first, then the older act at the judged place, then the reading once more, then the last read.
    ///
    /// `Ok` says that each of these read as asked, each at the time of its read, as [`no_request_pending_shown`](Self::no_request_pending_shown) says it of its own.
    ///
    /// # Errors
    ///
    /// As [`no_request_pending_shown`](Self::no_request_pending_shown), with `TimedOut` for the wait at the judged place as for the older one, and `Unsupported`, in words that say what was read, where a reading does not give `judged`: the capability at another place, with both places, or another reset bit.
    pub(crate) fn no_request_pending_as(&self, judged: Judged) -> io::Result<()> {
        let Judged {
            express,
            flr,
            began,
        } = judged;
        match began {
            #[cfg(any(test, kestrike_lab))]
            Began::Walk => {
                self.older(Some(express))?;
                self.three((express, flr))?;
            }
            Began::Reading => {
                self.three((express, flr))?;
                self.older(Some(express))?;
                same((express, flr), self.shown()?)?;
            }
        }
        let Express(express) = express;
        self.last(express)
    }

    /// The three acts of a proof's wait as they stood ahead of this order: the reading of the whole list, which has to give `judged`, the answer of the proof's shape step; the wait on Device Status at the judged place; and the reading again, with the same answer asked.
    fn three(&self, judged: (Express, bool)) -> io::Result<()> {
        same(judged, self.shown()?)?;
        let (Express(express), _) = judged;
        self.pending_awaited(express)?;
        same(judged, self.shown()?)
    }
}
