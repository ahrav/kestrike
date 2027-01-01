//! The plan of a duties' tenure: its layout, the storage and the capture policy over it, and the host's side, which is the
//! attach, the arena and the endpoint of the owner that the module's tree deploys for the kind.
//!
//! - ONE-EXTENT: every class of the shape fits one extent's payload, so the storage carries no sequence arena, which
//!   `Duties::capturing` refuses, and each pool slot takes one checkpoint row.
//! - SLOT-PER-PASS: the layout holds one checkpoint slot for each pass that the tenure is planned for, which is what a
//!   tenure that writes each slot once takes: the slot that a Publish leaves unnamed then stays quarantined to the
//!   tenure's end, and a start with no free slot is refused. Each tenure of the start commit's storage writes a slot once.
//!   One of this tree's storage takes a slot again once the store can name it no more, until a write of its metadata area
//!   ends otherwise than written. So the count bounds the passes of the first, and it is no bound on those of the second
//!   ahead of such an end.
//! - POLICY-COVERS-POOL: the policy admits a member and a side-list entry for every pool slot, so a full pool starts a
//!   pass, and the removals of a pass cannot end it at the side list's bound.
//! - MAINTAINED: the volume carries the marks of the host's side of the plan, since the owner's maintenance, which frees the
//!   fill record of each ended PUT, does nothing over a volume with none.
//! - RESIDENT: the payload holds the resident objects that the caller counts for each class beside the low mark of the
//!   host's side, where the free units left count as maintenance counts them: in whole charges of the largest object's
//!   first extent. The count takes the free units for one run. Free units in several runs hold fewer whole charges, and
//!   maintenance can then evict from a population that the plan admits.
//! - HOST-CLOSED: what the form's one constructor answers ([`host_form::host`]) stands in a [`Host`] whose members no case
//!   and no other file of the module can set: the form alone makes one, a plan keeps it behind its own members, which are
//!   private too, and both are read through functions. A case that needs an owner or a layout that no host plans takes it
//!   through `Plan::cased`, a door of a test's build alone with a name for each case's need, and no record of a run
//!   states a plan that it marked.

use std::fmt::Debug;
use std::ops::Deref;
use std::path::Path;
use std::sync::Arc;

use super::super::cell::ops::{Class, SHARDS};
use super::super::cell::owner::{CHUNK_LEN, ENGINE_BUDGET, Shape};
use super::super::cell::shape::{Dry, Planner};
use super::super::gated::owner::BOUNDS;
use super::client::unfit;
use super::front::Front;
use super::host_form;
use crate::failover::records::{Layout, MAX_ROOT_UNIT, MIN_SLOTS, prefix_floor, slot_units};
use crate::index::{IndexConfig, Ratio, ShardLimits};
use crate::net::OwnerConfig;
use crate::storage::checkpoint::SuffixBounds;
use crate::storage::layout::ObjectGeometry;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::{
    BufferArena, CaptureConfig, CapturePolicy, CpuSet, EXTENT_PAYLOAD, EngineBudget, HostShare,
    IO_UNIT, PlacementConfig, PoolKind, RecordConfig, ReservationLimits, ServingAuthority, Storage,
    StorageConfig, TickConfig, ValidatedBufferConfig, Volume, VolumeWatermarks,
};

/// The shape record of a tenure at a concurrency of 8, in working values, which a plan runs in the start commit's tree. In
/// this one the attach of the host's plan takes its place ([`host_form::host`]).
///
/// Its 16 read operations take 20 response buffers, which back 10 request slots at two buffers a read: 8 PUTs and a reserve
/// of 2 for GETs. The cell's values for a shape with no record back 6 slots at that concurrency.
pub(super) const RECORD: &str = r#"{"read_ops":16,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":16,"metadata_commands":1}"#;

/// The time behind one pass's start at which the next one comes due, which in this tree asks a change since the
/// tenure's last published pass as well. A start that is due waits for the running pass and for the lane, and a
/// publication that the journal owes makes one due sooner. The ceiling spaces the starts and not the Publishes: the
/// record view, which comes due every 50 ms, reads the newest named checkpoint, and two Publishes between two views
/// leave the first one unreported.
const TIME_CEILING_NS: u64 = 100_000_000;
/// The least time between two unit writes of a pass.
const PACED_UNIT_NS: u64 = 100_000;
/// The clean reserve of the storage, in units.
pub(super) const RESERVE_UNITS: u64 = 1;

