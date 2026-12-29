//! The thirteen calls whose form differs between the two trees that the module is built in, in this tree's form.
//! `host_form.start.rs` holds the same functions in the start commit's form. This tree's form alone holds cases, of the
//! literal answers that `endpoint` and `mismatched` give here and of the cut of a fill that `data_packets` brings.

use std::io::Write;
use std::ops::Range;
use std::thread::Scope;

use super::super::cell::ops::Outcome;
use crate::failover::poll::Holder;
use crate::failover::report::RecoveryStatus;
use crate::host::link::{Run, StatusCell};
use crate::host::serve::{Attachment, Endpoint, Handover};
use crate::host::time_namespace::Source;
use crate::host::{Duties, HostGate, Lane};
use crate::net::ownership::Shard;
use crate::net::{
    Datagrams, FragmentGeometry, Keys, Kind, OwnerConfig, PacketPool, PutConfig, RequestId,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::{Client, Store, WatermarkLog};
use crate::storage::{
    CpuSet, HostGrant, PhysicalClock, Storage, TickConfig, VolumeConfig, VolumeWatermarks,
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

/// The data packets of the owner's receive pool, beside its reserve: the least count at which this tree's owner reports
/// that it lends, and names a short first fragment in the READY of a fill. The start commit's owner has no such count.
///
/// The tenure's owner is not the product's host plan's owner of a volume of this kind. These differences stand:
///
/// - The host plan's pool has 1,024 packets or more, 600 of them kept from data use, and this one 256 beside a batch.
/// - The host plan's two windows are 16 fragments, and the endpoint's are 4.
/// - The packets stand in an arena apart from the rig's, whose command table takes no piece of it, so the volume copies each
///   lent piece and writes none from its packet. The host plan joins the kind's writes, and a volume that joins copies each
///   piece as well. The tenure's storage joins none.
pub(super) fn data_packets(put: &PutConfig) -> u32 {
    u32::try_from(put.lent_packets()).unwrap_or(u32::MAX)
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

/// The bytes of fragment `index` of a fill of `len` bytes, none ahead of the owner's READY and none behind the last
/// fragment. The READY names the length of the first fragment, which is short where the owner's pool holds
/// [`data_packets`] or more, and the product's client takes a fragment under that cut alone.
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

mod lent_tests {
    use std::collections::BTreeMap;

    use super::super::super::cell::ops::{Op, Outcome};
    use super::super::client::Objects;
    use super::super::client_tests::{SEED, frames, mixed, now_us, request, watched};
    use super::super::sizing::RECORD;
    use super::super::sizing_tests::small;
    use crate::net::Kind;

    /// The READY of a fill of the largest class names a first fragment that is shorter than a full one, which the owner does
    /// where its receive pool holds [`data_packets`](super::data_packets). A pool one packet short fails here. The case ends
    /// at the READY and shows no write of the device from a packet: the volume copies each piece, as that function says.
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
    /// An object of one whole extent, the largest that a class of the module can have: 253,952 bytes, which are 31 fragments
    /// of 8,192 bytes and 32 where the first one is short. The fill sends index 31 with the object's last bytes and no index
    /// behind it, each fragment starts where the one ahead of it ends, and the owner acknowledges the object.
    #[test]
    fn a_fill_of_a_whole_extent_sends_its_32nd_fragment_last() {
        let sized = (small(4, &[(0, 253_952)], RECORD).unwrap(), vec![4]);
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
