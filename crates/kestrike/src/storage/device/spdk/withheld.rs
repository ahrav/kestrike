//! The withheld attach and what follows it: the owner's stage attaches its volume's controller ahead of the
//! ownership sequence's records, with no authority and the medium withheld ([`Pending`]); the sequence's connect
//! installs the authority on that one attachment ([`Pending::install_restart`], [`Pending::install_fresh`]); and
//! every end hands the controller back for one stop ([`Handed`]).
//!
//! The form: the owner's stage attaches the storage controller with the medium withheld and with no authority,
//! the ownership sequence's connect installs the authority on that attachment, once, through the admission the
//! standing attach runs, and the stop takes its proof ahead of any park. The connect's own steps, which WITHHELD
//! lists, stand inside that form on a host that holds the volume's reservation and on one that does not.
//!
//! The module compiles for tests and under the lab cfg alone, and [`lab_withheld_attach`], under the lab cfg
//! alone, is the one way a binary reaches it. The attaches under an authority (`SpdkDisk::attach`,
//! `attach_mapped`, `attach_restart` and their single-reach forms), which these texts call the standing attaches,
//! connect under an authority their admission formed. A default build's one attach without an authority is the
//! inspection's, whose handle offers the acceptance record and the stop alone and is never promoted.
//!
//! Invariants:
//!
//! - WITHHELD: the withheld attach is one controller lease under the owner lock, the device lock and the checked
//!   inventory. It resets and connects this host's own controller, the one controller of the locked mappings
//!   file's entry on this host, and acts on no other. It stands ahead of the tenure's admission and its connect
//!   resets the function ahead of the serial's check, so it connects only where continuity with the bound
//!   instance is shown: the entry carries the mark of the instance its bind bound, and under the device lock the
//!   host shows that mark for the function at the recorded address, read with no access to the function. An
//!   entry with no mark, and a function that shows another mark or none, are refused ahead of every probe,
//!   reset and connect. The caller's stage takes that claim, with the look at the PCI pair, ahead of the
//!   environment's initialization, which is given the recorded address, and the attach connects under the same
//!   device lock: a refused claim keeps the environment's stage from the device as well. Mappings format 5 records a mark for each bound
//!   function. The bound claim requires that mark and rejects every format 4 entry. In order: the function is reset where the library opens
//!   it through VFIO, ahead of the library's initialization; a controller the library finds enabled is disabled
//!   and enabled again, which ends that controller's outstanding commands and deletes its I/O queues; the
//!   library sends the admin commands of its own initialization, which in the pinned release are the
//!   Identifies, the Asynchronous Event Configuration with its outstanding event requests, the Number of
//!   Queues, and Keep Alive where the controller asks for it; no case of this tree pins that list; and the
//!   driver requests `AttachShape::queue_pairs(kind)` I/O queue pairs and keeps those it is granted, one at the
//!   least. Both host identifiers are zero in
//!   the connect's options, so SPDK sends no Set Features Host Identifier, and the controller holds the
//!   identifier its reset left until the install. Ahead of the install the driver sends no reservation command,
//!   a Report included, no read or write, and no command that formats, sanitizes or manages a namespace. It
//!   reads no canary and holds no canary buffer. The driver binds no controller reset, no subsystem reset and
//!   no reconnect (`withheld_tests::the_driver_binds_one_disconnect_as_its_only_reset`), and its stop disables
//!   the controller once more, on every role, whether or not this host holds the volume's reservation.
//! - PENDING-REFUSES: until the install, the attached driver refuses every read and every write `NotVerified`,
//!   refuses every reservation command `NotVerified` ahead of the native layer, since it holds no pair, and
//!   `Disk::admit_medium` leaves its medium withheld whatever pair the gate value names. The handle exposes none
//!   of them: it offers the acceptance record, the stage's check, the admission, the installs and the stop.
//! - CHECK-RECORDS-RANGE: [`Pending::check`] records the page-verified range of the registration that leased
//!   the controller, for the reservation gate, and nothing else: no data range, no pair and no admission.
//! - INSTALL-ONCE: an install consumes the handle. It forms its authority through the admission the standing
//!   attach runs (`OwnerLock::restart_authority` over the record the restart's second step checked, or
//!   `OwnerLock::prepare_authority` behind the fresh path's acknowledged compare-and-swap), holds the locked
//!   mappings file to the running host and to the admitted entry through the check `connect_locked` runs, and
//!   requires that entry to equal, in every field, the one the attach connected for. The restart's install also
//!   holds the record it is given to the one the state directory holds, read through the owner lock as the
//!   restart's second step reads it, ahead of the admission. It makes no second attach
//!   and maps nothing.
//! - INSTALL-REVALIDATES: ahead of the authority the install reads the controller's readiness, requires the
//!   registration that leased the controller to be verified with the range the check recorded, and reads the
//!   controller's identity, the namespace, the geometry and the limits again, which must be the attach's. It sets
//!   the controller's extended host identifier to the authority's pair by Set Features and confirms it by Get
//!   Features, then reads identity and namespace once more, since those admin polls can serve a namespace notice,
//!   and the controller's readiness once more. Both readiness reads are the single-reach statement's sample:
//!   CC.EN and CSTS.RDY set, CSTS.CFS clear and the library's failure flag clear, so a controller that reports a
//!   fatal status gets no authority. The reads of identity, namespace, geometry and limits are of
//!   SPDK's cache, as the confirmation of an attach under an authority reads it: a change the controller did not
//!   notify, or one whose refresh SPDK failed, is not seen.
//!   Only then does the driver take the authority and the pair, ahead of any reservation command.
//! - INSTALL-KEEPS-WITHHELD: an installed driver still refuses reads and writes until a gate pass for its own
//!   pair (`Disk::admit_medium`), as an attach under an authority does. A refused install hands the driver back
//!   with no authority, no pair and the medium withheld.
//! - HAND-BACK: an end of the stage holds the controller as a [`Handed`]: the handle that no connect
//!   took, the driver a connect took, or a fencer's table that still owns a command. [`Handed::stop`] quiesces
//!   it to `Stopped` within its patience and takes the stop proof; [`Stopped::detach`] takes the proof of the
//!   registration's undo. A stop that stays unproven parks nothing and returns what it held ([`Unproven`]):
//!   the caller keeps it, and the buffers of an outstanding table with it, for the process's life, since the
//!   controller may still write them. A sequence that refuses ahead of its first device call drops its connect
//!   closure uncalled, so a connect closure takes the handle out of a place its stage owns and does not own the
//!   handle itself: the handle of an unused connect is then still the stage's, for its stop.
//!   A fencer takes the driver of a refused install and drops the refusal's reason, so the caller's connect
//!   closure records the refusal before returning it.

