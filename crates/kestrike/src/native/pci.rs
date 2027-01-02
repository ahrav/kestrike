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
/// The ids of the two capabilities that declare their own length in the list, the vendor-specific capability and Advanced Features, and the offset of the byte that declares it, behind the id and the next pointer.
const VENDOR_SPECIFIC: u8 = 0x09;
const ADVANCED_FEATURES: u8 = 0x13;
const DECLARED_LENGTH: u64 = 2;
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
    /// Whether the reading of the function's capability list at its open gave function-level reset. The open keeps this bit and no place of the capability: [`reset`](Self::reset) writes the kernel's `reset` file, which names no place, so nothing acts on an old one, and each later wait for Transactions Pending reads the list itself, ahead of its reads and behind them.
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

    /// The function over its command register and its `reset`, reading from `config` whether it supports function-level reset, by the one reading of its capability list ([`Command::shape`]). A function that the reading turns away counts as no support, so a reset of such a function is refused: one that shows no PCI Express capability, and one whose reading is malformed, as behind a status word or Device Capabilities that read all ones, or a capability whose registers would lie past the first 256 bytes.
    fn over(command: Command, reset: File) -> io::Result<Self> {
        let flr = command.shape()?.is_ok_and(|(_, flr)| flr);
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

    /// Whether the function's Transactions Pending reads set at this instant, for the line a case prints ahead of its port's stop: one read of Device Status between two readings of the capability list, as the stop's wait makes them ([`Command::between`]), with nothing written and no pause. `None` where either reading turns the function away, where the second gives another answer than the first, or where a read of `config` fails.
    #[cfg(test)]
    pub(crate) fn request_pending(&self) -> Option<bool> {
        let config = &self.command.config;
        let status = |express| read_u16(config, express + DEVICE_STATUS);
        let status = self.command.between(None, status).ok()?;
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

    /// Waits until the function has no request pending: reads Device Status of its PCI Express capability until Transactions Pending reads clear, the first read at once and each further one [`PENDING_PAUSE`] behind the last, [`PENDING_READS`] reads at most. The bound counts reads, so a read follows every pause: a thread the host held back reads the bit once more before it gives up. The capability is the one that a reading of the function's whole list ([`shape`](Self::shape)) gives ahead of the wait, and that reading is made again behind the wait and has to give the same answer ([`between`](Self::between)): `Ok` says that the list led to the word that read clear on both sides of the wait. A stop asks this behind the read that shows bus mastering off.
    ///
    /// # Errors
    ///
    /// `TimedOut` where the bit read set at every read. `Unsupported`, which says that nothing was shown and never that nothing is pending, in words that say what was read: where a reading turns the function away, each case of which the doc of [`shape`](Self::shape) names, a function that shows no PCI Express capability, a status word or Device Capabilities that read all ones and a capability whose registers would lie past the first 256 bytes among them; and where the reading behind the wait gives the capability at another place, or another reset bit, than the reading ahead of it. Otherwise the I/O error of a read, as of a `config` that ends ahead of the capability.
    pub(crate) fn no_request_pending(&self) -> io::Result<()> {
        self.between(None, |express| self.pending_awaited(express))
    }

    /// Reads a register of the PCI Express capability by `read`, at the place that one reading of the function's capability list gives ([`shape`](Self::shape)), and makes that reading again behind `read`: the order every reader of Device Status keeps, so that none takes a word for the capability's where the list did not lead to it on both sides of the read. `judged` is the answer of an earlier reading that the caller acted on, where it made one, and both readings then have to give that answer. A list that leads elsewhere and back between the two readings is seen by neither: no read of these registers shows it.
    ///
    /// # Errors
    ///
    /// `Unsupported`, in words that say what was read, where a reading turns the function away, where the first is not `judged`, and where the second is not the first: the capability at another place, or another reset bit. `read` is not called behind a first reading that ends so, and its value is dropped behind a second. Otherwise the error of `read`, or the I/O error of a read of `config`.
    fn between<T>(
        &self,
        judged: Option<(Express, bool)>,
        read: impl FnOnce(u64) -> io::Result<T>,
    ) -> io::Result<T> {
        let ahead = self.shown()?;
        if let Some(judged) = judged {
            same(judged, ahead)?;
        }
        let (Express(express), _) = ahead;
        let value = read(express)?;
        same(ahead, self.shown()?)?;
        Ok(value)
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

    /// The wait of [`no_request_pending`](Self::no_request_pending) on the PCI Express capability at `express`: its reads of Device Status there, its pauses between them and its `TimedOut`. It reads nothing else of `config`, so which capability it waits on is its caller's to have read, ahead of the wait and behind it.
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

/// What a pointer of the capability list leads to: the first capability pointer, or the next pointer of an entry.
enum Link {
    /// The list's end: the pointer names offset zero once its low two bits are clear.
    End,
    /// Neither an end nor an entry: the pointer reads all ones, as a failed read of the configuration space reaches its reader, or it points into the header, or the entry it names has an id that reads all ones.
    Unread,
    /// The entry at the offset `at`, with its id and its own next pointer.
    Entry { at: u8, id: u8, next: u8 },
}

/// Follows `pointer` by one link of the capability list, with one read of `config` where the pointer names an entry and none where it does not. The one reading of the list ([`Command::shape`]) takes each of its links from here, so every reader of the list holds a pointer or an entry unread where this does.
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

/// The place of the PCI Express capability in a function's configuration space, as one reading of the function's capability list ([`Command::shape`]) judged it. That reading alone makes one: the capability stood there in a list that read to its end, with its Device Capabilities and its Device Status whole below `0x100`, no other entry of the list beginning in the span that holds them, from the capability's offset plus 2 to plus `0x0b`, and no entry ahead of it declaring a length that runs into that span.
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

/// Holds the reading `read` of a function's shape to the answer `judged` of an earlier one: the capability at the same place, with the same reset bit.
///
/// # Errors
///
/// `Unsupported` where the two differ, in words that name both places, or that say what the bit reads now.
fn same(judged: (Express, bool), read: (Express, bool)) -> io::Result<()> {
    let why = if read.0 != judged.0 {
        let (express, judged) = (read.0, judged.0);
        format!(
            "the capability list leads to a PCI Express capability at {express}, where the function's shape read it at {judged}"
        )
    } else if read.1 != judged.1 {
        reset_bit_reads(read.1).to_owned()
    } else {
        return Ok(());
    };
    Err(io::Error::new(io::ErrorKind::Unsupported, why))
}

/// The one reading of a function's capability list. Every reader of the list takes its answer from here: [`Function::over`], the waits for Transactions Pending, and both proofs at their shape steps.
impl Command {
    /// Whether the function advertises function-level reset, with the place of the PCI Express capability the bit was read in, by one strict reading of the function's whole capability list. An answer stands behind these reads alone, each of which succeeded: one sample of the status word that does not read all ones and has its capabilities bit set; the first pointer and then each entry's id and next pointer, to the list's end at a pointer that names offset zero; one entry with the id of PCI Express among them, and no second; that capability at an offset that leaves its two registers whole below `0x100`, Device Capabilities at its offset plus 4 to 7 and Device Status at plus `0x0a` to `0x0b`; no other entry of the list, ahead of the capability or behind it, beginning in the span from the capability's offset plus 2, behind its two header bytes, to plus `0x0b`; no entry ahead of the capability declaring a length that runs into that span; and Device Capabilities that do not read all ones. The list is followed on that one sample: the status word is not read again. A word of all ones sets the capabilities bit and is refused all the same, since it is the value a read returns that did not reach the function, and Device Capabilities of all ones, which set bit 28, are refused so as well, ahead of the bit. The list does not read to its end, and the function then shows no capability, at a pointer that reads all ones, which is judged as it reads and ahead of any mask, at a pointer into the header, at an entry whose id reads all ones, and at a pointer to a place the reading has read already: each place is read once, so a list holds 48 entries at the most, one at each dword behind the header, and a 49th would stand at a place read already. A second entry with the id of PCI Express is refused, since nothing says which of the two is the function's. A capability at `0xf4`, whose Device Status lies at `0xfe` to `0xff`, is the last that is read. One at `0xf8` is refused since its Device Status would lie at `0x102`, and one at `0xfc` since its Device Capabilities would begin at `0x100`: both past the 256 bytes that a capability list spans, where a word or a dword is no field of the capability. An entry that begins inside the span would lie over the capability's own registers, so the list does not show them as the capability's. So would an entry ahead of the capability whose bytes run into the span, and the list shows how far an entry runs only where the entry declares its length: a vendor-specific capability and Advanced Features declare it in the byte behind their header, and such an entry is refused where the bytes it declares reach into the span. A declared length that ends ahead of the span reaches nothing, one of zero or one, shorter than the entry's own header, among them: such an entry is judged by where it begins alone. An entry of another id declares no length in the list, and how far it runs is not judged. An entry apart from the span is no reason to refuse, also where a link leads backwards to it. The reads show these values at these offsets, each at the time of its read: nothing here shows that a read reached the function, and a list that changes and changes back between two readings is seen by neither.
    ///
    /// The inner `Err` is a function that the reading turns away, with each read made having succeeded: [`Unshown::Unlisted`] where its capabilities bit reads clear, its list ends with no PCI Express capability, or its list does not read to its end; [`Unshown::Malformed`], in words that say what was read, where the status word reads all ones, the list holds a second PCI Express capability, with both places, the capability's Device Capabilities or its Device Status would not lie whole below `0x100`, with the capability's place, another entry of the list begins inside the span, with both places, an entry ahead of the capability declares a length that reaches into the span, with both places and the length, or Device Capabilities read all ones, with the capability's place.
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
        // The entries read so far, in the list's order, each by its offset and the length it declares where its id is one that declares one, and the offset of the one among them that holds the id of PCI Express.
        let (mut entries, mut express) = (Vec::new(), None);
        loop {
            let (at, id, next) = match link(&self.config, pointer)? {
                Link::End => break,
                Link::Unread => return Ok(Err(Unshown::Unlisted)),
                Link::Entry { at, id, next } => (at, id, next),
            };
            // A list that leads to a place it has read runs in a circle. Each place is read once, so the 48 dwords past the header bound the list.
            if entries.iter().any(|(read, _)| *read == at) {
                return Ok(Err(Unshown::Unlisted));
            }
            if id == PCI_EXPRESS {
                if let Some(first) = express {
                    return malformed(format!(
                        "the capability list holds a second PCI Express capability at {at:#04x}, beside the one at {first:#04x}"
                    ));
                }
                express = Some(at);
            }
            let declared = match id {
                VENDOR_SPECIFIC | ADVANCED_FEATURES => {
                    (self.config).read_exact_at(&mut byte, u64::from(at) + DECLARED_LENGTH)?;
                    Some(byte[0])
                }
                _ => None,
            };
            entries.push((at, declared));
            pointer = next;
        }
        let Some(express) = express.map(u64::from) else {
            return Ok(Err(Unshown::Unlisted));
        };
        // The span in which no other entry may begin, and into which no entry ahead of the capability may run: from behind the capability's two header bytes to the end of Device Status. Device Status ends behind Device Capabilities, so the span's end bounds both registers.
        let span = express + 2..express + DEVICE_STATUS + 2;
        if span.end > LISTED {
            return malformed(format!(
                "the PCI Express capability at {express:#04x} does not hold Device Capabilities and Device Status whole below {LISTED:#x}"
            ));
        }
        for (other, declared) in entries {
            let other = u64::from(other);
            if span.contains(&other) {
                return malformed(format!(
                    "another entry of the capability list begins at {other:#04x}, inside the registers of the PCI Express capability at {express:#04x}"
                ));
            }
            if let Some(length) = declared
                && other < span.start
                && other + u64::from(length) > span.start
            {
                return malformed(format!(
                    "the entry at {other:#04x} of the capability list declares a length of {length} bytes, which reaches into the registers of the PCI Express capability at {express:#04x}"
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
}

/// The reading and the wait as the two proofs ask them, each of which judges the function's shape at a step of its own and opens the function's device file behind it.
#[cfg(any(test, feature = "measure", kestrike_lab))]
impl Command {
    /// The answer of the one reading of the function's capability list ([`shape`](Self::shape)), for a proof's shape step: whether the function advertises function-level reset, with the place of the PCI Express capability the bit was read in.
    ///
    /// # Errors
    ///
    /// The I/O error of a read of `config` that fails. `InvalidData` where each read made succeeded and the function shows no PCI Express capability, and so neither answer: its capabilities bit reads clear, its list ends with no such capability, or its list does not read to its end. An error of kind `Other` that says in its own words what was read, where each read made succeeded and the reading is malformed: the status word reads all ones; the list holds a second PCI Express capability; the capability's Device Capabilities or its Device Status would not lie whole below `0x100`; another entry of the list begins inside the span of the capability's registers, or declares a length that reaches into it; or Device Capabilities read all ones.
    pub(crate) fn flr_shown(&self) -> io::Result<(Express, bool)> {
        self.shape()?.map_err(|unshown| match unshown {
            Unshown::Unlisted => io::ErrorKind::InvalidData.into(),
            Unshown::Malformed(why) => io::Error::other(why),
        })
    }

    /// The wait of [`no_request_pending`](Self::no_request_pending) for a caller that judged the function's shape earlier and acted on that answer, as each proof does at its shape step: the reading ahead of the wait and the one behind it both have to give `judged`, the capability at that place with that reset bit, so the wait goes on at no other place than the judged one.
    ///
    /// # Errors
    ///
    /// As [`no_request_pending`](Self::no_request_pending), with `Unsupported` as well where the reading ahead of the wait does not give `judged`.
    pub(crate) fn no_request_pending_as(&self, judged: (Express, bool)) -> io::Result<()> {
        self.between(Some(judged), |express| self.pending_awaited(express))
    }
}
