//! The proof that a volume's controller is quiet while it cannot write memory, in its one order, and the certificate that alone lifts the mark of a killed owner's boot.
//!
//! A killed owner leaves the volume's NVMe controller enabled with its queues. On a host with no IOMMU that controller writes by physical address, so a start in the same boot could register memory the controller still writes. [`admitted`] walks the steps below against one function and returns `Ok` only behind all of them. Its caller holds the volume's owner lock and the lock of the controller's address, and has started no environment, reserved no hugepage for one and set no bus mastering.
//!
//! | Step | Read or write | Refused where |
//! |---|---|---|
//! | 1 | the function opened by its `config` alone | the open fails |
//! | 2 | the function's shape, by one reading of its whole capability list: no function-level reset, read in a PCI Express capability whose place [`Shown`] keeps | the bit reads set, a function that shows no PCI Express capability (it lists none, or its capability list does not read to its end), a status word of all ones, a second PCI Express capability in the list, a capability whose Device Capabilities or Device Status do not lie whole below `0x100`, another entry of the list that begins in the span of bytes that holds them, a failed read |
//! | 3 | the function's device file, opened through its group | a busy group, a refused request |
//! | 4 | the command register | all zeroes, all ones, memory decoding clear, bus mastering set, a failed read |
//! | 5 | the low word of the controller's capabilities, which holds its timeout, and its configuration and status | all ones, a failed read, a capabilities' low word with no queue size |
//! | 6 | where the enable bit reads set: ready awaited where it reads clear, the bit written clear, the status polled until ready reads clear | a timeout that leaves a wait no read, a wait passes its count of reads, an invalid or failed read, a failed write |
//! | 7 | the certificate: configuration and status by [`disable_proven`], then the command register, then the function's shape as step 2 read it, Transactions Pending read clear in that capability, a pause, the shape once more, and Transactions Pending read clear a last time | a mismatch, an invalid or failed read, a shape that step 2 would refuse or whose capability stands at another place, in either reading, Transactions Pending set through its wait or set again at the last read |
//! | 8 | every descriptor of the function closed | a close fails |
//! | 9 | the mark removed by the caller's `lift`, which takes the [`Certificate`] by value | the removal fails |
//!
//! - ORDER: no step runs ahead of the one above it, and a refused step runs none below it. A refusal of steps 1 to 8 therefore leaves the mark, since `lift` is the last step and the one place a [`Certificate`] goes. A refusal of step 9 is the removal's own failure, and what stands at the mark's name behind it is the removal's to answer.
//! - ONE-WRITE: the proof writes one register, once: the controller's configuration with its enable bit clear, at step 6, and only where that bit read set. It writes nothing to the function's configuration space, and nothing behind a refusal.
//! - READ-BACK: the certificate is a read-back in every branch. Where the controller already reads disabled, step 6 writes nothing and step 7 still reads. The kernel's own acts at the open of the device file, its clear of bus mastering and its try of a reset, are no act of the proof and prove nothing here: step 4 reads the command register behind them and step 7 reads it again. The kernel acts on the function again at step 8's closes, behind the certificate, and the proof reads nothing behind them: that bus mastering reads clear there is asserted on a host by the ignored case of `hardware_tests/quiet_route.rs`, which no lane runs.
//! - BOUNDED-WAITS: each of the two waits of step 6 is at most [`READS`] reads of the status, each behind a pause of [`INTERVAL`], and fewer where the controller's own timeout (the field of its capabilities, in units of 500 ms) is shorter. A wait that passes its count is refused, and so is a timeout that leaves a wait no read, ahead of the write. The count bounds the reads of one wait. It is a floor on the wait's time and no ceiling: the proof reads no clock, so a pause that wakes late and the time each read takes are not counted, and one proof can take both waits. No wait takes more than [`READS`] reads, also where the controller's own timeout is longer: a controller that needs longer than the count to drop ready is refused where the specification would let a host wait on. A controller that reads enable clear and ready set at step 5, a disable still in progress, is waited for by nothing and refused at step 7, at each start until ready reads clear. Each of these refuses a start and admits none.
//! - CERTIFICATE: a [`Certificate`] is made by step 7 alone. It has no public constructor, is neither `Clone` nor `Copy`, and the mark's removal takes it by value, so no word, option or environment value stands in for the proof.
//!
//! What the proof covers and what it leaves:
//!
//! - It covers the controller's writes from its certificate on and undoes none made before it. The stretch at the kill, from the release of the dead owner's memory to the close of its device file, is closed by an IOMMU alone.
//! - That a controller with live queues completes the disable and then sends nothing rests on the NVMe specification's text on the enable bit (NVM Express Base Specification, Controller Configuration, Enable): a controller whose enable bit is cleared stops processing commands and posting completions, and reports the end of that reset by clearing ready.
//! - That a write the controller sent ahead of the certificate's reads has reached memory when those reads return rests on the bus's ordering of a read's completion behind writes the same function sent earlier. No step reads it, and this tree does not check it.
//! - Of the controller's status the waits and the certificate read the ready bit alone. The fatal status bit is not read: a controller that reads disabled and not ready is certified whatever that bit reads.
//! - `Ok` of step 8's closes shows that this process gave up its descriptors of the function. A child process started meanwhile that holds a copy of one keeps the group busy, and the driver's attach then refuses.
//! - A function whose function-level-reset bit reads set is refused at step 2: nothing here is built for that shape. So is a function that shows no PCI Express capability, the one place of that bit: it has not shown the bit clear, and step 3's open, at which the kernel may attempt a reset of the function, is not made on it. Step 2 takes the bit for clear only behind one reading of the function's whole capability list, each read of which succeeded: one sample of the status word that does not read all ones and has its capabilities bit set, the list's pointers and ids from that sample on to the list's end, each place read once, one PCI Express capability among the entries and no second, that capability at an offset that leaves its Device Capabilities, at its offset plus 4 to 7, and its Device Status, the word at plus `0x0a` to `0x0b` in which step 7 reads Transactions Pending, whole below `0x100`, where the bytes a capability list spans end, no other entry of the list, ahead of the capability or behind it, beginning in the span from the capability's offset plus 2 to plus `0x0b`, and Device Capabilities with bit 28 clear. A value of all ones, which a read returns that did not reach the function, is refused as a value; a read that fails is refused as its error. Each refusal of the step says what it read: a status word of all ones, both places of two PCI Express capabilities, the place of a capability whose registers do not lie so, and both places where another entry begins inside the span; a function that lists no capability, or whose list does not read to its end, at a pointer or an id of all ones, at a pointer into the header or at a place the reading has read already, is refused as one that shows no PCI Express capability. The reads show these values at these offsets and nothing of where the bytes came from. The reading holds an entry against the span by the place at which it begins and takes no entry's length: a neighbour that begins ahead of the span and reaches over the registers by its declared length is not seen. [`Shown`] reads the shape so, and the controller's path alone reads through it: this proof and the route's hardware case.
//! - Step 7 keeps the condition it has had, Transactions Pending read clear, and holds the function's list on top of it. [`Shown`] keeps the place of the capability that step 2 judged. Behind the command register step 7 makes step 2's reading again, since the kernel's acts at step 3's open stand between the two steps, and asks for the same answer: the capability at that place, and the reset bit clear. It waits on Device Status there, and behind the read that shows Transactions Pending clear it pauses once more, for the wait's own pause, makes the reading a last time with the same answer asked, and reads Device Status there once more, which has to read clear again. A reading that step 2 would refuse, a capability at another place, a reset bit that reads set and Transactions Pending set at that last read each end the proof at the certificate, in words that say what was read, and the proof never goes on at another place than the one step 2 judged. Another link of the list that reads otherwise than at step 2, with the capability where it stood, is no reason to refuse. Asked with no capability judged, [`Shown`] gives an error and no pass. These are separate reads of a live function. One change of the list and its change back is caught at whatever instant of the step it comes: the word that read clear while the list led elsewhere is followed by a reading that finds the list elsewhere, or by a read of the function's own word behind a reading that found it back. Two such changes inside the step are not caught: a list that leads elsewhere at the wait's last read, back to the place through the second reading and elsewhere again at the last read passes on two words that it did not lead to. No read here can catch them, and [`Command::no_request_pending`], the one walk and wait that the network function's proof takes, catches neither them nor one such change: it reads the list at no instant behind its walk.
//! - The proof is built for a function with no IOMMU behind it. The device file's module refuses a group in an IOMMU's domain at step 3.

