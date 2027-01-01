//! The eighteen calls whose form differs between the two trees that the module is built in, in this tree's form.
//! `host_form.start.rs` holds the same functions in the start commit's form. Each form holds cases of what it answers on its
//! own tree. Those here are of the literal answers of `endpoint`, `rest` and `mismatched`, of what `host` takes from the
//! host's plan and from its seating and what it refuses, of the load that a record states over that plan, and of the cut and
//! the road of a fill over it. Those of the start form are of the fixture's endpoint, of buffers longer than a turn's bytes,
//! of the marks over an object of two extents, of what a plan states there and of the answer of `rest`.

use std::io::Write;
use std::ops::Range;
use std::thread::Scope;

use super::super::cell::ops::Outcome;
use super::super::cell::owner::Shape;
use super::super::cell::shape::Values;
use super::sizing::{Asked, Host};
use crate::bind::DeviceKind;
use crate::failover::poll::Holder;
use crate::failover::report::RecoveryStatus;
use crate::host::fencer::Release;
use crate::host::link::{Run, StatusCell};
use crate::host::serve::{Attachment, Endpoint, Handover};
use crate::host::time_namespace::Source;
use crate::host::{Duties, HostGate, Lane};
use crate::net::ownership::Shard;
use crate::net::{
    Datagrams, FragmentGeometry, Keys, Kind, Owner, OwnerConfig, PacketPool, RequestId,
};
use crate::storage::checkpoint::SuffixBounds;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::{Client, Store, WatermarkLog};
use crate::storage::{
    CommandTable, CpuSet, Disk, EngineBudget, HostGrant, PhysicalClock, Storage, TickConfig,
    VolumeConfig,
};

/// Starts the store lane in `scope` over `client`. A failed start drops the client in either form: this tree's
/// [`Lane::start`] leaves it in its place, which ends here, and the start commit's takes it by value.
pub(super) fn lane<'scope, 'env, S, L>(
    gate: &HostGate,
    scope: &'scope Scope<'scope, 'env>,
    client: Client<S, L>,
    storage: &'scope Storage<TestPlatform>,
    cpus: CpuSet,
) -> std::io::Result<Lane<'scope, S, L, TestPlatform>>
where
    S: Store + Send + 'scope,
    L: WatermarkLog + Send + 'scope,
{
    Lane::start(gate, scope, &mut Some(client), storage, cpus)
}

/// The kind that the module's owner serves, as the product's names have it. The measure's name for it is `io2`.
const KIND: DeviceKind = DeviceKind::Ebs;

pub(super) use deployed::Seal;

/// The start of this tree's owner over a volume of the module's kind, which the host's side of a plan is read from. The
/// module alone makes a [`Seal`], so nothing outside it, a case of this file among them, makes a [`Host`].
mod deployed {
    use std::fmt::Debug;
    use std::net::{Ipv4Addr, SocketAddrV4};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::super::super::cell::binding::Rated;
    use super::super::super::cell::owner::{ENGINE_BUDGET, Shape};
    use super::super::super::cell::shape::{Record, Values};
    use super::super::sizing::{Answers, Asked, Host, Places, Table, beside, caps};
    use super::super::tenure::timed;
    use super::KIND;
    use crate::bind::{NvmeBinding, OwnerBudgets, Seating, identities};
    use crate::failover::attachments::InstanceId;
    use crate::host::config::{Client, Config};
    use crate::host::plan::Plan;
    use crate::storage::owner_fixture::TestPlatform;
    use crate::storage::{CpuSet, Decision, IO_UNIT, PutClass};

    /// The proof that a [`Host`] comes from [`host`]: its member is private to this module.
    pub(in super::super) struct Seal(());

    /// What the form holds of a seat: the plan with the seat laid on it, the table that it was taken over, and the entry
    /// that stands in a table of the caller's.
    type Seated = (Plan, Table, Option<Arc<dyn Debug + Send + Sync>>);

