//! Before its volume exists, a [`Fencer`] implements the device half of the same-host restart ([`restart::Device`]),
//! of the named standby's takeover ([`takeover::Device`]) and of the fresh first acquisition ([`fresh::Device`]) over
//! any [`Disk`] that executes reservation commands. It connects through its caller's closure, builds a
//! [`CommandTable`] over the connected driver, and runs each command through that table to its terminal or its step
//! deadline.
//!
//! Invariants:
//!
//! - HOST-GATE: building a [`Fencer`] requires a [`HostGate`].
//! - RecordsBeforeDevice, CAS-BEFORE-DEVICE: for a reserving fencer the connect closure runs at the sequence's
//!   first device call:
//!   `Device::start` of the restart and the takeover, and the fresh path's host-ID step, which follows its
//!   acknowledged `E` bump. A single-reach sequence reads the fencer's built statement and, where it is fresh,
//!   runs its admission ahead of the connect, and can refuse there with the closure never called and no device
//!   I/O made. A sequence that refuses before that call issued no device command through its fencer; the
//!   takeover starts only after its acknowledged compare-and-swap. Where the caller's stage attached the controller
//!   ahead of the records, that withheld attach is the one device work ahead of the call (the WITHHELD invariant
//!   of `storage::device::spdk::withheld`): it resets and connects this host's own controller, with no host
//!   identifier, no reservation command and no read or write, so a sequence that refused ahead of its connect
//!   sent that controller no command through the fencer, and the controller may have been reset and connected
//!   ahead of the refusal.
//!   The connect closure of such a caller installs the authority on that attachment and makes no second attach.
//! - The connect closure carries the device work before the first reservation command (see [`Connected`]): the
//!   fencer builds its table over the driver the closure returned ready, and the host-ID step compares the supplied
//!   host ID with the host ID of the pair the closure returned. A closure that attached and then failed a readiness
//!   step hands its driver back, and `release` returns it. A closure that returned an attach error handed no
//!   driver back: `release` answers [`Release::Refused`], and a controller the closure kept is its caller's
//!   stop to settle. A closure whose call unwound handed nothing back and may have left a controller attached:
//!   the fencer holds no driver, `release` answers [`Release::Unconnected`], and [`Fencer::unreturned`] says
//!   that the call began and did not return, so the incarnation hands its caller's stop a custody that says the
//!   controller is unproven. The fencer's state takes a driver the closure returned ahead of every further call: a
//!   reading of the step clock that unwinds behind a returned driver leaves that driver in the fencer, and
//!   `release` returns it.
//! - The fencer builds the table only when the driver reports the validated limits the fencer was given.
//! - Each Register, Acquire and Preempt-and-Abort names the connected pair as its issuer; a command for another pair
//!   refuses before its submit.
//! - Two Report contracts. The takeover's `report` returns a Report's bytes once the driver's identity check passed.
//!   On the restart and fresh paths, `report` returns the bytes of every successful Report the identity check
//!   evaluates, using `CommandTable::refused_report` if the check refuses the Report. The sequence preserves the
//!   flip when its parser observes an own-host-ID alias or a second own record.
//! - NoWriteBeforeFB: for `look` reads and `medium` commands, `fenced_unit` passes the caller's `Fenced` value to
//!   `CommandTable::admit_medium` before submission, so the driver admits a medium command only after the fencing
//!   boundary. When `fenced.own() != *pair`, `fenced_unit` returns `Err(Failed(None))` before admission. When
//!   `unit != UNIT`, `medium` returns `Err(Failed(None))` before admission or submission.
//! - DEVICE-FAILURE-HOLD: a command that ends without success, or whose wait ends before a poll delivers its
//!   terminal, returns `Failed`, which each sequence turns into its refusal. A step that ends with its command
//!   outstanding closes the table's admission, so every later submit refuses, and detaches a Report with
//!   [`CommandTable::timeout_report`]; its late terminal ends custody and exposes status alone.
//! - DEADLINE-NAMED: [`Fencer::passed_deadline`] returns true once a step's wait ended because the clock passed
//!   the step's deadline. The table is closed from that step on, so the answer holds for the fencer's life.
//! - DEVICE-LOSS-HOLD: a step returns `Failed` with no status when its poll leaves a device loss in the table's
//!   record (`CommandTable::recorded_loss`), including a poll that delivered the command's successful terminal.
//! - REPORT-JUDGED: a successful Report whose identity check gave no judgement (`ReportError::Unchecked`) fails its
//!   step.
//! - NoPredecessorEffectAfterFB: [`Fencer::release`] returns the driver through `CommandTable::release_idle` only
//!   after the fencer's table has received every command's terminal. If a command remains outstanding,
//!   `Fencer::release` returns the `CommandTable` with admission closed so the caller can stop the driver, and every
//!   step refuses before its submit.
//!
//! The validated [`ReservationLimits`] set the deadline interval: `report_timeout` for Report and activation-unit reads
//! and writes; `preempt_timeout` for Register, Acquire, and Preempt-and-Abort. The interval starts at the first
//! [`ServingClock`] reading after the step's first poll. Before submitting, the fencer refuses the step if the clock
//! returns `None` or a reading below the fencer's previous reading.

