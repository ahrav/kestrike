//! One warm recovery cycle of a class-bound recovery package over any [`Disk`]. Tenure one fills and reads back a
//! bounded set of objects, captures them, and writes its checkpoint through its own unit commands; the package's fault
//! ends that incarnation; tenure two, a new storage whose index starts empty, attaches the same media under a later
//! session with the warm source that names the checkpoint and a harness-built coverage copy holding an INVALIDATE of
//! [`COVERED`], loads to `Live`, reads every object tenure one filled, and then takes fill reservations.
//!
//! A [`Rig`] supplies the device, the fault and how long one operation may wait. The [`Simulated`] rig runs the cycle
//! over the simulated device in every lane, an uncredited proxy; the SPDK rig of the volume hardware cases runs the
//! same cycle on a bound EBS volume. The caller supplies each tenure's authority, a fixture authority under a session
//! above every earlier one, and the harness builds the shard record and the coverage copy: the same-host restart
//! sequence that mints a recovered tenure's authority and its fenced coverage runs over the simulated reservation card
//! alone, in the takeover history world, so a pass here shows the warm load, the allocator and the coverage check on
//! the device and leaves the restart's record checks, its bump, its Reports and the acknowledgement of the INVALIDATE
//! to that world.
//!
//! [`judge`] holds a cycle to the retained set S, every captured object other than [`COVERED`], the object the
//! fixture's INVALIDATE names; S is fixed by the workload whatever coverage copy a treatment builds. Each member of S
//! is served its exact bytes, the covered object misses, the load omits exactly one entry and installs every member of
//! S, and fill reservations occupy units disjoint from the served objects' units. The load reports the account of its
//! slot and no cause of a refusal, the covered object alone misses, and the storage takes a new reader behind it: the
//! cycle registers one reader ahead of the load and asks for two free records first. A miss of a member of S fails
//! retention whatever else served, so a cold attach, which serves nothing, fails.
//!
//! A [`Workload`] names what the tenures fill. That of the package cases captures every object and journals none; one
//! with journaled groups opens the tenure's suffix log behind the checkpoint, and tenure two replays it. [`judged`]
//! holds any workload's cycle to what its load owes, a refusal among the ends it can owe, and the module `damage`
//! runs the cycle over a unit that is damaged between the two tenures.
//!
//! Once its fill reservations drop, tenure two takes its residual inventory from the pool report: the filling slots,
//! reserved bytes, pending marks, escrowed units and quarantined slots, each against a zero baseline, the resident
//! slots against the entries the load installed, and the retired slots against the fill reservations the cycle
//! dropped. `judge` requires every residual to read zero. The retired bytes of the dropped reservations and the pool's
//! waste are printed beside the residuals. [`witness`], [`residuals`] and
//! [`persisted`] format the three lines each hardware case prints and the package profiles declare, in the shapes
//! the tools crate's `recovery_packages` library parses; `scripts/recovery-package-lines.json` holds one fixed instance of each
//! line, which the formatters and the package judge's tests both read.

#[cfg(test)]
use std::ops::Range;
use std::time::Duration;
#[cfg(test)]
use std::time::Instant;

#[cfg(test)]
use super::super::super::checkpoint::{PossiblyNamed, StagedCheckpoint};
#[cfg(test)]
use super::super::super::device::sim::{Media, QuiesceMode, SimControl, media};
#[cfg(test)]
use super::super::super::ledger::EngineBudget;
#[cfg(test)]
use super::super::super::lookup::LookupError;
#[cfg(test)]
use super::super::super::lookup_tests::lookup;
#[cfg(test)]
use super::super::super::publication_tests::{DEADLINE, payload as with_metadata, reserved};
#[cfg(test)]
use super::super::super::publish_tests::{TRIES, budget, key};
#[cfg(test)]
use super::super::super::record::Crc32c;
#[cfg(test)]
use super::super::super::recovery::Session;
#[cfg(test)]
use super::super::super::recovery::capture_tests::drain;
#[cfg(test)]
use super::super::super::recovery::checkpoint::{Checkpoint, UnitDamage};
#[cfg(test)]
use super::super::super::recovery::{CaptureEntry, LoadCause, LoadRefusal, delta, session_at};
#[cfg(test)]
use super::super::super::store_tests::record;
use super::super::super::test_platform::TestPlatform;
#[cfg(test)]
use super::super::super::volume_fixture::{BUFFER, open_stepping, pools_with};
#[cfg(test)]
use super::super::super::volume_fixture::{
    MEDIA, ample_io, close_and_release, device_byte, fenced, record_bytes,
};
#[cfg(test)]
use super::super::super::volume_fixture::{attach_granted, step};
#[cfg(test)]
use super::super::super::writable::WritableFill;
#[cfg(test)]
use super::super::super::{BufferArena, ExtentLease, ReadStatus, Registration, Storage};
use super::super::super::{Disk, ReadEvent, ServingAuthority, Volume};
#[cfg(test)]
use super::super::super::{
    MetadataOutcome, QuiesceStatus, Quiesced, RegisterError, ReserveError, WorkBudget,
};
#[cfg(test)]
use super::super::checkpoint::UnitDone;
#[cfg(test)]
use super::super::report::WarmReport;
#[cfg(test)]
use super::HOLD_SKIPS_RESTORE;
use super::WarmSource;
#[cfg(test)]
use super::sim_tests::{SUFFIX_LIMITS, layout, storage};
#[cfg(test)]
use super::tests::live;
use crate::failover::records::NamedCheckpoint;
#[cfg(test)]
use crate::failover::records::{Ancestry, ShardRecord, Suffix};
#[cfg(test)]
use crate::index::ShardIndex;
#[cfg(test)]
use crate::net::ownership::ShardGeneration;

#[cfg(test)]
#[path = "warm_cycle_damage_tests.rs"]
pub(crate) mod damage;

/// Tenure one fills objects `1..=OBJECTS`, keyed [`key`].
#[cfg(test)]
pub(crate) const OBJECTS: u8 = 24;
/// The object the fixture's INVALIDATE names, which the warm treatment's coverage copy holds.
#[cfg(test)]
pub(crate) const COVERED: u8 = 5;
/// The capture identity tenure one's checkpoint carries.
#[cfg(test)]
const CAPTURE: u32 = 9;
/// A byte of a record's header, which the record's checks cover.
#[cfg(test)]
const HEADER_BYTE: usize = 8;
/// The controller-reset hardware case, whose profile `cr1-controller-reset` declares the witnesses this module formats.
#[cfg(test)]
const RESET_CASE: &str = "storage::device::spdk::hardware_tests::warm_cycle::a_controller_reset_after_a_quiesced_close_keeps_the_retained_set_warm";
/// The process-kill hardware case, whose profile `pk1-process-kill` declares the witnesses this module formats.
#[cfg(test)]
const KILL_CASE: &str = "storage::device::spdk::hardware_tests::warm_cycle::a_killed_owner_keeps_the_retained_set_warm_for_its_restart";

/// The message with which `run` fails.
///
/// # Panics
///
/// When `run` passes.
#[cfg(test)]
fn failure<T>(run: impl FnOnce() -> T) -> String {
    let run = std::panic::AssertUnwindSafe(run);
    let caught = std::panic::catch_unwind(run).map(|_| ());
    let caught = caught.expect_err("the case lets a wrong state pass");
    let message = caught.downcast::<String>().map(|message| *message);
    message.unwrap_or_else(|other| other.downcast::<&str>().unwrap().to_string())
}

/// Object `n`'s payload: four metadata bytes, the key's first four, then a 40-byte body of `n`.
#[cfg(test)]
pub(crate) fn payload(n: u8) -> Vec<u8> {
    with_metadata(&key(n), &[n; 40])
}

/// What tenure one fills, and what the harness does to its history in a store's place.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Workload {
    /// The objects filled ahead of the capture, in the order of their fills.
    pub(crate) captured: Vec<u8>,
    /// The objects filled behind the checkpoint's writes: the INSERT records of one group leave in one journal
    /// command. A tenure with no group opens no suffix log.
    pub(crate) journaled: Vec<Vec<u8>>,
    /// How many of the groups, from the first, the harness certifies as a store's answer would.
    pub(crate) certified: usize,
    /// The object the fixture's INVALIDATE names.
    pub(crate) covered: u8,
}

#[cfg(test)]
impl Workload {
    /// The package cases' workload: [`OBJECTS`] objects in key order, [`COVERED`] covered, and no journal.
    fn standing() -> Self {
        Self {
            captured: (1..=OBJECTS).collect(),
            journaled: Vec::new(),
            certified: 0,
            covered: COVERED,
        }
    }

    /// Every object tenure one fills, in key order.
    pub(crate) fn objects(&self) -> Vec<u8> {
        let mut objects = self.captured.clone();
        objects.extend(self.journaled.iter().flatten());
        objects.sort_unstable();
        objects
    }

    /// S: the filled objects other than the covered one, in key order.
    pub(crate) fn eligible(&self) -> Vec<u8> {
        let mut eligible = self.objects();
        eligible.retain(|&n| n != self.covered);
        eligible
    }
}

/// S of the package cases' workload.
#[cfg(test)]
fn eligible() -> Vec<u8> {
    Workload::standing().eligible()
}

#[cfg(test)]
pub(crate) fn arena_on<P: super::super::super::Platform>(platform: P) -> BufferArena<P> {
    pools_with(platform, (4, BUFFER), (9, BUFFER), BUFFER, 2)
}

/// A tenure's volume over the rig's driver.
pub(crate) type RigVolume<'s, 'a, D> = Volume<'s, 'a, TestPlatform, D>;

/// How long one operation of the cycle waits before the cycle fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the measure build waits by wall time alone")
)]
pub(crate) enum Patience {
    /// At most this many device steps, for a device whose commands progress only on its steps.
    Polls(usize),
    /// Until this much wall time has passed, for a device whose commands complete in real time.
    Wall(Duration),
}

impl Patience {
    /// Whether the operation may take another step after `polls` steps over `elapsed`.
    pub(crate) fn allows(self, polls: usize, elapsed: Duration) -> bool {
        match self {
            Self::Polls(most) => polls < most,
            Self::Wall(most) => elapsed < most,
        }
    }
}

/// The class-bound recovery package whose fault ends tenure one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(test)]
pub(crate) enum Fault {
    /// The volume closes and releases its driver, and the controller is disabled until the driver proves the
    /// stop.
    ControllerReset,
    /// The process-kill control: the owner's incarnation ends without quiesce, its volume attached.
    ProcessDeath,
}

/// The device and the fault of one recovery package.
pub(crate) trait Rig<'a> {
    type Disk: Disk;

    /// How long each operation of the cycle waits on this rig's device.
    const PATIENCE: Patience;

    /// Attaches `storage`'s volume over a fresh driver of the rig's media under `authority`.
    #[cfg(test)]
    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk>;

    /// Runs the device and then the volume once, collecting the volume's read events in `out`.
    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>);

    fn read_failure(&self) -> Option<String> {
        None
    }

    /// The package's fault, which ends tenure one's incarnation after its checkpoint `captured` is written; its index
    /// ends with its storage. A rig whose fault ends the process does not return.
    #[cfg(test)]
    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Captured);

    /// Closes the recovered tenure's volume and releases its driver.
    #[cfg(test)]
    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>);
}

