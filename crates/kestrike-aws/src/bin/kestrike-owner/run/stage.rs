//! The owner role's stage of the dataplane bring-up: the volume's controller beside the port, on the one
//! registration.
//!
//! Up, ahead of every acquisition, the stage takes the bound claim of the mapped device entry and keeps it for
//! its attach.
//!
//! Up, behind the registration and ahead of the port's attach, a stage whose claim held runs the withheld attach
//! under it: it resets and connects this host's own controller with no authority and the medium withheld,
//! ahead of the ownership sequence's records, and sends no reservation command and no read or write. The
//! sequence's connect takes the handle from the stage's place and installs its authority on it, once. The
//! attach reads no canary and holds no canary buffer, so no buffer of the arena is forgotten behind a read
//! that timed out: the arena is released on one path alone, behind the controller's proven stop, and on the
//! other path, a stop that stays unproven, it is held with the process.
//!
//! Down, every end gives the controller to one stop, and the stop has one of two callers. The incarnation's
//! own stop, where one runs, takes the driver or the fencer's table it is handed, or the handle of the
//! withheld attach where it is handed the transport alone, as ahead of an exit's park, or in the custody
//! of a connect that ran and refused, and leaves the
//! stopped controller in the stage's place. A stop that stays unproven there keeps the process in the stop
//! itself and never comes back to the release. Where no stop of the incarnation ran, as behind a bring-up
//! that ended ahead of its body or a standby's run that returned its transport, the handle is still the
//! stage's, and the stage stops it where the release asks for its proof. That stop, where it stays
//! unproven, is returned to the release as the stage's refusal, which ends the release there with the port
//! running or stopped as it stands, every pool allocated and the arena mapped, and `run` then keeps the
//! process. The release detaches the stopped controller against the proof of the registration's undo.
//!
//! GIVEN-BACK-SAID: a run whose stage attached the controller says one line of what became of it, on
//! standard output, through a handoff of that line's own (`Lines::given`), as one of the run's own lines,
//! so that a supervisor's record keeps it as a `line`. Each line ends with the volume of the mapped device
//! entry, the incarnation the run was started as and the wall clock's reading when the line was made, in
//! microseconds since 1970, `unread` for a clock that reads earlier:
//!
//! 1. `the controller is given back`, in the arm of [`Stage::detach`] in which the controller's detach
//!    returned well, behind that return and never ahead of it;
//! 2. `the controller is not given back, its detach did not return well`, in that function's other arm;
//! 3. `the controller is not given back, its stop stayed unproven`, in the arm of [`Stage::halt`] in which
//!    the stop returned no proof, for the incarnation's own stop and for the release's;
//! 4. `the controller is not given back, the run ends with its handle given up and no proof of its stop`,
//!    where an end that leaves its device forgets the stage (`Stage::left`) and where a hold ends the
//!    process (`Unproven::hold_as` of `hold`, which writes the line to standard output itself).
//!
//! A run says one of the four at the most ([`Given`]), and a run whose stage's attach returned no handle
//! says none: a start that ended ahead of its stage, and one whose attach was refused. A process that is
//! kept over its custody ends nothing and says none of them: its line under
//! the custody tag stands. A run of several owners of one drive has no stage and says none.
//!
//! Line 1 is the run's one word that a device was given back. The run's last line says that the process
//! holds no device, beside the cause that an end carries for it, only behind a release that ran whole
//! (`closed_behind` of `start`); behind a release that is held and over a device that is left it names the
//! cause alone, so no word of it stands against line 2, 3 or 4.
//!
//! The line changes no end. The stage offers it once and reads no answer, its handoff's tally is read by
//! no rule, and no step of a stop or of the release waits for it. So a stream that takes no line, and a
//! process that a signal ends between the detach's return and the line's write, leave the release, its
//! order and the run's status as they are with no such line, and a record with no such line does not show
//! that the controller was kept.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kestrike::bind::{Host, Mappings, OwnerLock};
use kestrike::host::lab::{LabHanded, LabPending, LabStopped, lab_withheld_attach};
use kestrike::native::{
    ArenaRegistration, CallerStage, DeviceStopped, Handoff, Unregistered, marked_eni,
};
use kestrike::storage::device::BoundClaim;
use kestrike::storage::{BufferArena, LinuxPlatform, ReservationLimits, SpdkConfig};

use super::lines::offered;

/// How long a stop of the controller keeps polling for its proof.
const PATIENCE: Duration = Duration::from_secs(30);