use crate::bind::{NvmeBinding, identity_reach};
use crate::failover::admission::AdmissionError;
use crate::failover::evidence::Pair;
use crate::failover::fresh;
use crate::failover::identity::Exhid;
use crate::failover::records::Reach;
use crate::failover::restart::{self, Driver, Failed};
use crate::failover::single_reach::{self, SingleReachCheck, Start, Statement};
use crate::failover::takeover;
use crate::host::HostGate;
use crate::storage::SpdkAttachError;
use crate::storage::activation::{RECORD_LEN, UNIT};
pub use crate::storage::device::connect::Connected;
use crate::storage::device::connect::Unready;
use crate::storage::device::connect::{ConnectError, FreshAdmission, SingleConnected};
use crate::storage::device::{Mechanism, Supply, mechanism, serves_kind};
use crate::storage::{
    BufferArena, Classification, CommandTable, CommandToken, Crc32c, DeviceRange, Disk,
    EngineBudget, Fenced, IO_UNIT, LineagePreempt, Platform, PoolKind, ReportError,
    ReservationCommand, ReservationLimits, SelfPreempt, ServingClock, Session, Terminal, Unwritten,
    contain, first_look,
};

#[cfg(test)]
thread_local! {
    /// Whether the next [`Fencer::release`] of a fencer whose table is built submits one Report before it releases,
    /// so the table it returns still owns that command. The release takes the flag.
    pub(crate) static KEEPS_COMMAND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `table` with one Report submitted at `ordinal` when [`KEEPS_COMMAND`] is set. The flag clears once the table
/// admitted the Report, and a refused submit leaves it set.
#[cfg(test)]
fn kept<D: Disk>(mut table: CommandTable<'_, D>, ordinal: u64) -> CommandTable<'_, D> {
    if KEEPS_COMMAND.with(std::cell::Cell::get) {
        let report = ReservationCommand::Report { not_before: 0 };
        let admitted = table.submit_reservation(report, ordinal).is_ok();
        KEEPS_COMMAND.with(|keeps| keeps.set(!admitted));
    }
    table
}

/// The device half of one recovery sequence while the sequence's volume is unattached.
pub struct Fencer<'a, P: Platform, D: Disk, C> {
    arena: &'a BufferArena<P>,
    mode: Mode<'a>,
    /// The latest clock reading of any step.
    last: Option<u64>,
    /// The ordinal of the next reservation submission; each submission takes a higher one.
    ordinal: u64,
    state: State<'a, D, C>,
    /// The single-reach fencer's admission of the attach, which reads the mappings and the assignment and issues no
    /// device command.
    admit: Option<Admit<'a>>,
    built: Option<NvmeBinding>,
    admitted: Option<FreshAdmission>,
    /// `unconfirmed` preserves the host-ID failure distinction so `ready()` can return `Ok(())` in
    /// `Mode::Reserving` even in `State::Unready`.
    unconfirmed: bool,
    /// A step's wait ended because the clock passed the step's deadline (DEADLINE-NAMED).
    late: bool,
    /// `began` pairs the start's clock with its first reading ([`Fencer::dated`]).
    began: Option<(&'a dyn ServingClock, u64)>,
    waited: Option<u64>,
}

/// The attach's admission a single-reach fencer runs at `Device::admit`.
pub type Admit<'a> = Box<dyn FnMut(Reach) -> Result<FreshAdmission, SpdkAttachError> + 'a>;

pub enum Kept {
    Admission(FreshAdmission),
    Built(NvmeBinding),
}

/// The fencer's connector: the device work ahead of the first reservation command, with the obligations
/// [`Connected`] states. The fencer calls it at most once, when its sequence reaches its connect. In a
/// single-reach sequence the fencer's built statement and, in a fresh one, its admission come ahead of that
/// step, and a sequence that refuses there never calls it.
///
/// An implementation may unwind. What it built then drops in the frame that unwound, and a driver's drop is no
/// stop and proves no disable: a controller the implementation attached ahead of the unwind may still be
/// attached and enabled. The fencer holds no driver behind such a call and cannot tell what the call left, so
/// it releases [`Release::Unconnected`] and answers [`Fencer::unreturned`]; the incarnation then hands its
/// caller's stop the custody that says the controller's state is unproven, with the transport
/// (`incarnation::Held::Unwound`), and ends `Rerun::Unwound`, which does not park. An implementation that
/// must hold a controller it attached does so inside an unwind boundary of its own, as the SPDK connectors
/// hold their attach.
pub trait Connect<D> {
    const TAKES_ADMITTED: bool;

    fn connect(self, kept: Option<Kept>) -> Connected<D>;
}

impl<D, F: FnOnce() -> Connected<D>> Connect<D> for F {
    const TAKES_ADMITTED: bool = false;

    fn connect(self, _: Option<Kept>) -> Connected<D> {
        self()
    }
}

/// A single-reach connector: its closure takes the fencer's [`Kept`] and returns the [`SingleConnected`] of
/// `connect_single_fresh`, `connect_single_restart` or a withheld attachment's single-reach install. The [`Connect`] implementation for `Admitted` requires that
/// return type:
///
/// ```compile_fail,E0277
/// # use kestrike::host::fencer::{Admitted, Connect, Connected};
/// fn connector<D>(plain: impl FnOnce() -> Connected<D>) -> impl Connect<D> {
///     Admitted(move |_kept| plain())
/// }
/// ```
pub struct Admitted<F>(pub F);

impl<D, F: FnOnce(Kept) -> SingleConnected<D>> Connect<D> for Admitted<F> {
    const TAKES_ADMITTED: bool = true;

    fn connect(self, kept: Option<Kept>) -> Connected<D> {
        match kept {
            Some(kept) => (self.0)(kept).map(|(disk, pair, _)| (disk, pair)),
            None => Err(ConnectError::Attach(SpdkAttachError::Authority(
                AdmissionError::Binding,
            ))),
        }
    }
}

/// A reserving fencer times reservation commands on `clock` under `limits`. A single-reach fencer connects and
/// waits for ready.
#[derive(Clone, Copy)]
enum Mode<'a> {
    Reserving {
        clock: &'a dyn ServingClock,
        limits: ReservationLimits,
    },
    /// `reach` is the reach the mapped device entry the fencer was built from classifies as.
    SingleReach { reach: Reach },
}

enum State<'a, D: Disk, C> {
    /// Before the connect, holding the connect closure; `ready` refuses.
    Unconnected(Option<C>),
    /// The connect closure's call began and has not returned. [`Fencer::connect`] sets the state directly ahead
    /// of the call, and the arm that takes what the call returned replaces it, so a call that unwinds leaves
    /// it: the fencer then holds no driver, and what the closure attached is unproven
    /// ([`Fencer::unreturned`]).
    Connecting,
    /// The connect closure returned an attach error, which the fencer keeps for [`Fencer::refused_attach`]. Every
    /// later start answers with it again and runs no second connect: with its driver condition where
    /// [`Driver::of_attach`] names one, and with the error itself otherwise, which the reserving [`Fencer::start`]
    /// reads as `Ok`, so `ready` refuses.
    Refused(SpdkAttachError),
    /// The connect attached the driver and a readiness step failed; `release` returns the driver. Where that step
    /// was an install that refused with an attach error, the fencer keeps the error for
    /// [`Fencer::refused_attach`].
    Unready(D, Option<SpdkAttachError>),
    Connected {
        disk: D,
        pair: Pair,
    },
    Ready {
        table: CommandTable<'a, D>,
        pair: Pair,
    },
    /// A single-reach fencer's ready wait read the driver's single-reach statement for `pair`.
    Stated {
        disk: D,
        pair: Pair,
    },
}

