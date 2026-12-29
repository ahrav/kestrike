//! The fourteen calls whose form differs between the two trees that the module is built in, in this tree's form.
//! `host_form.start.rs` holds the same functions in the start commit's form. This tree's form alone holds cases: of the
//! literal outcome that `mismatched` answers here, and of what `classes` and `reported` give of this tree's owner.

use std::io::Write;
use std::path::Path;
use std::thread::Scope;

use serde_json::{Value, json};

use super::super::cell::binding::Recorded;
use super::super::cell::measure::{Steps, Tenures};
use super::super::cell::ops::Outcome;
use super::super::cell::owner::Shape;
use super::super::gated::owner::BOUNDS;
use crate::failover::poll::Holder;
use crate::failover::report::RecoveryStatus;
use crate::host::link::{Run, StatusCell};
use crate::host::serve::{Attachment, Endpoint, Handover};
use crate::host::time_namespace::Source;
use crate::host::{Duties, HostGate, Lane};
use crate::net::ownership::Shard;
use crate::net::{Datagrams, Keys, Kind, Owner, OwnerConfig, PacketPool, PutConfig};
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

/// The storage's test volume with `cpus` for its recovery helpers. It reads no affinity of the calling thread, where
/// `test_volume_with` does.
pub(super) fn volume_on(cpus: CpuSet, payload: usize, units: u64, slots: usize) -> VolumeConfig {
    crate::storage::test_volume_on(cpus, payload, units, slots)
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
/// [`HostGrant::UNSTATED`], the grant of a start that states no rate and grants no bytes, since the tenure's plan sizes
/// its storage and its command table by its shape's own values and by no grant of a host. The tenure's gate is
/// [`HostGate::qualified`], which reads no grant and holds the attach to no shape.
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

/// The cell's values of a tenure of `shape` over the volume of `binding`, in the state directory at `state`. This tree's
/// [`Tenures`] holds the device and inode numbers of the directory that the run was admitted in, which the start commit's
/// lacks. The io2 stand reads them from the directory itself and refuses a tenure whose values state others, zeros among
/// them where the run could not read its own.
pub(super) fn tenures<'t>(
    (state, admitted): (&'t Path, Option<(u64, u64)>),
    (binding, shape): (&'t Recorded, &'t Shape),
    scope: (&'t str, u64),
    (limit_us, boot): (u64, &'t str),
    binder: &'t dyn Steps,
) -> Tenures<'t> {
    Tenures {
        state,
        admitted: admitted.unwrap_or_default(),
        binding,
        shape,
        scope,
        limit_us,
        boot,
        binder,
    }
}

/// The network side of the owner. The start commit's [`Endpoint`] lacks the member `body_check_cpus`. The tenure names no
/// CPU in it, so the owner checks each body on its own thread, as the start commit's does.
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

/// Sets the small puts of an endpoint's put configuration, the owner's and each peer's alike, to `small`, and returns the
/// three limits that this tree's owner has beside the start commit's: the two of the small puts, and the cap in
/// nanoseconds on the log's pacing deadline. A `small` of 0 has the owner count each put as a large one, and the cap is the
/// gated owner's. Together they keep the start commit's admission and pacing. That commit's configuration and log hold no
/// such member.
pub(super) fn classes(put: &mut PutConfig, small: u32) -> [Option<u64>; 3] {
    (put.small_puts, put.peer_small_puts) = (small, small);
    let small = Some(u64::from(small));
    [small, small, Some(u64::from(BOUNDS.limits.rest_ns))]
}

/// The figures of the owner's report that `RECORD` states, by name and each as [`PutReport`](crate::net::PutReport) holds
/// it. All are counted from the owner's start but for `room_waiters` and `record_waiters`, the fills that wait now, and
/// `lends`, whether a fill of one extent takes the device's buffers by reference. Both forms name the same ones.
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

    /// Under one small put the owner refuses the second of two small fills that are due at once for its class, and with
    /// none, where it counts both as large ones, it refuses neither so. The expected counts are the case's own: it asks
    /// for two fills, each once.
    #[test]
    fn the_owner_s_count_of_fills_refused_for_their_class_is_what_the_case_asked_for() {
        let shape = small(2, &[(48, 100)], RECORD).unwrap();
        let arena = shape.arena(TestPlatform::heap(4096));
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
            plan.small_puts = small_puts;
            let setup = owner_setup();
            let mut rig = Sim::shaped(&arena, &shape);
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

    /// `RECORD` states the owner's count at both ends of the span, and the three limits as the tenure's endpoint and log
    /// hold them. A load of two small objects at once under one small put has a fill refused for its class and sends it
    /// again, so the count is one or more at the span's opening. The span sends no fill, so its end reads the same.
    #[test]
    fn the_record_states_the_count_and_the_three_limits_of_this_tree_s_owner() {
        let shape = small(2, &[(48, 100)], RECORD).unwrap();
        let run = Run {
            flights: 2,
            small_puts: 1,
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
        let limits = json!({"small_puts": 0, "peer_small_puts": 0, "rest_ns": 50_000_000});
        assert_eq!(stated["working"]["admission"], limits);
    }
}

mod mismatched_tests {
    use super::super::super::cell::ops::Outcome;

    /// This tree's cell names the outcome, and the judge of the samples refuses a file that holds one. The module's other
    /// cases take the outcome from the form, so this one alone fails where the form answers another failure.
    #[test]
    fn a_get_of_other_bytes_ends_mismatched_over_this_tree_s_cell() {
        assert_eq!(super::mismatched(), Outcome::Mismatched);
    }
}