use std::cell::Cell;
use std::fmt;
use std::io;
use std::time::Duration;

use spdk_sys as sys;

use super::certify::disable_proven;
use crate::bind::{Host, Kernel};
use crate::native::{Command, DeviceFile, Express, Unopened, nothing_pending, quiet_command};

/// Controller Capabilities, whose low word holds the timeout field, at [`TIMEOUT_SHIFT`].
const CAPABILITIES: u64 = 0x00;
const TIMEOUT_SHIFT: u32 = 24;
/// The maximum queue entries field of the capabilities' low word: the entries of the controller's largest queue less one, which no controller reports as zero. A low word that reads zero there is no read of a controller's capabilities.
pub(super) const QUEUE_ENTRIES: u32 = 0xffff;
/// The unit of the timeout field.
const TIMEOUT_UNIT: Duration = Duration::from_millis(500);
/// Controller Configuration.
const CONFIGURATION: u64 = 0x14;
/// Controller Status.
const STATUS: u64 = 0x1c;

/// The most reads of the status one wait of step 6 takes.
const READS: u32 = 1_000;
/// The pause ahead of each read of a wait.
const INTERVAL: Duration = Duration::from_millis(10);

/// What a refusal says of a function whose reset bit reads set, at step 2 and at each reading of step 7.
const RESETTABLE: &str = "the function-level-reset bit reads set";
/// What a refusal says of a function that shows no PCI Express capability, at step 2 and at each reading of step 7.
const UNSHOWN: &str = "the function shows no PCI Express capability: it lists none, or its capability list does not read to its end";
/// What a refusal says, behind the words for Transactions Pending, where step 7's last read of Device Status shows the bit set.
const PENDING_AGAIN: &str = "set again at the last read, behind a wait that read it clear";