/// The largest metadata and the largest body of `classes`, which two of them can hold.
pub(super) fn caps(classes: &[Class]) -> (usize, usize) {
    let largest = |bytes: fn(&Class) -> usize| classes.iter().map(bytes).max().unwrap_or(0);
    (largest(|class| class.metadata), largest(|class| class.body))
}

/// The CPUs that the owner of `shape` has for other threads than its own: those of the shape's pair, or those of the calling
/// thread where the shape states none, but for the one that the thread stands on. A thread that may use one CPU alone keeps
/// it. A shape with no pair pins no thread, so its owner can come to another CPU later.
///
/// # Errors
///
/// The text names the read of the thread's affinity or of its CPU.
pub(super) fn beside(shape: &Shape) -> Result<CpuSet, String> {
    if let Some(pair) = shape.cpus {
        return Ok(pair.recovery());
    }
    let mut cpus = CpuSet::current().map_err(|error| format!("cpus: the affinity: {error}"))?;
    // SAFETY: any thread may ask for the number of the CPU that it stands on.
    let standing = unsafe { libc::sched_getcpu() };
    let standing = usize::try_from(standing).map_err(|_| "cpus: the thread's own CPU")?;
    if cpus.len() > 1 {
        cpus.remove(standing);
    }
    Ok(cpus)
}

/// What the shape's objects charge, in units.
pub(super) struct Charges {
    /// One object of each class, in the shape's order.
    pub(super) classes: Vec<u64>,
    /// The smallest class's object.
    pub(super) least: u64,
    /// An object of the storage's two caps, the largest one it admits. It can span two extents where no class does.
    pub(super) capped: u64,
    /// The first extent of that object, the charge that maintenance counts free units in.
    pub(super) first: u64,
}

/// The charges of `shape`'s objects, by the product's geometry of an object over the tenure's chunk.
///
/// # Errors
///
/// The text names a shape with no class, or an object past the object limit.
pub(super) fn charges(shape: &Shape) -> Result<Charges, String> {
    let record = RecordConfig {
        chunk_len: CHUNK_LEN,
    }
    .validate()
    .map_err(|error| format!("record config: {error:?}"))?;
    let object = |bytes: usize| ObjectGeometry::new(bytes as u64, &record);
    let classes = (shape.classes.iter()).map(|class| Some(object(class.staged())?.total_units()));
    let classes = classes.collect::<Option<Vec<_>>>();
    let (metadata, body) = caps(&shape.classes);
    let capped = object(metadata.saturating_add(body));
    let (Some(classes), Some(capped)) = (classes, capped) else {
        return Err("classes: an object past the object limit".to_owned());
    };
    Ok(Charges {
        least: classes.iter().copied().min().ok_or("classes: none")?,
        classes,
        capped: capped.total_units(),
        first: capped.units(0),
    })
}

/// What the caller of a plan states of its volume, of the driver and of the host that the tenure runs on. A measure takes the
/// rates from its gate and the table from its host, and a case states its own.
#[derive(Debug, Clone, Copy)]
pub(super) struct Asked<'a> {
    /// The operations and the bytes that the volume is provisioned to complete in a second.
    pub(super) rates: (u64, u64),
    pub(super) limits: ReservationLimits,
    /// The host's table of running owners, which a start of the host enters for its seat. With none stated the form of a
    /// tree whose host seats its owner takes the seat that such a start has on a host with no other owner, and the plan
    /// states that ([`Stated::table`]).
    pub(super) seats: Option<Seats<'a>>,
}

/// Where a start of the host reads its running owners and the memory nodes of its CPUs.
#[derive(Debug, Clone, Copy)]
pub(super) struct Seats<'a> {
    /// The roots of the host's kernel state: the nodes of its CPUs and of the controller, its memory and its free pages.
    pub(super) host: &'a crate::bind::Host,
    /// The device lock directory, which holds an entry for each running owner.
    pub(super) locks: &'a Path,
    /// The PCI address of the device's controller, whose node the seating prefers, where the caller knows one.
    pub(super) controller: Option<&'a str>,
}

/// Over which table the seat of a plan was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Table {
    /// The host's own, which the plan's caller stated. The plan holds its entry there for as long as it lives.
    Stated,
    /// One of the form's own that held no other owner, since the caller stated none.
    Alone,
}

/// An owner's places for live PUTs, which its two classes hold apart, and the one client's share of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Places {
    pub(super) large: u32,
    pub(super) small: u32,
    pub(super) client_large: u32,
    pub(super) client_small: u32,
}