    /// The plan that [`Plan::starting`] makes of a volume of `shape`'s bytes for its keys and its largest body, at the
    /// rates of `asked` and for one client, over the CPUs beside the owner's own. It is the plan ahead of the owner's
    /// seat: the host's start seats the owner behind it ([`seated`]). The members that no count of the plan rests on hold
    /// any value.
    ///
    /// # Errors
    ///
    /// The refusal of the limits, of the thread's affinity, or the plan's own, in its words.
    pub(super) fn plan(shape: &Shape, asked: &Asked<'_>) -> Result<Plan, String> {
        let (bounds, periods) = timed(asked.limits).map_err(|cut| cut.what)?;
        let (_, body) = caps(&shape.classes);
        let config = Config {
            state: PathBuf::new(),
            keys: PathBuf::new(),
            endpoint: 0,
            port: 4000,
            clients: vec![Client {
                principal: 0,
                address: SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 2), 4100),
            }],
            put: Vec::new(),
            hugepages: PathBuf::new(),
            no_iommu: false,
            limits: asked.limits,
            bounds,
            clock_error_us: 0,
            periods,
            volume_bytes: shape.bytes,
            keys_max: shape.keys,
            object_bytes: body as u64,
            engine_bytes: ENGINE_BUDGET as u64,
            volume_iops: Some(asked.rates.0),
            volume_bytes_per_sec: Some(asked.rates.1),
            owners: 1,
            attachment: InstanceId::new("i-00000000000000000")
                .ok_or("the attachment's instance")?,
        };
        let row = identities().find(|&(kind, _, _)| kind == KIND);
        let mapped = NvmeBinding {
            volume: String::new(),
            bdf: String::new(),
            nsid: 1,
            sector_size: 512,
            capacity: 0,
            original_driver: String::new(),
            original_override: None,
            kind: KIND,
            serial: String::new(),
            pci: row.map_or((0, 0), |(_, _, pci)| pci),
        };
        Plan::starting(&config, beside(shape)?, Some(&mapped))
            .map_err(|refused| format!("the host's plan: {refused}"))
    }

    /// The CPU that the owner of `shape` stands on and the CPUs that its process may use, that one among them: the pair's,
    /// or the calling thread's own where the shape states none.
    fn standing(shape: &Shape) -> Result<(u32, Vec<u32>), String> {
        let (owner, mut cpus) = match shape.cpus {
            Some(pair) => (pair.owner(), pair.recovery()),
            None => {
                let cpus =
                    CpuSet::current().map_err(|error| format!("cpus: the affinity: {error}"))?;
                // SAFETY: any thread may ask for the number of the CPU that it stands on.
                let standing = unsafe { libc::sched_getcpu() };
                let standing = u32::try_from(standing).map_err(|_| "cpus: the thread's own CPU")?;
                (standing, cpus)
            }
        };
        cpus.insert(owner as usize);
        let permitted = cpus.cpus().map(|cpu| u32::try_from(cpu).ok());
        let permitted = permitted.collect::<Option<Vec<u32>>>();
        Ok((owner, permitted.ok_or("cpus: a CPU past 32 bits")?))
    }

    /// `plan` with the seat that a start of the host takes for it: the start enters the host's table of running owners
    /// ([`OwnerBudgets::enter`]), which gives the owner its CPU and node, its recovery helpers theirs and the checks of
    /// bodies theirs, past each CPU that a running owner polls or checks on, and lays that seat on the plan
    /// ([`Plan::seated`]). This is that call, with the plan's own figures as the start hands them over: its budgets, its
    /// arena's bytes and the threads that it asks. The table is the caller's, and its entry then stands for as long as the
    /// plan holds it. Where the caller states none, the table is a directory of this call's own that holds no other owner
    /// and goes with the call: the seat of a host that runs no other owner. The start binds its thread to the seat's CPU;
    /// this call binds nothing, since the cell has pinned a pair's thread and a shape with no pair pins none.
    ///
    /// # Errors
    ///
    /// The start's refusal of the seat, in its words. A seat on another CPU than the pair's owner or on another node than
    /// the pair's: the cell pinned the thread ahead of the plan, so such a tenure would not run the host's seat.
    pub(super) fn seated(shape: &Shape, asked: &Asked<'_>, plan: Plan) -> Result<Seated, String> {
        static CALLS: AtomicU64 = AtomicU64::new(0);
        let call = CALLS.fetch_add(1, Ordering::Relaxed);
        let name = format!("io2-duties-{}-{call}", std::process::id());
        let (standing, permitted) = standing(shape)?;
        let permitted = plan.permitted(&permitted);
        let unbound = |_: u32| -> std::io::Result<Option<std::io::Error>> { Ok(None) };
        let seating = Seating {
            permitted: &permitted,
            standing,
            controller: asked.seats.and_then(|seats| seats.controller),
            arena: plan.backing()?,
            checks: plan.body_checkers(),
            bind: &unbound,
        };
        let enter = |host: &crate::bind::Host, locks: &Path| {
            OwnerBudgets::enter(host, locks, Path::new(&name), plan.budgets(), &seating)
                .map_err(|refused| format!("cpus: the host's seat: {refused}"))
        };
        let (entered, table) = match asked.seats {
            Some(seats) => (enter(seats.host, seats.locks)?, Table::Stated),
            None => {
                let own = std::env::temp_dir().join(format!("kestrike-{name}"));
                let entered = enter(&crate::bind::Host::system(), &own);
                // The table held this call's entry alone, and nothing reads it behind the seat.
                let _ = std::fs::remove_dir_all(&own);
                (entered?, Table::Alone)
            }
        };
        let seat = entered.seat().clone();
        if let Some(pair) = shape.cpus {
            let (seated, node) = (seat.processor(), seat.node().unwrap_or(0));
            if seated != pair.owner() || node != pair.memory_node() {
                return Err(format!(
                    "cpus: a start of the host seats this owner on CPU {seated} of node {node}, and the pair has it on CPU {} of node {}",
                    pair.owner(),
                    pair.memory_node()
                ));
            }
        }
        let cpus = |seat: &[u32]| seat.iter().map(|cpu| *cpu as usize).collect::<Vec<_>>();
        let recovery = CpuSet::from_cpus(&cpus(seat.recovery()))
            .ok_or("cpus: a recovery CPU beyond the affinity mask")?;
        // A shape with no pair pins no thread, so its memory stands on node 0, where the cell's rig has its arena.
        let node = shape.cpus.and(seat.node());
        let plan = plan.seated(recovery, (&cpus(seat.checks()), seat.shares()), node)?;
        let entry: Arc<dyn Debug + Send + Sync> = Arc::new(entered);
        Ok((plan, table, (table == Table::Stated).then_some(entry)))
    }

    /// Holds `record`, which a rig of the plan is built from, to the attach of `plan`. The cell makes its record of a kind
    /// from a plan of its own at the same rates, over 1,024 keys on 1 GiB. The slots that a volume keeps free back its PUTs,
    /// and the PUTs its write buffers and its command table, so at other sizes the two can be two attaches. A record takes
    /// its poll from nothing but the cell's plan, so none can be made here for the sizes at which they part.
    ///
    /// # Errors
    ///
    /// The text gives both attaches with their polls.
    pub(super) fn runs(plan: &Plan, record: &Record) -> Result<(), String> {
        let (shaped, values) = (plan.shaped(), record.values());
        let own = Values {
            read_ops: shaped.shape.read_ops,
            read_commands: shaped.shape.read_commands,
            read_ahead: shaped.shape.read_ahead,
            buffer_bytes: shaped.shape.buffer_bytes,
            table_depth: shaped.shape.table_depth,
            metadata_commands: shaped.shape.metadata_commands,
            write_join: shaped.shape.write_join,
            read_buffers: Some(shaped.read_buffers),
            write_buffers: Some(shaped.write_buffers),
            read_buffer_bytes: Some(shaped.read_buffer_bytes),
            kept_tails: plan.kept_tails().is_some(),
            ..values
        };
        let (planned, stated) = ((own, plan.tick()), (values, record.tick()));
        match planned == stated {
            true => Ok(()),
            false => Err(format!(
                "the host's plan: at these sizes it runs {planned:?}, and a rig would run the cell's record of the rates, {stated:?}"
            )),
        }
    }

    /// The body of [`super::host`], which alone makes the seal.
    pub(super) fn host(shape: &Shape, asked: &Asked<'_>) -> Result<Host, String> {
        if let Some(bytes) = shape.record.as_ref().and_then(Record::budget)
            && bytes != ENGINE_BUDGET
        {
            return Err(format!(
                "engine budget: the shape's record states {bytes} bytes, and each storage of a plan is held to {ENGINE_BUDGET}"
            ));
        }
        let node = shape.cpus.and_then(|cpus| cpus.node()).unwrap_or(0);
        if node != 0 {
            return Err(format!(
                "cpus: the owner's CPU is on memory node {node}, and the start commit's owner has its arena on node 0 whatever its CPU"
            ));
        }
        let (plan, table, entry) = seated(shape, asked, plan(shape, asked)?)?;
        if let (Some(_), Some(short)) = (shape.cpus, plan.body_check_shortfall()) {
            return Err(short);
        }
        let rated = Rated {
            host: plan.grant(),
            limits: asked.limits,
        };
        let record = Record::selected(KIND.name(), Some(&rated))?.ok_or("the cell's record")?;
        runs(&plan, &record)?;
        let (data, storage) = (plan.dataplane(), plan.storage(TestPlatform::heap(4096))?);
        let mut classes = [false; 2];
        for class in &shape.classes {
            let admitted = match storage.decide_admission(Some(class.metadata), Some(class.body)) {
                Decision::Admit(admitted) => admitted,
                refused => {
                    return Err(format!(
                        "classes: the storage of the host's plan answers {refused:?} to {class:?}"
                    ));
                }
            };
            // The owner's own sort of a fill, by the units that its storage admits it at.
            let small = PutClass::of(admitted.units() * IO_UNIT as u64) == PutClass::Small;
            classes[usize::from(small)] = true;
        }
        let marks = storage.floor_terms().and_then(|terms| terms.marks);
        let marks = marks.ok_or("the storage of the host's plan answers no maintenance marks")?;
        let owner = plan.owner(&storage)?;
        let (arena, put) = (data.arena.validate(), owner.put);
        let places = Places {
            large: put.puts - put.small_puts,
            small: put.small_puts,
            client_large: put.peer_puts - put.peer_small_puts,
            client_small: put.peer_small_puts,
        };
        // A fill that the owner takes for a small one goes to a small place alone: where the client's share of those is
        // full the owner refuses it and lends it no large one. So the client's flights are held to its share of the
        // places that the shape's fills go to: the small share counts where a class of the shape is a small fill, and the
        // large one where a class is a large fill. An owner that sets no small place apart counts every fill as large.
        let flights = match (places.small, classes) {
            (0, _) | (_, [_, false]) => places.client_large,
            (_, [false, true]) => places.client_small,
            (_, [true, true]) => places.client_large.min(places.client_small),
        };
        let shape = Shape {
            record: Some(record),
            ..shape.clone()
        };
        let answers = Answers {
            places,
            flights,
            marks,
            owner,
            reserve: data.reserve,
            requests: owner.request_slots,
            helpers: storage.recovery.cpus,
            recovery_io: Some(storage.recovery.io),
            checks: plan.body_check_cpus().to_vec(),
            rates: Some(asked.rates),
            write_join: Some(shape.values().write_join),
            poll: plan.tick(),
            write_share: plan.shaped().write_commands,
            open_writes: Some(plan.shaped().open_writes),
            table: Some(table),
            entry,
            shape,
            arena: arena.map_err(|error| format!("arena config: {error:?}"))?,
        };
        Ok(Host::sealed(&Seal(()), answers))
    }
}