use std::time::{Duration, Instant};

use super::connect::{
    ConnectError, Connected, FreshAdmission, SingleConnected, StopUnproven, Unready, admitted_over,
    compared, proven,
};
use super::disk::{BoundClaim, InstallRefusal, SpdkAttachError, SpdkConfig, SpdkDisk};
use super::native::{Native, Spdk};
use crate::bind::{AttachAuthority, Host, Mappings, Metadata, NvmeBinding, OwnerLock};
use crate::failover::admission::AdmissionError;
use crate::failover::record::LocalRecord;
use crate::failover::records::Reach;
use crate::failover::restart::LocalSource;
use crate::native::{ArenaRegistration, DeviceStopped, Unregistered};
use crate::storage::device::disk::Disk;
use crate::storage::device::{
    CommandTable, DeviceAcceptance, Exclusion, QuiesceProgress, ReservationLimits, SubmitRefusal,
};

/// A controller the withheld attach connected: no authority, no pair, the medium withheld (WITHHELD,
/// PENDING-REFUSES). It is neither a driver nor an inspection: it submits nothing. Dropping it ends nothing, as
/// dropping an undetached driver ends nothing: the controller stays attached with its lease counted and its
/// device lock held, so the registration refuses its undo until the process ends.
#[must_use = "a pending controller ends through an install or through its stop"]
pub struct Pending<'l, N: Native = Spdk> {
    disk: SpdkDisk<'l, N>,
    /// The host and the owner lock the attach read, which the install reads again.
    host: Host,
    lock: &'l OwnerLock,
    /// The mapped device entry the attach connected for.
    entry: NvmeBinding,
    config: SpdkConfig,
}

impl<N: Native> std::fmt::Debug for Pending<'_, N> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pending")
            .field("disk", &self.disk)
            .field("entry", &self.entry)
            .finish_non_exhaustive()
    }
}