/// The steps of the proof, by their numbers in the module's table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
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

/// The function's configuration space, read alone: the proof writes nothing to it. A refusal of steps 2 to 7 drops the handle with no call of `close`.
pub(crate) trait Config {
    /// Whether the function advertises function-level reset, with `InvalidData` for a function that shows no PCI Express capability and so shows neither answer: one that lists none, and one whose capability list does not read to its end. A shape that is refused for another reason is an error of another kind that says in its own words what was read, and step 2's refusal gives those words.
    fn flr(&self) -> io::Result<bool>;
    /// The command register, with `InvalidData` for a register of all zeroes.
    fn command(&self) -> io::Result<u16>;
    fn no_request_pending(&self) -> io::Result<()>;
    /// Closes the descriptor and returns the close's own result.
    fn close(self) -> io::Result<()>;
}

/// The controller's registers. The one write is the configuration's. A refusal of steps 4 to 7 drops the handle with no call of `close`.
pub(crate) trait Registers {
    /// The low word of the controller's capabilities, which holds its timeout.
    fn capabilities(&self) -> io::Result<u32>;
    fn configuration(&self) -> io::Result<u32>;
    fn status(&self) -> io::Result<u32>;
    fn configure(&self, configuration: u32) -> io::Result<()>;
    /// Closes every descriptor and returns the first close that failed.
    fn close(self) -> io::Result<()>;
}

/// Walks the proof's nine steps against `controller` in the module's order and returns `Ok` only behind the last: `lift`, the mark's removal, called with the certificate once every descriptor of the function is closed. `pause` waits out one [`INTERVAL`] ahead of each read of a wait.
///
/// The caller holds the volume's owner lock and the lock of the controller's address through the call, and starts its environment only behind `Ok`. The lock of an address pins no function: the caller has established that the function at the address is the volume's controller. It passes as `lift` the removal of that volume's mark, and the removal is the caller's: this module shows only where a [`Certificate`] is made and that it reaches `lift` once. Between step 8 and step 9 the caller's two locks, and not the group, keep other users of this crate from the function; a program that takes neither lock is outside what the proof excludes.
///
/// # Errors
///
/// [`Refusal`] at the first step that does not pass. `lift` was not called, so the mark stands, unless the refusal is step 9's, where `lift` itself failed and answers for the mark. The proof's one write, the controller's disable, has been made where the refusal is the second wait of step 6 or a later step and the enable bit read set; no write follows a refusal.
pub(crate) fn admitted<C: Controller>(
    controller: &C,
    mut pause: impl FnMut(Duration),
    lift: impl FnOnce(Certificate) -> io::Result<()>,
) -> Result<(), Refusal> {
    let config = (controller.config()).map_err(|error| Refusal::at(Step::Function, error))?;
    match config.flr() {
        Ok(false) => {}
        Ok(true) => {
            return Err(Refusal::at(Step::Shape, RESETTABLE));
        }
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            return Err(Refusal::at(Step::Shape, UNSHOWN));
        }
        Err(error) => return Err(Refusal::at(Step::Shape, error)),
    }
    let registers =
        (controller.registers()).map_err(|error| Refusal::at(Step::DeviceFile, error))?;
    let certificate = certified(&config, &registers, &mut pause)?;
    let closes = [registers.close(), config.close()];
    (closes.into_iter().collect::<io::Result<()>>())
        .map_err(|error| Refusal::at(Step::Close, error))?;
    lift(certificate).map_err(|error| Refusal::at(Step::Mark, error))
}

