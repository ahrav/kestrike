super::binding::head_form! {
use std::ffi::OsStr;
use std::sync::Arc;
use std::time::Duration;

use super::super::Unreachable;
use super::cap::Capped;
use super::clocked::Provider;
use super::counted::metadata;
use super::device::{no_iommu_allowed, noted};
use super::loads::{Ask, Beside, Load};
use super::owner::Cut;
use super::owners::{self, Laid, Lease, Member, Ranges, Served, lived};
use super::shipped::{Device, Plan, Report};
use crate::bind::{FreshRecords, Host, MAPPINGS_NAME, Mappings, Marks, Metadata, OwnerLock};
use crate::failover::admission::AdmissionError;
use crate::failover::records::Reach;
use crate::failover::restart::LocalSource;
use crate::host::fencer::Kept;
use crate::host::owner_body;
use crate::host::several::{self, Closed, Frames, Linux};
use crate::native::{
    ArenaRegistration, DeviceStopped, DmaPolicy, DriveStage, Environment, Registrations, Watchdog,
};
use crate::storage::device::connect::{
    ConnectError, FreshAdmission, SingleConnected, admit_range, connect_range,
};
use crate::storage::device::held::HeldDrive;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{
    BootClock, BufferArena, Drive, FormatId, HeadSlots, Lent, LinuxPlatform, PhysicalClock, Seat,
    ServingClock, SpdkAttachError, SpdkConfig, SpdkDisk,
};

const TEARDOWN: Duration = Duration::from_secs(30);

type Disk<'l> = SpdkDisk<'l, crate::storage::device::Spdk, Lent>;

/// One owner's range of the held drive for one life.
struct Range<'f, 'a, 'l> {
    host: &'f Host,
    lock: &'l OwnerLock,
    metadata: &'f dyn Metadata,
    registration: &'f mut ArenaRegistration<'a>,
    report: &'f owner_body::Report<'f>,
    seat: Option<Seat>,
    head: Option<HeadSlots>,
    config: SpdkConfig,
    bytes: u64,
    refused: Option<String>,
    proof: Option<DeviceStopped>,
}

impl<'l> Range<'_, '_, 'l> {
    fn halt(&mut self, mut disk: Disk<'l>) -> Result<(), Cut> {
        let (boot, mut last) = (BootClock::default(), 0);
        let now_us = || {
            last = boot.now_us().map_or(last, |now: u64| now.max(last));
            last
        };
        self.proof = several::stopped(&mut disk, now_us, std::thread::yield_now);
        proven(self.proof.as_ref())
    }
}

/// The answer of a range's stop by its proof. The proof shows that the range's own commands are drained, as
/// its lease's `drained` states, and says nothing of the controller, which is the holder's. So a range's proof
/// takes nothing back at the process's gate: the count fell for no range and falls at the stop of the
/// controller itself alone.
pub(super) fn proven(proof: Option<&DeviceStopped>) -> Result<(), Cut> {
    match proof {
        Some(_) => Ok(()),
        None => Err(Cut::unproven("the range's driver")),
    }
}

impl<'x, 'l> Device<'x, LinuxPlatform> for Range<'_, '_, 'l> {
    type Disk = Capped<Disk<'l>>;

    fn admit(&mut self, reach: Reach) -> Result<FreshAdmission, SpdkAttachError> {
        let lent = self.seat.as_ref().filter(|_| reach == Reach::Instance);
        let lent = lent.ok_or(SpdkAttachError::Authority(AdmissionError::Binding))?;
        let entry = lent.entry();
        admit_range(self.host, self.lock, self.metadata, self.config, entry)
    }