/// What tenure one wrote before its fault: the checkpoint and how many entries it captured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Captured {
    pub(crate) named: NamedCheckpoint,
    pub(crate) entries: usize,
}

impl Captured {
    /// The report line a tenure that runs in another process prints, which [`parse`](Self::parse) reads back.
    pub(crate) fn line(&self) -> String {
        let NamedCheckpoint {
            slot,
            session,
            capture,
            units,
        } = self.named;
        format!(
            "captured slot {slot} session {session} capture {capture} units {units} entries {}",
            self.entries
        )
    }

    /// The value whose [`line`](Self::line) is exactly `line`, or `None` for any other line.
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let mut words = line.strip_prefix("captured ")?.split(' ');
        let mut field = |name: &str| -> Option<u64> {
            (words.next()? == name).then_some(())?;
            words.next()?.parse().ok()
        };
        let slot = u32::try_from(field("slot")?).ok()?;
        let session = field("session")?;
        let capture = u32::try_from(field("capture")?).ok()?;
        let units = u32::try_from(field("units")?).ok()?;
        let entries = usize::try_from(field("entries")?).ok()?;
        let captured = Self {
            named: NamedCheckpoint {
                slot,
                session,
                capture,
                units,
            },
            entries,
        };
        (captured.line() == line).then_some(captured)
    }
}

/// What tenure one left on its volume, as its own writers report it.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Wrote {
    pub(crate) captured: Captured,
    /// The captured entries in the pass's order, which is the order of the checkpoint's rows.
    pub(crate) entries: Vec<CaptureEntry>,
    /// The suffix as the tenure's log held it ahead of the close, and the LSNs of each of its commands.
    pub(crate) suffix: Option<Suffix>,
    pub(crate) commands: Vec<Range<u64>>,
    /// The end up to which the volume counted its journal as certified.
    pub(crate) certified_to: u64,
}

/// How tenure two treats the record: the warm load, or one of the four controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(test)]
pub(crate) enum Treatment {
    /// The warm load: the warm source names the checkpoint and the coverage copy holds the INVALIDATE of the
    /// workload's covered object.
    Warm,
    /// Control: tenure two attaches with no warm source, the treatment of an actual volume loss.
    Cold,
    /// Control: the coverage copy loses the INVALIDATE of the covered object.
    CoverageDropped,
    /// Control: the warm load, with the first fill reservation at `Live` held open across the residual inventory.
    HeldFill,
    /// Control: the warm load, with every reader record but the cycle's first taken ahead of it, so that the storage
    /// takes no new reader behind it.
    ReadersTaken,
}

/// The recovered tenure's residual inventory: each measured quantity less what the cycle accounts for, so a leak
/// reads positive and a shortfall reads negative. The resident slots count against the entries the warm load
/// installed, the retired slots against the fill reservations the cycle dropped, and every other quantity against
/// zero.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg(test)]
pub(crate) struct Residuals {
    pub(crate) filling: i64,
    pub(crate) reserved_bytes: i64,
    pub(crate) pending_marks: i64,
    pub(crate) escrow_units: i64,
    pub(crate) quarantined: i64,
    pub(crate) resident_slots: i64,
    pub(crate) retired_slots: i64,
}

#[cfg(test)]
impl Residuals {
    /// Each residual under the name the residual line prints it with, in the line's order.
    fn named(&self) -> [(&'static str, i64); 7] {
        [
            ("filling", self.filling),
            ("reserved-bytes", self.reserved_bytes),
            ("pending-marks", self.pending_marks),
            ("escrow-units", self.escrow_units),
            ("quarantined", self.quarantined),
            ("resident-slots", self.resident_slots),
            ("retired-slots", self.retired_slots),
        ]
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg(test)]
pub(crate) struct Retirement {
    pub(crate) bytes: u64,
    pub(crate) waste: u64,
}

/// What tenure two served.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg(test)]
pub(crate) struct Retained {
    /// Objects served their exact bytes, in key order, the covered one included when it served.
    pub(crate) served: Vec<u8>,
    /// Objects whose read failed the exact-bytes check, each with the status its read ended with: `Complete` marks a
    /// read that completed with other bytes.
    pub(crate) wrong: Vec<(u8, ReadStatus)>,
    /// Objects whose lookup gave no object, in key order, each with the reason that the lookup gave.
    pub(crate) missed: Vec<(u8, LookupError)>,
    /// How the storage answered the registration of one more reader behind the load.
    pub(crate) reader: Result<(), RegisterError>,
    /// The bytes of every member of S in `served`.
    pub(crate) bytes: u64,
    /// The payload bytes of every member of S.
    pub(crate) eligible_bytes: u64,
    /// Slot units the warm load found damaged or could not read.
    pub(crate) damaged_units: u32,
    /// Fill reservations taken at `Live` until the payload filled, and those whose units overlap a served object's.
    pub(crate) reserved: usize,
    pub(crate) overlapping: usize,
    /// Why the storage gave no further fill reservation behind those.
    pub(crate) unreserved: ReserveError,
    /// From the start of tenure two's attach to the end of its first exact read.
    pub(crate) first_hit: Option<Duration>,
    /// The warm load's omitted and installed entries. `omitted` also counts an entry whose portable deadline lies at or
    /// below the earliest bound of the load's reading, less one second on a stepped scale; any other entry the load
    /// reads expired counts in `installed`.
    pub(crate) omitted: u64,
    pub(crate) installed: u64,
    pub(crate) session: u64,
    pub(crate) checkpoint_session: u64,
    /// The inventory taken once the fill reservations dropped, before the reader and the volume close.
    pub(crate) residuals: Residuals,
    pub(crate) retirement: Retirement,
    pub(crate) load: Load,
}

/// How the attach of tenure two ended, and its account of what it lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(test)]
pub(crate) struct Load {
    pub(crate) outcome: MetadataOutcome,
    pub(crate) report: WarmReport,
}

#[cfg(test)]
impl Load {
    /// A load that opened, lost nothing and recorded its slot's account.
    fn whole() -> Self {
        Self {
            outcome: MetadataOutcome::Open,
            report: WarmReport {
                slot_version: Some(0),
                ..WarmReport::default()
            },
        }
    }
}

/// What the load of a cycle owes beyond its [`Workload`]: the standing cycle owes [`Owed::default`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg(test)]
pub(crate) struct Owed {
    /// The load refuses as `StaleWrite` of the cause `Saved` and installs nothing; otherwise it opens.
    pub(crate) refuses: bool,
    /// The one slot unit that fails its chunk check.
    pub(crate) failed_unit: Option<u32>,
    /// The objects that an open load loses with that unit, in key order.
    pub(crate) lost: Vec<u8>,
    /// The suffixes whose first hole is damage.
    pub(crate) damaged_suffixes: u32,
}

#[cfg(test)]
impl Owed {
    /// The objects a cycle of `workload` serves, in key order; every other one misses.
    pub(crate) fn hits(&self, workload: &Workload) -> Vec<u8> {
        let mut hits = workload.eligible();
        hits.retain(|n| !self.refuses && !self.lost.contains(n));
        hits
    }

    /// The objects of a cycle of `workload` that owe no hit, in key order.
    pub(crate) fn misses(&self, workload: &Workload) -> Vec<u8> {
        let hits = self.hits(workload);
        let mut misses = workload.objects();
        misses.retain(|n| !hits.contains(n));
        misses
    }

    /// The entries an open load omits for the INVALIDATE: the covered object's, unless the damage took it.
    pub(crate) fn omitted(&self, workload: &Workload) -> u64 {
        u64::from(!self.lost.contains(&workload.covered))
    }
}

/// Tenure one of the package cases' workload, [`wrote`] by its checkpoint alone.
#[cfg(test)]
pub(crate) fn before<'a, R: Rig<'a>>(rig: &mut R, authority: ServingAuthority) -> Captured {
    wrote(rig, authority, &Workload::standing()).captured
}

/// Tenure one: attaches cold under `authority` carrying [`layout`], which the attach binds, fills the workload's
/// captured objects and reads each back, captures them, writes the checkpoint under that layout, journals the
/// workload's groups, and hands the live volume to the rig's fault.
#[cfg(test)]
pub(crate) fn wrote<'a, R: Rig<'a>>(
    rig: &mut R,
    authority: ServingAuthority,
    workload: &Workload,
) -> Wrote {
    let storage = storage(1);
    let (tenure, session) = (authority.session().shard(), authority.session().get());
    let mut volume = rig.attach(&storage, authority.laid_out(layout()));
    let mut out = Vec::with_capacity(16);
    open(rig, &mut volume, &mut out);
    for &n in &workload.captured {
        let lease = publish(rig, &storage, &mut volume, n, &mut out);
        reads_back(rig, &mut volume, (n, lease), &mut out);
    }
    storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(&storage);
    assert_eq!(
        entries.len(),
        workload.captured.len(),
        "the pass captures every object"
    );
    let mut possible = PossiblyNamed::new((tenure, session), layout(), None);
    let checkpoint = Checkpoint {
        shard: tenure,
        session,
        capture: CAPTURE,
    };
    let mut stage = StagedCheckpoint::new(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        &mut possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    for unit in 0..stage.units().len() as u32 {
        volume
            .stage_unit_write(&possible, &mut stage, unit)
            .unwrap();
        let done = wait(
            R::PATIENCE,
            &format!("checkpoint unit {unit}'s write"),
            || {
                rig.step(&mut volume, &mut out);
                out.clear();
                volume.take_unit()
            },
        );
        assert_eq!(
            done,
            UnitDone::Written {
                slot: stage.slot(),
                unit,
                count: 1
            }
        );
    }
    let captured = Captured {
        named: stage.named(),
        entries: entries.len(),
    };
    let (suffix, commands) = match workload.journaled.is_empty() {
        true => (None, Vec::new()),
        false => journaled(rig, &storage, &mut volume, workload, &mut out),
    };
    let certified_to = volume.certified_to();
    drop(out);
    rig.fault(volume, captured);
    Wrote {
        captured,
        entries,
        suffix,
        commands,
        certified_to,
    }
}

/// Opens the tenure's suffix log at LSN 0 over the whole delta region of [`layout`], where a tenure's log opens
/// behind its first Publish, and journals each group of `workload`: the group's fills are written first and then
/// published with no step of the volume between them, so the volume's delta writer finds their records in one open
/// block and sends them in one command, which ends before the next group's first record. Returns the suffix as the
/// log records it and each command's LSNs.
#[cfg(test)]
fn journaled<'s, 'a, R: Rig<'a>>(
    rig: &mut R,
    storage: &'s Storage<TestPlatform>,
    volume: &mut RigVolume<'s, 'a, R::Disk>,
    workload: &Workload,
    out: &mut Vec<ReadEvent<'a>>,
) -> (Option<Suffix>, Vec<Range<u64>>) {
    let (shard, session) = (volume.tenure().shard(), volume.tenure().get());
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: delta::blocks(&layout()),
    };
    let block = (Crc32c::detect(), shard);
    let opened = storage.with_suffix(|log| log.open(block, (SUFFIX_LIMITS, &layout()), own, 0));
    assert_eq!(opened, Ok(true), "the tenure's suffix log opens");
    let ends = || {
        let ends = storage.with_suffix(|log| (log.durable(), log.head(), log.idle()));
        ends.expect("the log is free between steps")
    };
    let mut commands = Vec::new();
    for (at, group) in workload.journaled.iter().enumerate() {
        let (from, _, _) = ends();
        let fills: Vec<_> = (group.iter())
            .map(|&n| (n, filled(rig, storage, volume, n, out)))
            .collect();
        let leases: Vec<_> = (fills.into_iter())
            .map(|(n, fill)| (n, published(storage, volume, fill)))
            .collect();
        let end = wait(
            R::PATIENCE,
            &format!("the journal command from {from}"),
            || {
                rig.step(volume, out);
                out.clear();
                let (durable, head, idle) = ends();
                (idle && durable == head).then_some(head)
            },
        );
        if at < workload.certified {
            storage.with_suffix(|log| log.certified(end)).unwrap();
            volume.certify_to(end);
        }
        commands.push(from..end);
        for read in leases {
            reads_back(rig, volume, read, out);
        }
    }
    let suffix = storage.with_suffix(|log| log.recorded()).unwrap();
    (Some(suffix), commands)
}

/// Reads object `n` back through `lease` and holds it to its payload.
#[cfg(test)]
fn reads_back<'s, 'a, R: Rig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'s, 'a, R::Disk>,
    (n, lease): (u8, ExtentLease<'s, TestPlatform>),
    out: &mut Vec<ReadEvent<'a>>,
) {
    let (bytes, status) = read(rig, volume, lease, out);
    assert_eq!(status, ReadStatus::Complete, "object {n} reads back");
    assert!(bytes == payload(n), "object {n} reads back exact");
}

/// The shard record a tenure of `session` recovers from: the fixture's record naming `captured`'s checkpoint and
/// `suffix`, with the cut where that suffix starts, or at LSN 0 without one.
#[cfg(test)]
pub(crate) fn recorded(
    session: &Session,
    captured: Captured,
    suffix: Option<Suffix>,
) -> ShardRecord {
    ShardRecord {
        shard: session.shard(),
        generation: ShardGeneration::new(session.generation().get()).unwrap(),
        checkpoint: Some(captured.named),
        cut: suffix.map_or(0, |suffix| suffix.start),
        ancestry: Ancestry::new(suffix.as_slice()).unwrap(),
        ..record()
    }
}

/// Tenure two of the package cases' workload, [`recovered`] from the checkpoint alone.
///
/// # Panics
///
/// When the load ends other than open.
#[cfg(test)]
pub(crate) fn after<'a, R: Rig<'a>>(
    rig: &mut R,
    authority: ServingAuthority,
    captured: Captured,
    treatment: Treatment,
) -> Retained {
    let record = recorded(authority.session(), captured, None);
    let retained = recovered(rig, authority, (&record, &Workload::standing()), treatment);
    assert_eq!(
        retained.load.outcome,
        MetadataOutcome::Open,
        "the warm load commits: {:?}",
        retained.load.report
    );
    retained
}

/// The cycle's first reader of `storage`, registered ahead of the load, once a second one was registered beside it and
/// gave its record back: the cycle asks for one more reader behind the load, and with no free record left a sound load
/// would fail that rule.
///
/// # Panics
///
/// When `storage` does not hold two free reader records.
#[cfg(test)]
fn first_reader(storage: &Storage<TestPlatform>) -> Registration<'_, TestPlatform> {
    let (first, second) = (storage.register(), storage.register());
    assert!(
        first.is_ok() && second.is_ok(),
        "the storage holds two free reader records ahead of the cycle's first reader"
    );
    first.unwrap()
}