/// The host's side of a plan for `shape`, at the rates and over the table of `asked`: what an owner of this tree starts with
/// on a volume of the kind. It is the module's one constructor of a [`Host`], and it works out no figure of the deployment:
/// it asks the functions that a start of the host runs and keeps what they answer. The start commit has no owner that
/// starts, so its form keeps the shape's own record and the wire fixture's values.
///
/// What each member is the answer of:
///
/// - The attach, whole and with its join, and the storage poll: `host::plan::Plan::starting`, by `shaped` and `tick`. They
///   take the place of a record that `shape` states, and the join that the plan states is the one of the record that takes
///   its place.
/// - The pools of the arena, the packets of the receive pool among them, and the packets kept from data use:
///   `Plan::dataplane`. The rig's driver registers that arena, so a write can leave from the packets that brought its
///   bytes. The volume decides that by the record's length: one of more than half the join leaves from its packets, and a
///   shorter one from a copy, which the volume can join with others.
/// - The endpoint: the windows, the budgets of a turn, each count of requests and of live PUTs, the client's share of them,
///   the waits and the maintenance work: `Plan::owner`, over the storage that `Plan::storage` initialized, which the form
///   makes for the call and drops.
/// - The marks of the storage: the low units, the free slots, the retired allowance, the units apart, the units of a read
///   and the spare rights, all six as that same storage holds them, which `watermarked` of `host/plan.rs` made. The
///   tenure's own storage carries them whole and its layout is made for them ([`Plan::over`](super::sizing::Plan::over)).
/// - Whether the owner takes a class, and for a small place or a large one: `decide_admission` of that storage and
///   `PutClass::of`, as the owner's PREPARE sorts a fill. The flights that the client has places for follow from it: its
///   share of the places that the fills of the shape's classes go to, and the lesser share where the shape has both.
/// - The owner's CPU and node, the CPUs of the recovery helpers and those of the threads that check bodies:
///   `bind::OwnerBudgets::enter`, the seating of a start, over the table that `asked` states, and `Plan::seated` with its
///   answer. At the rates of the kind's workload the host starts one such thread.
/// - The share of the volume's bytes that the recovery of its storage takes, and the bound on the payload writes that stand
///   open with the share of the command table that is left to writes: that storage and `Plan::shaped`.
///
/// The fixture's choices: what no function of the deployment gives a rig. No case and no record of a run may state one of
/// them as the deployment's.
///
/// 1. The layout of the tenure's storage: a checkpoint slot for each pass, a journal block for each fill, and a pool of a
///    slot for each key, each PUT, each smallest object of the retired allowance and the free slots of the marks. The host
///    lays out a volume that the control plane made.
/// 2. That storage's metadata cap, the largest of the shape's classes, where the host's is 64 bytes whatever the classes,
///    and the limits of its recovery but the CPUs and the share. A class that the host's storage does not admit is refused,
///    so a fill of this tenure is one that the deployed owner's storage takes too.
/// 3. The bounds of the journal, the ceiling and the pace of the capture policy, and the periods of the views and of the
///    listing: the gated owner's and the tenure's constants.
/// 4. The engine budget: the cell's, which the form hands the host's plan as its configuration's. A record that states
///    another is refused.
/// 5. One client with its address and its keys, and the tenure's gate, which reads no grant.
/// 6. The depth of the command table and the bound on the open payload writes as the host asks them of the device. A
///    serving start attaches at the lower shape that its gate derives where the device grants fewer commands; the tenure
///    does not, and such a device refuses its attach behind the store's first records.
/// 7. The record that a rig is built from: the cell's, of 1,024 keys on 1 GiB at the same rates. Sizes at which the host's
///    attach is another are refused.
/// 8. With no table stated, a host that runs no other owner, and with no address stated, no controller. A shape with no
///    CPU pair pins no thread: it is seated for the CPU that the planning thread stands on, and its memory stands on
///    node 0.
/// 9. The five members that a case can give a plan in a test's build, each by its name: a longest wait of 7 s and one of
///    9 ms, a get's window of 16 fragments, a batch of no datagram, and a prefix of 32 units
///    (`Plan::cased`). No record of a run states a plan that holds one.
///
/// The host lays the arena on the memory node of the owner's CPU. The start commit's owner has its arena on node 0 whatever
/// that CPU is, so over a CPU on another node the two trees would not run one comparison, and the form takes no pair that
/// states such a node. A pair whose host states no node for that CPU is taken, as a start of the host takes it, with the arena
/// on node 0. Nothing then says that the CPU lies there.
///
/// # Errors
///
/// A record with another engine budget than the one that each storage of a plan is held to. A CPU pair that states another
/// node than 0. The refusal of the seat by the host's start, a thread that may use one CPU alone among them, and a seat on
/// another CPU or node than the pair's. A pair whose seat leaves no CPU of its own for a thread that the host's owner checks
/// bodies on: over such a pair the tenure would run another owner than the one of its rates. A shape with no pair goes on
/// without the thread where its seat has none for it, as a start of the host does over two CPUs. The refusal of the thread's
/// affinity, and the plan's refusal of the shape or the rates, in its words. Sizes at which the cell's record of the rates is
/// another attach than the plan's. A class that the storage of the host's plan does not admit: that storage is made ahead
/// of the answer, and the refusal stands ahead of the tenure's own storage, of its store and of its driver.
pub(super) fn host(shape: &Shape, asked: &Asked<'_>) -> Result<Host, String> {
    deployed::host(shape, asked)
}

/// The storage's test volume with `cpus` for its recovery helpers and the write rules of `values`, which the start
/// commit's volume has none of. It reads no affinity of the calling thread, where `test_volume_with` does.
pub(super) fn volume_on(
    cpus: CpuSet,
    payload: usize,
    units: u64,
    slots: usize,
    values: &Values,
) -> VolumeConfig {
    VolumeConfig {
        write_join: values.write_join,
        write_cut: values.read_buffer_bytes.unwrap_or(0),
        best_fit: values.best_fit,
        hold_full: values.hold_full,
        ..crate::storage::test_volume_on(cpus, payload, units, slots)
    }
}

/// The hand-over of a bring-up's final status, in one try. The start commit's [`Handover`] lacks two of the members set
/// here, `ended` and `sink`. The first labels the exit of the incarnation before this one, for the statuses that a
/// bring-up publishes on its way. A tenure runs one incarnation and none before it, so there is no exit to label.
/// `sink` takes the line of a load held on a clock refusal. The bring-up writes it on the owner's thread, so a call of
/// `sink` and the drop of what it answers must not block, as [`Handover::sink`] asks. Nothing here holds `sink` to that. The
/// tenure hands over [`std::io::sink`], which never blocks.
pub(super) fn handover<'w>(
    (holder, shard, run): (Holder, Shard, Run),
    (status, sink): (&'w StatusCell, &'w mut dyn Write),
    recovery: RecoveryStatus,
) -> Handover<'w> {
    Handover {
        holder,
        shard,
        run,
        ended: None,
        status,
        recovery,
        tries: 1,
        sink,
    }
}

/// The shape of the first argument of [`recover`](crate::host::recover()) and of [`bring_up`](crate::host::bring_up())
/// for the gate type `G` that its user names: a borrow of the gate beside one of a time namespace's source.
pub(super) type Gated<'g, G> = (&'g G, &'g Source<'g>);

/// The gate beside the constant reading of the initial time namespace, as the host's cases hand it, so the tenure holds
/// its process to no time namespace on either tree: a caller that runs on a host and needs the product's check makes it
/// itself, as the gated owner's command does with [`Source::host`].
pub(super) fn gated(gate: &HostGate) -> Gated<'_, HostGate> {
    (gate, &Source::INITIAL)
}

/// What the fencer's release leaves of the rig's driver: the driver, the command table that still holds it, or neither. The
/// match names every variant, so one that comes to this tree's [`Release`] later fails to compile here. Two of them hold no
/// driver, and the start commit's has one such.
pub(super) fn released<D: Disk>(release: Release<'_, D>) -> Option<Result<D, CommandTable<'_, D>>> {
    match release {
        Release::Driver(disk) => Some(Ok(disk)),
        Release::Outstanding(table) => Some(Err(table)),
        Release::Unconnected | Release::Refused => None,
    }
}

/// Owes the duties a publication, which makes their next start due. This tree's duties start no pass at the policy's
/// time ceiling while the tenure's named checkpoint holds every change, and the start commit's start one at each
/// ceiling.
pub(super) fn owe<S: Store, L: WatermarkLog>(duties: &mut Duties<'_, S, L, TestPlatform>) {
    duties.owe_publication();
}

/// The storage side of the attach. The start commit's [`Attachment`] lacks the member `grant`. Here it is
/// [`HostGrant::UNSTATED`], the grant of a start that states no rate and grants no bytes. The tenure's gate is
/// [`HostGate::qualified`], which reads no grant, so the value takes no part in the attach: [`host`] has already taken the
/// shape from the plan.
pub(super) fn attachment(
    storage: &Storage<TestPlatform>,
    clock: Box<dyn PhysicalClock>,
    depth: u16,
    tick: TickConfig,
) -> Attachment<'_, TestPlatform> {
    Attachment {
        storage,
        clock,
        depth,
        grant: HostGrant::UNSTATED,
        tick,
    }
}

/// Holds the payload writes that stand open at the device at once to `open_writes`, as a serving start of this tree
/// does between its attach and its owner's start. The writes of the journal and of a checkpoint are not among them: one can
/// stand beside as many. The start commit's start sets no such bound and its volume has none.
pub(super) fn bound_writes<'a, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, TestPlatform, D, T>,
    open_writes: Option<u32>,
) {
    if let Some(most) = open_writes {
        owner.bound_open_writes(most);
    }
}

/// The payload writes that the owner's volume has room for at this reading, which its bound on them holds down.
pub(super) fn write_room<'a, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, TestPlatform, D, T>,
) -> Option<usize> {
    Some(owner.volume_write_room())
}

/// The threads beside the owner's own that the owner checks bodies on.
pub(super) fn check_threads<'a, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, TestPlatform, D, T>,
) -> Option<usize> {
    Some(owner.body_check_threads())
}

/// Ends those threads, for an owner that stays with the rig and that nobody turns any more. The owner then checks a body on
/// its own thread, and it has none to check.
///
/// # Errors
///
/// The text of the owner's refusal where one of the threads has a job out: a turn of the owner alone takes the job back, so
/// the threads run on.
pub(super) fn end_checks<'a, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, TestPlatform, D, T>,
) -> Result<(), String> {
    let ended = owner.check_bodies_on(&[], &mut EngineBudget::unlimited());
    ended.map_err(|refused| refused.to_string())
}