/// What became of the controller a stage attached, as one of the four lines of GIVEN-BACK-SAID names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// Its detach returned well.
    Back,
    /// Its detach did not return well.
    Detach,
    /// Its stop stayed unproven.
    Stop,
    /// The run ends with its handle given up and no proof of its stop.
    Left,
}

/// No handle of the stage's attach stands.
const NONE: u8 = 0;
/// The attach returned its handle, and the run has said no line of the controller.
const HELD: u8 = 1;
/// The run has said its one line of the controller.
const SAID: u8 = 2;

/// A run's word on the controller its stage attached (GIVEN-BACK-SAID): the volume and the incarnation each
/// line names, and whether the stage attached and the run has said its line. The stage and the run's hold
/// share one, so the run says one line whichever of them comes to it first.
pub(crate) struct Given {
    volume: String,
    incarnation: u64,
    state: AtomicU8,
}

impl Given {
    /// The word of the run that was started as `incarnation`, over the volume `volume`, with no controller
    /// attached.
    pub(crate) fn new(volume: &str, incarnation: u64) -> Self {
        Self {
            volume: volume.to_owned(),
            incarnation,
            state: AtomicU8::new(NONE),
        }
    }

    /// Marks that the stage's attach returned its handle.
    pub(crate) fn attached(&self) {
        self.state.store(HELD, Ordering::Release);
    }

    /// The line that says the controller went `way`, made at the wall clock's reading `unix_us`, where the
    /// stage attached and the run has said no line yet, and `None` otherwise: one call of a run returns a
    /// line at the most.
    pub(crate) fn says(&self, way: Way, unix_us: Option<u128>) -> Option<String> {
        let turn = (self.state).compare_exchange(HELD, SAID, Ordering::AcqRel, Ordering::Acquire);
        turn.ok()?;
        let what = match way {
            Way::Back => "the controller is given back",
            Way::Detach => "the controller is not given back, its detach did not return well",
            Way::Stop => "the controller is not given back, its stop stayed unproven",
            Way::Left => {
                "the controller is not given back, the run ends with its handle given up and no proof of \
                 its stop"
            }
        };
        let at = unix_us.map_or_else(|| "unread".to_owned(), |at| at.to_string());
        Some(format!(
            "{what}: volume={} incarnation={} unix_us={at}",
            self.volume, self.incarnation
        ))
    }
}

/// The wall clock's reading in microseconds since 1970, and `None` for a clock that reads earlier.
pub(crate) fn wall_us() -> Option<u128> {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.ok().map(|since| since.as_micros())
}

/// The owner role's stage: what the withheld attach is called with, and the controller's one place from its
/// attach to its detach.
pub(crate) struct Stage<'l> {
    host: &'l Host,
    /// The owner lock the attach borrowed, which the connect reads a restart's local record through.
    pub(crate) lock: &'l OwnerLock,
    inventory: &'l Mappings,
    spdk: SpdkConfig,
    limits: ReservationLimits,
    /// The bound claim of the inventory's device entry, from the stage's claim until its attach takes it.
    claim: Option<BoundClaim>,
    /// The handle of the withheld attach, until a connect or a stop takes it.
    pending: Cell<Option<LabPending<'l>>>,
    /// The controller behind its proven stop, until the release detaches it.
    stopped: Cell<Option<LabStopped<'l>>>,
    /// The run's word on the controller, and the handoff that takes its line (GIVEN-BACK-SAID).
    told: (Arc<Given>, &'l Handoff),
}

impl<'l> Stage<'l> {
    pub(crate) fn new(
        host: &'l Host,
        lock: &'l OwnerLock,
        inventory: &'l Mappings,
        spdk: SpdkConfig,
        limits: ReservationLimits,
        told: (Arc<Given>, &'l Handoff),
    ) -> Self {
        Self {
            host,
            lock,
            inventory,
            spdk,
            limits,
            claim: None,
            pending: Cell::new(None),
            stopped: Cell::new(None),
            told,
        }
    }

    /// Offers the line that says the controller went `way` to the line's handoff, where the run has a line
    /// to say ([`Given::says`]). The handoff's answer is not read: a line it refuses changes nothing.
    fn tell(&self, way: Way) {
        let (given, out) = &self.told;
        if let Some(line) = given.says(way, wall_us()) {
            let _ = offered(out, line);
        }
    }

    /// Says that the run ends with the stage's handle given up and no proof of its stop, where the stage
    /// attached and the run has said no line of the controller: for the end that leaves its device and
    /// forgets the stage.
    pub(crate) fn left(&self) {
        self.tell(Way::Left);
    }

    /// The handle of the withheld attach, for the connect that installs its authority or for the stop of a
    /// controller no connect took. `None` once either took it.
    pub(crate) fn take(&self) -> Option<LabPending<'l>> {
        self.pending.take()
    }