impl<'l, N: Native> Pending<'l, N> {
    /// The withheld attach (WITHHELD): connects the controller of the device entry `inventory` read from the
    /// locked mappings file, which the caller's start checked for the running host, under `lock` and under
    /// `claim`, and leases it from `registration`. `claim` is the entry's bound claim ([`BoundClaim::acquire`]),
    /// which the caller took ahead of the environment `registration` borrows: under its device lock the PCI pair
    /// and the mark of the function at the recorded address read as the recorded ones, and the attach connects
    /// under that same lock. `limits` are the reservation limits the caller's sequence holds; the attach
    /// validates them against the queue and submits no reservation command. The handle keeps `host` and `lock`
    /// for its install, so the install reads the state directory the attach read.
    ///
    /// # Errors
    ///
    /// `Identity(IdentityPart::Record)` for an inventory that records no device entry, and
    /// `Authority(AdmissionError::Binding)` for an entry of a kind whose ownership mechanism is not NVMe
    /// reservations, both ahead of every native call; then the refusals of the standing attach's connect for an
    /// inspection, in its order, among them `Authority(AdmissionError::Binding)` for a claim of another address. A
    /// refusal whose rollback leaves the stop unproven or the detach refused keeps the controller attached, with
    /// its lease counted on `registration`, as [`SpdkAttachError`] describes.
    pub(crate) fn attach(
        host: &Host,
        lock: &'l OwnerLock,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
        inventory: &Mappings,
        claimed: (ReservationLimits, BoundClaim),
    ) -> Result<Self, SpdkAttachError> {
        let disk = SpdkDisk::attach_withheld(host, lock, registration, config, inventory, claimed)?;
        let entry = (inventory.nvme.clone())
            .expect("the withheld attach connected for the inventory's device entry");
        Ok(Self {
            disk,
            host: host.clone(),
            lock,
            entry,
            config,
        })
    }

    /// The acceptance record the attach formed.
    pub fn acceptance(&self) -> &DeviceAcceptance {
        self.disk.acceptance()
    }

    /// `queues` returns `((requested, granted), (requested, kept))`: the queue-pair counts, then the queue
    /// depths of the attach's configuration and of the driver's geometry.
    pub fn queues(&self) -> ((u32, u32), (u32, u32)) {
        let queue = Disk::attach_facts(&self.disk).and_then(|facts| facts.identify.queue());
        let granted = queue.map_or(0, |queue| queue.pairs);
        let kept = Disk::geometry(&self.disk).queue_depth;
        (
            (self.config.queue_pairs, granted),
            (self.config.queue_depth, kept),
        )
    }

    pub fn part_grant(&self) -> Option<((u32, u32), u32)> {
        Disk::attach_facts(&self.disk).and_then(|facts| facts.part_grant())
    }

    /// The stage's check over the verified registration (CHECK-RECORDS-RANGE).
    ///
    /// # Errors
    ///
    /// `NotVerified` unless `registration` leased this controller and verified every page.
    pub fn check(&mut self, registration: &ArenaRegistration<'_>) -> Result<(), SubmitRefusal> {
        self.disk.record_range(registration)
    }