/// The result of [`Fencer::release`]. Dropping it or an unreleased fencer runs the fields' destructors alone: an
/// outstanding table keeps owning its commands' buffers, a driver ends through its own drop, and a controller stops
/// only through the caller's stop.
#[must_use = "an outstanding table ends through a proven stop, and a driver passes to the volume or to its stop"]
#[derive(Debug)]
pub enum Release<'a, D: Disk> {
    /// The driver, after a sequence that succeeded or refused, with every command of the fencer's table ended
    /// (NoPredecessorEffectAfterFB). The sequence's result alone grants the attach, and the driver's controller still
    /// runs: the caller must stop the controller before exiting.
    Driver(D),
    /// The fencer's table, closed to admission, which still owns a pending or abandoned command; the caller ends it
    /// through a proven stop.
    Outstanding(CommandTable<'a, D>),
    /// The fencer holds no driver, and its connect closure returned no attach error: the closure was never
    /// called, or its call unwound and returned nothing. [`Fencer::unreturned`] tells the two apart ahead of the
    /// release. Where the closure was never called the fencer took no controller. Behind a call that unwound
    /// the closure may have left one attached, and the incarnation hands its caller's stop the custody that
    /// says so (`incarnation::Held::Unwound`).
    Unconnected,
    /// After a connect closure that returned an attach error, whose effects [`Connected`] states. The fencer
    /// holds no driver, and the connect closure retains custody of any controller that still requires cleanup:
    /// the incarnation hands its caller's stop the custody that says so (`incarnation::Held::Refused`), and that
    /// stop settles or proves the controller.
    Refused,
}

/// One command the fencer runs through its table.
#[derive(Clone, Copy)]
enum Step<'b> {
    Reservation(ReservationCommand),
    /// A write whose buffer begins with the activation record.
    Write(DeviceRange, &'b [u8; RECORD_LEN]),
    Read(DeviceRange),
}

/// What one command's terminal showed the fencer.
enum Ended {
    Done,
    /// A successful read and the bytes it returned.
    Read(Vec<u8>),
}

impl<'a, P: Platform, D: Disk, C: Connect<D>> Fencer<'a, P, D, C> {
    /// A fencer that runs `connect` at the sequence's first device call with the obligations [`Connected`] states,
    /// builds its table over `arena` for a driver that reports `limits`, the validated limits its sequence holds, and
    /// times each step on `clock`. The fencer only reads `clock`. A latched suspend makes `clock` return `None`. If a
    /// step's first read returns `None`, the fencer refuses the step. A waiting step can time out only if `clock`
    /// advances between reads.
    pub fn new(
        _gate: &HostGate,
        connect: C,
        limits: ReservationLimits,
        arena: &'a BufferArena<P>,
        clock: &'a dyn ServingClock,
    ) -> Self {
        Self {
            arena,
            mode: Mode::Reserving { clock, limits },
            last: None,
            ordinal: 0,
            state: State::Unconnected(Some(connect)),
            admit: None,
            built: None,
            admitted: None,
            unconfirmed: false,
            late: false,
            began: None,
            waited: None,
        }
    }