    /// Runs `body` over the handle of the withheld attach, which stays with the stage. `None` once a connect or a stop took it.
    pub(crate) fn lent<T>(&self, body: impl FnOnce(&LabPending<'l>) -> T) -> Option<T> {
        let pending = self.pending.take()?;
        let value = body(&pending);
        self.pending.set(Some(pending));
        Some(value)
    }

    /// Stops what `handed` holds to its proven stop and keeps the stopped controller for the release.
    ///
    /// # Errors
    ///
    /// The cause of a stop that stayed unproven, in its own words. What the stop held stays allocated and is
    /// never dropped: the controller may still reach it.
    pub(crate) fn halt(&self, handed: LabHanded<'_, 'l>) -> Result<(), String> {
        match handed.stop(PATIENCE) {
            Ok(stopped) => {
                self.stopped.set(Some(stopped));
                Ok(())
            }
            Err(unproven) => {
                self.tell(Way::Stop);
                let cause = unproven.cause.to_string();
                std::mem::forget(unproven);
                Err(cause)
            }
        }
    }
}

/// The stop of the allowed functions that a release makes for a start refused with no port attached reads and
/// writes no controller. Behind an attach, the release goes past this stage's stop only with the controller's
/// own disable read back, and behind a refused attach only where the registration counts no lease of it.
impl<'l> CallerStage<LinuxPlatform> for Stage<'l> {
    type Error = String;

    /// The stage brings the volume's controller, so its start runs over an owner's inventory.
    fn brings_device(&self) -> bool {
        true
    }

    fn claim(&mut self) -> Result<(), String> {
        let Some(entry) = self.inventory.nvme.as_ref() else {
            return Err("the bound claim: the mappings record no device entry".to_owned());
        };
        let claimed = BoundClaim::acquire(self.host, entry, self.inventory.marks.nvme);
        let claimed = claimed.map_err(|error| format!("the bound claim: {error:?}"))?;
        let interface = marked_eni(self.host, self.inventory);
        interface.map_err(|error| format!("the network interface's mark: {error:?}"))?;
        self.claim = Some(claimed);
        Ok(())
    }

    fn attach(&mut self, registration: &mut ArenaRegistration<'_>) -> Result<(), String> {
        let Some(claim) = self.claim.take() else {
            return Err("the withheld attach: the stage holds no bound claim".to_owned());
        };
        let attached = lab_withheld_attach(
            self.host,
            self.lock,
            registration,
            self.spdk,
            self.inventory,
            self.limits,
            claim,
        );
        let pending = attached.map_err(|error| format!("the withheld attach: {error:?}"))?;
        self.pending.set(Some(pending));
        self.told.0.attached();
        Ok(())
    }

    fn check(
        &mut self,
        registration: &ArenaRegistration<'_>,
        _: &BufferArena<LinuxPlatform>,
    ) -> Result<(), String> {
        let Some(pending) = self.pending.get_mut() else {
            return Err("the withheld attach left no handle to check".to_owned());
        };
        let checked = pending.check(registration);
        checked.map_err(|error| format!("the verified registration: {error:?}"))
    }

    fn stop(&mut self) -> Result<Option<DeviceStopped>, String> {
        // A controller that no end of the incarnation stopped: the handle that no connect took.
        if let Some(pending) = self.pending.take() {
            self.halt(LabHanded::Pending(pending))?;
        }
        let stopped = self.stopped.get_mut();
        Ok(stopped.as_mut().and_then(LabStopped::proof))
    }

    fn detach(&mut self, undone: &Unregistered<'_>) -> Result<(), String> {
        let Some(stopped) = self.stopped.get_mut().take() else {
            return Ok(());
        };
        match stopped.detach(undone) {
            Ok(()) => {
                self.tell(Way::Back);
                Ok(())
            }
            Err(kept) => {
                *self.stopped.get_mut() = Some(kept);
                self.tell(Way::Detach);
                Err("the stopped controller stayed attached".to_owned())
            }
        }
    }
}