/// What a plan was asked for, what its owner runs at and what the front of the record's rows ran at, for the caller's
/// record. A member is `None` where the module's tree has nothing of the kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stated {
    /// The operations and the bytes a second that the host planned from.
    pub(super) rates: Option<(u64, u64)>,
    /// The most requests that the front of the record's rows lets stand in flight, which is no member of the owner.
    pub(super) load: u32,
    pub(super) places: Places,
    /// The fragments of a get's window and of a PUT's.
    pub(super) windows: (u32, u32),
    /// The packets of the owner's receive pool, and those of them that it keeps from data use.
    pub(super) pool: (u32, u32),
    /// The bytes that one write joins at most.
    pub(super) write_join: Option<u32>,
    /// The datagrams that one poll receives and sends at most.
    pub(super) batch: u32,
    /// The bytes that one turn copies out of packets at most.
    pub(super) copy_bytes: usize,
    /// The threads beside the owner's own that check the bodies of fills and the bytes of hits, and the CPUs that the host set
    /// apart for them, one each. A tree whose owner has no such thread states none of either.
    pub(super) check_threads: usize,
    pub(super) check_cpus: CpuSet,
    /// The commands that one poll of the storage submits, the ends that it applies and the bytes that it checks, at most.
    pub(super) poll: TickConfig,
    /// The commands of the command table that its read, metadata and reservation commands leave to writes.
    pub(super) write_share: u32,
    /// The payload writes that stand open at the device at once at most. A write of the journal or of a checkpoint is none of
    /// them and can stand beside as many.
    pub(super) open_writes: Option<u32>,
    /// The commands that the command table holds.
    pub(super) depth: u16,
    /// Over which table the seat of the owner, of its helpers and of its checks was taken, and `None` on a tree whose host
    /// seats no owner.
    pub(super) table: Option<Table>,
}

/// The bounds of the journal that a tenure handed its duties, for the caller's record. The blocks of one journal command are
/// none of its members, since no tenure hands them over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Journal {
    /// Where the tenure took them, in the word of the caller's record.
    pub(super) from: &'static str,
    /// The nanoseconds of the setting by which the log seals an open block. A block can be sealed sooner, by a call that asks
    /// it, and it can stay open longer, behind sealed blocks that wait or by the log's pace. So this is a setting and no
    /// reading of how long a block gathered records.
    pub(super) gathers_ns: u64,
    /// The nanoseconds that the log's pace can hold an open block back, and `None` on a tree whose log has no pace.
    pub(super) rest_ns: Option<u64>,
    /// The age in nanoseconds of a block that is not durable past which the log refuses a record.
    pub(super) oldest_ns: u64,
    /// The blocks that may be not durable, the open one among them.
    pub(super) queue: u64,
    /// The blocks that may stand above the certified end.
    pub(super) uncertified: u64,
    /// The blocks of one reservation of the journal, and those ahead of its end at which the duties ask the next one.
    pub(super) step: u64,
    pub(super) margin: u64,
}

impl Journal {
    pub(super) fn of(bounds: SuffixBounds, from: &'static str) -> Journal {
        let limits = bounds.limits;
        Journal {
            from,
            gathers_ns: u64::from(limits.flush_ns),
            rest_ns: host_form::rest(&bounds),
            oldest_ns: limits.oldest_ns,
            queue: limits.queue_blocks as u64,
            uncertified: limits.uncertified,
            step: bounds.step,
            margin: bounds.margin,
        }
    }
}

