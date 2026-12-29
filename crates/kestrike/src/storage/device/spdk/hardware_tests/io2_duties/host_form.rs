//! The fifteen calls whose form differs between the two trees that the module is built in, in this tree's form.
//! `host_form.start.rs` holds the same functions in the start commit's form. This tree's form alone holds cases: of the
//! literal answers that `endpoint` and `mismatched` give here, of the attach and the arena that `host` takes from the host's
//! plan, of the cut and the road of a fill over them, and of what `reported` gives of this tree's owner.

use std::io::Write;
use std::ops::Range;
use std::thread::Scope;

use serde_json::{Value, json};

use super::super::cell::binding::Rated;
use super::super::cell::ops::Outcome;
use super::super::cell::owner::Shape;
use super::super::cell::shape::{Record, Values};
use super::super::gated::owner::BOUNDS;
use super::sizing::{Asked, Host, Places};
use crate::bind::DeviceKind;
use crate::failover::poll::Holder;
use crate::failover::report::RecoveryStatus;
use crate::host::link::{Run, StatusCell};
use crate::host::serve::{Attachment, Endpoint, Handover};
use crate::host::time_namespace::Source;
use crate::host::{Duties, HostGate, Lane};
use crate::net::ownership::Shard;
use crate::net::{
    Datagrams, FragmentGeometry, Keys, Kind, Owner, OwnerConfig, PacketPool, RequestId,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::{Client, Store, WatermarkLog};
use crate::storage::{
    CpuSet, Disk, HostGrant, PhysicalClock, Platform, Storage, TickConfig, VolumeConfig,
    VolumeWatermarks,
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

/// The start of this tree's owner over a volume of the module's kind, which the host's side of a plan is read from.
mod deployed {
    use std::net::{Ipv4Addr, SocketAddrV4};
    use std::path::PathBuf;

    use super::super::super::cell::owner::{ENGINE_BUDGET, Shape};
    use super::super::sizing::{Asked, caps};
    use super::super::tenure::timed;
    use super::KIND;
    use crate::bind::{NvmeBinding, identities};
    use crate::failover::attachments::InstanceId;
    use crate::host::config::{Client, Config};
    use crate::host::plan::Plan;
    use crate::storage::CpuSet;

    /// The plan that [`Plan::starting`] makes of a volume of `shape`'s bytes for its keys and its largest body, at the
    /// rates of `asked` and for one client. The members that no count of the plan rests on hold any value.
    ///
    /// # Errors
    ///
    /// The refusal of the limits, or the plan's own, in its words.
    pub(super) fn plan(shape: &Shape, asked: &Asked) -> Result<Plan, String> {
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
        let plan = Plan::starting(&config, CpuSet::empty(), Some(&mapped))
            .map_err(|refused| format!("the host's plan: {refused}"))?;
        match shape.cpus {
            Some(cpus) => plan.seated(cpus.recovery(), cpus.node()),
            None => Ok(plan),
        }
    }
}

/// The host's side of a plan for `shape`, at the rates of `asked`: what an owner of this tree starts with on a volume of the
/// kind. The start commit has no owner that starts, so its form keeps the shape's own record and the wire fixture's values.
///
/// - The attach, whole and with its join, and the storage poll. They take the place of a record that `shape` states.
/// - The pools of the arena, the packets of the receive pool among them. The rig's driver registers that arena, so a write
///   can leave from the packets that brought its bytes. The volume decides that by the record's length: one of more than
///   half the join leaves from its packets, and a shorter one is copied and joined with others.
/// - The endpoint: the windows, the budgets of a turn, each count of requests and of live PUTs, the client's share of them,
///   the waits, and the packets kept from data use. `Plan::owner` asks for a storage that the same plan initialized, so the
///   form makes one for the call and drops it.
///
/// The storage of a tenure stays the module's own: its layout holds a checkpoint slot for each pass and a journal block for
/// each fill, and its watermarks stand at the floor of the owner's places, where the host's stand above it.
///
/// # Errors
///
/// The plan's refusal of the shape or the rates, in its words, and rates at which the host's owner checks the bodies of
/// fills on threads of its own, which the tenure's does not start.
pub(super) fn host(shape: &Shape, asked: &Asked) -> Result<Host, String> {
    let plan = deployed::plan(shape, asked)?;
    if let Some(checks) = plan.body_check_shortfall() {
        return Err(checks);
    }
    let rated = Rated {
        host: plan.grant(),
        limits: asked.limits,
    };
    let record = Record::selected(KIND.name(), Some(&rated))?;
    let (data, storage) = (plan.dataplane(), plan.storage(TestPlatform::heap(4096))?);
    let owner = plan.owner(&storage)?;
    let (arena, put) = (data.arena.validate(), owner.put);
    Ok(Host {
        places: Places {
            large: put.puts - put.small_puts,
            small: put.small_puts,
            client_large: put.peer_puts - put.peer_small_puts,
            client_small: put.peer_small_puts,
        },
        owner,
        reserve: data.reserve,
        requests: owner.request_slots,
        rates: Some(asked.rates),
        write_join: Some(plan.shaped().shape.write_join),
        poll: plan.tick(),
        open_writes: Some(plan.shaped().open_writes),
        shape: Shape {
            record,
            ..shape.clone()
        },
        arena: arena.map_err(|error| format!("arena config: {error:?}"))?,
    })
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
        best_fit: values.best_fit,
        hold_full: values.hold_full,
        ..crate::storage::test_volume_on(cpus, payload, units, slots)
    }
}

/// The hand-over of a bring-up's final status, in one try. The start commit's [`Handover`] lacks two of the members set
/// here, `ended` and `sink`. The first labels the exit of the incarnation before this one, for the statuses that a
/// bring-up publishes on its way. A tenure runs one incarnation and none before it, so there is no exit to label.
/// `sink` takes the line of a load held on a clock refusal. The bring-up writes it on the owner's thread, so a call of
/// `sink` and the drop of what it answers never block, as [`Handover::sink`] asks.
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

/// The volume's watermarks, with one free slot kept. The start commit's [`VolumeWatermarks`] lacks the last three
/// members. Their values here charge no unit that a read holds apart from the retired allowance, and hold none of an
/// object's rights back.
pub(super) fn watermarks(low_units: u64, retired_units: u64) -> VolumeWatermarks {
    VolumeWatermarks {
        low_units,
        min_free_slots: 1,
        retired_units,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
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

/// The network side of the owner. The start commit's [`Endpoint`] lacks the member `body_check_cpus`. The tenure names no
/// CPU in it, so the owner checks each body on its own thread, as the start commit's does. The host names none either at
/// the rates that [`host`] takes.
pub(super) fn endpoint<'k, 'm, 'a, T>(
    (config, keys): (OwnerConfig, Keys<'k>),
    transport: T,
    receive: &'m PacketPool<'a>,
) -> Endpoint<'k, 'm, 'a, T> {
    Endpoint {
        config,
        keys,
        transport,
        receive,
        body_check_cpus: Vec::new(),
    }
}

/// The bytes of fragment `index` of a fill of `len` bytes, none ahead of the owner's READY and none behind the last
/// fragment. The READY names the length of the first fragment, which is short where the owner writes the fill from its
/// packets, and the product's client takes a fragment under that cut alone.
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

/// The cell's outcome of a get that ended complete with other bytes than the named object's, or incomplete behind such a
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

/// The cap in nanoseconds on the log's pacing deadline that the tenure's log holds, the gated owner's. The start commit's log
/// holds no such cap.
pub(super) fn rest_ns() -> Option<u64> {
    Some(u64::from(BOUNDS.limits.rest_ns))
}

/// The figures of the owner's report that `RECORD` states, by name and each as [`PutReport`](crate::net::PutReport) holds
/// it. All are counted from the owner's start but for `room_waiters` and `record_waiters`, the fills that wait now, and
/// `lends`, which the owner sets once at its start: whether its receive pool holds the data packets that its put
/// configuration asks for lending. It says nothing of what the device then does with a fill's packets. Both forms name the
/// same ones.
pub(super) const REPORTED: &[&str] = &[
    "failed_publish",
    "failed_receive",
    "lends",
    "record_waiters",
    "record_waits",
    "refused_class",
    "reserve_refused_bootstrapping",
    "room_waiters",
    "room_waits",
];

/// The figures of [`REPORTED`] as the owner's report holds them. One that the start commit's report lacks is null there.
pub(super) fn reported<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
) -> Value {
    let puts = owner.put_report();
    json!({
        "failed_publish": puts.failed_publish,
        "failed_receive": puts.failed_receive,
        "lends": puts.lends,
        "record_waiters": puts.record_waiters,
        "record_waits": puts.record_waits,
        "refused_class": puts.refused_class,
        "reserve_refused_bootstrapping": puts.reserve_refused_bootstrapping,
        "room_waiters": puts.room_waiters,
        "room_waits": puts.room_waits,
    })
}

mod classed_tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use serde_json::json;

    use super::super::super::cell::ops::{Op, Request};
    use super::super::super::cell::sim::Sim;
    use super::super::super::cell::timed::Row;
    use super::super::client::Objects;
    use super::super::client_tests::{SEED, now_us, request};
    use super::super::front::Front;
    use super::super::hit_tests::{RUN, Run, played};
    use super::super::record::{Built, record};
    use super::super::sizing::{Plan, RECORD};
    use super::super::sizing_tests::small;
    use super::super::tenure::tenure;
    use super::super::tenure_tests::doubled;
    use crate::bind::authority_tests::{owner_records, owner_setup};
    use crate::host::Exit;
    use crate::storage::owner_fixture::TestPlatform;

    /// Holds `small` of the owner's places, and as many of the client's share, apart for small puts.
    fn classed(plan: &mut Plan, small: u32) {
        let put = &mut plan.host.owner.put;
        (put.small_puts, put.peer_small_puts) = (small, small);
    }

    /// Under one small put the owner refuses the second of two small fills that are due at once for its class, and with
    /// none, where it counts both as large ones, it refuses neither so. The expected counts are the case's own: it asks
    /// for two fills, each once.
    #[test]
    fn the_owner_s_count_of_fills_refused_for_their_class_is_what_the_case_asked_for() {
        let shape = small(2, &[(48, 100)], RECORD).unwrap();
        let fills = [0, 1].map(|key| Row {
            offset_us: Some(0),
            request: Request {
                class: 0,
                ..request(Op::Fill, key)
            },
        });
        let objects = Objects {
            seed: SEED,
            classes: &shape.classes,
        };
        for (small_puts, expected) in [(1, 1), (0, 0)] {
            let mut plan = Plan::new(&shape, &[2], 4, 8).unwrap();
            classed(&mut plan, small_puts);
            let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
            let setup = owner_setup();
            let mut rig = Sim::shaped(&arena, plan.shape());
            let (stop, mut front, mut count) = (AtomicBool::new(false), None, None);
            let records = owner_records(&setup);
            let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |turn| {
                let front =
                    front.get_or_insert_with(|| Front::tape((&fills, now_us()), objects, 2));
                let clock = &mut || Some(now_us());
                let ended = front.step(&mut turn.client.borrow_mut(), clock, &mut |_| Ok(()));
                if ended.unwrap() {
                    count = (turn.reported)()["refused_class"].as_u64();
                    stop.store(true, Ordering::Release);
                }
            });
            assert_eq!(ended, Ok(Exit::Stopped));
            assert_eq!(count, Some(expected), "under {small_puts} small puts");
        }
    }

    /// `RECORD` states the owner's count at both ends of the span, and the cap on the log's pacing as the tenure's log
    /// holds it. A load of two small objects at once under one small put has a fill refused for its class and sends it
    /// again, so the count is one or more at the span's opening. The span sends no fill, so its end reads the same.
    #[test]
    fn the_record_states_the_count_of_this_tree_s_owner_and_the_cap_of_its_log() {
        let shape = small(2, &[(48, 100)], RECORD).unwrap();
        let run = Run {
            flights: 2,
            change: |plan| classed(plan, 1),
            ..RUN
        };
        let left = played(&(shape.clone(), vec![2]), &[], run).left;
        let stated = left.span.json("io2", None, None);
        let [opening, end] =
            ["opening", "end"].map(|at| stated["reported"][at]["refused_class"].as_u64());
        assert!(opening.is_some_and(|count| count >= 1), "{stated}");
        assert_eq!(opening, end);
        let plan = Plan::new(&shape, &[2], 4, 8).unwrap();
        let built = Built {
            commit: "",
            install_run: 16,
        };
        let stated = record(Vec::new(), (&plan, 0, None), built);
        assert_eq!(stated["working"]["rest_ns"], 50_000_000);
    }
}