/// Steps 4 to 7 over the open function: the command register, the controller's registers, the disable where the enable bit reads set, and the certificate.
fn certified(
    config: &impl Config,
    registers: &impl Registers,
    pause: &mut impl FnMut(Duration),
) -> Result<Certificate, Refusal> {
    let (enable, ready) = masks();
    quiet_command(config.command()).map_err(|why| Refusal::at(Step::Command, why))?;
    let read = |step, what, value: io::Result<u32>| match value {
        Ok(u32::MAX) => Err(Refusal::at(step, format!("the {what} reads all ones"))),
        Ok(value) => Ok(value),
        Err(error) => Err(Refusal::at(step, format!("the {what}: {error}"))),
    };
    let capabilities = read(
        Step::Registers,
        "capabilities' low word",
        registers.capabilities(),
    )?;
    if capabilities & QUEUE_ENTRIES == 0 {
        let why = "the capabilities' low word reads no queue size";
        return Err(Refusal::at(Step::Registers, why));
    }
    let configuration = read(Step::Registers, "configuration", registers.configuration())?;
    let status = read(Step::Registers, "status", registers.status())?;
    if configuration & enable != 0 {
        let reads = reads_within(capabilities);
        if reads == 0 {
            let why = "the controller's timeout leaves a wait no read of the status";
            return Err(Refusal::at(Step::Disable, why));
        }
        let mut awaited = |set: bool| {
            for _ in 0..reads {
                pause(INTERVAL);
                let status = read(Step::Disable, "status", registers.status())?;
                if (status & ready != 0) == set {
                    return Ok(());
                }
            }
            let stayed = if set { "clear" } else { "set" };
            let why = format!("ready stayed {stayed} through {reads} reads of the status");
            Err(Refusal::at(Step::Disable, why))
        };
        if status & ready == 0 {
            awaited(true)?;
        }
        (registers.configure(configuration & !enable))
            .map_err(|error| Refusal::at(Step::Disable, format!("the disable's write: {error}")))?;
        awaited(false)?;
    }
    let configuration = read(
        Step::Certificate,
        "configuration",
        registers.configuration(),
    )?;
    let status = read(Step::Certificate, "status", registers.status())?;
    if !disable_proven(configuration, status, enable, ready) {
        let why = format!(
            "configuration {configuration:#010x} and status {status:#010x} do not read disabled"
        );
        return Err(Refusal::at(Step::Certificate, why));
    }
    let command =
        quiet_command(config.command()).map_err(|why| Refusal::at(Step::Certificate, why))?;
    nothing_pending(config.no_request_pending())
        .map_err(|why| Refusal::at(Step::Certificate, why))?;
    Ok(Certificate {
        configuration,
        status,
        command,
    })
}

/// The reads one wait takes: [`READS`], or as many as fit the controller's own timeout where that is shorter.
fn reads_within(capabilities: u32) -> u32 {
    let field = (capabilities >> TIMEOUT_SHIFT) as u8;
    let timeout = TIMEOUT_UNIT * u32::from(field);
    let fit = timeout.as_millis() / INTERVAL.as_millis();
    READS.min(fit as u32)
}

/// The masks of the configuration's enable bit and the status's ready bit, from the native layout the driver reads them from.
fn masks() -> (u32, u32) {
    // SAFETY: the mask accessors read native constants.
    unsafe {
        (
            sys::spdk_sys_nvme_cc_en_mask(),
            sys::spdk_sys_nvme_csts_rdy_mask(),
        )
    }
}

/// The controller at `bdf` on `host`, by the kernel's own files: `config` as [`Command::open`] judges it, and the device file as [`DeviceFile::open`] takes it through the group.
pub(crate) struct OnHost<'a, K> {
    pub(crate) host: &'a Host,
    pub(crate) kernel: &'a K,
    pub(crate) bdf: &'a str,
}