/// Tenure two: attaches a new storage over the same media under `authority`, as `treatment` builds it from `record`,
/// loads, reaches `Live` where the load opens, and looks up and reads every object of `workload` whether it opened or
/// refused. One reader is registered ahead of the load and one more behind it, which looks the objects up where the
/// storage takes it; a refused load closes the storage to new readers, and there the first one does.
///
/// # Panics
///
/// When `record` gives no warm source for a treatment that loads warm, or when the storage has no two free reader
/// records ahead of the load.
#[cfg(test)]
pub(crate) fn recovered<'a, R: Rig<'a>>(
    rig: &mut R,
    mut authority: ServingAuthority,
    (record, workload): (&ShardRecord, &Workload),
    treatment: Treatment,
) -> Retained {
    let storage = storage(1);
    let session = authority.session().get();
    let named = record.checkpoint.expect("the record names the checkpoint");
    assert!(
        session > named.session,
        "the recovered tenure's session is above the checkpoint's"
    );
    let coverage = match treatment {
        Treatment::Warm | Treatment::HeldFill | Treatment::ReadersTaken => {
            Some(fenced(&[key(workload.covered)]))
        }
        Treatment::CoverageDropped => Some(fenced(&[])),
        Treatment::Cold => None,
    };
    if let Some(coverage) = &coverage {
        let source = WarmSource::new(record, layout(), authority.session(), coverage);
        authority.warm = source.map(Box::new);
        assert!(
            authority.warm.is_some(),
            "the record gives a warm source of its checkpoint"
        );
    }
    let eligible = workload.eligible();
    let eligible_bytes = eligible.iter().map(|&n| payload(n).len() as u64).sum();
    let started = Instant::now();
    let mut volume = rig.attach(&storage, authority);
    let mut early = first_reader(&storage);
    let taken: Vec<_> = match treatment {
        Treatment::ReadersTaken => std::iter::from_fn(|| storage.register().ok()).collect(),
        Treatment::Warm | Treatment::Cold | Treatment::CoverageDropped | Treatment::HeldFill => {
            Vec::new()
        }
    };
    let mut out = Vec::with_capacity(16);
    match coverage {
        None => open(rig, &mut volume, &mut out),
        Some(_) => {
            wait(R::PATIENCE, "the warm load", || {
                if volume.readiness().initializing() {
                    rig.step(&mut volume, &mut out);
                    out.clear();
                }
                (!volume.readiness().initializing()).then_some(())
            });
            if volume.metadata_outcome() == MetadataOutcome::Open {
                live(&storage, &mut volume);
            }
        }
    }
    let load = Load {
        outcome: volume.metadata_outcome(),
        report: volume.recovery_report().warm,
    };
    let (mut late, answer) = match storage.register() {
        Ok(reader) => (Some(reader), Ok(())),
        Err(refused) => (None, Err(refused)),
    };
    let reader = late.as_mut().unwrap_or(&mut early);
    let warm = &load.report;
    let damaged_units = warm.failed_units + warm.unread_units;
    let mut retained = Retained {
        eligible_bytes,
        served: Vec::new(),
        wrong: Vec::new(),
        missed: Vec::new(),
        reader: answer,
        bytes: 0,
        damaged_units,
        reserved: 0,
        overlapping: 0,
        unreserved: ReserveError::PayloadFull,
        first_hit: None,
        omitted: warm.omitted.saturating_add(warm.expired),
        installed: warm.installed,
        session,
        checkpoint_session: named.session,
        residuals: Residuals::default(),
        retirement: Retirement::default(),
        load,
    };
    let open = load.outcome == MetadataOutcome::Open;
    let mut held = Vec::new();
    for n in workload.objects() {
        match lookup(reader, &key(n), 4) {
            Ok(lease) => {
                let locator =
                    storage.live_pool().unwrap().records()[lease.id().slot_index()].locator();
                let (bytes, status) = read(rig, &mut volume, lease, &mut out);
                if status == ReadStatus::Complete && bytes == payload(n) {
                    retained.first_hit.get_or_insert_with(|| started.elapsed());
                    if eligible.contains(&n) {
                        retained.bytes += bytes.len() as u64;
                    }
                    retained.served.push(n);
                    held.push(units(locator));
                } else {
                    retained.wrong.push((n, status));
                }
            }
            Err(reason @ LookupError::Missing) => retained.missed.push((n, reason)),
            Err(reason @ LookupError::Closed) if !open => retained.missed.push((n, reason)),
            Err(other) => panic!("object {n}: {other:?}"),
        }
    }
    if open {
        storage.readiness.opened();
    }
    let mut reservations = Vec::new();
    retained.unreserved = loop {
        match storage.reserve(Some(0), Some(100), &mut WorkBudget::new(1 << 20)) {
            Ok(reservation) => {
                let (start, end) = units(reservation.locator());
                retained.overlapping +=
                    usize::from(held.iter().any(|&(s, e)| s < end && start < e));
                reservations.push(reservation);
            }
            Err(
                reason @ (ReserveError::PayloadFull
                | ReserveError::ObjectSlotsFull
                | ReserveError::CleanReserve),
            ) => {
                break reason;
            }
            Err(reason) if !open => break reason,
            Err(other) => panic!("a fill reservation at Live: {other:?}"),
        }
        assert!(reservations.len() <= 256, "the payload fills");
    };
    retained.reserved = reservations.len();
    let held_fill = match treatment {
        Treatment::HeldFill => reservations.drain(..1).next(),
        Treatment::Warm
        | Treatment::Cold
        | Treatment::CoverageDropped
        | Treatment::ReadersTaken => None,
    };
    let dropped = reservations.len() as u64;
    drop(reservations);
    (retained.residuals, retained.retirement) = inventory(&storage, retained.installed, dropped);
    drop((held_fill, early, late, taken, out));
    rig.close(volume);
    retained
}

/// A harness outside the volume module can supply a [`WarmSource`] built from its own `ShardRecord` for attachment;
/// the volume module controls access to `ServingAuthority::warm`.
pub(crate) fn warmed(mut authority: ServingAuthority, source: WarmSource) -> ServingAuthority {
    authority.warm = Some(Box::new(source));
    authority
}

pub(crate) fn install_run() -> usize {
    super::INSTALL_RUN
}

/// The second tenure uses the first tenure's checkpoint as its warm source. The tuple holds the fullest lane's
/// pending entries before one install tick, the slots that tick makes resident, the entries pending after it, and
/// whether the load is then at its publication stage.
#[cfg(test)]
pub(crate) fn install_tick() -> (usize, usize, usize, bool) {
    let arena = arena_on(TestPlatform::heap(4096));
    let mut rig = Simulated::new(&arena, Fault::ControllerReset);
    let captured = before(&mut rig, ServingAuthority::fixture_under(session_at(3, 2)));
    let mut authority = ServingAuthority::fixture_under(session_at(3, 3));
    let storage = storage(1);
    let record = ShardRecord {
        generation: ShardGeneration::new(authority.session().generation().get()).unwrap(),
        checkpoint: Some(captured.named),
        cut: 0,
        ancestry: Ancestry::new(&[]).unwrap(),
        ..record()
    };
    let coverage = fenced(&[key(COVERED)]);
    let source = WarmSource::new(&record, layout(), authority.session(), &coverage);
    authority.warm = source.map(Box::new);
    let mut volume = rig.attach(&storage, authority);
    let mut out = Vec::with_capacity(16);
    let at = |volume: &RigVolume<'_, '_, _>, stage| super::tests::stage(volume) == Some(stage);
    wait(Simulated::PATIENCE, "the install stage", || {
        if !at(&volume, super::Stage::Install) {
            rig.step(&mut volume, &mut out);
            out.clear();
        }
        at(&volume, super::Stage::Install).then_some(())
    });
    let pending = |volume: &RigVolume<'_, '_, _>| -> Vec<usize> {
        let warm = volume.metadata.warm.as_ref().expect("a staged warm load");
        let entries = |lane| {
            let runs = super::lane_runs(&warm.converted, &warm.merges[lane], warm.split, lane);
            runs.iter().map(|run| run.len()).sum()
        };
        (0..warm.split.lanes).map(entries).collect()
    };
    let lane = pending(&volume).into_iter().max().unwrap_or(0);
    let resident = super::tests::resident(&storage);
    volume.warm_step();
    let installed = super::tests::resident(&storage) - resident;
    let left = pending(&volume).into_iter().sum();
    let publishing = at(&volume, super::Stage::Publish);
    drop(out);
    rig.close(volume);
    (lane, installed, left, publishing)
}