/// The nanoseconds that the pace of this tree's log can hold an open block back, from the bounds that a tenure hands its
/// duties. The start commit's bounds have no such member.
pub(super) fn rest(bounds: &SuffixBounds) -> Option<u64> {
    Some(u64::from(bounds.limits.rest_ns))
}

/// The network side of the owner. The start commit's [`Endpoint`] lacks the member `body_check_cpus`, the CPUs that the
/// bring-up starts a thread on each of for the checks of bodies. Here it is the plan's list, as in a start of the host.
pub(super) fn endpoint<'k, 'm, 'a, T>(
    (config, keys): (OwnerConfig, Keys<'k>),
    checks: &[usize],
    transport: T,
    receive: &'m PacketPool<'a>,
) -> Endpoint<'k, 'm, 'a, T> {
    Endpoint {
        config,
        keys,
        transport,
        receive,
        body_check_cpus: checks.to_vec(),
    }
}

/// The bytes of fragment `index` of a fill of `len` bytes, and none behind the last one. There is none either while the
/// client may send no data of the fill. For most fills that lasts until the owner's READY, which names the length of the
/// first fragment, short where the owner writes the fill from its packets. A fill of one fragment that the session lets the
/// client send ahead has its cut without a READY. The product's client takes a fragment under that cut alone.
pub(super) fn fragment<'m, T: Datagrams<'m>>(
    client: &crate::net::Client<'m, T>,
    fill: RequestId,
    index: u32,
    len: usize,
) -> Option<Range<usize>> {
    let (first, total) = (client.put_first(fill)?, len as u64);
    let held = u64::from(index) < FragmentGeometry::cut_fragments(first, total);
    let range = held.then(|| FragmentGeometry::cut_fragment(first, index, total))?;
    Some(range.start as usize..range.end as usize)
}

/// The kind of the frame that ends a get which hits, where it is the last of its request's frames of that kind. The
/// start commit's owner sends a frame of its own behind the object's last DATA frame, and this tree's ends the get with
/// that DATA frame.
pub(super) fn hit_end() -> Kind {
    Kind::Data
}

/// The cell's outcome of a get that ended complete with other bytes than the named object's, or otherwise behind such a
/// byte. The start commit's cell has no outcome of its own for it. Over either tree the io2 module's count takes it for a
/// failed get.
pub(super) fn mismatched() -> Outcome {
    Outcome::Mismatched
}

/// Ends the tenure's second use of its journal blocks and checkpoint slots, as a write of its metadata area that ends
/// otherwise than written does. The start commit's storage makes no second use of either and holds no such mark. It is a
/// seam of a case: no watch of a measure calls it.
pub(super) fn stray(storage: &Storage<TestPlatform>) {
    storage.stray();
}

mod deployed_tests {
    use super::super::super::cell::ops::Op;
    use super::super::super::cell::owner::{Shape, cpus_of};
    use super::super::super::cell::shape::Record;
    use super::super::super::cell::timed::Row;
    use super::super::client_tests::{WAIT_US, mixed, request, standing_over, watched};
    use super::super::front::{Front, Tape};
    use super::super::front_tests::{stated, step};
    use super::super::sizing::{Asked, Plan, RECORD, Table};
    use super::super::sizing_tests::{Tabled, asked, small};
    use crate::storage::owner_fixture::TestPlatform;
    use crate::storage::{AttachShape, CpuSet, Decision, NodeMask, PoolKind};

    /// The host's own plan for `shape`, with the seat of a start of the host laid on it.
    fn planned(shape: &Shape, asked: &Asked<'_>) -> crate::host::plan::Plan {
        let plan = super::deployed::plan(shape, asked).unwrap();
        let (plan, ..) = super::deployed::seated(shape, asked, plan).unwrap();
        plan
    }

    /// A plan runs the attach that the host plans at the same rates: the rig's shape and storage poll, the pools of its
    /// arena, the join of its storage and the share of the volume's bytes that its storage's recovery takes. The case takes
    /// each value from the host's own plan and states none, so a form
    /// that keeps the case's record or leaves the join out fails here. The two rules by which the kind places a fill, the
    /// best fit and the hold of a full volume, are the kind's row's at the volume that the form makes. The storage states
    /// the second of them alone, so the first one is read at that volume.
    ///
    /// The volume cuts a write at the length of a read buffer, as the host's start holds it to. At the workload's rates that
    /// is the whole buffer of 262,144 bytes. 24,000 operations and 1,500 MiB a second give each buffer four commands, so
    /// there it is 65,536.
    #[test]
    fn a_plan_runs_the_host_s_own_attach_whole_and_with_its_join() {
        let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
        let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
        let host = planned(&shape, &asked());
        let values = plan.shape().values();
        let ran = AttachShape {
            read_ops: values.read_ops,
            read_commands: values.read_commands,
            read_ahead: values.read_ahead,
            buffer_bytes: values.buffer_bytes,
            table_depth: values.table_depth,
            metadata_commands: values.metadata_commands,
            write_join: values.write_join,
        };
        assert_eq!(ran, host.shaped().shape);
        assert!(ran.write_join > 0, "premise: the kind joins");
        assert_eq!(plan.shape().tick(), host.tick());
        let arena = plan.host().arena.clone();
        assert_eq!(Ok(arena), host.dataplane().arena.validate());
        assert_eq!(plan.storage().unwrap().write_join, ran.write_join);
        assert_eq!(plan.storage().unwrap().recovery.io, host.recovery_share());
        let row = AttachShape::named(super::KIND.name()).unwrap();
        assert!(row.best_fit && row.hold_full, "premise: the kind's rules");
        let cpus = CpuSet::current().unwrap();
        let formed = super::volume_on(cpus, 48 << 20, 896, 721, &values);
        let rules = (formed.write_join, formed.best_fit, formed.hold_full);
        assert_eq!(rules, (ran.write_join, row.best_fit, row.hold_full));
        assert_eq!(plan.storage().unwrap().hold_full, row.hold_full);
        let parted = Asked {
            rates: (24_000, 1_500 << 20),
            ..asked()
        };
        let parted = super::host(&shape, &parted).unwrap().shape.values();
        let cuts = [values, parted]
            .map(|values| super::volume_on(cpus, 48 << 20, 896, 721, &values).write_cut);
        assert_eq!(cuts, [262_144, 65_536]);
    }

    /// The host sets one CPU beside the owner's apart for the one thread that checks bodies at the workload's rates, and leaves
    /// the other one to the helpers of the tenure's storage. At 6,000 operations and 1,500 MiB a second it asks for no such
    /// thread, and the helpers have both. A pair of two CPUs leaves none for the thread and is refused in the host's words.
    /// The pair's CPUs stand on node 0 of the case's own host, which runs no other owner.
    #[test]
    fn a_plan_sets_a_cpu_beside_the_owner_s_apart_for_the_checks_of_bodies() {
        let tabled = Tabled::on(&[(0, &[3, 7, 11])]);
        let slow = (6_000, 1_500 << 20);
        let planned = |cpus: &[usize], rates| {
            let shape = Shape {
                concurrency: 4,
                cpus: Some(cpus_of(Ok(CpuSet::from_cpus(cpus).unwrap()), Ok(7)).unwrap()),
                ..small(24, &[(48, 241_011)], RECORD).unwrap()
            };
            let asked = Asked {
                rates,
                ..tabled.asked()
            };
            let plan = Plan::over(&shape, &[24], 24, 8, &asked)?;
            let (helpers, stated) = (plan.storage()?.recovery.cpus, stated(&plan));
            let apart = stated.check_cpus.cpus().collect::<Vec<_>>();
            assert_eq!(stated.check_threads, apart.len());
            assert_eq!(stated.table, Some(Table::Stated));
            assert_eq!(plan.host().checks, apart, "what the endpoint is handed");
            Ok::<_, String>((apart, helpers))
        };
        let held = |cpus: &[usize]| CpuSet::from_cpus(cpus).unwrap();
        let fast = asked().rates;
        assert_eq!(planned(&[3, 7, 11], fast), Ok((vec![11], held(&[3]))));
        assert_eq!(planned(&[3, 7, 11], slow), Ok((vec![], held(&[3, 11]))));
        let why = planned(&[3, 7], fast).expect_err("no CPU for the thread");
        assert!(why.starts_with("body checks: 0 of 1 threads"), "{why}");
    }