    /// The restart's install, at its connect: under `record`, which must be the record the restart checked at its
    /// second step, read through the owner lock the attach borrowed (INSTALL-ONCE, INSTALL-REVALIDATES). The
    /// install reads the state directory's record through that lock again, as the second step reads it, and
    /// refuses a `record` that is not that one in every field, ahead of the admission and of every command: a
    /// fencer compares the connected pair's host identifier alone, so a record of the same identifier under
    /// another key would pass its step and spend a restart attempt.
    /// `registration` is the one the attach leased from, verified.
    ///
    /// # Errors
    ///
    /// Each error carries the driver, with no authority and the medium withheld (INSTALL-KEEPS-WITHHELD):
    /// [`ConnectError::Unready`] with [`Unready::Install`] for a `record` that is not the state directory's, or
    /// a state directory whose record does not read (`Authority(AdmissionError::Record)`), for a refusal of the admission
    /// (`OwnerLock::restart_authority`, as `attach_restart` maps it), of the mappings check, of an entry that
    /// differs from the attach's (`Authority(AdmissionError::Binding)`), of the controller's or the namespace's
    /// second read, or of the host identifier (`HostIdUnconfirmed`, `HostIdMismatch`);
    /// [`ConnectError::Controller`] for a controller that reads not ready or stopped running;
    /// [`ConnectError::Unready`] with [`Unready::Reservations`] for a registration
    /// that is not the attach's, is
    /// unverified, or whose range the check did not record.
    pub fn install_restart(
        self,
        registration: &ArenaRegistration<'_>,
        record: LocalRecord,
    ) -> Connected<SpdkDisk<'l, N>> {
        self.restarted(registration, record, None)
    }

    pub fn install_single_restart(
        self,
        registration: &ArenaRegistration<'_>,
        (record, reach, built): (LocalRecord, Reach, &NvmeBinding),
    ) -> SingleConnected<SpdkDisk<'l, N>> {
        compared(self.restarted(registration, record, Some((reach, built))))
    }

    fn restarted(
        self,
        registration: &ArenaRegistration<'_>,
        record: LocalRecord,
        single: Option<(Reach, &NvmeBinding)>,
    ) -> Connected<SpdkDisk<'l, N>> {
        let (host, lock) = (self.host.clone(), self.lock);
        let form = single.map_or(Exclusion::Reservations, |(reach, _)| {
            Exclusion::SingleReach(reach)
        });
        self.install(registration, form, || {
            if lock.local().ok().as_ref() != Some(&record) {
                let stored = AdmissionError::Record;
                return Err(SpdkAttachError::Authority(stored));
            }
            super::disk::restart_authority(&host, lock, record, single)
        })
    }

    /// The fresh first acquisition's install, at its connect: the fresh path calls it only behind its
    /// acknowledged `E` compare-and-swap, over the local record it persisted under the owner lock the attach
    /// borrowed, which the admission reads and checks against the assignment and against `metadata`, as
    /// [`SpdkDisk::attach`] does (INSTALL-ONCE, INSTALL-REVALIDATES). `registration` is the attach's.
    ///
    /// # Errors
    ///
    /// As [`install_restart`](Self::install_restart), with the refusals of `OwnerLock::prepare_authority` as the
    /// admission's. An absent local record refuses there: the install draws no record and guesses no pair.
    /// An unwind of the caller's `metadata` inside the admission ends the install refused as well, with the
    /// admission's refusal of a metadata service that does not answer (`Authority(AdmissionError::Instance)`) and
    /// the driver handed back; the provider's message has gone to standard error by the panic hook.
    pub fn install_fresh(
        self,
        metadata: &dyn Metadata,
        registration: &ArenaRegistration<'_>,
    ) -> Connected<SpdkDisk<'l, N>> {
        let (host, lock, entry) = (self.host.clone(), self.lock, self.entry.clone());
        self.install(registration, Exclusion::Reservations, || {
            let rule = super::disk::Rule::Serving;
            super::disk::fresh_authority(&host, lock, metadata, Some(&entry), true, rule)
        })
    }

    pub fn admit(
        &self,
        metadata: &dyn Metadata,
        reach: Reach,
    ) -> Result<FreshAdmission, SpdkAttachError> {
        answered(|| {
            let config = (self.config, reach);
            admitted_over(&self.host, self.lock, metadata, config, Some(&self.entry))
        })
    }

    pub fn install_single_fresh(
        self,
        metadata: &dyn Metadata,
        registration: &ArenaRegistration<'_>,
        (admission, reach): (FreshAdmission, Reach),
    ) -> SingleConnected<SpdkDisk<'l, N>> {
        let (host, lock, entry) = (self.host.clone(), self.lock, self.entry.clone());
        compared(
            self.install(registration, Exclusion::SingleReach(reach), || {
                let admitted = (admission.opened().0, reach);
                super::disk::single_authority(&host, lock, metadata, admitted, Some(&entry))
            }),
        )
    }

    /// The one install: forms the authority through `admitted`, the standing admission of the caller's path, and
    /// gives it to the driver's install. A refused admission hands the driver back as every refusal does.
    ///
    /// The admission runs the caller's code. An unwind out of it is contained here, the drop of its payload
    /// included, and ends the install as the admission's refusal `Authority(AdmissionError::Instance)`: the
    /// driver is this call's alone by then, so an unwind that passed through, out of the admission or out of its
    /// payload's drop, would drop the driver with its controller attached, its device lock held and its lease
    /// counted, and no stop could take its proof.
    fn install(
        self,
        registration: &ArenaRegistration<'_>,
        form: Exclusion,
        admitted: impl FnOnce() -> Result<AttachAuthority, SpdkAttachError>,
    ) -> Connected<SpdkDisk<'l, N>> {
        let Self {
            mut disk,
            host,
            lock,
            entry,
            config,
        } = self;
        let authority = match answered(admitted) {
            Ok(authority) => authority,
            Err(refused) => {
                let unready = Unready::Install(refused);
                return Err(ConnectError::Unready(Box::new(disk), unready));
            }
        };
        match disk.install(
            &host,
            lock,
            registration,
            (&entry, config),
            (authority, form),
        ) {
            Ok(pair) => Ok((disk, pair)),
            Err(InstallRefusal::Controller) => Err(ConnectError::Controller(Box::new(disk))),
            Err(InstallRefusal::Unready(unready)) => {
                Err(ConnectError::Unready(Box::new(disk), unready))
            }
        }
    }

    /// The pending driver itself, for the cases that show what it refuses.
    #[cfg(test)]
    pub(crate) fn into_disk(self) -> SpdkDisk<'l, N> {
        self.disk
    }
}