/// The bytes an attach charges for the arrays that the storage's read operations alone size: the read records, the
/// ready set and the waiting set. Every attach of a storage with `read_ops` read operations charges at least this
/// sum, so a harness outside the volume module bounds an attach's charge from below by that count alone.
pub(crate) fn read_arrays(read_ops: u32) -> usize {
    use super::super::read::ReadRecord;
    use super::super::ready::{SlotSet, WaitingSet};
    crate::records::Records::<ReadRecord<'_>>::metadata_bytes(read_ops)
        .saturating_add(SlotSet::metadata_bytes(read_ops))
        .saturating_add(WaitingSet::metadata_bytes(read_ops))
}

/// The pool's residuals against the cycle's account, with `installed` the entries the warm load installed, and its
/// retirement counts.
#[cfg(test)]
fn inventory(
    storage: &Storage<TestPlatform>,
    installed: u64,
    dropped: u64,
) -> (Residuals, Retirement) {
    let pool = storage.pool_report().expect("a live pool");
    let ledger = pool.ledger.expect("an unpoisoned pool");
    let signed = |value: u64| i64::try_from(value).expect("a ledger count fits i64");
    let residuals = Residuals {
        filling: signed(ledger.slots.filling as u64),
        reserved_bytes: signed(ledger.raw.reserved as u64),
        pending_marks: signed(pool.pending_marks as u64),
        escrow_units: signed(pool.escrow_units),
        quarantined: signed(ledger.slots.quarantined as u64),
        resident_slots: signed(ledger.slots.resident as u64) - signed(installed),
        retired_slots: signed(ledger.slots.retired as u64) - signed(dropped),
    };
    let retirement = Retirement {
        bytes: ledger.raw.retired as u64,
        waste: ledger.raw.waste as u64,
    };
    (residuals, retirement)
}

/// Holds tenure two of the package cases' workload, whose load owes no loss, to [`judged`].
#[cfg(test)]
pub(crate) fn judge(retained: &Retained) -> Result<(), &'static str> {
    judged(retained, &Workload::standing(), &Owed::default())
}

/// The rule a cycle of `workload` broke, or `Ok` when tenure two's load ended as `owed` states and served every
/// object that `owed` leaves its exact bytes and no other.
///
/// Where the load owes a refusal, an open names the wrong recovery by what it installed: `OpensWithNothingInstalled`,
/// `DamageTakenAsWhole` when it installed every member of S, and `DamageTakenAsTail` when it installed some. Then
/// `RefusalClass` stands for another refusal or cause, `RefusedLoadServes` for an object served behind it,
/// `RefusedLoadInstalls` for an entry, and `RefusedLoadAdmits` for a storage that gave a new reader or a fill
/// reservation behind it, or denied one of them for another reason than its closed admission.
///
/// Where the load owes an open, `LoadOpens` stands for any other end, `LiveTakesNewReader` for a storage that took no
/// new reader behind it, `CoveredObjectMisses` when the covered object served, `ExactBytes` when a read returned
/// other bytes, `FailedUnitEntryInstalled` when an object with a row on the failed unit served, `RetainedSetServed`
/// when any other member of S missed, `LoadCounts` when the load omitted or installed other than `owed` leaves, and
/// `OpenReportsNoCause` when it reported a refusal's cause. The load's counts show how many entries it omitted; the
/// covered object's miss shows which. `DisjointAllocation` stands for a reservation that overlapped a served object's
/// units and for zero reservations. A load that lost a unit writes no fill before its first Publish, so the rule asks
/// nothing of the reservations that the cycle takes there.
///
/// Both ends owe a miss of each object that `owed` leaves no hit and of no other, `MissesStand`, each by a lookup that
/// found no object where the load opened and by one that read admission closed behind a refusal. Both owe the account
/// of the loaded slot, `AccountStands`, and of the loss, `FailedUnits`, `DamagedSuffixes` and `NothingWithheld`, and
/// every residual at zero, `ResidualsZero`. `NothingWithheld` reads the slot's count of withheld entries: no field of
/// the report gives the journal's.
#[cfg(test)]
pub(crate) fn judged(
    retained: &Retained,
    workload: &Workload,
    owed: &Owed,
) -> Result<(), &'static str> {
    let Load { outcome, report } = &retained.load;
    let s = workload.eligible();
    if owed.refuses {
        match outcome {
            MetadataOutcome::Open if retained.installed == 0 => {
                return Err("OpensWithNothingInstalled");
            }
            MetadataOutcome::Open if retained.installed == s.len() as u64 => {
                return Err("DamageTakenAsWhole");
            }
            MetadataOutcome::Open => return Err("DamageTakenAsTail"),
            MetadataOutcome::Unloadable(LoadRefusal::StaleWrite)
                if report.cause == Some(LoadCause::Saved) => {}
            _ => return Err("RefusalClass"),
        }
        if !retained.served.is_empty() || !retained.wrong.is_empty() {
            return Err("RefusedLoadServes");
        }
        if retained.installed != 0 {
            return Err("RefusedLoadInstalls");
        }
        if retained.reader != Err(RegisterError::Closed)
            || retained.reserved != 0
            || retained.unreserved != ReserveError::Closed
        {
            return Err("RefusedLoadAdmits");
        }
    } else {
        if *outcome != MetadataOutcome::Open {
            return Err("LoadOpens");
        }
        if retained.reader.is_err() {
            return Err("LiveTakesNewReader");
        }
        if retained.served.contains(&workload.covered) {
            return Err("CoveredObjectMisses");
        }
        if !retained.wrong.is_empty() {
            return Err("ExactBytes");
        }
        if retained.served.iter().any(|n| owed.lost.contains(n)) {
            return Err("FailedUnitEntryInstalled");
        }
        let hits = owed.hits(workload);
        if retained.served != hits {
            return Err("RetainedSetServed");
        }
        if retained.omitted != owed.omitted(workload) || retained.installed != hits.len() as u64 {
            return Err("LoadCounts");
        }
        if report.cause.is_some() {
            return Err("OpenReportsNoCause");
        }
    }
    let reason = match owed.refuses {
        true => LookupError::Closed,
        false => LookupError::Missing,
    };
    let misses = owed.misses(workload).into_iter().map(|n| (n, reason));
    if !misses.eq(retained.missed.iter().copied()) {
        return Err("MissesStand");
    }
    // The slot's version is recorded with the account alone, so its absence tells an unrecorded count from a zero.
    if report.slot_version.is_none() {
        return Err("AccountStands");
    }
    let failed = owed.failed_unit.map(|unit| UnitDamage::Chunk { unit });
    if report.failed_units != u32::from(failed.is_some()) || report.first_damage != failed {
        return Err("FailedUnits");
    }
    if report.suffix_damage != owed.damaged_suffixes {
        return Err("DamagedSuffixes");
    }
    let unread = u64::from(report.unread_units) + report.suffix_unread;
    if unread + report.slot_withheld + report.expired != 0 {
        return Err("NothingWithheld");
    }
    let fills = !owed.refuses && failed.is_none();
    if fills && (retained.overlapping > 0 || retained.reserved == 0) {
        return Err("DisjointAllocation");
    }
    if retained.residuals != Residuals::default() {
        return Err("ResidualsZero");
    }
    Ok(())
}

/// The units `locator` names, as a half-open range.
#[cfg(test)]
fn units(locator: super::super::super::ExtentLocator) -> (u64, u64) {
    let start = locator.start_unit();
    (start, start + u64::from(locator.len_units()))
}

/// The retained-set witness line: the members of S served of S's size, the bytes served to members of S, the load's
/// counts, the first hit, the sessions, the fixture legs, and `episode`, the run's episode.
#[cfg(test)]
pub(crate) fn witness(retained: &Retained, episode: &str) -> String {
    let s = eligible();
    let members = (retained.served.iter()).filter(|n| s.contains(n)).count();
    let (unaffected, affected) = if retained.damaged_units == 0 {
        (retained.eligible_bytes.to_string(), "0".to_owned())
    } else {
        ("unmeasured".to_owned(), "unmeasured".to_owned())
    };
    format!(
        "retained S {members}/{} bytes {} wrong {} eligible-bytes {} unaffected-bytes {unaffected} affected-bytes {affected} damaged-units {} omitted {} installed {} covered-miss {} reserved {} overlapping {} first-hit-us {} session {:#x} over checkpoint session {:#x} authority fixture coverage harness episode {episode}",
        s.len(),
        retained.bytes,
        retained.wrong.len(),
        retained.eligible_bytes,
        retained.damaged_units,
        retained.omitted,
        retained.installed,
        !retained.served.contains(&COVERED),
        retained.reserved,
        retained.overlapping,
        retained
            .first_hit
            .map_or_else(|| "none".into(), |at| at.as_micros().to_string()),
        retained.session,
        retained.checkpoint_session,
    )
}

/// The residual line reports retirement counts alongside the residuals checked by `judge`.
#[cfg(test)]
pub(crate) fn residuals(retained: &Retained) -> String {
    let mut line = String::from("residual");
    for (name, value) in retained.residuals.named() {
        line.push_str(&format!(" {name} {value:+}"));
    }
    let Retirement { bytes, waste } = retained.retirement;
    line.push_str(&format!(" retired-bytes {bytes} waste {waste}"));
    line
}

/// The persisted-checkpoint witness line: tenure one's captured checkpoint, and the entries the warm load installed
/// and omitted from it.
#[cfg(test)]
pub(crate) fn persisted(captured: &Captured, retained: &Retained) -> String {
    format!(
        "persisted {} installed {} omitted {}",
        captured.line(),
        retained.installed,
        retained.omitted
    )
}

/// The reset fault witness: the controller's CC and CSTS registers after its disable, and tenure one's checkpoint.
#[cfg(test)]
pub(crate) fn reset_witness(cc: u32, csts: u32, captured: &Captured) -> String {
    format!(
        "controller-reset cc {cc:#x} csts {csts:#x} after {}",
        captured.line()
    )
}

/// The kill fault witness: the process SIGKILL ended, and the checkpoint it reported before.
#[cfg(test)]
pub(crate) fn kill_witness(pid: u32, captured: &Captured) -> String {
    format!("process-kill signal 9 pid {pid} after {}", captured.line())
}