/// What the form's constructor keeps of the owner that the module's tree deploys for the kind: each member is the answer of
/// a function of that deployment, and the form's doc names the function. A member that no such function gives is a choice
/// of the fixture, which that doc lists.
#[derive(Debug, Clone)]
pub(super) struct Answers {
    /// The shape under the record of the attach that this owner runs, which the rig is built from too.
    pub(super) shape: Shape,
    /// The pools of this owner's arena. In this tree it stands on the node of the shape's owner CPU. In the start commit's
    /// tree it stands on node 0 whatever that CPU, as that tree's own arena does.
    pub(super) arena: ValidatedBufferConfig,
    /// This owner's endpoint for one client. Its places for live PUTs are the host's. What the front of a plan keeps in
    /// flight at most is the shape's concurrency, which is no member of it, and a case can give a front another limit. Its
    /// maintenance work is counted from the least of the storage that the host's plan makes, and not from the least of the
    /// tenure's own storage ([`Plan::storage`]), which can be another.
    pub(super) owner: OwnerConfig,
    /// The endpoint's places for live PUTs.
    pub(super) places: Places,
    /// The most requests that the one client keeps in flight with none of its fills refused for want of a place, over the
    /// classes of the shape: the client's share of the places that a fill of each class goes to, and the lesser one where
    /// the shape has fills of both.
    pub(super) flights: u32,
    /// The marks that the storage of a tenure maintains under: the low units, the free slots, the retired allowance, the
    /// units apart, the units of a read and the spare rights.
    pub(super) marks: VolumeWatermarks,
    /// The packets of the arena's receive pool that the endpoint keeps from data use.
    pub(super) reserve: u32,
    /// The live requests that the storage holds leases and object rights for.
    pub(super) requests: u32,
    /// The CPUs of the storage's recovery helpers and of the store lane.
    pub(super) helpers: CpuSet,
    /// The share of the volume's bytes that the recovery of this owner's storage takes, the units of its checkpoints among
    /// them, and none on a tree whose host plans no owner.
    pub(super) recovery_io: Option<HostShare>,
    /// The CPUs on which this owner checks the bodies of fills and the bytes of hits apart from its own thread, one thread
    /// each. None of them is among `helpers`.
    pub(super) checks: Vec<usize>,
    /// The rates that this side of the plan was made from, and the join of its attach.
    pub(super) rates: Option<(u64, u64)>,
    pub(super) write_join: Option<u32>,
    /// The storage poll of the attach, the share of its command table that is left to writes, and its bound on the payload
    /// writes that stand open.
    pub(super) poll: TickConfig,
    pub(super) write_share: u32,
    pub(super) open_writes: Option<u32>,
    /// Over which table the seat was taken, and `None` on a tree whose host seats no owner.
    pub(super) table: Option<Table>,
    /// What the form holds for as long as the plan lives: the owner's entry in a table that the caller stated.
    pub(super) entry: Option<Arc<dyn Debug + Send + Sync>>,
}

/// The host's side of a plan, closed (HOST-CLOSED). It reads as its [`Answers`] and no member of it can be set: the one
/// way to a value is the form's constructor, which alone can make the seal that [`Host::sealed`] asks for.
#[derive(Debug, Clone)]
pub(super) struct Host(Answers);

impl Host {
    /// The host's side that holds `answers`, for the form's constructor, which proves itself by its seal.
    pub(super) fn sealed(_: &host_form::Seal, answers: Answers) -> Self {
        Self(answers)
    }
}

impl Deref for Host {
    type Target = Answers;

    fn deref(&self) -> &Answers {
        &self.0
    }
}

/// A member that a case gives a plan where the host's side has another, or where no plan makes it ([`Plan::cased`]). Each
/// is one case's need, by name and with no value of the caller's.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cased {
    /// A longest wait of a request at the endpoint of 7 s, for the case of a request held to its own owner's wait.
    WaitOfSevenSeconds,
    /// A longest wait of 9 ms, for the same case, under which a fill is sent again.
    WaitOfNineMillis,
    /// A get's window of 16 fragments at the most, for the case of eight flights that stand at the owner together.
    GetWindowOfSixteen,
    /// An endpoint of no datagram a poll, for the case of what a tenure's checks refuse.
    BatchOfNone,
    /// A prefix of 32 units, which leaves the journal fewer blocks than one step, for the case of duties whose open stops.
    PrefixOfThirtyTwo,
}

#[derive(Debug, Clone)]
pub(super) struct Plan {
    host: Host,
    /// The endpoint that the tenure's owner starts with: the host's, but for what a case gave it.
    endpoint: OwnerConfig,
    /// The limits of the driver that the host's side was planned for.
    limits: ReservationLimits,
    /// The volume record's layout. Its entries are the pool's slots.
    layout: Layout,
    /// Whether a case gave the plan a member of its own. No record of a run states such a plan ([`Plan::stated`]).
    cased: bool,
}