    fn connect(
        &mut self,
        kept: Kept,
        _: &'x BufferArena<LinuxPlatform>,
    ) -> SingleConnected<Capped<Disk<'l>>> {
        let entry = match &kept {
            Kept::Admission(admitted) => admitted.entry(),
            Kept::Built(entry) => entry,
        };
        let Some(seat) = self.seat.take() else {
            let twice = SpdkAttachError::Authority(AdmissionError::Binding);
            return Err(ConnectError::Attach(twice));
        };
        let connected = connect_range(self.host, self.lock, self.registration, entry, seat);
        let (disk, pair, compared) = match connected {
            Ok(connected) => connected,
            Err(ConnectError::Attach(error)) => {
                self.refused = Some(format!("the range: {error:?}"));
                return Err(ConnectError::Attach(error));
            }
            Err(ConnectError::Controller(disk)) => {
                self.refused = Some("the controller's readiness sample failed".to_owned());
                let _ = self.halt(*disk);
                return Err(ConnectError::Attach(SpdkAttachError::Connect));
            }
            Err(ConnectError::Unready(disk, unready)) => {
                self.refused = Some(format!("the driver's arena: {unready:?}"));
                let _ = self.halt(*disk);
                return Err(ConnectError::Attach(SpdkAttachError::Connect));
            }
        };
        match Capped::new(disk, self.bytes) {
            Ok(capped) => Ok((capped, pair, compared)),
            Err((error, disk)) => {
                self.refused = Some(format!("cap: {error:?}"));
                let _ = self.halt(disk);
                Err(ConnectError::Attach(SpdkAttachError::Connect))
            }
        }
    }

    fn head(&self) -> Option<HeadSlots> {
        self.head
    }

    fn rooted(&mut self, format: FormatId, disk: &Capped<Disk<'l>>) {
        self.report.rooted(Some(format), |format| {
            if !disk.inner().head_formatted(format) {
                noted(
                    "head",
                    &"the holder took no format of the first range's roots",
                );
            }
        });
    }

    fn stop(&mut self, disk: Capped<Disk<'l>>) -> Result<(), Cut> {
        self.halt(disk.into_inner())
    }
}

/// The ranges of a held local drive.
pub(super) struct Drives<'e> {
    frames: Linux<'e>,
    host: &'e Host,
    clock: Provider,
    bytes: u64,
}

fn policy() -> DmaPolicy {
    DmaPolicy {
        allow_no_iommu: no_iommu_allowed(),
    }
}

impl<'e> Ranges for Drives<'e> {
    type Platform = LinuxPlatform;
    type Seat = Seat;
    type Env = &'e Registrations;

    fn platform(&self) -> LinuxPlatform {
        LinuxPlatform
    }

    fn env(&self) -> &'e Registrations {
        self.frames.env()
    }

    fn register<'a>(
        &self,
        _: &Plan,
        env: &'a &'e Registrations,
        arena: &'a BufferArena<LinuxPlatform>,
    ) -> Result<ArenaRegistration<'a>, String> {
        self.frames.register(env, arena, policy(), TEARDOWN)
    }

    fn watchdog(&self) -> Result<Watchdog, String> {
        self.frames.watchdog(TEARDOWN)
    }

    fn life(
        &self,
        at: usize,
        owner: &Member,
        lease: Lease<'_, '_, '_, LinuxPlatform, Seat>,
    ) -> (Result<Report, String>, Option<DeviceStopped>) {
        let record = match LocalSource::local(lease.lock) {
            Ok(record) => record,
            Err(error) => return (Err(format!("the host-local record: {error:?}")), None),
        };
        // The assignment is checked against the instance at each start, and a session ends after 60 s.
        let metadata = metadata();
        let range = Range {
            host: self.host,
            lock: lease.lock,
            metadata: &*metadata,
            registration: lease.registration,
            report: lease.report,
            head: (at > 0).then(|| lease.seat.head()),
            seat: Some(lease.seat),
            config: owner.plan.product().spdk(),
            bytes: self.bytes,
            refused: None,
            proof: None,
        };
        let local = FreshRecords {
            lock: lease.lock,
            host: self.host,
            metadata: &*metadata,
            binding: record.binding().clone(),
            key: record.pair().key,
        };
        let mut clocks = || -> Result<Box<dyn PhysicalClock>, String> {
            match self.clock {
                Provider::Segment => super::binding::segment(&|| false),
                Provider::Scripted => {
                    Ok(crate::storage::portable::scripted::ScriptedClock::trusted())
                }
            }
        };
        let (lived, range) = lived(
            owner,
            (lease.storage, lease.arena, lease.budget),
            range,
            (local, &mut clocks, LinuxPlatform),
            lease.incarnation,
        );
        let clock = match self.clock {
            Provider::Segment => "segment",
            Provider::Scripted => "scripted",
        };
        let lived = match (lived, range.refused) {
            (Ok(report), None) => Ok(Report { clock, ..report }),
            (Ok(report), Some(refused)) => {
                let mut report = Report { clock, ..report };
                report.lines.push(format!("the connect: {refused}"));
                Ok(report)
            }
            (Err(why), Some(refused)) => Err(format!("{why}; the connect: {refused}")),
            (Err(why), None) => Err(why),
        };
        (lived, range.proof)
    }
}