    /// The checks of bodies take the CPU that a start of the host seats them on, over the host's own table of running owners.
    /// The owner has CPU 7 of node 0, and CPU 3 is the helpers' as the lowest. Of 9 and 11 the start takes the one on the
    /// owner's node, and the higher one where both or neither lie there. The case's host states each node. A form that keeps
    /// the plan's own choice ahead of the seat has 11 each time.
    ///
    /// In the last arm another owner has entered the table with its thread of the checks on CPU 11. The start passes that
    /// CPU by for the checks and for the helpers, so the checks stand on 9 and the helpers keep 3 alone. A form that sorts the
    /// CPUs itself knows nothing of that owner and has 11: it read no table. The case enters that owner by the host's own
    /// call and takes each figure that it expects from the rule of that call's doc, worked by hand.
    #[test]
    fn the_checks_of_bodies_take_the_cpu_that_the_host_s_seating_grants_them() {
        use crate::bind::{OwnerBudgets, Seating};
        let held = |cpus: &[usize]| CpuSet::from_cpus(cpus).unwrap();
        let pair = cpus_of(Ok(held(&[3, 7, 9, 11])), Ok(7)).unwrap();
        let pair = pair.on(Some(0));
        let shape = Shape {
            cpus: Some(pair),
            ..small(24, &[(48, 241_011)], RECORD).unwrap()
        };
        let seated = |tabled: &Tabled| {
            let plan = Plan::over(&shape, &[24], 24, 8, &tabled.asked()).unwrap();
            let helpers = plan.storage().unwrap().recovery.cpus;
            assert_eq!(plan.host().helpers, helpers, "the helpers of the storage");
            (plan.host().checks.clone(), helpers)
        };
        let arms: [(Option<u32>, Option<u32>, usize, [usize; 2]); 4] = [
            (Some(0), Some(1), 9, [3, 11]),
            (Some(0), None, 9, [3, 11]),
            (Some(0), Some(0), 11, [3, 9]),
            (Some(1), Some(1), 11, [3, 9]),
        ];
        for (nine, eleven, granted, helpers) in arms {
            let mut nodes = vec![(0_u32, vec![3_u32, 7]), (1, vec![])];
            for (cpu, node) in [(9, nine), (11, eleven)] {
                if let Some(node) = node {
                    nodes[node as usize].1.push(cpu);
                }
            }
            let nodes: Vec<(u32, &[u32])> =
                (nodes.iter().map(|(node, cpus)| (*node, &cpus[..]))).collect();
            let seat = seated(&Tabled::on(&nodes));
            assert_eq!(seat, (vec![granted], held(&helpers)), "{nine:?} {eleven:?}");
        }
        let tabled = Tabled::on(&[(0, &[1, 3, 5, 7, 9, 11])]);
        let unbound = |_: u32| -> std::io::Result<Option<std::io::Error>> { Ok(None) };
        let other = Seating {
            permitted: &[1, 5, 11],
            standing: 5,
            controller: None,
            arena: 2 << 20,
            checks: 1,
            bind: &unbound,
        };
        let name = std::path::Path::new("/etc/kestrike-owner/other.conf");
        let other = OwnerBudgets::enter(&tabled.host, &tabled.locks, name, 1, &other).unwrap();
        let entered = (other.seat().processor(), other.seat().checks());
        assert_eq!(entered, (5, &[11][..]), "premise: the other owner's seat");
        assert_eq!(seated(&tabled), (vec![9], held(&[3])));
        drop(other);
    }

    /// A shape with no CPU pair is seated as a start of the host seats an owner over the CPUs of the thread that plans it. A
    /// thread that may use one CPU has no seat, as no start has one there. Over two CPUs one is the owner's and one the
    /// helpers', and the shape goes on without the thread of the checks. From the third CPU on it has that thread. Each
    /// thread of the case is held to as many CPUs as it names, as far as the case's own thread has them. A form that counts
    /// the owner's CPU among those beside it states a thread over two CPUs, and one that refuses such a shape as it refuses
    /// a pair fails there too. The plan states that it was seated over a table of the form's own.
    #[test]
    fn a_shape_with_no_pair_has_a_thread_of_the_checks_from_its_third_cpu_on() {
        let own: Vec<usize> = CpuSet::current().unwrap().cpus().collect();
        for (count, seated) in [(1, None), (2, Some((1, 0))), (3, Some((1, 1)))] {
            let Some(cpus) = own.get(..count) else {
                continue;
            };
            let held = CpuSet::from_cpus(cpus).unwrap();
            let planned = std::thread::spawn(move || {
                held.apply_current().unwrap();
                let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
                let plan = Plan::new(&shape, &[24], 24, 8)?;
                assert_eq!(stated(&plan).table, Some(Table::Alone));
                Ok::<_, String>((plan.host().helpers.len(), plan.host().checks.len()))
            });
            match (planned.join().unwrap(), seated) {
                (Err(why), None) => assert!(why.starts_with("cpus: the host's seat: "), "{why}"),
                (planned, seated) => assert_eq!(planned.ok(), seated, "{count} CPUs"),
            }
        }
    }

    /// A plan whose sizes give another attach than the cell's record of its rates is refused with both. 100,000 keys of
    /// 8 KiB on 8 GiB at 32,000 operations a second keep 97 slots free, which back 48 large PUTs at two slots each and 96
    /// write buffers. So 48 writes stand beside 128 reads, one metadata command and two reservation commands, a table of
    /// 179. The cell's record comes of 1,024 keys on 1 GiB, whose 64 free slots back 32 PUTs, and states 192. A rig is built
    /// from the record, so the plan would state a depth that its host does not run and refuse its own rig. At 24 keys the two
    /// are one attach at the same rates.
    #[test]
    fn a_plan_whose_rig_would_run_another_attach_than_its_host_is_refused() {
        let asked = Asked {
            rates: (32_000, 4_000 << 20),
            ..asked()
        };
        let over = |bytes, keys| {
            let shape = Shape {
                bytes,
                ..small(keys, &[(48, 8192)], RECORD).unwrap()
            };
            Plan::over(&shape, &[keys], keys, 8, &asked).map(|plan| stated(&plan).depth)
        };
        let why = over(8 << 30, 100_000).expect_err("two attaches");
        let (own, record) = why.split_once("the cell's record").expect("both attaches");
        assert!(
            own.starts_with("the host's plan: ") && own.contains("table_depth: 179"),
            "{why}"
        );
        assert!(record.contains("table_depth: 192"), "{why}");
        assert_eq!(over(64 << 20, 24), Ok(192));
    }

    /// A shape whose record states another engine budget than the one that each storage of a plan is held to is refused ahead
    /// of each other step, and so ahead of the two storages, neither of which would keep it: on a sound shape with no pair,
    /// and on a pair of node 1, whose own refusal comes ahead of any plan and behind the budget's. A record that states the
    /// enforced budget itself states nothing that a plan does not hold, and has the plan of a record with none. A form that
    /// refuses every stated budget fails on it, and one that refuses a budget on an unsound pair alone plans the first.
    #[test]
    fn a_shape_with_another_engine_budget_than_the_enforced_one_is_refused_ahead_of_any_storage() {
        use super::super::super::cell::owner::ENGINE_BUDGET;
        assert_eq!(ENGINE_BUDGET, 268_435_456, "premise: the cell's budget");
        let pair = cpus_of(Ok(CpuSet::from_cpus(&[3, 7, 11]).unwrap()), Ok(7)).unwrap();
        let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
        let budgeted = |bytes, cpus| {
            let shape = Shape {
                record: Some(Record::budgeted(shape.record.clone(), 8, bytes)),
                cpus,
                ..shape.clone()
            };
            Plan::new(&shape, &[24], 24, 8)
        };
        for cpus in [None, Some(pair.on(Some(1)))] {
            let why = budgeted(4096, cpus).map(drop);
            let why = why.expect_err("a budget that no storage keeps");
            let named = "engine budget: the shape's record states 4096 bytes, and each storage of a plan is held to 268435456";
            assert_eq!(why, named);
        }
        let stated = budgeted(268_435_456, None).expect("the enforced budget, stated");
        let plain = Plan::new(&shape, &[24], 24, 8).unwrap();
        assert_eq!(stated.host().owner, plain.host().owner);
        assert_eq!(stated.host().marks, plain.host().marks);
        assert_eq!(stated.layout(), plain.layout());
    }

    /// A class that the storage of a deployed owner does not admit is refused. That storage caps an object's metadata at 64
    /// bytes, whatever the classes are. The tenure's own storage takes its cap from the classes, so it would take a fill that
    /// the deployed owner refuses.
    #[test]
    fn a_class_past_the_metadata_of_a_deployed_owner_is_refused() {
        let planned = |metadata| {
            let shape = small(24, &[(48, 241_011), (metadata, 48)], RECORD).unwrap();
            Plan::new(&shape, &[12, 12], 24, 8).map(drop)
        };
        assert_eq!(planned(64), Ok(()));
        let why = planned(65).expect_err("a class that no deployed owner takes");
        assert!(
            why.starts_with("classes: the storage of the host's plan"),
            "{why}"
        );
    }