impl Plan {
    /// Plans a tenure of `shape` whose layout is sized for `fills` fills and `passes` checkpoints. Both are the
    /// caller's estimates, and the layout they size bounds the tenure: it ends as a fault at a pass's start that finds
    /// none of the layout's slots free, `passes` of them and at least [`MIN_SLOTS`], and where the journal comes within
    /// its handoff margin. A tenure that uses its slots and its journal's blocks a second time, as SLOT-PER-PASS has it of
    /// the slots, can run past both counts. Passes can start once the tenure serves and its open has settled, so both
    /// counts take in the load ahead of a measured span, and an eviction or an expiry counts with the fills.
    ///
    /// `residents` counts the resident keys of each class at their most, in the order of the shape's classes, and sums
    /// to the shape's keys. A tape that draws each key's class at equal weights gives no equal counts, so its caller
    /// counts the tape.
    ///
    /// The pool holds a slot for each key, one for each PUT in flight, one for each smallest object that the retired
    /// allowance of the host's marks admits, since a replaced object keeps its slot until its removal is durable, and the
    /// free slots that those marks keep. The journal holds one block for each fill, since the log may seal a block behind
    /// every record, and the margins of the suffix bounds.
    ///
    /// The host's side of the plan comes from the tree that the module is built in ([`host_form::host`]), for the shape and
    /// what its caller states in `asked`. The marks are that side's, whole: this function works out none of them, and the
    /// layout is made for them.
    ///
    /// # Errors
    ///
    /// The text names the shape's member or the count that no layout holds, a class of the shape that the client starts no
    /// flight over, a
    /// load of no request, resident counts that are not the shape's, the host's refusal of the shape at the rates of `asked`,
    /// a load that passes the flights that the client has places for over the shape's classes, whose fills the owner would
    /// refuse for want of one, or the payload that the residents fill past the low mark. A class that the host's storage does
    /// not admit and a load past the client's flights are found behind the host's side, whose storage the form makes for its
    /// answers and drops. Both stand ahead of the tenure's own storage, of its store and of its driver.
    pub(super) fn over(
        shape: &Shape,
        residents: &[u64],
        fills: u64,
        passes: u32,
        asked: &Asked<'_>,
    ) -> Result<Self, String> {
        let largest = shape.largest()? as u64;
        if largest > EXTENT_PAYLOAD {
            return Err(format!(
                "classes: a class of {largest} bytes passes one extent's payload of {EXTENT_PAYLOAD}"
            ));
        }
        let charges = charges(shape)?;
        // A front whose objects are the shape's classes starts no flight while they name such a class, whichever one the
        // request is of. A front takes its objects from its caller, so this holds the plan's own list: it is no check of a
        // front that is given another one, which the client cuts where such a front plays.
        if let Some(class) = shape.classes.iter().find(|class| unfit(class)) {
            return Err(format!("classes: no front plays a tape over {class:?}"));
        }
        if shape.concurrency == 0 {
            return Err("concurrency: a load of no request plays no row".to_owned());
        }
        let counted = residents.iter().map(|&keys| u128::from(keys)).sum::<u128>();
        if residents.len() != shape.classes.len() || counted != u128::from(shape.keys) {
            return Err(format!(
                "residents: {residents:?} for {} keys of {} classes",
                shape.keys,
                shape.classes.len()
            ));
        }
        let host = host_form::host(shape, asked)?;
        let (load, places) = (shape.concurrency, host.places);
        if host.flights < load {
            let (most, large, small) = (host.flights, places.client_large, places.client_small);
            return Err(format!(
                "rates: a load of {load} passes the {most} requests that the client has places for over these classes, of its {large} large and {small} small"
            ));
        }
        let (puts, marks) = (u64::from(host.owner.put.puts), host.marks);
        let kept = (marks.retired_units / charges.least).checked_add(marks.min_free_slots as u64);
        let entries = kept
            .and_then(|kept| shape.keys.checked_add(puts)?.checked_add(kept))
            .and_then(|slots| u32::try_from(slots).ok())
            .ok_or("keys: the pool's slots")?;
        let slots = passes.max(MIN_SLOTS as u32);
        let margins = 2 * (BOUNDS.step + BOUNDS.margin) + BOUNDS.limits.uncertified;
        let units = prefix_floor(u64::from(slots), u64::from(entries))
            .and_then(|floor| floor.checked_add(fills)?.checked_add(margins))
            .and_then(|units| units.checked_next_multiple_of(MAX_ROOT_UNIT / IO_UNIT as u64))
            .ok_or("fills, passes: the prefix")?;
        let layout = Layout {
            units,
            slots,
            slot_units: u32::try_from(slot_units(u64::from(entries)))
                .map_err(|_| "keys: the slot units")?,
            entries,
        };
        let payload = (shape.payload(&layout)? / IO_UNIT) as u64;
        let resident = (residents.iter().zip(&charges.classes))
            .map(|(&keys, &units)| u128::from(keys) * u128::from(units))
            .sum::<u128>();
        let low = marks.low_units;
        let free = u128::from(payload).saturating_sub(resident);
        let placeable = free - free % u128::from(charges.first);
        if placeable < u128::from(low) {
            return Err(format!(
                "keys: beside the population's {resident} units the payload's {payload} leave {placeable} placeable, under the low mark's {low}"
            ));
        }
        Ok(Self {
            endpoint: host.owner,
            host,
            limits: asked.limits,
            layout,
            cased: false,
        })
    }