/// Calls `attempt`, which steps the rig's device once when it yields `None`, until it yields a value.
///
/// # Panics
///
/// With `what` once the rig's [`Patience`] refuses another step.
#[cfg(test)]
fn wait<T>(patience: Patience, what: &str, mut attempt: impl FnMut() -> Option<T>) -> T {
    let (started, mut polls) = (Instant::now(), 0);
    while patience.allows(polls, started.elapsed()) {
        if let Some(done) = attempt() {
            return done;
        }
        polls += 1;
    }
    panic!(
        "{what} stayed unfinished after {polls} polls over {:?}",
        started.elapsed()
    )
}

/// Ticks the bootstrap until the volume reaches `Live`, formatting a volume the bootstrap reports `Unformatted`.
#[cfg(test)]
fn open<'a, R: Rig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'_, 'a, R::Disk>,
    out: &mut Vec<ReadEvent<'a>>,
) {
    let started = Instant::now();
    open_stepping(
        volume,
        |ticks| R::PATIENCE.allows(ticks, started.elapsed()),
        |volume| {
            rig.step(volume, out);
            out.clear();
        },
    );
}

/// Fills object `n`, publishes it, and services both index shards' fills.
#[cfg(test)]
fn publish<'s, 'a, R: Rig<'a>>(
    rig: &mut R,
    storage: &'s Storage<TestPlatform>,
    volume: &mut RigVolume<'s, 'a, R::Disk>,
    n: u8,
    out: &mut Vec<ReadEvent<'a>>,
) -> ExtentLease<'s, TestPlatform> {
    let fill = filled(rig, storage, volume, n, out);
    published(storage, volume, fill)
}

/// Writes object `n`'s record through a fill and returns the fill once every write of it succeeded.
#[cfg(test)]
fn filled<'s, 'a, R: Rig<'a>>(
    rig: &mut R,
    storage: &'s Storage<TestPlatform>,
    volume: &mut RigVolume<'s, 'a, R::Disk>,
    n: u8,
    out: &mut Vec<ReadEvent<'a>>,
) -> WritableFill<'s, 'a, TestPlatform> {
    let bytes = payload(n);
    let mut fill = reserved(storage, &key(n), &bytes[4..]).expect("a reservation");
    let mut taken = 0;
    wait(R::PATIENCE, &format!("object {n}'s writes"), || {
        let progress = fill.progress(volume);
        assert!(!progress.failed, "every write of object {n} succeeds");
        if progress.is_ready() {
            return Some(());
        }
        // A submit the volume refused leaves its segment staged; a receive of no bytes retries it.
        if let Ok(count) = fill.receive(volume, &bytes[taken..], &mut ample_io()) {
            taken += count;
        }
        rig.step(volume, out);
        out.clear();
        let progress = fill.progress(volume);
        assert!(!progress.failed, "every write of object {n} succeeds");
        progress.is_ready().then_some(())
    });
    fill
}

/// Publishes `fill`, whose writes all succeeded, with no step of the volume, and services both index shards' fills.
#[cfg(test)]
fn published<'s, 'a, D: Disk>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut RigVolume<'s, 'a, D>,
    fill: WritableFill<'s, 'a, TestPlatform>,
) -> ExtentLease<'s, TestPlatform> {
    let lease = fill
        .publish(volume, DEADLINE, TRIES, &mut budget())
        .expect("published");
    for shard in 0..2 {
        storage
            .service_fills(ShardIndex(shard), 8, &mut WorkBudget::new(1 << 20))
            .unwrap();
    }
    lease
}

/// Reads `lease`'s object to its `Done`, granting each next command after a chunk.
#[cfg(test)]
fn read<'s, 'a, R: Rig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'s, 'a, R::Disk>,
    lease: ExtentLease<'s, TestPlatform>,
    out: &mut Vec<ReadEvent<'a>>,
) -> (Vec<u8>, ReadStatus) {
    let op = volume.read(lease, u64::MAX).expect("admitted");
    let mut bytes = Vec::new();
    let status = wait(R::PATIENCE, "the read", || {
        rig.step(volume, out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { op: of, chunk, .. } => {
                    assert_eq!(of, op);
                    bytes.extend_from_slice(chunk.bytes());
                    let _ = volume.grant_read(op);
                }
                ReadEvent::Done { op: of, status, .. } => {
                    assert_eq!(of, op);
                    return Some(status);
                }
            }
        }
        None
    });
    (bytes, status)
}

/// What the simulated rig writes over one object's record on the medium between the tenures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(test)]
enum Damage {
    /// One byte of the record header flips, so the record's checks refuse the read.
    Header(u8),
    /// A valid record of the same identity and lengths whose body differs, so the read completes with other bytes.
    Body(u8),
}

/// The uncredited proxy rig: one simulated medium every incarnation attaches, the fault it plants, and the damage
/// it writes over one object's record after the fault.
#[cfg(test)]
pub(crate) struct Simulated<'a> {
    media: Media,
    arena: &'a BufferArena<TestPlatform>,
    control: Option<SimControl>,
    fault: Fault,
    damage: Option<Damage>,
    /// A prefix unit of which each write at rest also turns one byte.
    stray: Option<u64>,
    /// Two prefix units that stand in each other's place once the first count of commands at rest ended and until the
    /// second one did, and how many ended.
    crossed: Option<([usize; 2], [u64; 2])>,
    at_rest: usize,
    grant: u32,
}

#[cfg(test)]
impl<'a> Simulated<'a> {
    pub(crate) fn new(arena: &'a BufferArena<TestPlatform>, fault: Fault) -> Self {
        Self {
            media: media(MEDIA),
            arena,
            control: None,
            fault,
            damage: None,
            stray: None,
            crossed: None,
            at_rest: 0,
            grant: BUFFER,
        }
    }
}

#[cfg(test)]
impl<'a> Rig<'a> for Simulated<'a> {
    type Disk = super::super::super::device::sim::SimDisk;

    const PATIENCE: Patience = Patience::Polls(1 << 16);

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        let clock = crate::storage::portable::scripted::ScriptedClock::trusted();
        let (volume, control) = attach_granted(
            storage,
            self.arena,
            &self.media,
            (authority, clock),
            self.grant,
        )
        .expect("attach");
        self.control = Some(control);
        volume
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        step(
            volume,
            self.control.as_ref().expect("an attached disk"),
            out,
        );
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, _: Captured) {
        let written = self.damage.map(|damage| {
            let n = match damage {
                Damage::Header(n) | Damage::Body(n) => n,
            };
            let storage = volume.storage();
            let mut reader = storage.register().unwrap();
            let lease = lookup(&mut reader, &key(n), 4).expect("tenure one holds the object");
            let slot = lease.id().slot_index();
            let pool = storage.live_pool().unwrap();
            let at = device_byte(storage, pool.records()[slot].locator());
            match damage {
                Damage::Header(_) => (
                    at + HEADER_BYTE,
                    vec![self.media.borrow()[at + HEADER_BYTE] ^ 0xFF],
                ),
                Damage::Body(_) => {
                    let session =
                        pool.generations()[slot].load(std::sync::atomic::Ordering::Relaxed);
                    let bytes = payload(n);
                    (
                        at,
                        record_bytes(storage, key(n), lease.id(), session, &bytes[..4], &[!n; 40]),
                    )
                }
            }
        });
        match self.fault {
            Fault::ControllerReset => {
                let control = self.control.as_ref().expect("an attached disk");
                let mut out = Vec::with_capacity(8);
                let (quiesced, mut disk) = close_and_release(
                    volume,
                    |ticks| Self::PATIENCE.allows(ticks, Duration::ZERO),
                    |volume| {
                        step(volume, control, &mut out);
                        out.clear();
                    },
                );
                assert_eq!(
                    quiesced,
                    Quiesced::AllReturned,
                    "every command returned before the disable"
                );
                control.set_quiesce(QuiesceMode::Reset);
                assert_eq!(
                    disk.quiesce(),
                    QuiesceStatus::Stopped,
                    "the disable is proven"
                );
            }
            Fault::ProcessDeath => drop(volume),
        }
        if let Some((at, bytes)) = written {
            self.media.borrow_mut()[at..at + bytes.len()].copy_from_slice(&bytes);
        }
        self.control = None;
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        drop(volume);
        self.control = None;
    }
}

/// One cycle over the simulated device under `fault` and `treatment`, with `damage` written over one object's
/// record on the medium between the tenures when it names one. Tenure one serves under session `(3, 2)`, tenure
/// two under `(3, 3)`.
#[cfg(test)]
fn cycle(fault: Fault, treatment: Treatment, damage: Option<Damage>) -> (Captured, Retained) {
    cycle_under(
        (session_at(3, 2), session_at(3, 3)),
        fault,
        treatment,
        damage,
    )
}

#[cfg(test)]
fn cycle_under(
    (first, second): (Session, Session),
    fault: Fault,
    treatment: Treatment,
    damage: Option<Damage>,
) -> (Captured, Retained) {
    let arena = arena_on(TestPlatform::heap(4096));
    let mut rig = Simulated::new(&arena, fault);
    rig.damage = damage;
    let captured = before(&mut rig, ServingAuthority::fixture_under(first));
    assert_eq!(Captured::parse(&captured.line()), Some(captured));
    let retained = after(
        &mut rig,
        ServingAuthority::fixture_under(second),
        captured,
        treatment,
    );
    (captured, retained)
}

/// A passing cycle's account: every member of S served, the load's counts of the warm treatment, and disjoint
/// reservations.
#[cfg(test)]
fn passing() -> Retained {
    Retained {
        served: eligible(),
        wrong: Vec::new(),
        missed: vec![(COVERED, LookupError::Missing)],
        reader: Ok(()),
        bytes: 44 * eligible().len() as u64,
        eligible_bytes: 44 * eligible().len() as u64,
        damaged_units: 0,
        reserved: 41,
        overlapping: 0,
        unreserved: ReserveError::PayloadFull,
        first_hit: Some(Duration::from_micros(1)),
        omitted: 1,
        installed: eligible().len() as u64,
        session: 0x3_0000_0003,
        checkpoint_session: 0x3_0000_0002,
        residuals: Residuals::default(),
        retirement: Retirement {
            bytes: 4100,
            waste: 257_032,
        },
        load: Load::whole(),
    }
}

#[cfg(test)]
fn assert_retained(captured: &Captured, retained: &Retained) {
    assert_eq!(judge(retained), Ok(()), "{}", witness(retained, "sim"));
    assert!(retained.first_hit.is_some());
    let bytes = 44 * eligible().len() as u64;
    assert_eq!(
        (
            retained.bytes,
            retained.eligible_bytes,
            retained.damaged_units
        ),
        (bytes, bytes, 0)
    );
    assert!(
        witness(retained, "sim").contains(&format!(
            "wrong 0 eligible-bytes {bytes} unaffected-bytes {bytes} affected-bytes 0 damaged-units 0 "
        )),
        "{}",
        witness(retained, "sim")
    );
    assert!(
        residuals(retained).starts_with(
            "residual filling +0 reserved-bytes +0 pending-marks +0 escrow-units +0 quarantined +0 resident-slots +0 retired-slots +0 retired-bytes "
        ),
        "{}",
        residuals(retained)
    );
    assert_eq!(
        persisted(captured, retained),
        format!("persisted {} installed 23 omitted 1", captured.line())
    );
    eprintln!(
        "{}\n{}\n{}",
        witness(retained, "sim"),
        residuals(retained),
        persisted(captured, retained)
    );
}