    /// The single-reach fencer runs `admit` at the fresh sequence's admission step, ahead of its bump, and `connect`
    /// at the sequence's start, behind its read of the built statement and, in a fresh sequence, behind that
    /// admission. Its start refuses a sequence whose record's reach differs from the reach
    /// of `mapped`, before running `connect`. Its ready wait requires the connected driver's single-reach statement
    /// for the connected pair.
    ///
    /// # Errors
    ///
    /// Before running `connect`, `single_reach` runs two checks in order. It returns
    /// `SingleReachCheck::Statement(Statement::Limits)` when `mechanism(mapped.kind, mapped.pci, Supply::Ownership)` is
    /// `Some(Mechanism::NvmeReservations)`. The ownership mechanism match's fallback arm returns
    /// `SingleReachCheck::Statement(Statement::Neither)`. Under single-reach ownership, it then returns
    /// `SingleReachCheck::Unsupplied` when `serves_kind(mapped.kind, mapped.pci)` is false for the build.
    ///
    /// A refused construction built no fencer, so the constructor still owns both closures and called neither.
    /// Ahead of its check's return it drops `connect` and then `admit`, each inside an unwind boundary of its own:
    /// a capture whose drop unwinds reaches neither the other closure nor the check. That cleanup is the
    /// constructor's alone. A fencer that was built keeps both closures, and its release is another frame's:
    /// the host's recovery drops them as LENT-DROPS of [`host`](crate::host) states, and [`Fencer::release`]
    /// contains nothing.
    pub fn single_reach(
        gate: &HostGate,
        mapped: &NvmeBinding,
        lent: (C, Admit<'a>),
        arena: &'a BufferArena<P>,
    ) -> Result<Self, SingleReachCheck> {
        let fencer = match Self::try_single_reach(gate, mapped, lent, arena) {
            Ok(fencer) => fencer,
            Err((check, connect, admit)) => {
                let _ = contain(move || drop(connect));
                let _ = contain(move || drop(admit));
                return Err(check);
            }
        };
        Ok(fencer)
    }

    /// As [`Fencer::single_reach`], except that a refusal returns `connect` and `admit` for the caller to drop.
    pub(super) fn try_single_reach(
        _gate: &HostGate,
        mapped: &NvmeBinding,
        (connect, admit): (C, Admit<'a>),
        arena: &'a BufferArena<P>,
    ) -> Result<Self, (SingleReachCheck, C, Admit<'a>)> {
        let refused = match mechanism(mapped.kind, mapped.pci, Supply::Ownership) {
            Some(Mechanism::SingleReach) if serves_kind(mapped.kind, mapped.pci) => None,
            Some(Mechanism::SingleReach) => Some(SingleReachCheck::Unsupplied),
            Some(Mechanism::NvmeReservations) => {
                Some(SingleReachCheck::Statement(Statement::Limits))
            }
            _ => Some(SingleReachCheck::Statement(Statement::Neither)),
        };
        if let Some(check) = refused {
            return Err((check, connect, admit));
        }
        let reach = identity_reach(mapped.kind, mapped.pci);
        Ok(Self {
            arena,
            mode: Mode::SingleReach { reach },
            last: None,
            ordinal: 0,
            state: State::Unconnected(Some(connect)),
            admit: Some(admit),
            built: Some(mapped.clone()),
            admitted: None,
            unconfirmed: false,
            late: false,
            began: None,
            waited: None,
        })
    }

    /// `began` is the reading of `steps` directly ahead of the fencer; a start whose clock gave none stays undated.
    pub(super) fn dated(mut self, steps: &'a dyn ServingClock, began: Option<u64>) -> Self {
        self.began = began.map(|began| (steps, began));
        self
    }

    pub(super) fn waited_us(&self) -> Option<u64> {
        self.waited
    }

    /// The arena the fencer's table is built over: the one whose memory the connected driver registered.
    pub(super) fn arena(&self) -> &'a BufferArena<P> {
        self.arena
    }

    pub(super) fn holds_device(&self) -> bool {
        match &self.state {
            State::Unconnected(_) | State::Connecting | State::Refused(_) => false,
            State::Unready(..)
            | State::Connected { .. }
            | State::Ready { .. }
            | State::Stated { .. } => true,
        }
    }

    /// The attach error the connect closure returned, or the one its install on an attached driver refused with
    /// ([`Unready::Install`]); `None` before the connect and after a connect that gave neither.
    /// A sequence whose check names the refusal keeps that check as its cause: the restart's and the takeover's
    /// `Check::Driver` for a driver condition, and the single-reach check that wraps the error. Every other step
    /// that refuses behind the failed connect names no cause of its own (`Check::Ready`; `Check::HostId`, which
    /// a reserving sequence reaches behind an install that could not confirm the host identifier; and the fresh
    /// path's `Check::HostId` for any attach error), and this error is that refusal's cause: a Host Identifier
    /// command that did not end in the driver's admin timeout reads
    /// `SpdkAttachError::HostIdUnconfirmed failure=Timeout` there. A connect that attached and then failed another readiness step keeps no reason: the refusal carries
    /// its sequence's `Check::Ready`, the fresh path's `Check::HostId`, or a single-reach sequence's
    /// `SingleReachCheck::Ready`, and nothing more.
    /// Returns true when a step's command passed its deadline (DEADLINE-NAMED). A refused submit, a terminal
    /// without success, a device loss and a clock without a reading each fail their step and leave it false.
    pub(super) fn passed_deadline(&self) -> bool {
        self.late
    }

    pub(super) fn refused_attach(&self) -> Option<&SpdkAttachError> {
        match &self.state {
            State::Refused(error) => Some(error),
            State::Unready(_, install) => install.as_ref(),
            _ => None,
        }
    }

    /// Whether the connect closure's call began and did not return: behind a sequence that ended, a call that
    /// unwound. The fencer holds no driver then and releases [`Release::Unconnected`], as it does where the
    /// closure was never called, so this answer alone tells the two apart, and a caller reads it ahead of
    /// [`Fencer::release`]. The closure may have attached a controller ahead of its unwind, whose stop nothing
    /// proved ([`Connect`]).
    ///
    /// A caller that contains the unwind of a start itself hands that fencer to no phase of the host's
    /// recovery: no entry of `recover` or of `stand_by` checks this answer. Where one is handed on all the
    /// same, the mark vetoes nothing. A later start finds no closure to call and connects nothing, so a
    /// sequence that reaches its ready step refuses there, and a fresh single-reach sequence can consume an
    /// attempt ahead of that refusal, where its admission and its bump succeed.
    pub fn unreturned(&self) -> bool {
        matches!(self.state, State::Connecting)
    }

    /// Hands out the connect closure where it was never called, and `None` behind a connect that ran. The closure
    /// is the caller's value, whose drop may unwind: the host's recovery takes it ahead of [`Fencer::release`] and
    /// drops it inside an unwind boundary of its own. A fencer whose closure was handed out releases as
    /// unconnected, as one whose closure it drops itself.
    pub(super) fn uncalled(&mut self) -> Option<C> {
        match &mut self.state {
            State::Unconnected(connect) => connect.take(),
            _ => None,
        }
    }

    /// The host's recovery takes the admission closure before [`Fencer::release`] and drops it in its own unwind
    /// boundary because dropping a caller-supplied closure may unwind.
    pub(super) fn admission(&mut self) -> Option<Admit<'a>> {
        self.admit.take()
    }