mod deployed_tests {
    use super::super::super::cell::owner::Shape;
    use super::super::client_tests::mixed;
    use super::super::sizing::{Asked, Plan, RECORD};
    use super::super::sizing_tests::{asked, small};
    use crate::storage::owner_fixture::TestPlatform;
    use crate::storage::{AttachShape, PoolKind};

    /// A plan runs the attach that the host plans at the same rates: the rig's shape and storage poll, the pools of its
    /// arena, and the join of its storage. The case takes each value from the host's own plan and states none, so a form
    /// that keeps the case's record or leaves the join out fails here.
    ///
    /// At 100,000 operations and 4,000 MiB a second the host's owner checks bodies on a thread of its own, and the form
    /// refuses the plan.
    #[test]
    fn a_plan_runs_the_host_s_own_attach_whole_and_with_its_join() {
        let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
        let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
        let host = super::deployed::plan(&shape, &asked()).unwrap();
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
        assert_eq!(Ok(plan.host.arena), host.dataplane().arena.validate());
        assert_eq!(plan.storage().unwrap().write_join, ran.write_join);
        let fast = Asked {
            rates: (100_000, 4_000 << 20),
            ..asked()
        };
        let why = super::host(&shape, &fast).expect_err("an owner with a body checker");
        assert!(why.starts_with("body checks: "), "{why}");
    }