/// Lays the mapped entry of each owner's range in that owner's state directory, whose host-local record must name the
/// same range already.
pub(super) fn entered(drive: &Mappings, owners: &[Member]) -> Result<(), String> {
    for (at, owner) in owners.iter().enumerate() {
        let (state, range) = (owner.state.display(), owner.plan.mapped());
        let refused = |why: String| format!("owner {at}: {state}: {why}");
        let lock = OwnerLock::acquire(&owner.state).map_err(|error| refused(error.to_string()))?;
        let record = LocalSource::local(&lock).map_err(|error| {
            refused(format!(
                "the host-local record: {error:?}: lay it with kinds-prepare for the volume {}",
                range.volume
            ))
        })?;
        let binding = record.binding();
        if binding.volume != range.volume || binding.instance != drive.instance {
            return Err(refused(format!(
                "its host-local record names {} of {}, and its range is {} of {}",
                binding.volume, binding.instance, range.volume, drive.instance
            )));
        }
        let mapped = Mappings {
            nvme: Some(range.clone()),
            eni: None,
            marks: Marks {
                nvme: drive.marks.nvme,
                eni: None,
            },
            ..drive.clone()
        };
        (mapped.write_in(lock.directory(), OsStr::new(MAPPINGS_NAME)))
            .map_err(|error| refused(format!("the range's entry: {error}")))?;
    }
    Ok(())
}

/// What a process of several owners stands on: the environment and the arena of the calling thread, and the lock and
/// the record of the drive.
pub(super) struct Custody<'c> {
    pub(super) env: &'c Environment,
    pub(super) arena: &'c BufferArena<TestPlatform>,
    pub(super) host: &'c Host,
    pub(super) lock: &'c OwnerLock,
    pub(super) drive: &'c Mappings,
    pub(super) clock: Provider,
    /// The volume's bytes of each owner.
    pub(super) bytes: u64,
}

/// How the held drive ended. `Kept` leaves the controller, the arena and the environment to the process's end.
pub(super) enum End {
    Whole,
    Kept(String),
}

type Stage<'c> = HeldDrive<'c>;

/// Claims and attaches the drive and splits it into the owners' ranges. An attach that is refused behind the claim is
/// undone, and `Err` states whether the drive stays held.
fn split<'c>(
    custody: &Custody<'c>,
    owners: &[Member],
    registration: &mut ArenaRegistration<'_>,
    stage: &mut Stage<'c>,
) -> Result<Drive<'c>, (String, bool)> {
    let count = owners.len();
    let ahead =
        |step: &str, why: &dyn std::fmt::Debug| (format!("the drive's {step}: {why:?}"), false);
    let behind =
        |step: &str, why: &dyn std::fmt::Debug| (format!("the drive's {step}: {why:?}"), true);
    DriveStage::<TestPlatform, _>::claim(stage).map_err(|why| ahead("claim", &why))?;
    let leased = registration.devices();
    super::gate::attaching();
    let attached = DriveStage::<TestPlatform, _>::attach(stage, registration);
    if attached.is_err() && registration.devices() == leased {
        super::gate::unattached();
    }
    attached.map_err(|why| ahead("attach", &why))?;
    registration.map().map_err(|why| behind("map", &why))?;
    registration
        .verify()
        .map_err(|why| behind("verify", &why))?;
    let drive = stage.split(registration, custody.arena);
    drive.map_err(|why| behind(&format!("split into {count} ranges"), &why))
}