    /// The marks that a tenure's storage maintains under are those of the host's own storage for the same shape at the same
    /// rates, all six, at the workload's sizes: 64 GiB and 600,000 keys of the four classes. The case reads them from the
    /// storage of the host's plan, which nothing of the tenure's plan writes, and states the figures that it read there at
    /// the commit that introduced the case, so a host whose marks move fails it and shows the move. A tenure that works its
    /// own marks out, as one of this module did, has a low mark of 17,394 over an allowance of 15,104 and one free slot.
    ///
    /// The pool of the tenure's storage holds the slots that those marks ask beside the keys: one for each of the 256 PUTs,
    /// one for each 2 units of the retired allowance, since the smallest object charges 2, and the free slots of the marks.
    #[test]
    fn the_marks_of_a_tenure_s_storage_are_those_of_the_host_s_own_storage() {
        let shape = Shape {
            bytes: 64 << 30,
            keys: 600_000,
            ..mixed(24).0
        };
        let plan = Plan::new(&shape, &[150_000; 4], 600_000, 8).unwrap();
        let storage = plan.storage().unwrap();
        let own = storage.floor_terms().unwrap().marks.unwrap();
        let host = planned(&shape, &asked());
        let host = host.storage(TestPlatform::heap(4096)).unwrap();
        let host = host.floor_terms().unwrap().marks.unwrap();
        assert_eq!(own, host, "the tenure's marks and the host's");
        let figures = (host.low_units, host.min_free_slots, host.retired_units);
        assert_eq!(figures, (131_661, 13_546, 129_371), "the host's marks");
        let held = (host.apart_units, host.read_units, host.spare_rights);
        assert_eq!(held, (19_293, 59, 1), "the host's marks for reads");
        let slots = storage.pool().records().len() as u64;
        assert_eq!(slots, 600_000 + 256 + 129_371 / 2 + 13_546, "the pool");
    }

    /// The host's plan is made from the members of the shape, each read where it stands and handed over as it is. The case
    /// changes one member at a time and holds the plan to figures that the form takes no part in: the layout that the host's
    /// public sizing gives for the same bytes, keys and largest body, whose entries are the storage's slots, the empty
    /// payload that the storage counts behind that layout's prefix, and the largest body that the storage admits, with one
    /// byte more refused. So a form that states one of the three itself fails here, also one that states the workload's
    /// largest body, which each other case of this form has as its own, and one that hands over a key more than the shape
    /// has. The bytes are held to within one charge of the largest object, which the storage counts its payload in.
    #[test]
    fn the_host_s_plan_is_made_from_each_member_of_the_shape() {
        use super::super::super::cell::owner::ENGINE_BUDGET;
        use crate::host::plan::sizing::Sizing;
        let base = small(24, &[(48, 241_011)], RECORD).unwrap();
        for (bytes, keys, body) in [
            (64 << 20, 24, 241_011),
            (128 << 20, 24, 241_011),
            (64 << 20, 1_500, 241_011),
            (64 << 20, 24, 8_192),
        ] {
            let shape = Shape {
                bytes,
                keys,
                classes: small(keys, &[(48, body)], RECORD).unwrap().classes,
                ..base.clone()
            };
            let host = planned(&shape, &asked());
            let storage = host.storage(TestPlatform::heap(4096)).unwrap();
            let sized = Sizing::of(bytes, keys, body as u64, ENGINE_BUDGET as u64).unwrap();
            // The ceiling counts the empty payload in whole charges of the largest object, each under 64 units.
            let payload = bytes / 4096 - sized.layout.units;
            let ceiling = storage.floor_terms().unwrap().ceiling;
            let counted = (payload - 64..=payload).contains(&ceiling);
            assert!(counted, "{ceiling} units of {bytes} bytes");
            assert_eq!(
                sized.placed_bytes,
                body as u64 + 64,
                "premise: the sizing's body"
            );
            assert_eq!(host.layout(), sized.layout, "{keys} keys of {body} bytes");
            let slots = storage.pool().records().len() as u64;
            assert_eq!(slots, u64::from(sized.layout.entries), "{keys} keys");
            let one_more = Sizing::of(bytes, keys + 1, body as u64, ENGINE_BUDGET as u64);
            assert_ne!(
                one_more.unwrap().layout,
                sized.layout,
                "premise: a key moves it"
            );
            let admits = |body| {
                let decision = storage.decide_admission(Some(48), Some(body));
                matches!(decision, Decision::Admit(_))
            };
            assert_eq!(
                (admits(body), admits(body + 1)),
                (true, false),
                "{body} bytes"
            );
        }
    }

    /// A serving tenure's owner checks bodies on as many threads beside its own as its plan states, in each call of the
    /// watch. A bring-up that is handed no CPU for them starts none. On a host whose thread may use fewer than three CPUs the
    /// plan states none either.
    #[test]
    fn a_tenure_s_owner_checks_bodies_on_the_threads_that_its_plan_states() {
        let (shape, residents) = mixed(4);
        let plan = Plan::new(&shape, &residents, 8, 32).unwrap();
        let stated = stated(&plan).check_threads;
        let free = CpuSet::current().unwrap().len();
        assert_eq!(stated, usize::from(free > 2), "premise: one thread");
        let mut calls = 0;
        watched(&(shape, residents), &mut |turn| {
            assert_eq!(turn.check_threads(), Some(stated));
            calls += 1;
            calls == 4
        });
    }

    /// A CPU pair that states memory node 1 for the owner's CPU is refused in words that name the start commit's owner, whose
    /// arena stands on node 0 whatever its CPU. A pair on node 0, and one whose host states no node, are planned with the
    /// arena there. Of the second nothing says where its CPU lies.
    #[test]
    fn a_plan_refuses_an_owner_s_cpu_on_another_node_than_0() {
        let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
        let pair = cpus_of(Ok(CpuSet::from_cpus(&[3, 7, 11]).unwrap()), Ok(7)).unwrap();
        let planned = |node| {
            // A host that states node 0 for the owner's CPU, and one that states none for it.
            let tabled = match node {
                Some(_) => Tabled::on(&[(0, &[3, 7, 11])]),
                None => Tabled::on(&[(0, &[3, 11])]),
            };
            let shape = Shape {
                cpus: Some(pair.on(node)),
                ..shape.clone()
            };
            Plan::over(&shape, &[24], 24, 8, &tabled.asked()).map(|plan| *plan.host().arena.nodes())
        };
        for node in [None, Some(0)] {
            assert_eq!(planned(node), Ok(NodeMask::from_nodes(&[0]).unwrap()));
        }
        let why = planned(Some(1)).expect_err("an owner on another node");
        let named = "cpus: the owner's CPU is on memory node 1, and the start commit's owner has its arena on node 0 whatever its CPU";
        assert_eq!(why, named);
    }

    /// The endpoint's configuration that a tenure starts is the host's own, member by member, and so is each value that its
    /// plan states: at the small rig's sizes at two pairs of rates, whose tables and places differ, and at the sizes of the
    /// kind's workload, which alone has small places. The case takes each value from the host's plan and states none, so a
    /// form that states one of them itself fails here. Who may send to the endpoint is no part of it: the tenure hands it the
    /// keys of a fixture, and the host's plan names no client with the right to fill.
    #[test]
    fn a_plan_s_endpoint_is_the_host_s_own_at_the_small_rig_and_at_the_workload_s_sizes() {
        let (small, few) = mixed(24);
        let workload = Shape {
            bytes: 64 << 30,
            keys: 600_000,
            ..small.clone()
        };
        let many = vec![150_000; 4];
        let slow = Asked {
            rates: (6_000, 1_500 << 20),
            ..asked()
        };
        let mut depths = Vec::new();
        // The client's share of the places holds this load at the lower rates.
        let light = Shape {
            concurrency: 4,
            ..small.clone()
        };
        for ((shape, residents), asked, classed) in [
            ((light, few.clone()), slow, false),
            ((small, few), asked(), false),
            ((workload, many), asked(), true),
        ] {
            let host = planned(&shape, &asked);
            let storage = host.storage(TestPlatform::heap(4096)).unwrap();
            let owner = host.owner(&storage).unwrap();
            let plan = Plan::over(&shape, &residents, shape.keys, 8, &asked).unwrap();
            assert_eq!(plan.host().owner, owner);
            assert!(host.lends(), "the plan's pool backs its lending");
            let (data, shaped, stated) = (host.dataplane(), host.shaped(), stated(&plan));
            let mut pools = data.arena.pools.iter();
            let packets = pools.find(|pool| pool.kind == PoolKind::PacketReceive);
            assert_eq!(stated.rates, Some(asked.rates));
            assert_eq!(stated.load, shape.concurrency);
            assert_eq!(stated.windows, (owner.caps.window, owner.put.window));
            assert_eq!(stated.pool, (packets.unwrap().count, data.reserve));
            assert_eq!(stated.write_join, Some(shaped.shape.write_join));
            assert_eq!(stated.batch, owner.batch);
            assert_eq!(stated.copy_bytes, owner.put.copy_bytes);
            assert_eq!(stated.check_threads, host.body_check_cpus().len());
            assert_eq!(stated.poll, host.tick());
            assert_eq!(stated.write_share, shaped.write_commands);
            assert_eq!(stated.open_writes, Some(shaped.open_writes));
            assert_eq!(stated.depth, host.depth());
            depths.push(stated.depth);
            let places = stated.places;
            assert_eq!(
                (places.large, places.small),
                (shaped.puts, shaped.small_puts)
            );
            assert_eq!(places.small > 0, classed, "{places:?}");
            let client = (places.client_large, places.client_small);
            let put = owner.put;
            let share = (put.peer_puts - put.peer_small_puts, put.peer_small_puts);
            assert_eq!(client, share);
        }
        assert_ne!(depths[0], depths[1], "premise: the rates move the table");
    }