    /// The endpoint that a tenure starts is the host's own, member by member, and so is each value that its plan states: at
    /// the small rig's sizes at two pairs of rates, whose tables and places differ, and at the sizes of the kind's workload,
    /// which alone has small places. The case takes each value from the host's plan and states none, so a form that states
    /// one of them itself fails here.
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
            let host = super::deployed::plan(&shape, &asked).unwrap();
            let storage = host.storage(TestPlatform::heap(4096)).unwrap();
            let owner = host.owner(&storage).unwrap();
            let plan = Plan::over(&shape, &residents, shape.keys, 8, &asked).unwrap();
            assert_eq!(plan.host.owner, owner);
            assert!(host.lends(), "the plan's pool backs its lending");
            let (data, shaped, stated) = (host.dataplane(), host.shaped(), plan.stated());
            let mut pools = data.arena.pools.iter();
            let packets = pools.find(|pool| pool.kind == PoolKind::PacketReceive);
            assert_eq!(stated.rates, Some(asked.rates));
            assert_eq!(stated.load, shape.concurrency);
            assert_eq!(stated.windows, (owner.caps.window, owner.put.window));
            assert_eq!(stated.pool, (packets.unwrap().count, data.reserve));
            assert_eq!(stated.write_join, Some(shaped.shape.write_join));
            assert_eq!(stated.batch, owner.batch);
            assert_eq!(stated.copy_bytes, owner.put.copy_bytes);
            assert_eq!(stated.poll, host.tick());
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
            Plan::over(&shape, &residents, 24, 8, &slow).map(|plan| plan.stated().places)
        };
        let share = planned(1).unwrap().client_large;
        assert_eq!(share, 4, "premise: half of eight");
        assert!(planned(share).is_ok());
        let why = planned(share + 1).expect_err("a load past the share");
        let named = "rates: a load of 5 passes the client's 4 places for large PUTs";
        assert_eq!(why, named);
    }
}