    /// The host's side of the plan, which reads as its [`Answers`].
    pub(super) fn host(&self) -> &Host {
        &self.host
    }

    /// The endpoint that the tenure's owner starts with: the host's, but for a member that a case gave the plan.
    pub(super) fn endpoint(&self) -> OwnerConfig {
        self.endpoint
    }

    /// The most requests that the one client keeps in flight over this plan ([`Answers::flights`]).
    pub(super) fn flights(&self) -> u32 {
        self.host.flights
    }

    /// The limits of the driver that the plan was asked at.
    pub(super) fn limits(&self) -> ReservationLimits {
        self.limits
    }

    /// The volume record's layout.
    pub(super) fn layout(&self) -> Layout {
        self.layout
    }

    /// This plan with `member` as a case gives it, for the cases alone: it compiles in a test's build and in no other, and no
    /// command of a measure calls it. The host's side stays what the form answered, and the plan is marked, so
    /// [`Plan::stated`] refuses it: no record of a run states an owner or a layout that a case made. A get's window is only
    /// ever narrowed, since the arena holds the packets of the host's own.
    #[cfg(test)]
    pub(super) fn cased(&self, member: Cased) -> Self {
        let mut plan = self.clone();
        match member {
            Cased::WaitOfSevenSeconds => plan.endpoint.serve.max_wait_us = 7_000_000,
            Cased::WaitOfNineMillis => plan.endpoint.serve.max_wait_us = 9_000,
            Cased::GetWindowOfSixteen => {
                plan.endpoint.caps.window = plan.endpoint.caps.window.min(16);
            }
            Cased::BatchOfNone => plan.endpoint.batch = 0,
            Cased::PrefixOfThirtyTwo => plan.layout.units = 32,
        }
        plan.cased = true;
        plan
    }

    /// The shape that the plan runs, which its rig is built from.
    pub(super) fn shape(&self) -> &Shape {
        &self.host.shape
    }

    /// What a record of the rows of `front` states, where `front` is the one that played them. The load is the limit that
    /// `front` runs under, and no call gives a load without a front. The rest is what the plan was asked for and what the
    /// tenure's owner runs at: the endpoint, the pool and the attach that [`tenure`](super::tenure::tenure) starts from this
    /// plan, so it holds ahead of the tenure and while it serves. A caller that publishes the samples of a run or writes its
    /// record asks this ahead of either, so that a refusal here leaves nothing published.
    ///
    /// # Errors
    ///
    /// A plan that a case gave a member of its own: its owner or its layout is no host's, and no record of a run states it.
    pub(super) fn stated(&self, front: &Front<'_>) -> Result<Stated, String> {
        if self.cased {
            return Err(
                "plan: a case made a member of this plan, and no record of a run states it"
                    .to_owned(),
            );
        }
        let (host, owner) = (&self.host, &self.endpoint);
        Ok(Stated {
            rates: host.rates,
            load: front.flights(),
            places: host.places,
            windows: (owner.caps.window, owner.put.window),
            pool: (host.arena.pool(PoolKind::PacketReceive).count, host.reserve),
            write_join: host.write_join,
            batch: owner.batch,
            copy_bytes: owner.put.copy_bytes,
            check_threads: host.checks.len(),
            check_cpus: CpuSet::from_cpus(&host.checks).expect("the CPUs of a plan fit a set"),
            poll: host.poll,
            write_share: host.write_share,
            open_writes: host.open_writes,
            depth: host.shape.values().table_depth,
            table: host.table,
        })
    }

    /// The arena of a rig for this plan, on `platform`: a case's on a heap and a device's on huge pages. The plan asks for
    /// memory nodes and a page size, and the platform alone can give them: a heap takes the same configuration and binds
    /// nothing.
    ///
    /// # Errors
    ///
    /// The text names the arena's refusal.
    pub(super) fn arena(
        &self,
        platform: TestPlatform,
    ) -> Result<BufferArena<TestPlatform>, String> {
        BufferArena::initialize(
            &self.host.arena,
            platform,
            &mut EngineBudget::new(usize::MAX),
        )
        .map_err(|error| format!("arena: {error:?}"))
    }