/// The function's `config` on the controller's path, which this proof and the route's hardware case read: [`Command`], with the shape of step 2 read by [`Command::flr_shown`], one strict reading of the function's whole capability list. It answers only behind one sample of the status word that neither reads all ones nor lacks its capabilities bit, a list that reads to its end with one PCI Express capability in it, that capability's Device Capabilities and Device Status whole below `0x100`, and no other entry of the list beginning in the span of bytes that holds them. It keeps the place of the capability that reading judged and answers step 7 there: between two further readings of the shape, each of which has to lead to that place with the reset bit clear, it waits for Transactions Pending to read clear, and behind the second it reads the bit clear once more. `Command` itself answers [`Config::flr`] by [`Command::flr`], for the proof that resets a network function and asks the bit set.
pub(crate) struct Shown {
    command: Command,
    /// The capability that the last read of the shape judged: `None` until one has answered, and again behind one that was refused.
    express: Cell<Option<Express>>,
}

impl Shown {
    /// `command` with no shape read of it.
    fn over(command: Command) -> Self {
        let express = Cell::new(None);
        Self { command, express }
    }

    /// One more reading of the whole shape for step 7, which goes on only at the answer that step 2 had: the capability at the place `judged`, and the reset bit clear. A reading that step 2 would refuse is an error in the words of that refusal, a capability at another place in words that name both places, and a set bit in the words of step 2. A read that fails keeps its own words, under a kind that the words for the wait's own end do not take: a read of the shape that timed out is no bit that stayed set. Another link of the list that reads otherwise than before, with the capability where it stood, is no error.
    fn read_again(&self, judged: Express) -> io::Result<()> {
        let shown = self.command.flr_shown();
        let (express, flr) = shown.map_err(|error| match error.kind() {
            io::ErrorKind::InvalidData => io::Error::other(UNSHOWN),
            _ => io::Error::other(error),
        })?;
        if express != judged {
            let why = format!(
                "the capability list leads to a PCI Express capability at {express}, where the function's shape read it at {judged}"
            );
            return Err(io::Error::other(why));
        }
        match flr {
            true => Err(io::Error::other(RESETTABLE)),
            false => Ok(()),
        }
    }
}

impl<K: Kernel> Controller for OnHost<'_, K> {
    type Config = Shown;
    type Registers = DeviceFile;

    fn config(&self) -> io::Result<Shown> {
        Command::open(self.host, self.bdf).map(Shown::over)
    }

    fn registers(&self) -> Result<DeviceFile, Unopened> {
        DeviceFile::open(self.host, self.kernel, self.bdf)
    }
}

impl Config for Shown {
    fn flr(&self) -> io::Result<bool> {
        let shown = self.command.flr_shown();
        self.express
            .set(shown.as_ref().ok().map(|(express, _)| *express));
        shown.map(|(_, flr)| flr)
    }

    fn command(&self) -> io::Result<u16> {
        self.command.command()
    }

    /// Transactions Pending read clear in the capability that [`Config::flr`] judged, with the function's list held on top of it: a reading of the shape, the wait, one pause more of the wait's own length, a second reading of the shape, and one more read of Device Status at the judged place, which has to read clear again. Each reading has to lead to that capability with its reset bit clear. Asked with no capability judged it is an error and makes no read: nothing here finds a capability of its own, and it goes on at no other place than the judged one.
    fn no_request_pending(&self) -> io::Result<()> {
        let Some(judged) = self.express.get() else {
            let why = "the function's shape judged no PCI Express capability to read it in";
            return Err(io::Error::other(why));
        };
        self.read_again(judged)?;
        self.command.no_request_pending_in(judged)?;
        self.read_again(judged)?;
        let pending = self.command.request_pending_in(judged);
        match pending.map_err(io::Error::other)? {
            true => Err(io::Error::other(PENDING_AGAIN)),
            false => Ok(()),
        }
    }

    fn close(self) -> io::Result<()> {
        self.command.close()
    }
}

impl Config for Command {
    fn flr(&self) -> io::Result<bool> {
        Command::flr(self)
    }

    fn command(&self) -> io::Result<u16> {
        Command::command(self)
    }

    fn no_request_pending(&self) -> io::Result<()> {
        Command::no_request_pending(self)
    }

    fn close(self) -> io::Result<()> {
        Command::close(self)
    }
}

impl Registers for DeviceFile {
    fn capabilities(&self) -> io::Result<u32> {
        self.read_u32(CAPABILITIES)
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
pub(crate) mod tests;