fn undone(
    mut registration: ArenaRegistration<'_>,
    stage: &mut Stage<'_>,
    attached: bool,
) -> Result<(), String> {
    let said = |step: &str, why: &dyn std::fmt::Debug| format!("{step}: {why:?}");
    if attached {
        let proof = DriveStage::<TestPlatform, _>::stop(stage);
        let proof = proof.map_err(|why| said("the drive's stop", &why))?;
        super::gate::shown();
        let taken = registration.device_stopped(proof);
        taken.map_err(|why| said("the drive's stop proof", &why))?;
    }
    if registration.devices() > 0 {
        return Err("the refused attach left the controller attached".to_owned());
    }
    let watchdog = Watchdog::arm(TEARDOWN, Arc::new(Unreachable));
    let watchdog = watchdog.map_err(|error| said("the undo's watchdog", &error))?;
    let undone = registration.unregister(&watchdog);
    let undone = undone.map_err(|kept| said("the holder's registration", &kept.error))?;
    if attached {
        DriveStage::<TestPlatform, _>::detach(stage, &undone)
            .map_err(|why| said("the drive's detach", &why))?;
    }
    Ok(())
}

/// Holds the drive on the calling thread, lends each owner its range for one life under `load` and reads the
/// controller off ahead of the return of each arena.
pub(super) fn held(
    custody: &Custody<'_>,
    owners: &[Member],
    loads: (&mut [Load], Vec<Laid>),
    load: (&[Ask<'_>], u64, Beside<'_>),
) -> (Result<Served, String>, End) {
    let refused = |why: String| (Err(why), End::Whole);
    let (Some(first), Ok(count)) = (owners.first(), u8::try_from(owners.len())) else {
        return refused("the process names no owner, or more than 255".to_owned());
    };
    if let Err(why) = owners::startable().and_then(|()| entered(custody.drive, owners)) {
        return refused(why);
    }
    let registered = ArenaRegistration::register(custody.env, custody.arena, policy());
    let mut registration = match registered {
        Ok(registration) => registration,
        Err(error) if error.retained => {
            let why = format!("the holder's registration: {error:?}");
            return (Err(why.clone()), End::Kept(why));
        }
        Err(error) => return refused(format!("the holder's registration: {error:?}")),
    };
    let product = first.plan.product();
    let places = (custody.host, custody.lock, custody.drive);
    let mut stage = Stage::new(places, product.spdk(), count, product.layout().units);
    let drive = match split(custody, owners, &mut registration, &mut stage) {
        Ok(drive) => drive,
        Err((why, attached)) => {
            return match undone(registration, &mut stage, attached) {
                Ok(()) => refused(why),
                Err(left) => {
                    std::mem::forget(stage);
                    (Err(format!("{why}; {left}")), End::Kept(left))
                }
            };
        }
    };
    // SAFETY: `owners::run` runs every register and every undo of an owner's arena under the process's one lock, as
    // `host::owner_body::body` holds `Owner::serial` around both. Its `guarded` holder frees the queue pairs under the
    // same lock. The holder allocated every queue pair above, and no port pool exists in a process with no network
    // card, so no other call changes the size of DPDK's heap until the last undo.
    let frames = unsafe { Linux::new(custody.env.registrations(), Arc::default()) };
    let ranges = Drives {
        frames,
        host: custody.host,
        clock: custody.clock,
        bytes: custody.bytes,
    };
    let (ran, served) = match owners::run(&ranges, drive, owners, loads, load) {
        Ok(ran) => ran,
        Err(why) => {
            std::mem::forget((registration, stage));
            return (Err(why.clone()), End::Kept(why));
        }
    };
    let watchdog = match Watchdog::arm(TEARDOWN, Arc::new(Unreachable)) {
        Ok(watchdog) => watchdog,
        Err(error) => {
            std::mem::forget((ran, registration));
            return (
                Ok(served),
                End::Kept(format!("the undo's watchdog: {error}")),
            );
        }
    };
    // The environment was allowed the controller alone, so the process holds no network function to show stopped.
    match several::close(ran, || Ok(()), registration, &watchdog, None) {
        Closed::Released { .. } => {
            super::gate::shown();
            (Ok(served), End::Whole)
        }
        Closed::Kept { held, drive, left, .. } => {
            std::mem::forget((drive, left));
            watchdog.disarm();
            (Ok(served), End::Kept(held.to_string()))
        }
    }
}
}