/// The controller-reset package's cycle, the uncredited proxy of its hardware case: after a proven
/// controller disable ends tenure one, tenure two loads the checkpoint warm and serves every member of S its exact
/// bytes while the covered object misses, with one entry omitted and every member of S installed.
#[test]
fn a_controller_reset_keeps_the_retained_set_over_the_simulated_device_uncredited() {
    let (captured, retained) = cycle(Fault::ControllerReset, Treatment::Warm, None);
    assert_retained(&captured, &retained);
}

/// The process-kill control of the reboot package, the uncredited proxy of its hardware case: tenure one
/// drops without quiesce, and tenure two loads warm and serves S as after the controller reset.
#[test]
fn a_killed_owner_keeps_the_retained_set_over_the_simulated_device_uncredited() {
    let (captured, retained) = cycle(Fault::ProcessDeath, Treatment::Warm, None);
    assert_retained(&captured, &retained);
}

/// The first tenure stages checkpoint units on its attached shard (shard 1), and the second loads them warm.
#[test]
fn the_cycle_under_a_shard_other_than_the_fixture_shard_keeps_the_retained_set() {
    use super::super::super::recovery::session_on;
    let soak = crate::net::ownership::Shard::new(1).unwrap();
    let sessions = (session_on(soak, 3, 2), session_on(soak, 3, 3));
    let (captured, retained) = super::sim_tests::inline(|| {
        cycle_under(sessions, Fault::ControllerReset, Treatment::Warm, None)
    });
    assert_retained(&captured, &retained);
}

/// Control: a fill reservation held open across the inventory leaves a filling slot and its reserved bytes, signed
/// positive, so `judge` returns `Err("ResidualsZero")` even when all eligible entries are served.
#[test]
fn control_a_fill_held_past_the_boundary_leaves_a_signed_residual() {
    let (_, retained) = cycle(Fault::ControllerReset, Treatment::HeldFill, None);
    assert_eq!(retained.served, eligible(), "{}", witness(&retained, "sim"));
    assert_eq!(retained.residuals.filling, 1, "{}", residuals(&retained));
    assert!(
        retained.residuals.reserved_bytes > 0,
        "{}",
        residuals(&retained)
    );
    assert!(residuals(&retained).starts_with("residual filling +1 reserved-bytes +"));
    assert_eq!(judge(&retained), Err("ResidualsZero"));
}

/// Control: every other reader record is taken ahead of the load, so the storage takes no new reader behind it. The
/// reader registered ahead of the load still serves every member of S, and the cycle fails by name.
#[test]
fn control_a_storage_that_takes_no_new_reader_behind_its_load_fails_by_name() {
    let (_, retained) = cycle(Fault::ControllerReset, Treatment::ReadersTaken, None);
    assert_eq!(retained.served, eligible(), "{}", witness(&retained, "sim"));
    assert_eq!(retained.reader, Err(RegisterError::ReaderLimit));
    assert_eq!(judge(&retained), Err("LiveTakesNewReader"));
}

/// A storage with one free reader record ahead of the cycle's first reader stops the cycle there: the first reader would
/// take the last record, and a sound load would fail `LiveTakesNewReader`. With two free records the first reader
/// leaves one behind it.
#[test]
fn a_storage_with_one_free_reader_record_stops_the_cycle_ahead_of_its_first_reader() {
    let storage = storage(1);
    let mut taken: Vec<_> = std::iter::from_fn(|| storage.register().ok()).collect();
    taken.pop();
    let message = failure(|| first_reader(&storage));
    assert!(
        message.contains("the storage holds two free reader records"),
        "{message}"
    );
    taken.pop();
    let first = first_reader(&storage);
    assert_eq!(storage.register().map(|_| ()), Ok(()));
    drop(first);
}

/// Control: tenure two attaches with no warm source, so its index starts empty, every member of S misses, and
/// the cycle fails retention by name.
#[test]
fn control_a_cold_attach_after_the_fault_fails_retention() {
    let (_, retained) = cycle(Fault::ProcessDeath, Treatment::Cold, None);
    assert!(retained.served.is_empty(), "{}", witness(&retained, "sim"));
    assert_eq!((retained.omitted, retained.installed), (0, 0));
    assert_eq!(judge(&retained), Err("RetainedSetServed"));
}

/// Control: the coverage copy loses the INVALIDATE, so the load installs the covered object and serves it, and the
/// cycle fails by name.
#[test]
fn control_a_coverage_copy_without_the_invalidate_serves_the_covered_object() {
    let (_, retained) = cycle(Fault::ControllerReset, Treatment::CoverageDropped, None);
    assert!(
        retained.served.contains(&COVERED),
        "{}",
        witness(&retained, "sim")
    );
    assert_eq!(
        (retained.bytes, retained.omitted, retained.installed),
        (44 * eligible().len() as u64, 0, u64::from(OBJECTS)),
        "the served bytes count members of S alone"
    );
    assert_eq!(judge(&retained), Err("CoveredObjectMisses"));
}

/// Control: a byte of object 7's record header flips on the medium between the tenures, so its read ends other than
/// complete, and the cycle fails by name.
#[test]
fn control_a_record_header_flipped_between_the_tenures_fails_exact_bytes() {
    let (_, retained) = cycle(
        Fault::ProcessDeath,
        Treatment::Warm,
        Some(Damage::Header(7)),
    );
    assert!(
        matches!(retained.wrong[..], [(7, status)] if status != ReadStatus::Complete),
        "{:?}: {}",
        retained.wrong,
        witness(&retained, "sim")
    );
    assert_eq!(judge(&retained), Err("ExactBytes"));
}

/// Control: a valid record of object 7's identity and lengths with another body replaces it on the medium between
/// the tenures, so its read completes with other bytes than tenure one wrote, and the cycle fails by name.
#[test]
fn control_a_record_with_another_body_fails_exact_bytes() {
    let (_, retained) = cycle(Fault::ProcessDeath, Treatment::Warm, Some(Damage::Body(7)));
    assert_eq!(
        retained.wrong,
        [(7, ReadStatus::Complete)],
        "{}",
        witness(&retained, "sim")
    );
    assert_eq!(judge(&retained), Err("ExactBytes"));
}

/// Control: the warm load's hold skips restoring the restored extents into the allocator (`HOLD_SKIPS_RESTORE`), so
/// fill reservations at `Live` place over served objects' units, and the cycle fails by name.
#[test]
fn control_reservations_over_restored_units_fail_disjoint_allocation() {
    struct Planted;
    impl Drop for Planted {
        fn drop(&mut self) {
            HOLD_SKIPS_RESTORE.with(|plant| plant.set(false));
        }
    }
    let planted = Planted;
    HOLD_SKIPS_RESTORE.with(|plant| plant.set(true));
    let (_, retained) = cycle(Fault::ControllerReset, Treatment::Warm, None);
    drop(planted);
    assert!(retained.overlapping > 0, "{}", witness(&retained, "sim"));
    assert_eq!(judge(&retained), Err("DisjointAllocation"));
}

/// Each rule fails a passing account changed in that rule's quantity alone, by its name; a passing account passes.
#[test]
fn the_judge_names_each_rule_an_account_breaks() {
    assert_eq!(judge(&passing()), Ok(()));
    let short = |edit: fn(&mut Retained)| {
        let mut retained = passing();
        edit(&mut retained);
        judge(&retained)
    };
    assert_eq!(
        short(|r| r.served.insert(4, COVERED)),
        Err("CoveredObjectMisses")
    );
    assert_eq!(
        short(|r| r.wrong.push((3, ReadStatus::Complete))),
        Err("ExactBytes")
    );
    assert_eq!(
        short(|r| r.wrong.push((3, ReadStatus::Short))),
        Err("ExactBytes")
    );
    assert_eq!(
        short(|r| r.served.truncate(r.served.len() - 1)),
        Err("RetainedSetServed")
    );
    assert_eq!(short(|r| r.omitted = 0), Err("LoadCounts"));
    assert_eq!(short(|r| r.omitted = 2), Err("LoadCounts"));
    assert_eq!(short(|r| r.installed -= 1), Err("LoadCounts"));
    assert_eq!(short(|r| r.installed += 1), Err("LoadCounts"));
    assert_eq!(
        short(|r| r.reader = Err(RegisterError::Closed)),
        Err("LiveTakesNewReader")
    );
    assert_eq!(
        short(|r| r.load.report.cause = Some(LoadCause::Saved)),
        Err("OpenReportsNoCause")
    );
    assert_eq!(
        short(|r| r.load.report.slot_version = None),
        Err("AccountStands")
    );
    assert_eq!(short(|r| r.missed.clear()), Err("MissesStand"));
    assert_eq!(
        short(|r| r.missed.push((7, LookupError::Missing))),
        Err("MissesStand")
    );
    assert_eq!(
        short(|r| r.missed[0].1 = LookupError::Closed),
        Err("MissesStand")
    );
    assert_eq!(short(|r| r.overlapping = 1), Err("DisjointAllocation"));
    assert_eq!(short(|r| r.reserved = 0), Err("DisjointAllocation"));
    assert_eq!(short(|r| r.residuals.filling = 1), Err("ResidualsZero"));
    assert_eq!(
        short(|r| r.residuals.resident_slots = -1),
        Err("ResidualsZero")
    );
    assert_eq!(
        short(|r| r.residuals.pending_marks = 1),
        Err("ResidualsZero")
    );
    assert_eq!(
        short(|r| r.residuals.escrow_units = 1),
        Err("ResidualsZero")
    );
    assert_eq!(short(|r| r.residuals.quarantined = 1), Err("ResidualsZero"));
    assert_eq!(
        short(|r| r.residuals.reserved_bytes = 1),
        Err("ResidualsZero")
    );
    assert_eq!(
        short(|r| r.residuals.retired_slots = 1),
        Err("ResidualsZero")
    );
    assert_eq!(short(|r| r.retirement = Retirement::default()), Ok(()));
}

/// The witness counts only members of S as served: a served covered object adds nothing to its numerator.
#[test]
fn the_witness_counts_only_members_of_s() {
    let mut retained = passing();
    retained.served.pop();
    retained.served.insert(4, COVERED);
    let line = witness(&retained, "e");
    assert!(line.starts_with("retained S 22/23 "), "{line}");
    assert!(line.contains(" covered-miss false "), "{line}");
    assert!(
        line.contains(" authority fixture coverage harness "),
        "{line}"
    );
    assert!(line.ends_with(" episode e"), "{line}");
}

#[test]
fn a_damaged_unit_leaves_the_witness_byte_split_unmeasured() {
    let mut retained = passing();
    retained.damaged_units = 1;
    let line = witness(&retained, "e");
    assert!(
        line.contains(" eligible-bytes 1012 unaffected-bytes unmeasured affected-bytes unmeasured damaged-units 1 "),
        "{line}"
    );
}