    /// The client's share of the places for large PUTs holds the load. At 6,000 operations and 1,500 MiB a second the host
    /// gives the one client half of eight places. A load of as many as its share is planned and one more is refused.
    #[test]
    fn a_plan_refuses_a_load_past_the_client_s_places_for_large_puts() {
        let (shape, residents) = mixed(24);
        let slow = Asked {
            rates: (6_000, 1_500 << 20),
            ..asked()
        };
        let planned = |concurrency| {
            let shape = Shape {
                concurrency,
                ..shape.clone()
            };
            Plan::over(&shape, &residents, 24, 8, &slow).map(|plan| plan.host().places)
        };
        let share = planned(1).unwrap().client_large;
        assert_eq!(share, 4, "premise: half of eight");
        assert!(planned(share).is_ok());
        let why = planned(share + 1).expect_err("a load past the share");
        let named = "rates: a load of 5 passes the 4 requests that the client has places for over these classes, of its 4 large and 0 small";
        assert_eq!(why, named);
    }

    /// The flights that the one client keeps are held to its share of the places that the fills of the shape's classes go
    /// to. 73,664 keys on 8 GiB at the case's rates leave the owner 23 large places and 4 small ones, 11 and 2 of them the
    /// client's. A fill of 32 KiB takes a large place, so over such bodies alone no fill can want a small one, and a load of
    /// 8 is planned: a plan that held every shape to the lesser share refuses it at 2. With a class of 8 KiB beside it, whose
    /// fills go to a small place alone, 2 flights are the most, and a load of 3 is refused with both shares: a plan that
    /// held every shape to the large share takes it. The largest body is the same in both shapes, so the host's plan and its
    /// places are one.
    #[test]
    fn a_client_s_flights_are_held_to_its_share_of_the_places_that_the_shape_s_fills_take() {
        let planned = |sizes: &[(usize, usize)], residents: &[u64], load| {
            let shape = Shape {
                bytes: 8 << 30,
                concurrency: load,
                ..small(73_664, sizes, RECORD).unwrap()
            };
            Plan::new(&shape, residents, 73_664, 8).map(|plan| {
                let places = plan.host().places;
                let shares = (places.client_large, places.client_small);
                ((places.large, places.small), shares, plan.flights())
            })
        };
        let large = planned(&[(48, 32_768)], &[73_664], 8);
        assert_eq!(large, Ok(((23, 4), (11, 2), 11)));
        let both = [(48, 32_768), (0, 8076)];
        let halves = [36_832, 36_832];
        assert_eq!(planned(&both, &halves, 2), Ok(((23, 4), (11, 2), 2)));
        let why = planned(&both, &halves, 3).expect_err("a load past the small share");
        let named = "rates: a load of 3 passes the 2 requests that the client has places for over these classes, of its 11 large and 2 small";
        assert_eq!(why, named);
    }

    /// The load that a record states is the limit that the front of its rows ran under. The plan has a load of 1, and at the
    /// case's rates its client has a share of 11 places and its owner 23. 24 gets are due at once. The plan's own front keeps
    /// one of them in flight, and a record of its rows states 1. A front that the case limits to 3 keeps three, and a record
    /// of its rows states 3. So a record states what its front ran at, and no other count of the plan, of the client or of
    /// the owner.
    #[test]
    fn a_row_states_the_flights_that_its_front_kept_and_not_the_plan_s_load() {
        let (mut shape, residents) = mixed(4);
        shape.concurrency = 1;
        let plan = Plan::new(&shape, &residents, 8, 32).unwrap();
        let places = plan.host().places;
        let apart = 3 < places.client_large && places.client_large < places.large;
        assert!(apart, "premise: four counts apart: {places:?}");
        let due = (0..24).map(|key| Row {
            offset_us: Some(0),
            request: request(Op::Get, key),
        });
        let rows: Vec<Row> = due.collect();
        let tape = Tape::checked(&rows).unwrap();
        standing_over(&plan, &mut |client, mut at, objects| {
            let own = Front::tape((tape, at), objects, &plan, client).unwrap();
            let other = Front::tape((tape, at), objects, &plan, client).unwrap();
            for (mut front, flights) in [(own, 1_u32), (other.limited(3), 3)] {
                assert_eq!(step(&mut front, client, at), Ok(false));
                let ran = (client.in_flight(), plan.stated(&front).unwrap().load);
                assert_eq!(ran, (flights as usize, flights));
                at += WAIT_US;
                let end = &mut |_, _, _| Ok(());
                client.turn(&mut || Some(at), end).unwrap();
            }
        });
    }
}