mod lent_tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use super::super::super::cell::ops::{Op, Outcome};
    use super::super::super::cell::owner::CellRig;
    use super::super::client::Objects;
    use super::super::client_tests::{SEED, frames, mixed, now_us, request, watched, watched_on};
    use super::super::sizing::RECORD;
    use super::super::sizing_tests::small;
    use crate::net::Kind;
    use crate::storage::device::sim::{Captured, SimControl};
    use crate::storage::{Operation, PoolKind};

    /// Three fills of 15,791 bytes and then three of the largest class, 241,059 bytes: the driver is given no payload of the
    /// first from a packet and some of the second. A write is known by the place of its bytes in the rig's arena, the
    /// packet pool's span or another pool's. Over an arena apart the command table takes no range of a packet, and the
    /// count of the large fills is 0.
    #[test]
    fn a_fill_of_the_largest_class_alone_is_written_from_its_packets() {
        let sized = mixed(12);
        let objects = Objects {
            seed: SEED,
            classes: &sized.0.classes,
        };
        let control = Rc::new(RefCell::new(None::<SimControl>));
        let span = RefCell::new(0..0);
        let (mut counts, mut acked) = ([0; 2], [0; 2]);
        watched_on(
            &sized,
            &mut |rig| {
                let arena = rig.arena().config();
                let packets = arena.pool(PoolKind::PacketReceive);
                let start = arena.start(PoolKind::PacketReceive);
                let bytes = packets.count as usize * packets.buffer_len as usize;
                span.replace(start..start + bytes);
                let control = Rc::clone(&control);
                rig.watch = Some(Box::new(move |given| {
                    if let Some(given) = given {
                        control.replace(Some(given.clone()));
                    }
                }));
            },
            &mut |turn| {
                let mut client = turn.client.borrow_mut();
                let part = usize::from(acked[0] == 3);
                let now = now_us();
                if client.ready() && client.in_flight() == 0 {
                    let key = [1, 2][part] + 4 * acked[part];
                    let fill = request(Op::Fill, key);
                    client.start((now, now), fill, objects).unwrap();
                }
                let end = &mut |_, outcome, _| {
                    acked[part] += u64::from(outcome == Outcome::Acked);
                    Ok(())
                };
                client.turn(&mut || Some(now), end).unwrap();
                if acked[part] < 3 {
                    return false;
                }
                let capture = control.borrow().as_ref().unwrap().capture();
                assert!(!capture.overflow, "the capture holds each command");
                let sent = capture.events.iter().filter(|event| {
                    matches!(event, Captured::Submitted { operation: Operation::Write, host, .. }
                        if span.borrow().contains(host))
                });
                counts[part] = sent.count();
                part == 1
            },
        );
        assert_eq!(counts[0], 0, "a small fill left from its packets");
        assert!(counts[1] > 0, "no write left from its packets");
    }

    /// The READY of a fill of the largest class names a first fragment that is shorter than a full one, which the owner does
    /// where it writes the fill from its packets and where its receive pool holds the packets for each PUT that it admits.
    #[test]
    fn a_large_fill_s_ready_names_a_short_first_fragment_where_the_pool_meets_the_lending() {
        let sized = mixed(4);
        let objects = Objects {
            seed: SEED,
            classes: &sized.0.classes,
        };
        watched(&sized, &mut |turn| {
            let mut client = turn.client.borrow_mut();
            let mut arrived = frames(&client.net, 0).into_iter();
            if let Some(ready) = arrived.find(|frame| frame.kind == Kind::PutReady) {
                assert!(ready.offset > 0, "a full first fragment: {ready:?}");
                return true;
            }
            let now = now_us();
            if client.ready() && client.in_flight() == 0 {
                let fill = request(Op::Fill, 2);
                client.start((now, now), fill, objects).unwrap();
            }
            let end = &mut |_, outcome, _| panic!("no READY: {outcome:?}");
            client.turn(&mut || Some(now), end).unwrap();
            false
        });
    }

    /// An object of one whole extent, the largest that a class of the module can have: 64 bytes of metadata and 253,888 of
    /// body, the host's bound of each, are 253,952 bytes. These are 31 fragments of 8,192 bytes, and 32 where the first one
    /// is short. The fill sends index 31 with the object's last bytes and no index behind it, each fragment starts where the
    /// one ahead of it ends, and the owner acknowledges the object.
    #[test]
    fn a_fill_of_a_whole_extent_sends_its_32nd_fragment_last() {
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
                sent.insert(frame.index, (place, u64::from(frame.datagram_len)));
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
    use super::super::client::PACKET_LEN;
    use crate::net::owner_tests::{OWNER, packet_arena};
    use crate::net::{Keys, PacketPool};
    use crate::storage::PoolKind;

    /// The start commit's owner has no other thread for the checks of a body than its own. Under a form that named a CPU
    /// here, this tree's owner would check bodies on that CPU, and the two trees would not run the same work.
    #[test]
    fn the_endpoint_names_no_cpu_for_the_checks_of_a_body() {
        let packets = packet_arena(2, PACKET_LEN);
        let receive = PacketPool::new(&packets, PoolKind::PacketReceive, 1).unwrap();
        let keys = Keys {
            principals: &[],
            entries: &[],
            epoch: 1,
            put: &[],
        };
        let endpoint = super::endpoint((OWNER, keys), (), &receive);
        assert!(endpoint.body_check_cpus.is_empty());
    }

    /// This tree's cell names the outcome, and the judge of the samples refuses a file that holds one. The module's other
    /// cases take the outcome from the form, so this one alone fails where the form answers another failure.
    #[test]
    fn a_get_of_other_bytes_ends_mismatched_over_this_tree_s_cell() {
        assert_eq!(super::mismatched(), Outcome::Mismatched);
    }
}
