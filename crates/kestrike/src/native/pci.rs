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
    /// `TimedOut` where the bit read set at every read. `Unsupported` where the function shows no PCI Express capability, each case of which the doc of [`flr_capable`] names, so that its pending transactions cannot be read. Otherwise the I/O error of a read, as of a `config` that ends ahead of the capability.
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

pub(crate) fn nothing_pending(read: io::Result<()>) -> Result<(), String> {
    read.map_err(|error| match error.kind() {
        io::ErrorKind::TimedOut => "Transactions Pending stayed set through its wait".to_owned(),
        _ => format!("Transactions Pending: {error}"),
    })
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
    Ok(listed_express(config, |_| ())?.map(|(express, _)| express))
}

/// The walk of [`pci_express`] from the first capability pointer on, for a caller that has judged the status word: it reads nothing of that word. Beside the capability's offset it gives the next pointer of the capability's own entry, which it read with the id and does not follow, and it tells `passed` the offset of each entry it read ahead of that one.
fn listed_express(config: &File, mut passed: impl FnMut(u8)) -> io::Result<Option<(u64, u8)>> {
    let mut byte = [0; 1];
    config.read_exact_at(&mut byte, CAPABILITIES)?;
    let mut next = byte[0];
    // The 48 dwords past the header bound a well-formed list.
    for _ in 0..48 {
        let at = next & !3;
        // A next pointer of zero ends the list, and any other pointer below 0x40 points into the header.
        if next == u8::MAX || at < 0x40 {
            return Ok(None);
        }
        let mut entry = [0; 2];
        config.read_exact_at(&mut entry, u64::from(at))?;
        if entry[0] == u8::MAX {
            return Ok(None);
        }
        if entry[0] == PCI_EXPRESS {
            return Ok(Some((u64::from(at), entry[1])));
        }
        passed(at);
        next = entry[1];
    }
    Ok(None)
}

/// The place of a PCI Express capability as [`Command::flr_shown`] judged it. That read alone makes one, so its holder reads the capability where the shape was judged: at an offset that leaves Device Capabilities and Device Status whole below `0x100`, with no other entry of the list inside them.
#[cfg(any(test, feature = "measure", kestrike_lab))]
#[derive(Debug, Clone, Copy)]
pub(crate) struct Express(u64);

/// The shape of a function as the proof of a quiet controller reads it, which opens the function's device file only behind a function-level-reset bit that reads clear, and that proof's wait for Transactions Pending in the capability the shape was read in: reads of its own beside [`Command::flr`] and [`Command::no_request_pending`], so that every other reader of the walk makes the reads it makes.
#[cfg(any(test, feature = "measure", kestrike_lab))]
impl Command {
    /// Whether the function advertises function-level reset, with the place of the PCI Express capability the bit was read in: the answer of [`Command::flr`], held to one sample of the status word, to a bound on the capability's place and to a list that begins no other entry inside the capability's registers. `false` stands behind these reads alone, each of which succeeded: one sample of the status word that does not read all ones and has its capabilities bit set; the first pointer and each entry's id and next pointer, as [`pci_express`] walks them, up to the id of the PCI Express capability; that capability at an offset that leaves the two registers the proof reads of it, Device Capabilities and Device Status, whole below `0x100`; no entry that the walk read ahead of the capability, and none that the capability's own next pointer names, beginning in the bytes from behind the capability's two header bytes to the end of Device Status; and Device Capabilities with bit 28 clear. The list is followed on that one sample: the status word is not read again. A word of all ones sets the capabilities bit and is refused all the same, since it is the value a read returns that did not reach the function. A capability at `0xf4`, whose Device Status lies at `0xfe` to `0xff`, is the last that is read. One at `0xf8` is refused since its Device Status, the word in which [`Command::no_request_pending_in`] reads Transactions Pending for the proof's certificate, would lie at `0x102`, and one at `0xfc` since its Device Capabilities would begin at `0x100`: both past the 256 bytes that a capability list spans, where a word or a dword is no field of the capability. An entry that begins inside the two registers would lie over the dword the bit is read in or over Device Status, so the list does not show that register as the capability's own. The capability's next pointer is judged as the walk would follow it, with its low two bits clear, and is not followed. An entry apart from those bytes is no reason to refuse, also where the capability's next pointer leads backwards to it. The reads show these values at these offsets; nothing here shows that a read reached the function.
    ///
    /// # Errors
    ///
    /// The I/O error of a read of `config` that fails. `InvalidData` where each read made succeeded and the function shows no PCI Express capability, and so neither answer: its capabilities bit reads clear, or the list reaches no such capability, each case of which the doc of [`flr_capable`] names. An error of kind `Other` that says in its own words what was read, where each read made succeeded and the shape is refused for another reason: the status word reads all ones; the capability's Device Capabilities or its Device Status would not lie whole below `0x100`, with the capability's place; or another entry of the list begins inside those registers, with both places.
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
        let mut others = Vec::new();
        let walked = listed_express(&self.config, |at| others.push(at))?;
        let Some((express, next)) = walked else {
            return Err(unshown());
        };
        // Device Status ends behind Device Capabilities in the capability, so its end bounds both registers.
        let registers = express + 2..express + DEVICE_STATUS + 2;
        if registers.end > LISTED {
            let why = format!(
                "the PCI Express capability at {express:#04x} does not hold Device Capabilities and Device Status whole below {LISTED:#x}"
            );
            return Err(io::Error::other(why));
        }
        // The walk reads an entry at its pointer with the low two bits clear, so the capability's own pointer names an entry there.
        others.push(next & !3);
        let inside = |at: &u8| registers.contains(&u64::from(*at));
        if let Some(other) = others.into_iter().find(inside) {
            let why = format!(
                "another entry of the capability list begins at {other:#04x}, inside the registers of the PCI Express capability at {express:#04x}"
            );
            return Err(io::Error::other(why));
        }
        let mut caps = [0; 4];
        (self.config).read_exact_at(&mut caps, express + DEVICE_CAPABILITIES)?;
        Ok((Express(express), u32::from_le_bytes(caps) & FLR != 0))
    }

    /// Waits until the function has no request pending, as [`Command::no_request_pending`] does, on the capability `express` that [`Command::flr_shown`] judged, and walks no list for it: one read of the id at that place, and then the wait's reads of Device Status there alone. A reset of the function can stand between the shape's read and this one, so the id is read once more: a place that does not read as PCI Express holds no Device Status.
    ///
    /// # Errors
    ///
    /// `TimedOut` where the bit read set at every read of the wait, and the I/O error of a read that fails, as [`Command::no_request_pending`] gives them. An error of kind `Other` that names the place and the id read there, where that id is not PCI Express: the wait is not made.
    pub(crate) fn no_request_pending_in(&self, express: Express) -> io::Result<()> {
        let Express(express) = express;
        let mut id = [0; 1];
        (self.config).read_exact_at(&mut id, express)?;
        let [id] = id;
        if id != PCI_EXPRESS {
            let why = format!(
                "the id at {express:#04x} reads {id:#04x}, where the function's shape read a PCI Express capability"
            );
            return Err(io::Error::other(why));
        }
        self.pending_awaited(express)
    }
}