fn answered<T>(
    admitted: impl FnOnce() -> Result<T, SpdkAttachError>,
) -> Result<T, SpdkAttachError> {
    let unanswered = SpdkAttachError::Authority(AdmissionError::Instance);
    crate::storage::contain(admitted).unwrap_or(Err(unanswered))
}

/// What an end of the owner's stage holds of its controller, for the stage's stop (HAND-BACK).
#[must_use = "a controller that was handed back ends through its stop"]
pub enum Handed<'a, 'l, N: Native = Spdk> {
    /// No connect took the handle: the sequence refused ahead of its first device call, the role waits, the
    /// process was asked to stop, or the connect ended ahead of its take of the handle.
    Pending(Pending<'l, N>),
    /// The driver a connect took: an installed one that a sequence, a volume or a teardown gave back with every
    /// command ended, or the one a refused install handed back.
    Driver(SpdkDisk<'l, N>),
    /// A fencer's table that still owns a command.
    Table(CommandTable<'a, SpdkDisk<'l, N>>),
}

/// Why a stop stayed unproven.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopCause {
    /// The table's quiesce did not end every command within the patience, or the quiesced table still owned
    /// one.
    Table,
    /// The controller's disable stayed unproven within the patience.
    Disable,
    /// The stopped driver gave no stop proof: an earlier stop took it.
    Proof,
}

impl std::fmt::Display for StopCause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Table => "the fencer's table stayed unquiesced",
            Self::Disable => "the controller's stop stayed unproven",
            Self::Proof => "the controller gave no stop proof",
        })
    }
}

/// A stop that stayed unproven: what it held, and why. Behind [`StopCause::Table`] and [`StopCause::Disable`]
/// the controller stays attached with its lease counted. The count blocks the registration's undo and the
/// arena's release, and that is all the lease holds: the arena stays mapped where its platform's drop unmaps
/// nothing, which holds for the one platform a build outside tests has, and the lease does not keep a platform
/// from unmapping at its drop. The caller keeps what was held, and the arena, for the process's life, and an outstanding table retains its
/// commands' buffers even after the caller drops [`Unproven`]. Behind [`StopCause::Proof`] the driver is stopped
/// and an earlier stop took its proof: the lease is retired by whoever holds that proof, and the driver that
/// comes back detaches through `SpdkDisk::detach` against the undo of that holder's registration.
#[must_use = "an unproven stop hands its custody back, and what a controller can still reach stays held"]
pub struct Unproven<'a, 'l, N: Native = Spdk> {
    pub held: Handed<'a, 'l, N>,
    pub cause: StopCause,
}

/// A controller whose stop is proven: the stopped driver and, until [`Stopped::proof`] takes it, its stop proof.
/// A value dropped with its proof untaken leaves the lease counted, so the registration refuses its undo and the
/// arena stays mapped.
#[must_use = "a stopped controller detaches against the proof of its registration's undo"]
pub struct Stopped<'l, N: Native = Spdk> {
    disk: SpdkDisk<'l, N>,
    proof: Option<DeviceStopped>,
}