    /// Ends the fencer after its sequence succeeded or refused, before a volume attaches over the driver. Only a
    /// successful sequence permits volume attachment.
    pub fn release(self) -> Release<'a, D> {
        match self.state {
            State::Unconnected(_) | State::Connecting => Release::Unconnected,
            State::Refused(_) => Release::Refused,
            State::Unready(disk, _)
            | State::Connected { disk, .. }
            | State::Stated { disk, .. } => Release::Driver(disk),
            State::Ready { table, .. } => {
                #[cfg(test)]
                let table = kept(table, self.ordinal);
                match table.release_idle() {
                    Ok(disk) => Release::Driver(disk),
                    Err(mut table) => {
                        table.close();
                        Release::Outstanding(table)
                    }
                }
            }
        }
    }

    /// Runs the connect closure on the first call. A driver condition refuses this start and every later one; any
    /// other attach error leaves the fencer with no driver and the error kept ([`Fencer::refused_attach`]), and a
    /// failed readiness step keeps the attached driver.
    fn start(&mut self) -> Result<(), Driver> {
        match self.connect() {
            Err(Start::Driver(driver)) => Err(driver),
            Ok(()) | Err(Start::Attach(_)) => Ok(()),
        }
    }

    /// When [`Driver::of_attach`] returns `None` for the attach error, `connect` returns [`Start::Attach`] and
    /// [`Fencer::start`] returns `Ok(())`. A fencer whose connect returned an attach error answers each later call
    /// with that error's start again ([`refused`]), so a single-reach sequence that starts it again refuses on the
    /// attach and not on the ready step behind it. A fencer whose connect closure's call unwound has no closure
    /// left to call, and a later call returns `Ok` with nothing connected, as for a closure that was handed out.
    fn connect(&mut self) -> Result<(), Start> {
        let connect = match &mut self.state {
            State::Refused(error) => return Err(refused(error)),
            State::Unconnected(connect) => connect.take(),
            State::Connecting
            | State::Unready(..)
            | State::Connected { .. }
            | State::Ready { .. }
            | State::Stated { .. } => None,
        };
        let Some(connect) = connect else {
            return Ok(());
        };
        let admitted = self.admitted.take().map(Kept::Admission);
        let kept = admitted.or_else(|| self.built.clone().map(Kept::Built));
        // The mark stands from here until an arm below stores what the call returned: where the call unwinds,
        // the closure may have attached a controller that this fencer never held, and `unreturned` says so.
        self.state = State::Connecting;
        match connect.connect(kept) {
            Ok((disk, pair)) => {
                // The state takes the driver ahead of the reading: a step clock that unwinds leaves the driver
                // here, and the release returns it for the caller's stop.
                self.state = State::Connected { disk, pair };
                self.waited =
                    (self.began).and_then(|(steps, began)| steps.now_us()?.checked_sub(began));
            }
            Err(ConnectError::Controller(disk)) => self.state = State::Unready(*disk, None),
            Err(ConnectError::Unready(disk, unready)) => {
                self.unconfirmed = matches!(
                    unready,
                    Unready::Install(
                        SpdkAttachError::HostIdUnconfirmed(_) | SpdkAttachError::HostIdMismatch
                    )
                );
                let install = match unready {
                    Unready::Install(error) => Some(error),
                    Unready::Map(_) | Unready::Verify(_) | Unready::Reservations(_) => None,
                };
                self.state = State::Unready(*disk, install);
            }
            Err(ConnectError::Attach(error)) => {
                let start = refused(&error);
                self.state = State::Refused(error);
                return Err(start);
            }
        }
        Ok(())
    }

    /// Builds the table over the connected driver with one slot beyond the driver's reservation share, the least
    /// depth [`CommandTable::new`] admits. A refusal keeps the driver connected, so `release` returns it.
    fn ready(&mut self) -> Result<(), Failed> {
        if self.unconfirmed && matches!(self.mode, Mode::Reserving { .. }) {
            return Ok(());
        }
        let State::Connected { disk, .. } = &self.state else {
            return Err(Failed(None));
        };
        let Mode::Reserving { limits, .. } = self.mode else {
            return Err(Failed(None));
        };
        if !limits.reported_by(disk.reservation_limits()) {
            return Err(Failed(None));
        }
        let depth = limits
            .commands()
            .checked_add(1)
            .and_then(|depth| u16::try_from(depth).ok())
            .ok_or(Failed(None))?;
        // The budget covers exactly the metadata charge of this one table.
        let mut budget = EngineBudget::new(
            CommandTable::<D>::metadata_bytes(depth)
                .saturating_add(CommandTable::<D>::reservation_metadata_bytes(disk)),
        );
        // Everything the table's build reads of the driver, takes of the arena and allocates runs here, through
        // a borrow, while the state still holds the driver: where a call of the driver unwinds, the state is as
        // it was, the release returns the driver and the caller's stop still runs. The driver then leaves the
        // state for the table's assembly alone, which calls nothing: once the driver has left the state, no
        // call can unwind before the table holds it, so the caller's stop runs for every controller the fencer
        // acquired. An unwind of the build leaves this step's own budget, which drops with the step's frame,
        // and returns to the arena the reservation buffers the build had taken.
        let Ok(planned) = CommandTable::<D>::planned(disk, self.arena, depth, &mut budget) else {
            return Err(Failed(None));
        };
        let State::Connected { disk, pair } =
            std::mem::replace(&mut self.state, State::Unconnected(None))
        else {
            unreachable!("the state was connected above")
        };
        let table = CommandTable::assembled(disk, planned);
        self.state = State::Ready { table, pair };
        Ok(())
    }

    /// Confirms that the controller connected with `exhid`, the host ID of the local record's pair.
    fn set_host_id(&self, exhid: Exhid) -> Result<(), Failed> {
        match &self.state {
            State::Ready { pair, .. } if pair.exhid == exhid => Ok(()),
            _ => Err(Failed(None)),
        }
    }

    /// Command admission requires `issuer` to match the connected pair.
    fn issued_by(&self, issuer: Pair) -> Result<(), Failed> {
        match &self.state {
            State::Ready { pair, .. } if *pair == issuer => Ok(()),
            _ => Err(Failed(None)),
        }
    }

    /// The fencer treats `None` or a reading below its previous reading as a clock fault.
    fn read_clock(&mut self) -> Option<u64> {
        let Mode::Reserving { clock, .. } = self.mode else {
            return None;
        };
        let now = clock.now_us()?;
        if self.last.is_some_and(|last| now < last) {
            return None;
        }
        self.last = Some(now);
        Some(now)
    }

    /// Submits `step`, polls the table until its terminal or its deadline, and returns the command's token with what
    /// a successful terminal showed. A reservation terminal succeeds only on a status that classifies as success for
    /// the command's transfer length. A table that still owns a command refuses the step before its submit.
    fn run(&mut self, step: Step<'_>) -> Result<(CommandToken, Ended), Failed> {
        let State::Ready { table, .. } = &self.state else {
            return Err(Failed(None));
        };
        let report = table.report();
        if report.pending + report.abandoned > 0 {
            return Err(Failed(None));
        }
        let Mode::Reserving { limits, .. } = self.mode else {
            return Err(Failed(None));
        };
        let (deadline, requested) = match step {
            Step::Reservation(command) if command.is_report() => {
                (limits.report_timeout(), command.len(limits))
            }
            Step::Reservation(command) => (limits.preempt_timeout(), command.len(limits)),
            Step::Write(..) | Step::Read(_) => (limits.report_timeout(), 0),
        };
        self.read_clock().ok_or(Failed(None))?;
        let ordinal = self.ordinal;
        let arena = self.arena;
        let State::Ready { table, .. } = &mut self.state else {
            unreachable!("the state was ready above")
        };
        let token = match step {
            Step::Reservation(command) => {
                self.ordinal += 1;
                table.submit_reservation(command, ordinal).ok()
            }
            Step::Write(range, bytes) => {
                arena
                    .acquire(PoolKind::ReceiveWrite)
                    .ok()
                    .and_then(|mut buffer| {
                        buffer.bytes_mut()[..RECORD_LEN].copy_from_slice(bytes);
                        table.submit_write(buffer, range).ok()
                    })
            }
            Step::Read(range) => arena
                .acquire(PoolKind::ReadResponse)
                .ok()
                .and_then(|buffer| table.submit_read(buffer, range).ok()),
        }
        .ok_or(Failed(None))?;
        let mut out = Vec::with_capacity(usize::from(table.report().depth));
        let mut heard = None;
        let mut late = false;
        loop {
            let State::Ready { table, .. } = &mut self.state else {
                unreachable!("the state stays ready while a step waits")
            };
            table.poll(&mut out);
            // DEVICE-LOSS-HOLD: A recorded device loss takes precedence over a terminal result delivered by the poll.
            if table.recorded_loss() {
                table.timeout_report(token);
                table.close();
                return Err(Failed(None));
            }
            if let Some(terminal) = out.drain(..).find(|terminal| terminal.token() == token) {
                let ended = match terminal {
                    // REPORT-JUDGED: `Unchecked` means the driver's identity check gave no judgement of this Report.
                    Terminal::Reservation {
                        report_error: Some(ReportError::Unchecked),
                        ..
                    } => Err(Failed(None)),
                    Terminal::Reservation {
                        status: Some(status),
                        ..
                    } if status.classify(requested) == Classification::Success => Ok(Ended::Done),
                    Terminal::Written { .. } => Ok(Ended::Done),
                    Terminal::Read { done, .. } => Ok(Ended::Read(done.bytes().to_vec())),
                    Terminal::Reservation { status, .. } => Err(Failed(status)),
                    Terminal::Failed { status, .. } => Err(Failed(Some(status))),
                    Terminal::Quiesced { .. } | Terminal::Abandoned { .. } => Err(Failed(None)),
                };
                return ended.map(|ended| (token, ended));
            }
            if !late && let Some(now) = self.read_clock() {
                late = now - *heard.get_or_insert(now) > deadline;
                continue;
            }
            self.late |= late;
            let State::Ready { table, .. } = &mut self.state else {
                unreachable!("the state stays ready while a step waits")
            };
            table.timeout_report(token);
            table.close();
            return Err(Failed(None));
        }
    }

    /// Runs one reservation command other than a Report, issued by `issuer`, to its successful terminal.
    fn reservation(&mut self, issuer: Pair, command: ReservationCommand) -> Result<(), Failed> {
        self.issued_by(issuer)?;
        self.run(Step::Reservation(command)).map(drop)
    }

    /// Takes a Report and returns its bytes when its identity check passed, and with `refused` also when it refused.
    fn report(&mut self, refused: bool) -> Result<Vec<u8>, Failed> {
        let (token, _) = self.run(Step::Reservation(ReservationCommand::Report {
            not_before: 0,
        }))?;
        let State::Ready { table, .. } = &self.state else {
            unreachable!("a command that completed ran on the fencer's table")
        };
        table
            .reservation_report(token)
            .or_else(|| refused.then(|| table.refused_report(token)).flatten())
            .map(<[u8]>::to_vec)
            .ok_or(Failed(None))
    }

    fn medium(
        &mut self,
        fenced: &Fenced,
        unit: u64,
        bytes: Option<&[u8; RECORD_LEN]>,
    ) -> Result<Ended, Failed> {
        if unit != UNIT {
            return Err(Failed(None));
        }
        self.fenced_unit(fenced, unit, bytes)
    }

    fn fenced_unit(
        &mut self,
        fenced: &Fenced,
        unit: u64,
        bytes: Option<&[u8; RECORD_LEN]>,
    ) -> Result<Ended, Failed> {
        let State::Ready { table, pair } = &mut self.state else {
            return Err(Failed(None));
        };
        if fenced.own() != *pair {
            return Err(Failed(None));
        }
        table.admit_medium(fenced);
        let range = unit
            .checked_mul(IO_UNIT as u64)
            .and_then(|start| DeviceRange::new(start, IO_UNIT as u32).ok())
            .ok_or(Failed(None))?;
        let step = match bytes {
            Some(bytes) => Step::Write(range, bytes),
            None => Step::Read(range),
        };
        self.run(step).map(|(_, ended)| ended)
    }

    /// `look` submits one single-unit read command under `fenced` for each guard read.
    fn look(
        &mut self,
        fenced: &Fenced,
        units: u64,
        session: &Session,
    ) -> Result<Option<Unwritten>, Failed> {
        let State::Ready { table, .. } = &self.state else {
            return Err(Failed(None));
        };
        let facts = table.attach_facts().cloned();
        let facts = (facts.as_ref(), units);
        first_look(Crc32c::detect(), facts, session, |unit| {
            match self.fenced_unit(fenced, unit, None)? {
                Ended::Read(bytes) => Ok(bytes),
                Ended::Done => Err(Failed(None)),
            }
        })
    }
}