    /// Holds a rig to what the plan and a driver of `limits` ask of it: `cap`, the bytes the owner may write, its
    /// `planner`, whose storage poll is the plan's, and its `arena`. That arena is configured for the plan's memory nodes and
    /// for huge pages of the plan's size, and its pools are the plan's in count and length. Its response buffers and its
    /// packets are all free at this reading, the first as the owner's start asks and the second since the plan states how
    /// many the owner receives into, and it has a receive buffer free, as the fencer asks. The volume's attach, that start and
    /// the fencer refuse a rig short of these as well, but behind the store's first records and the driver. They take a larger
    /// pool, any poll with no zero field, an arena on any node and of any page size, and a pool whose packets another holder
    /// has, over which the owner would hear no client. The rig runs at the depth and the buffer lengths that the shape's
    /// record states and at the poll and the pools that the plan states, so a run's record names what it ran at. A record
    /// names neither the nodes nor the page size, so this check alone holds the arena to the plan's. It reads the arena's
    /// configuration and not where its pages lie: a caller over a device owes a platform that places them.
    ///
    /// # Errors
    ///
    /// The text names the part of the rig that falls short or differs, with both figures.
    pub(super) fn carried(
        &self,
        (cap, planner): (u64, &Planner),
        arena: &BufferArena<TestPlatform>,
        limits: ReservationLimits,
    ) -> Result<(), String> {
        let bytes = self.host.shape.bytes;
        if bytes > cap {
            return Err(format!(
                "bytes: the plan's {bytes} pass the rig's cap of {cap}"
            ));
        }
        let (values, reserving) = (self.host.shape.values(), limits.commands());
        let depth = u64::from(planner.table_depth);
        let burst = u64::from(planner.tick.submit_burst.max(planner.tick.terminal_burst));
        // A write needs a slot beside every read, metadata and reservation command.
        let shares = [values.read_commands, values.metadata_commands, reserving];
        let shares: u64 = shares.into_iter().map(u64::from).sum();
        if shares >= depth || burst > depth {
            return Err(format!(
                "table depth: {depth} for {shares} commands beside a write and a burst of {burst}"
            ));
        }
        if planner.table_depth != values.table_depth {
            return Err(format!(
                "table depth: {depth} where the shape's record states {}",
                values.table_depth
            ));
        }
        if planner.tick != self.host.poll {
            return Err(format!(
                "storage poll: {:?} where the plan has {:?}",
                planner.tick, self.host.poll
            ));
        }
        let (planned, pools) = (&self.host.arena, arena.config());
        let [asked, held] = [planned, pools].map(|config| {
            let nodes: Vec<usize> = config.nodes().nodes().collect();
            (nodes, config.hugepage())
        });
        if held != asked {
            return Err(format!(
                "arena: the plan asks nodes and pages of {asked:?}, and the rig holds {held:?}"
            ));
        }
        for asked in PoolKind::ALL.map(|kind| planned.pool(kind)) {
            let held = pools.pool(asked.kind);
            if held != asked {
                return Err(format!(
                    "arena: the plan asks {asked:?}, and the rig holds {held:?}"
                ));
            }
        }
        let (report, held) = (limits.report_bytes(), pools.pool(PoolKind::Reservation));
        if held.count < reserving || held.buffer_len < report {
            return Err(format!(
                "arena: {reserving} commands and a Report of {report} bytes, and the rig holds {held:?}"
            ));
        }
        for (kind, buffers) in [
            (PoolKind::ReadResponse, "response buffers"),
            (PoolKind::PacketReceive, "packets"),
        ] {
            let report = arena.report(kind);
            if report.free != report.count {
                let (free, count) = (report.free, report.count);
                return Err(format!("arena: {free} of {count} {buffers} are free"));
            }
        }
        // The fencer writes its activation block from one.
        if arena.report(PoolKind::ReceiveWrite).free == 0 {
            return Err("arena: no receive buffer is free".to_owned());
        }
        Ok(())
    }