impl<'a, 'l, N: Native> Handed<'a, 'l, N> {
    /// Quiesces the controller until it reports `Stopped` and takes its stop proof: a table
    /// first quiesces until every command of it ended and releases its driver. The stop parks nothing.
    ///
    /// `patience` bounds how long the stop keeps polling, and the table's quiesce and the controller's disable
    /// share it. The clock is read between polls: a poll in flight runs to its end, and a `Stopped` that a poll
    /// returns behind the patience still gives the proof. With no patience, the stop of a running driver starts
    /// the disable and comes back unproven.
    ///
    /// # Errors
    ///
    /// [`Unproven`] with what the stop held: a table that stayed unquiesced as [`Handed::Table`], and every other
    /// custody as [`Handed::Driver`], so a [`Handed::Pending`] comes back as its driver.
    #[expect(
        clippy::result_large_err,
        reason = "an unproven stop hands its custody back by value, once, on the teardown path"
    )]
    pub fn stop(self, patience: Duration) -> Result<Stopped<'l, N>, Unproven<'a, 'l, N>> {
        let stopping = Instant::now();
        let mut disk = match self {
            Self::Pending(pending) => pending.disk,
            Self::Driver(disk) => disk,
            Self::Table(mut table) => {
                let mut out = Vec::with_capacity(usize::from(table.report().depth));
                while !matches!(table.quiesce(&mut out), QuiesceProgress::Quiesced(_)) {
                    out.clear();
                    if stopping.elapsed() > patience {
                        let held = Self::Table(table);
                        return Err(Unproven {
                            held,
                            cause: StopCause::Table,
                        });
                    }
                }
                out.clear();
                match table.release_idle() {
                    Ok(disk) => disk,
                    Err(table) => {
                        let held = Self::Table(table);
                        return Err(Unproven {
                            held,
                            cause: StopCause::Table,
                        });
                    }
                }
            }
        };
        match proven(&mut disk, patience.saturating_sub(stopping.elapsed())) {
            Ok(proof) => Ok(Stopped {
                disk,
                proof: Some(proof),
            }),
            Err(unproven) => Err(Unproven {
                held: Self::Driver(disk),
                cause: match unproven {
                    StopUnproven::Disable => StopCause::Disable,
                    StopUnproven::Proof => StopCause::Proof,
                },
            }),
        }
    }
}

impl<N: Native> Stopped<'_, N> {
    /// The stop proof for the registration that leased the controller, once.
    #[must_use = "the registration's undo needs the stop proof"]
    pub fn proof(&mut self) -> Option<DeviceStopped> {
        self.proof.take()
    }

    /// Detaches the stopped controller against the proof of its registration's undo.
    ///
    /// # Errors
    ///
    /// The stopped controller, still attached and holding its device lock, when `undone` is another
    /// registration's or SPDK refused the detach.
    #[expect(
        clippy::result_large_err,
        reason = "a refused detach hands the stopped controller back by value for a retry"
    )]
    pub fn detach(self, undone: &Unregistered<'_>) -> Result<(), Self> {
        let Self { disk, proof } = self;
        disk.detach(undone).map_err(|disk| Self { disk, proof })
    }
}

/// A lab build's withheld attach, as [`Pending::attach`] states it: the owner binary's stage calls it behind its
/// registration and ahead of its records, and holds the handle until the sequence's connect installs an authority
/// on it or the stage's stop ends it. `claim` is the bound claim of the inventory's device entry, which the stage
/// takes ahead of the environment's initialization, at its claim of the bring-up ([`BoundClaim::acquire`]). The
/// bound claim requires the instance mark recorded at bind time and rejects every format 4 entry: where continuity with the bound instance is not
/// shown, the attach ahead of the tenure's admission is not made.
///
/// # Errors
///
/// `Identity(IdentityPart::Record)` for an inventory that records no device entry, and
/// `Authority(AdmissionError::Binding)` for an entry of a kind whose ownership mechanism is not NVMe
/// reservations, both ahead of every native call; then the refusals of an inspection's connect, in its order. A
/// refusal whose rollback leaves the stop unproven or the detach refused keeps the controller attached, with
/// its lease counted on `registration`, as [`SpdkAttachError`] describes.
#[cfg(kestrike_lab)]
pub fn lab_withheld_attach<'l>(
    host: &Host,
    lock: &'l OwnerLock,
    registration: &mut ArenaRegistration<'_>,
    config: SpdkConfig,
    inventory: &Mappings,
    limits: ReservationLimits,
    claim: BoundClaim,
) -> Result<LabPending<'l>, SpdkAttachError> {
    Pending::attach(host, lock, registration, config, inventory, (limits, claim))
}

/// The handle [`lab_withheld_attach`] returns.
#[cfg(kestrike_lab)]
pub type LabPending<'l> = Pending<'l, Spdk>;

/// What an end of a lab build's stage hands back for its stop.
#[cfg(kestrike_lab)]
pub type LabHanded<'a, 'l> = Handed<'a, 'l, Spdk>;

/// A lab build's controller behind its proven stop.
#[cfg(kestrike_lab)]
pub type LabStopped<'l> = Stopped<'l, Spdk>;