mod lent_tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use super::super::super::cell::ops::{Op, Outcome, Request, key_bytes};
    use super::super::super::cell::owner::{CellRig, Shape};
    use super::super::client::Objects;
    use super::super::client_tests::planned as planned_of;
    use super::super::client_tests::{SEED, frames, mixed, now_us, request, watched, watched_on};
    use super::super::sizing::{Plan, RECORD};
    use super::super::sizing_tests::small;
    use crate::net::{FRAGMENT_LEN, Kind};
    use crate::storage::device::sim::{Captured, SimControl};
    use crate::storage::{IO_UNIT, Operation, PoolKind};

    /// A fill leaves from its packets where its record is longer than half the join that the plan states, and from a copy
    /// where it is not. A record is the object behind its header, in whole units: that of an object of half the join's bytes
    /// is one unit longer than the half, and that of an object a unit shorter is the half itself. Three fills of each length
    /// follow one another, and each is read from the start of the attempt that the owner acknowledged to that acknowledgment.
    /// Every payload command of a shorter one starts in the receive-write pool, and every one of a longer one in the packet
    /// pool. A payload command is known by its place on the device, behind the layout's prefix, where the journal and the
    /// checkpoints lie, and its start by the place of its first byte in the rig's arena. The case counts each payload command
    /// of a fill by the pool that it starts in, so a fill with one command from its packets and one from a third pool fails
    /// it, where a look for one command in the right pool and none in the other would pass. Over an arena apart the command
    /// table takes no range of a packet, and no fill leaves from there.
    ///
    /// A command can join several ranges of memory, and the simulated driver records the place of the first one alone. So the
    /// case shows where each command begins, and not that each range behind the first lies in the same pool. One fill stands
    /// at a time, so the case shows no write that joins two.
    #[test]
    fn a_fill_leaves_from_its_packets_where_its_record_is_longer_than_half_the_join() {
        let join = |(shape, residents): &(Shape, Vec<u64>)| {
            let plan = Plan::new(shape, residents, 12, 8).unwrap();
            plan.host().write_join.unwrap() as usize
        };
        let half = join(&mixed(12)) / 2;
        let lengths = [half - IO_UNIT, half].map(|bytes| (48, bytes - 48));
        let shape = Shape {
            concurrency: 1,
            ..small(12, &lengths, RECORD).unwrap()
        };
        let sized = (shape, vec![6, 6]);
        assert_eq!(join(&sized), 2 * half, "premise: one join for both shapes");
        let prefix = planned_of(&sized).layout().units * IO_UNIT as u64;
        let objects = Objects {
            seed: SEED,
            classes: &sized.0.classes,
        };
        let control = Rc::new(RefCell::new(None::<SimControl>));
        let spans = RefCell::new([0..0, 0..0]);
        let (mut begun, mut acked) = (0, Vec::new());
        watched_on(
            &sized,
            &mut |rig| {
                let arena = rig.arena().config();
                spans.replace(
                    [PoolKind::PacketReceive, PoolKind::ReceiveWrite].map(|kind| {
                        let (start, pool) = (arena.start(kind), arena.pool(kind));
                        start..start + pool.count as usize * pool.buffer_len as usize
                    }),
                );
                let control = Rc::clone(&control);
                rig.watch = Some(Box::new(move |given| {
                    if let Some(given) = given {
                        control.replace(Some(given.clone()));
                    }
                }));
            },
            &mut |turn| {
                let mut client = turn.client.borrow_mut();
                let captured = || control.borrow().as_ref().unwrap().capture();
                let (now, key) = (now_us(), acked.len() as u64);
                if client.ready() && client.in_flight() == 0 {
                    let fill = Request {
                        class: usize::from(key >= 3),
                        ..request(Op::Fill, key)
                    };
                    client.start((now, now), fill, objects).unwrap();
                    begun = captured().events.len();
                }
                let mut ended = false;
                let end = &mut |_, outcome, _| {
                    ended = outcome == Outcome::Acked;
                    Ok(())
                };
                client.turn(&mut || Some(now), end).unwrap();
                if !ended {
                    return false;
                }
                let capture = captured();
                assert!(!capture.overflow, "the capture holds each command");
                let spans = spans.borrow();
                let mut writes = [0_usize; 3];
                for event in &capture.events[begun..] {
                    if let Captured::Submitted {
                        operation: Operation::Write,
                        device,
                        host,
                        ..
                    } = event
                        && device.start() >= prefix
                    {
                        let pool = spans.iter().position(|span| span.contains(host));
                        writes[pool.unwrap_or(2)] += 1;
                    }
                }
                acked.push(writes);
                acked.len() == 6
            },
        );
        // The payload commands of each fill that start in its packets, in a copy and elsewhere.
        let (shorter, longer) = acked.split_at(3);
        for &[packets, copies, elsewhere] in shorter {
            assert!(copies > 0, "a shorter fill wrote no payload");
            assert_eq!((packets, elsewhere), (0, 0), "a shorter fill");
        }
        for &[packets, copies, elsewhere] in longer {
            assert!(packets > 0, "a longer fill wrote no payload");
            assert_eq!((copies, elsewhere), (0, 0), "a longer fill");
        }
    }

    /// The READY of a fill of the largest class names a first fragment that is shorter than a full one and not empty, which
    /// the owner does where it writes the fill from its packets and where its receive pool holds the packets for each PUT
    /// that it admits. The frame states by how much the fragment is short. It is the answer to the fill that the case started,
    /// by the request of the BEGIN that the client sent for that key, and the client takes it: the first fragment that
    /// it then sends has the length that the READY leaves, and the second one a full fragment's. Each fragment that the case
    /// reads is one of that request, and the case gathers them by their index over as many turns as the two take, so two
    /// fragments of those lengths for another request fail it, and one fragment alone in a turn is no failure.
    #[test]
    fn a_large_fill_s_ready_names_a_short_first_fragment_where_the_pool_meets_the_lending() {
        let sized = mixed(4);
        let objects = Objects {
            seed: SEED,
            classes: &sized.0.classes,
        };
        let (mut asked, mut first) = (None, None);
        let mut lengths = BTreeMap::new();
        watched(&sized, &mut |turn| {
            let mut client = turn.client.borrow_mut();
            let mut arrived = frames(&client.net, 0).into_iter();
            if let Some(ready) = arrived.find(|frame| frame.kind == Kind::PutReady) {
                let short = 1..u64::from(FRAGMENT_LEN);
                assert!(short.contains(&ready.offset), "the first one: {ready:?}");
                assert_eq!(Some(ready.request), asked, "another fill's: {ready:?}");
                first.get_or_insert(FRAGMENT_LEN - ready.offset as u32);
            }
            let now = now_us();
            if client.ready() && client.in_flight() == 0 {
                let fill = request(Op::Fill, 2);
                client.start((now, now), fill, objects).unwrap();
            }
            let end = &mut |_, outcome, _| panic!("no READY: {outcome:?}");
            client.turn(&mut || Some(now), end).unwrap();
            let sent = frames(&client.net, 1);
            if let Some(begin) = sent.iter().find(|frame| frame.kind == Kind::PutBegin) {
                assert_eq!(begin.key, key_bytes(2), "the BEGIN of another key");
                asked.get_or_insert(begin.request);
            }
            for frame in sent.iter().filter(|frame| frame.kind == Kind::PutData) {
                assert_eq!(Some(frame.request), asked, "another fill's: {frame:?}");
                lengths.insert(frame.index, frame.datagram_len);
            }
            let (Some(first), Some(&head), Some(&next)) = (first, lengths.get(&0), lengths.get(&1))
            else {
                return false;
            };
            assert_eq!((head, next), (first, FRAGMENT_LEN));
            true
        });
    }

    /// An object of one whole extent, the largest that a class of the module can have: 64 bytes of metadata and 253,888 of
    /// body, the host's bound of each, are 253,952 bytes. These are 31 fragments of 8,192 bytes, and 32 where the first one
    /// is short. The case gathers the fragments by their index, over each fill that it starts until the owner acknowledges
    /// one. They have the indexes 0 to 31, each starts where the one of the index below it ends, and the last one ends at the
    /// object's last byte. An index that is sent again, by the same fill or by a later one, has the same range. The claim is
    /// that cut, and neither the order in which the fragments left nor that one fill sent all of them.
    #[test]
    fn a_fill_of_a_whole_extent_is_cut_into_32_fragments_that_end_at_its_last_byte() {
        let sized = (small(4, &[(64, 253_888)], RECORD).unwrap(), vec![4]);
        let objects = Objects {
            seed: SEED,
            classes: &sized.0.classes,
        };
        let (mut sent, mut acked) = (BTreeMap::new(), false);
        watched(&sized, &mut |turn| {
            let mut client = turn.client.borrow_mut();
            let now = now_us();
            if client.ready() && client.in_flight() == 0 {
                let fill = request(Op::Fill, 0);
                client.start((now, now), fill, objects).unwrap();
            }
            let end = &mut |_, outcome, _| {
                acked = outcome == Outcome::Acked;
                Ok(())
            };
            client.turn(&mut || Some(now), end).unwrap();
            let data = frames(&client.net, 1).into_iter();
            for frame in data.filter(|frame| frame.kind == Kind::PutData) {
                // The offset field holds the fragment's place in its low 48 bits.
                let place = frame.offset & ((1 << 48) - 1);
                let range = (place, u64::from(frame.datagram_len));
                let again = sent.insert(frame.index, range);
                assert_eq!(again.unwrap_or(range), range, "index {} twice", frame.index);
            }
            acked || sent.len() > 32
        });
        let mut end = 0;
        for (nth, (index, (place, len))) in (0..).zip(&sent) {
            assert_eq!((*index, *place), (nth, end));
            end += len;
        }
        assert_eq!((sent.len(), end, acked), (32, 253_952, true));
    }
}

mod literal_tests {
    use super::super::super::cell::ops::Outcome;
    use super::super::super::gated::owner::BOUNDS;
    use super::super::client::PACKET_LEN;
    use crate::net::owner_tests::{OWNER, packet_arena};
    use crate::net::{Keys, PacketPool};
    use crate::storage::PoolKind;

    /// The endpoint hands the bring-up the CPUs that it is given for the checks of bodies, in their order.
    #[test]
    fn the_endpoint_holds_the_cpus_that_it_is_handed_for_the_checks_of_bodies() {
        let packets = packet_arena(2, PACKET_LEN);
        let receive = PacketPool::new(&packets, PoolKind::PacketReceive, 1).unwrap();
        let keys = Keys {
            principals: &[],
            entries: &[],
            epoch: 1,
            put: &[],
        };
        let endpoint = super::endpoint((OWNER, keys), &[11, 5], (), &receive);
        assert_eq!(endpoint.body_check_cpus, [11, 5]);
    }

    /// The rest is read from the bounds that are handed over. The case gives that member two figures of its own, one after the
    /// other, so a form that answers with another member, or with a constant, fails.
    #[test]
    fn the_rest_of_an_open_block_is_the_handed_bounds_own() {
        let mut bounds = BOUNDS;
        for rest_ns in [23, 29] {
            bounds.limits.rest_ns = rest_ns;
            assert_eq!(super::rest(&bounds), Some(u64::from(rest_ns)));
        }
    }

    /// This tree's cell names the outcome, and the judge of the samples refuses a file that holds one. The module's other
    /// cases take the outcome from the form, so this one alone fails where the form answers another failure.
    #[test]
    fn a_get_of_other_bytes_ends_mismatched_over_this_tree_s_cell() {
        assert_eq!(super::mismatched(), Outcome::Mismatched);
    }
}