    /// Runs the volume's attach dry over `storage`, the rig's `arena` and `planner` and a stand-in driver of `limits`,
    /// and holds its charge to the planner's budget. It holds every rule of the attach that rests on these alone: the
    /// read commands and the read-ahead, the tick's fields, the buffers' lengths against the record's chunk, the free
    /// maintenance and reservation buffers against their commands, and the receive buffers that are not retired against
    /// the fills. What rests on the driver's own reports, and the charge of the owner's start, stay with the attach and
    /// that start. It takes no other limits than the plan was asked at, since the host's command table follows them.
    ///
    /// # Errors
    ///
    /// The text names the attach's refusal, or the charge past the budget.
    pub(super) fn attachable(
        &self,
        storage: &Storage<TestPlatform>,
        arena: &BufferArena<TestPlatform>,
        (planner, limits): (&Planner, ReservationLimits),
    ) -> Result<(), String> {
        if limits != self.limits {
            return Err(format!(
                "attach: the plan was asked at {:?}, and the driver has {limits:?}",
                self.limits
            ));
        }
        let disk = Dry::new(self.host.shape.bytes, &self.host.shape.values(), limits)
            .map_err(|error| format!("attach: {error}"))?;
        let charge = Volume::attach_charge(
            storage,
            arena,
            &disk,
            &*ScriptedClock::trusted(),
            &ServingAuthority::fixture_limits(limits),
            planner.table_depth,
            planner.tick,
        );
        let charge = charge.map_err(|error| format!("attach: {error:?}"))?;
        (EngineBudget::new(planner.budget).charge(charge))
            .map_err(|error| format!("attach: {error:?}"))
    }

    /// The storage of one tenure. Its marks are those of the host's side of the plan, as they stand there. Its recovery
    /// helpers take the CPUs that the host's side leaves them, and its recovery that side's share of the volume's bytes.
    ///
    /// # Errors
    ///
    /// The text names the refusal of the shape's payload under the layout, of a configuration, or of the storage's
    /// initialization.
    pub(super) fn storage(&self) -> Result<Storage<TestPlatform>, String> {
        let (shape, slots) = (&self.host.shape, self.layout.entries as usize);
        let (payload, cpus) = (shape.payload(&self.layout)?, self.host.helpers);
        let values = shape.values();
        let mut volume = host_form::volume_on(cpus, payload, self.layout.units, slots, &values);
        volume.record.chunk_len = CHUNK_LEN;
        volume.reserve_units = RESERVE_UNITS;
        volume.maintenance = Some(self.host.marks);
        if let Some(share) = self.host.recovery_io {
            volume.recovery.io = share;
        }
        volume.read_ops = values.read_ops;
        volume.read_commands = values.read_commands;
        volume.read_ahead = values.read_ahead;
        volume.metadata_commands = values.metadata_commands;
        let (puts, requests) = (self.endpoint.put.puts as usize, self.host.requests as usize);
        let (metadata_cap, body_cap) = caps(&shape.classes);
        let config = StorageConfig {
            page_size: 4096,
            engine_budget: ENGINE_BUDGET,
            body_cap,
            metadata_cap: Some(metadata_cap),
            lease_limit: 2 * requests + 16,
            object_rights: (requests + 1).max(8),
            reader_limit: 2,
            volume,
        };
        let validated = config
            .validate()
            .map_err(|error| format!("storage config: {error:?}"))?;
        let limits = [slots; SHARDS];
        let fills = [puts; SHARDS];
        let index = IndexConfig {
            shards: ShardLimits::Explicit(&limits),
            load: Ratio {
                numerator: 1,
                denominator: 2,
            },
            overflow: Ratio {
                numerator: 1,
                denominator: 1,
            },
            depth: 1,
            batch_max: 4,
            fills: &fills,
        }
        .validate(&validated)
        .map_err(|error| format!("index config: {error:?}"))?;
        let placement = PlacementConfig { control_home: 0 };
        let platform = TestPlatform::heap(validated.page_size());
        Storage::initialize_indexed(&validated, index, &placement, platform)
            .map_err(|failure| format!("storage: {:?}", failure.error))
    }

    /// The policy under which one pass follows another while the tenure serves, for as long as the layout has a slot free
    /// for the next one. Its time ceiling counts from `now_us`, a reading of the tenure's turn clock.
    ///
    /// # Errors
    ///
    /// The text names the policy's refusal.
    pub(super) fn policy(&self, now_us: u64) -> Result<CapturePolicy, String> {
        let slots = self.layout.entries as usize;
        let config = CaptureConfig {
            n_max: slots,
            slot_bound: slots,
            byte_trigger: u64::MAX,
            time_ceiling_ns: TIME_CEILING_NS,
            paced_unit_ns: PACED_UNIT_NS,
            fast_unit_ns: PACED_UNIT_NS,
            decision_ns: 1,
            max_removals_per_second: 1,
            q_cap: slots,
            extent_words: slots,
        };
        let now_ns = now_us.saturating_mul(1_000);
        CapturePolicy::new(config, now_ns, &mut EngineBudget::unlimited())
            .map_err(|error| format!("capture policy: {error:?}"))
    }
}