impl<P: Platform, D: Disk, C: Connect<D>> restart::Device for Fencer<'_, P, D, C> {
    fn start(&mut self) -> Result<(), Driver> {
        Fencer::start(self)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        Fencer::ready(self)
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        Fencer::set_host_id(self, exhid)
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        Fencer::report(self, true)
    }

    fn preempt(&mut self, preempt: SelfPreempt) -> Result<(), Failed> {
        self.reservation(preempt.pair(), ReservationCommand::PreemptAndAbort(preempt))
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.reservation(own, ReservationCommand::Register { new: own.key })
    }

    fn preempt_lineage(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        self.reservation(preempt.pair(), ReservationCommand::PreemptLineage(preempt))
    }
}

impl<P: Platform, D: Disk, C: Connect<D>> takeover::Device for Fencer<'_, P, D, C> {
    fn start(&mut self) -> Result<(), Driver> {
        Fencer::start(self)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        Fencer::ready(self)
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        Fencer::set_host_id(self, exhid)
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        Fencer::report(self, false)
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.reservation(own, ReservationCommand::Register { new: own.key })
    }

    fn preempt(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        self.reservation(preempt.pair(), ReservationCommand::PreemptLineage(preempt))
    }
}

impl<P: Platform, D: Disk, C: Connect<D>> fresh::Device for Fencer<'_, P, D, C> {
    /// The fresh path's first device call: the connect, the table and the host-ID check.
    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.start().map_err(|_| Failed(None))?;
        self.ready()?;
        Fencer::set_host_id(self, exhid)
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.reservation(own, ReservationCommand::Register { new: own.key })
    }

    fn acquire(&mut self, own: Pair) -> Result<(), Failed> {
        self.reservation(own, ReservationCommand::Acquire { current: own.key })
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        Fencer::report(self, true)
    }

    fn look(
        &mut self,
        fenced: &Fenced,
        units: u64,
        session: &Session,
    ) -> Result<Option<Unwritten>, Failed> {
        Fencer::look(self, fenced, units, session)
    }

    fn write(
        &mut self,
        fenced: &Fenced,
        unit: u64,
        bytes: &[u8; RECORD_LEN],
    ) -> Result<(), Failed> {
        self.medium(fenced, unit, Some(bytes)).map(drop)
    }

    fn read(&mut self, fenced: &Fenced, unit: u64) -> Result<Vec<u8>, Failed> {
        match self.medium(fenced, unit, None)? {
            Ended::Read(bytes) => Ok(bytes),
            Ended::Done => Err(Failed(None)),
        }
    }
}