#[cfg(test)]
fn fixture_checkpoint() -> Captured {
    Captured {
        named: NamedCheckpoint {
            slot: 0,
            session: 0x3_0000_0002,
            capture: CAPTURE,
            units: 3,
        },
        entries: usize::from(OBJECTS),
    }
}

#[cfg(test)]
fn fixture_lines() -> [(&'static str, String); 5] {
    let captured = fixture_checkpoint();
    [
        ("controller-reset", reset_witness(0x46_0000, 0, &captured)),
        ("process-kill", kill_witness(7, &captured)),
        ("retained", witness(&passing(), "e")),
        ("residual", residuals(&passing())),
        ("persisted", persisted(&captured, &passing())),
    ]
}

#[test]
fn the_formatters_print_the_committed_package_lines() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../scripts/recovery-package-lines.json"
    ))
    .unwrap();
    for (name, line) in fixture_lines() {
        assert_eq!(fixture[name], line.as_str(), "{name}");
    }
    assert_eq!(fixture.as_object().unwrap().len(), 5);
}

#[test]
fn the_witness_prints_each_field_in_its_own_place() {
    let retained = Retained {
        served: vec![1, 2, 3],
        wrong: vec![(6, ReadStatus::Complete), (7, ReadStatus::Short)],
        missed: [4, 5].map(|n| (n, LookupError::Missing)).to_vec(),
        reader: Ok(()),
        bytes: 132,
        eligible_bytes: 1012,
        damaged_units: 0,
        reserved: 17,
        overlapping: 4,
        unreserved: ReserveError::PayloadFull,
        first_hit: Some(Duration::from_micros(2737)),
        omitted: 9,
        installed: 11,
        session: 0x3_0000_0009,
        checkpoint_session: 0x3_0000_0008,
        residuals: Residuals {
            filling: 1,
            reserved_bytes: -2,
            pending_marks: 3,
            escrow_units: -4,
            quarantined: 5,
            resident_slots: -6,
            retired_slots: 7,
        },
        retirement: Retirement {
            bytes: 8,
            waste: 10,
        },
        load: Load::whole(),
    };
    assert_eq!(
        witness(&retained, "r1"),
        "retained S 3/23 bytes 132 wrong 2 eligible-bytes 1012 unaffected-bytes 1012 affected-bytes 0 damaged-units 0 omitted 9 installed 11 covered-miss true reserved 17 overlapping 4 first-hit-us 2737 session 0x300000009 over checkpoint session 0x300000008 authority fixture coverage harness episode r1"
    );
    assert_eq!(
        residuals(&retained),
        "residual filling +1 reserved-bytes -2 pending-marks +3 escrow-units -4 quarantined +5 resident-slots -6 retired-slots +7 retired-bytes 8 waste 10"
    );
}

/// A wait accepts an operation that finishes on its last allowed step, and names an operation still pending then.
#[test]
fn a_wait_accepts_the_last_allowed_step_and_names_a_pending_operation() {
    let mut steps = 0;
    wait(Patience::Polls(3), "the operation", || {
        steps += 1;
        (steps == 3).then_some(())
    });
    assert_eq!(steps, 3);
    let pending =
        std::panic::catch_unwind(|| wait(Patience::Polls(3), "the warm load", || None::<()>));
    let message = *pending.unwrap_err().downcast::<String>().unwrap();
    assert!(
        message.contains("the warm load stayed unfinished after 3 polls"),
        "{message}"
    );
}

/// A wall-time patience ends only on elapsed time and a poll patience only on its step count.
#[test]
fn patience_ends_on_its_own_measure_alone() {
    let wall = Patience::Wall(Duration::from_secs(10));
    assert!(wall.allows(usize::MAX, Duration::from_secs(9)));
    assert!(!wall.allows(0, Duration::from_secs(10)));
    let polls = Patience::Polls(4);
    assert!(polls.allows(3, Duration::MAX));
    assert!(!polls.allows(4, Duration::ZERO));
}

/// Each package profile declares exactly the witnesses its case prints: the libtest pass line, the fault witness
/// this module formats, the retained-set witness of a passing cycle over the whole of S, the residual line and the
/// persisted line. A change to the workload, the covered object or a witness's wording fails here until the manifest
/// agrees.
#[test]
fn the_package_profiles_declare_the_witnesses_the_cycle_prints() {
    let manifest: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../scripts/hardware-profiles.json"
    ))
    .unwrap();
    let lines = fixture_lines();
    let printed_line = |name: &str| {
        let (_, line) = lines.iter().find(|(n, _)| *n == name).unwrap();
        format!("observe: {line}")
    };
    for (profile, case, fault) in [
        ("cr1-controller-reset", RESET_CASE, "controller-reset"),
        ("pk1-process-kill", KILL_CASE, "process-kill"),
    ] {
        let declared = &manifest["profiles"][profile]["roles"]["owner"]["cases"][0];
        assert_eq!(declared["id"], case, "{profile} runs {case}");
        let witnesses: Vec<&str> = (declared["witnesses"].as_array().unwrap().iter())
            .map(|witness| witness.as_str().unwrap())
            .collect();
        let printed = [
            format!("test {case} ... ok"),
            printed_line(fault),
            printed_line("retained"),
            printed_line("residual"),
            printed_line("persisted"),
        ];
        assert_eq!(witnesses.len(), printed.len(), "{profile}: {witnesses:?}");
        for line in &printed {
            let matching = witnesses.iter().filter(|w| line.starts_with(**w)).count();
            assert_eq!(matching, 1, "{profile} declares one witness of {line}");
        }
    }
}

/// A report line that names other fields, carries one more word, or spells a number other than as `line` prints
/// it, reads as no capture.
#[test]
fn a_capture_line_parses_only_in_its_own_shape() {
    let captured = Captured {
        named: NamedCheckpoint {
            slot: 1,
            session: 0x3_0000_0006,
            capture: CAPTURE,
            units: 3,
        },
        entries: 24,
    };
    assert_eq!(Captured::parse(&captured.line()), Some(captured));
    assert_eq!(Captured::parse(&format!("{} more", captured.line())), None);
    assert_eq!(
        Captured::parse(&captured.line().replace("units", "unit")),
        None
    );
    assert_eq!(
        Captured::parse(&captured.line().replace("units 3", "units 03")),
        None
    );
    assert_eq!(
        Captured::parse(&captured.line().replace("slot 1", "slot +1")),
        None
    );
    assert_eq!(Captured::parse("entered"), None);
}

#[test]
fn a_full_extent_fill_cut_between_its_two_commands_over_a_131_072_grant_reads_missing_after_a_warm_reopen()
 {
    const GRANT: u32 = 131_072;
    const CUT: u8 = 0xC7;
    let kept = [1u8, 2];
    let body_cap = super::super::super::geometry::EXTENT_PAYLOAD as usize;
    let arena = pools_with(TestPlatform::heap(4096), (4, GRANT), (9, GRANT), BUFFER, 2);
    let mut rig = Simulated::new(&arena, Fault::ProcessDeath);
    rig.grant = GRANT;
    let storage = super::sim_tests::storage_bodied(65 + 64, body_cap);
    let authority = ServingAuthority::fixture_under(session_at(3, 2));
    let (tenure, session) = (authority.session().shard(), authority.session().get());
    let mut volume = rig.attach(&storage, authority.laid_out(layout()));
    let mut out = Vec::with_capacity(16);
    open(&mut rig, &mut volume, &mut out);
    for n in kept {
        let lease = publish(&mut rig, &storage, &mut volume, n, &mut out);
        let (bytes, status) = read(&mut rig, &mut volume, lease, &mut out);
        assert_eq!((status, bytes == payload(n)), (ReadStatus::Complete, true));
    }
    storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(&storage);
    let mut possible = PossiblyNamed::new((tenure, session), layout(), None);
    let checkpoint = Checkpoint {
        shard: tenure,
        session,
        capture: CAPTURE,
    };
    let mut stage = StagedCheckpoint::new(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        &mut possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    for unit in 0..stage.units().len() as u32 {
        volume
            .stage_unit_write(&possible, &mut stage, unit)
            .unwrap();
        let _ = wait(Simulated::PATIENCE, "a checkpoint unit", || {
            rig.step(&mut volume, &mut out);
            out.clear();
            volume.take_unit()
        });
    }
    let captured = Captured {
        named: stage.named(),
        entries: entries.len(),
    };
    let control = rig.control.clone().expect("an attached disk");
    let writes = |control: &SimControl| -> Vec<crate::storage::CommandToken> {
        (control.capture().events.iter())
            .filter_map(|event| match event {
                super::super::super::device::sim::Captured::Submitted {
                    token,
                    operation: crate::storage::Operation::Write,
                    ..
                } => Some(*token),
                _ => None,
            })
            .collect()
    };
    let before = writes(&control).len();
    let body = vec![0x5c; body_cap];
    let mut fill = super::super::super::writable_tests::reserve_at(
        &storage,
        &key(CUT),
        crate::storage::CacheVersion(0),
        0,
        body.len(),
    )
    .expect("a full-extent reservation");
    let (mut taken, mut held) = (0, None);
    wait(Simulated::PATIENCE, "the cut fill's two commands", || {
        if taken < body.len()
            && let Ok(count) = fill.receive(&mut volume, &body[taken..], &mut ample_io())
        {
            taken += count;
        }
        let ours = writes(&control)[before..].to_vec();
        if held.is_none()
            && let [_, header] = ours[..]
        {
            control.hold(header);
            held = Some(header);
        }
        rig.step(&mut volume, &mut out);
        out.clear();
        (held.is_some() && control.outstanding() == 1).then_some(())
    });
    let ready = fill.is_ready(&volume);
    let published = (fill.publish(&mut volume, DEADLINE, TRIES, &mut budget())).map(|_| ());
    let _cut = control.cut(0xC7);
    std::mem::forget(volume);
    std::mem::forget(storage);
    rig.control = None;

    let storage = super::sim_tests::storage_bodied(65 + 64, body_cap);
    let mut authority = ServingAuthority::fixture_under(session_at(3, 3));
    let record = ShardRecord {
        shard: authority.session().shard(),
        generation: ShardGeneration::new(authority.session().generation().get()).unwrap(),
        checkpoint: Some(captured.named),
        cut: 0,
        ancestry: Ancestry::new(&[]).unwrap(),
        ..record()
    };
    let coverage = fenced(&[]);
    let source = WarmSource::new(&record, layout(), authority.session(), &coverage);
    authority.warm = source.map(Box::new);
    let mut volume = rig.attach(&storage, authority);
    wait(Simulated::PATIENCE, "the warm load", || {
        if volume.readiness().initializing() {
            rig.step(&mut volume, &mut out);
            out.clear();
        }
        (!volume.readiness().initializing()).then_some(())
    });
    let outcome = volume.metadata_outcome();
    live(&storage, &mut volume);
    let installed = volume.recovery_report().warm.installed;
    let mut reader = storage.register().unwrap();
    let mut served = Vec::new();
    for n in kept {
        let lease = lookup(&mut reader, &key(n), 4).expect("a retained object");
        let (bytes, status) = read(&mut rig, &mut volume, lease, &mut out);
        served.push((n, status, bytes == payload(n)));
    }
    let cut = lookup(&mut reader, &key(CUT), 4).map(|_| ());
    drop((reader, out));
    rig.close(volume);
    assert!(
        held.is_some() && !ready,
        "premise: the header segment never landed"
    );
    assert_eq!(
        published,
        Err(crate::storage::FillPublishError::Incomplete),
        "a fill cut between its two commands publishes nothing"
    );
    assert_eq!(outcome, MetadataOutcome::Open, "the warm load commits");
    assert_eq!(installed, kept.len() as u64);
    assert_eq!(
        served,
        [
            (1, ReadStatus::Complete, true),
            (2, ReadStatus::Complete, true)
        ]
    );
    assert_eq!(cut, Err(LookupError::Missing));
}

/// What the device holds of a lent fill's two commands at the power cut.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq)]
enum Landed {
    /// The header's segment alone.
    Page,
    /// The later segment alone.
    Payload,
    /// Both, with every piece owed.
    Owed,
    /// Both, and the fill is refuted.
    Refuted,
}

/// A lent fill of two commands on a volume that sends ahead leaves both commands with its last piece, the
/// header's last, and no piece is counted. The device lands what `landed` names, the fill's publication is
/// refused `Incomplete`, and the power is cut. The next start, cold or warm from the checkpoint the first tenure
/// captured ahead of the fill, finds no object under the fill's key; the warm start serves the two captured
/// objects. Returns nothing: each premise and each reading is asserted here.
#[cfg(test)]
fn lent_fill_cut(landed: Landed, warm: bool) {
    const GRANT: u32 = 131_072;
    const CUT: u8 = 0xC7;
    let said = format!("{landed:?}, warm {warm}");
    let kept = [1u8, 2];
    let body_cap = super::super::super::geometry::EXTENT_PAYLOAD as usize;
    let arena = pools_with(TestPlatform::heap(4096), (40, GRANT), (9, GRANT), BUFFER, 2);
    let mut rig = Simulated::new(&arena, Fault::ProcessDeath);
    rig.grant = GRANT;
    let storage = super::sim_tests::storage_bodied(65 + 64, body_cap);
    let authority = ServingAuthority::fixture_under(session_at(3, 2));
    let (tenure, session) = (authority.session().shard(), authority.session().get());
    let mut volume = rig.attach(&storage, authority.laid_out(layout()));
    let mut out = Vec::with_capacity(16);
    open(&mut rig, &mut volume, &mut out);
    for n in kept {
        let lease = publish(&mut rig, &storage, &mut volume, n, &mut out);
        let (bytes, status) = read(&mut rig, &mut volume, lease, &mut out);
        assert_eq!((status, bytes == payload(n)), (ReadStatus::Complete, true));
    }
    storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(&storage);
    let mut possible = PossiblyNamed::new((tenure, session), layout(), None);
    let checkpoint = Checkpoint {
        shard: tenure,
        session,
        capture: CAPTURE,
    };
    let mut stage = StagedCheckpoint::new(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        &mut possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    for unit in 0..stage.units().len() as u32 {
        volume
            .stage_unit_write(&possible, &mut stage, unit)
            .unwrap();
        let _ = wait(Simulated::PATIENCE, "a checkpoint unit", || {
            rig.step(&mut volume, &mut out);
            out.clear();
            volume.take_unit()
        });
    }
    let captured = Captured {
        named: stage.named(),
        entries: entries.len(),
    };
    let control = rig.control.clone().expect("an attached disk");
    let writes = |control: &SimControl| -> Vec<crate::storage::CommandToken> {
        (control.capture().events.iter())
            .filter_map(|event| match event {
                super::super::super::device::sim::Captured::Submitted {
                    token,
                    operation: crate::storage::Operation::Write,
                    ..
                } => Some(*token),
                _ => None,
            })
            .collect()
    };
    let before = writes(&control).len();
    volume.lend_ahead(true);
    let len = GRANT as usize + 20_000;
    let body: Vec<u8> = (0..len).map(|at| (at % 251) as u8).collect();
    let mut fill = super::super::super::writable_tests::reserve_at(
        &storage,
        &key(CUT),
        crate::storage::CacheVersion(0),
        0,
        len,
    )
    .expect("a reservation");
    let first = fill.lends(&volume).expect("the fill lends");
    let crc = Crc32c::detect();
    let unit = crate::storage::IO_UNIT;
    let (mut packets, mut at) = (Vec::new(), 0);
    while at < len {
        let end = (at + if at == 0 { first } else { 8192 }).min(len);
        let fragment = &body[at..end];
        let mut packet = arena
            .acquire(crate::storage::PoolKind::ReadResponse)
            .expect("a packet");
        packet.bytes_mut()[unit..unit + fragment.len()].copy_from_slice(fragment);
        let piece = packet.source(unit..unit + fragment.len()).unwrap();
        let lent = fill.lend(
            &mut volume,
            piece.hold().unwrap(),
            crc.checksum(fragment),
            &mut ample_io(),
        );
        assert!(lent.is_ok(), "{said}: the fill takes the piece at {at}");
        packets.push(packet);
        at = end;
    }
    let ours = writes(&control)[before..].to_vec();
    let [payload_command, page_command] = ours[..] else {
        panic!("{said}: premise: the last piece sends two commands: {ours:?}");
    };
    let out_at_cut = match landed {
        Landed::Page => {
            control.hold(payload_command);
            1
        }
        Landed::Payload => {
            control.hold(page_command);
            1
        }
        Landed::Owed | Landed::Refuted => 0,
    };
    wait(Simulated::PATIENCE, "the commands that land", || {
        rig.step(&mut volume, &mut out);
        out.clear();
        (control.outstanding() == out_at_cut).then_some(())
    });
    if landed == Landed::Refuted {
        fill.refuted();
    }
    let progress = fill.progress(&volume);
    let page_units = GRANT / unit as u32;
    let done = match landed {
        Landed::Page => page_units,
        Landed::Payload => progress.len_units - page_units,
        Landed::Owed | Landed::Refuted => progress.len_units,
    };
    assert_eq!(
        (progress.completed_units, progress.failed),
        (done, false),
        "{said}: premise: the units that landed"
    );
    assert!(!fill.is_ready(&volume), "{said}: the fill is not ready");
    let published = (fill.publish(&mut volume, DEADLINE, TRIES, &mut budget())).map(|_| ());
    assert_eq!(
        published,
        Err(crate::storage::FillPublishError::Incomplete),
        "{said}: the publication is refused"
    );
    let _cut = control.cut(0xC7);
    std::mem::forget(packets);
    std::mem::forget(volume);
    std::mem::forget(storage);
    rig.control = None;

    let storage = super::sim_tests::storage_bodied(65 + 64, body_cap);
    let mut authority = ServingAuthority::fixture_under(session_at(3, 3));
    let mut volume = if warm {
        let record = ShardRecord {
            shard: authority.session().shard(),
            generation: ShardGeneration::new(authority.session().generation().get()).unwrap(),
            checkpoint: Some(captured.named),
            cut: 0,
            ancestry: Ancestry::new(&[]).unwrap(),
            ..record()
        };
        let coverage = fenced(&[]);
        let source = WarmSource::new(&record, layout(), authority.session(), &coverage);
        authority.warm = source.map(Box::new);
        let mut volume = rig.attach(&storage, authority);
        wait(Simulated::PATIENCE, "the warm load", || {
            if volume.readiness().initializing() {
                rig.step(&mut volume, &mut out);
                out.clear();
            }
            (!volume.readiness().initializing()).then_some(())
        });
        volume
    } else {
        let mut volume = rig.attach(&storage, authority.laid_out(layout()));
        open(&mut rig, &mut volume, &mut out);
        volume
    };
    let outcome = volume.metadata_outcome();
    if warm {
        live(&storage, &mut volume);
    }
    let installed = volume.recovery_report().warm.installed;
    let mut reader = storage.register().unwrap();
    let mut served = Vec::new();
    for n in kept {
        match lookup(&mut reader, &key(n), 4) {
            Ok(lease) => {
                let (bytes, status) = read(&mut rig, &mut volume, lease, &mut out);
                served.push((n, status, bytes == payload(n)));
            }
            Err(missing) => assert_eq!(
                (missing, warm),
                (LookupError::Missing, false),
                "{said}: object {n}"
            ),
        }
    }
    let cut = lookup(&mut reader, &key(CUT), 4).map(|_| ());
    drop((reader, out));
    rig.close(volume);
    assert_eq!(outcome, MetadataOutcome::Open, "{said}: the start opens");
    let retained: Vec<(u8, ReadStatus, bool)> = match warm {
        true => kept.map(|n| (n, ReadStatus::Complete, true)).to_vec(),
        false => Vec::new(),
    };
    assert_eq!(
        (installed, served),
        (retained.len() as u64, retained),
        "{said}: the objects the start serves"
    );
    assert_eq!(
        cut,
        Err(LookupError::Missing),
        "{said}: no start finds the fill's object"
    );
}

/// The four cuts of a lent fill whose header's command left with its last payload command, each behind a cold and
/// a warm start: behind the header's segment alone, behind the later segment alone, and behind both with the
/// pieces owed and with the fill refuted. The wrong form names the record to a start by its landed header.
#[test]
fn a_power_cut_behind_a_lent_fill_s_header_or_payload_or_both_unchecked_leaves_no_object_for_a_cold_or_a_warm_start()
 {
    for landed in [Landed::Page, Landed::Payload, Landed::Owed, Landed::Refuted] {
        for warm in [false, true] {
            lent_fill_cut(landed, warm);
        }
    }
}

#[test]
fn metadata_writes_over_a_131_072_grant_carry_whole_blocks_of_a_16_384_byte_unit_in_one_command_each()
 {
    const GRANT: u32 = 131_072;
    let _unit = super::super::super::volume_fixture::Unit::hold(16_384);
    let arena = pools_with(TestPlatform::heap(4096), (4, GRANT), (9, GRANT), BUFFER, 2);
    let mut rig = Simulated::new(&arena, Fault::ProcessDeath);
    rig.grant = GRANT;
    let storage = storage(1);
    let authority = ServingAuthority::fixture_under(session_at(3, 2));
    let mut volume = rig.attach(&storage, authority.laid_out(layout()));
    let mut out = Vec::with_capacity(16);
    open(&mut rig, &mut volume, &mut out);
    let capture = rig.control.clone().expect("an attached disk").capture();
    let writes: Vec<u32> = (capture.events.iter())
        .filter_map(|event| match event {
            super::super::super::device::sim::Captured::Submitted {
                operation: crate::storage::Operation::Write,
                device,
                ..
            } => Some(device.byte_len()),
            _ => None,
        })
        .collect();
    drop(out);
    rig.close(volume);
    assert!(
        !capture.overflow,
        "premise: the capture holds every command"
    );
    assert!(!writes.is_empty(), "premise: the bootstrap wrote metadata");
    for len in &writes {
        assert!(
            len.is_multiple_of(16_384) && *len <= GRANT,
            "a metadata command of {len} bytes splits a block of the unit: {writes:?}"
        );
    }
}