impl<P: Platform, D: Disk, C: Connect<D>> Fencer<'_, P, D, C> {
    /// A single-reach fencer refuses a record's `reach` other than the reach of the mapping it was built from.
    fn reaches(&self, reach: Reach) -> Result<(), Start> {
        match self.mode {
            Mode::SingleReach { reach: mapped } if mapped != reach => Err(Start::Attach(
                SpdkAttachError::Authority(AdmissionError::Binding),
            )),
            _ => Ok(()),
        }
    }
}

/// What a start answers for an attach error the connect closure returned: the error's driver condition where
/// [`Driver::of_attach`] names one, and the error itself otherwise.
fn refused(error: &SpdkAttachError) -> Start {
    match Driver::of_attach(error) {
        Some(driver) => Start::Driver(driver),
        None => Start::Attach(error.clone()),
    }
}

fn statement<D: Disk>(disk: &D, pair: Pair, own: Pair) -> (Statement, Option<Reach>) {
    let stated = disk
        .single_reach()
        .filter(|reach| pair == own && reach.own() == pair);
    let statement = Statement::of(disk.reservation_limits().is_some(), stated.is_some());
    (statement, stated.map(|reach| reach.reach()))
}

impl<P: Platform, D: Disk, C: Connect<D>> single_reach::Device for Fencer<'_, P, D, C> {
    fn built(&self) -> Statement {
        match self.mode {
            Mode::Reserving { .. } => Statement::Limits,
            Mode::SingleReach { .. } => Statement::SingleReach,
        }
    }

    /// A single-reach fencer whose mapped reach differs from `reach` refuses with
    /// `SpdkAttachError::Authority(AdmissionError::Binding)` and runs no admission. A fencer whose connect already
    /// returned an attach error refuses the admission with that error's start ([`refused`]), behind the reach
    /// check and the admission's own refusals: a sequence that admits ahead of its bump, as the fresh one does,
    /// then commits no bump over a connect that already failed.
    fn admit(&mut self, own: Pair, reach: Reach) -> Result<(), Start> {
        self.reaches(reach)?;
        let entry = match &mut self.admit {
            Some(admit) => {
                let entry = admit(reach).map_err(Start::Attach)?;
                let mapped = self.built.as_ref() == Some(entry.entry());
                if !C::TAKES_ADMITTED || !mapped || entry.pair() != own {
                    return Err(Start::Attach(SpdkAttachError::Authority(
                        AdmissionError::Binding,
                    )));
                }
                Some(entry)
            }
            None if matches!(self.mode, Mode::SingleReach { .. }) => {
                return Err(Start::Attach(SpdkAttachError::Authority(
                    AdmissionError::Binding,
                )));
            }
            None => None,
        };
        if let State::Refused(error) = &self.state {
            return Err(refused(error));
        }
        if entry.is_some() {
            self.admitted = entry;
        }
        Ok(())
    }

    /// A single-reach fencer whose mapped reach differs from `reach` refuses with
    /// `SpdkAttachError::Authority(AdmissionError::Binding)` and runs no connect.
    fn start(&mut self, reach: Reach) -> Result<(), Start> {
        self.reaches(reach)?;
        if matches!(self.mode, Mode::SingleReach { .. }) && !C::TAKES_ADMITTED {
            return Err(Start::Attach(SpdkAttachError::Authority(
                AdmissionError::Binding,
            )));
        }
        self.connect()
    }

    fn ready(&mut self, own: Pair) -> Result<(Statement, Option<Reach>), Failed> {
        let stated = match &self.state {
            State::Connected { disk, pair } | State::Stated { disk, pair } => {
                statement(disk, *pair, own)
            }
            _ => return Err(Failed(None)),
        };
        let admitted = stated.0 == Statement::SingleReach
            && matches!(self.mode, Mode::SingleReach { reach } if stated.1 == Some(reach));
        self.state = match std::mem::replace(&mut self.state, State::Unconnected(None)) {
            State::Connected { disk, pair } if admitted => State::Stated { disk, pair },
            State::Stated { disk, pair } if !admitted => State::Connected { disk, pair },
            other => other,
        };
        Ok(stated)
    }

    fn mint(&self, _: &crate::storage::Session, own: Pair, expected: Reach) -> Option<Fenced> {
        let State::Stated { disk, pair } = &self.state else {
            return None;
        };
        let Mode::SingleReach { reach: kept } = self.mode else {
            return None;
        };
        let reach = disk.single_reach()?;
        let single =
            *pair == own && reach.own() == own && reach.reach() == kept && expected == kept;
        (single && disk.reservation_limits().is_none())
            .then(|| Fenced::single_reach(&reach, own))
            .flatten()
    }
}
