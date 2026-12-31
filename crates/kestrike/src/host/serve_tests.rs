use std::cell::Cell;
use std::rc::Rc;

use super::{
    Attachment, Custody, Endpoint, Handover, Rising, Unbrought, bring_up, short_of_live, start_up,
    start_up_with_nonce, turn_up,
};
use crate::failover::evidence::Pair;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::fresh::tests::registrant;
use crate::failover::records::{ShardRecord, Suffix};
use crate::failover::restart::tests::{own, shard_now};
use crate::failover::retire::Target;
use crate::host::cause::Cause;
use crate::host::fallback::{Held, Verdict};
use crate::host::fencer_tests::{Driving, commands, fencer_of, shared_table};
use crate::host::recover::{Role, Tenure};
use crate::host::recover_tests::{fresh_own, own_holds, recovered, tenure};
use crate::host::time_namespace::{PROC_TIME_INIT_INO, Refused, Source};
use crate::host::{Exit, HostGate, Rerun};
use crate::net::link::{Faults, LinkEnd, network};
use crate::net::owner_tests::{Mux, OWNER, PRINCIPALS, composed_owner, entries, packet_arena};
use crate::net::{Datagrams, Keys, Owner, OwnerConfig, PacketPool};
use crate::storage::device::sim::{Captured, Media, SimControl, sim_attached};
use crate::storage::gate_fixture::Ticking;
use crate::storage::gate_fixture::{Control, Reserving, arena_with, foreign};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::store::sim::Shared;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{BUFFER, DEPTH, TICK, config_for, facts};
use crate::storage::warm_sim::{
    SuffixRecord, block_unit, object_key, region, replacement_unit, shard_store_with, storage,
    suffix_block, tenure_replacing,
};
use crate::storage::{
    BufferArena, CaptureEntry, Disk, EngineBudget, HostGrant, IO_UNIT, MetadataOutcome, Operation,
    Platform, PoolKind, Readiness, Storage, WorkBudget,
};

/// The shard record of the read that the restart or takeover of `owner` completed on, whose cut and suffixes its warm
/// load took. The owner keeps its read.
pub(crate) fn loaded_record<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
) -> Option<ShardRecord> {
    super::named_read(owner).map(|read| *read.value())
}

/// The bytes of object `n`: four metadata bytes, then a body of `fill`.
pub(crate) fn content(n: u8, fill: u8) -> Vec<u8> {
    [&object_key(n)[..4], &[fill; 40][..]].concat()
}

/// A volume the record names this host's at `E = 4`, with a named checkpoint of objects `1..=4` and one certified
/// suffix whose one block, on the media, replaces object 2. Returns the shard's store and the media.
pub(crate) fn warm_volume() -> (Shared, Media) {
    let (store, media, _) = warm_volume_with(false);
    (store, media)
}

/// [`warm_volume`] whose recorded suffix is certified `certified` blocks past its start.
pub(crate) fn warm_volume_certified(certified: u64) -> (Shared, Media) {
    let (store, media, _) = warm_volume_of(false, certified);
    (store, media)
}

/// [`warm_volume`], with the suffix block's bytes flipped when `damaged`, and the device unit of the replacement's
/// payload.
pub(crate) fn warm_volume_with(damaged: bool) -> (Shared, Media, u32) {
    warm_volume_of(damaged, 1)
}

fn warm_volume_of(damaged: bool, certified: u64) -> (Shared, Media, u32) {
    warm_volume_holding((certified, 1), damaged, |replace, _| vec![replace])
}

/// [`warm_volume`] whose recorded suffix is certified `certified` blocks and ends `end` blocks past its start. The
/// on-media suffix block stores the records that `records` returns for the replacement record and captured entries,
/// with every bit flipped when `damaged`. The third value is the device unit of the replacement's payload.
pub(crate) fn warm_volume_holding(
    (certified, end): (u64, u64),
    damaged: bool,
    records: impl FnOnce(SuffixRecord, &[CaptureEntry]) -> Vec<SuffixRecord>,
) -> (Shared, Media, u32) {
    let encode: SuffixEncoder = if damaged {
        |session, lsn, records| {
            let mut block = suffix_block(session, lsn, records);
            block.iter_mut().for_each(|byte| *byte = !*byte);
            block
        }
    } else {
        suffix_block
    };
    warm_volume_encoded(4, region(), (certified, end), records, &[encode])
}

/// [`warm_volume`] whose named checkpoint covers objects `1..=48`.
pub(crate) fn warm_volume_wide() -> (Shared, Media) {
    let (store, media, _) = warm_volume_encoded(
        48,
        region(),
        (1, 1),
        |replace, _| vec![replace],
        &[suffix_block],
    );
    (store, media)
}

/// Encodes a suffix block from its session, its LSN and the records it stores.
pub(crate) type SuffixEncoder = fn(u64, u64, &[SuffixRecord]) -> Vec<u8>;

pub(crate) fn warm_volume_from(certified: u64, blocks: &[SuffixEncoder]) -> (Shared, Media, u32) {
    let end = blocks.len() as u64;
    assert!(
        (1..=region()).contains(&end),
        "the suffix holds one block or more, within one lap"
    );
    assert!(certified <= end, "the certified end lies within the suffix");
    warm_volume_encoded(
        4,
        region(),
        (certified, end),
        |replace, _| vec![replace],
        blocks,
    )
}

#[test]
#[should_panic(expected = "the suffix holds one block or more, within one lap")]
fn warm_volume_from_refuses_an_empty_suffix() {
    warm_volume_from(0, &[]);
}

#[test]
#[should_panic(expected = "the suffix holds one block or more, within one lap")]
fn warm_volume_from_refuses_a_suffix_past_one_lap() {
    let blocks = vec![suffix_block as SuffixEncoder; region() as usize + 1];
    warm_volume_from(0, &blocks);
}

#[test]
#[should_panic(expected = "blocks in a row differ in encoding")]
fn warm_volume_from_refuses_two_blocks_in_a_row_of_one_encoding() {
    warm_volume_from(0, &[suffix_block as SuffixEncoder; 2]);
}

#[test]
#[should_panic(expected = "the certified end lies within the suffix")]
fn warm_volume_from_refuses_a_certified_end_past_the_suffix() {
    warm_volume_from(2, &[suffix_block as SuffixEncoder]);
}

/// A recorded suffix of exactly the region's `J` blocks lies within one lap, so the restart reads and judges every
/// block of it, the block at the lap's last unit included. The second block is of the other encoding at the
/// certified end, and the load ends `OtherEncoding`. The restart reads each unit of the named checkpoint once and
/// each of the `J` blocks once. It reads a second time each of the `J / 2` blocks of the other encoding and the
/// third block, whose passed checks class the first hole as damage.
#[test]
fn a_restart_over_a_suffix_of_exactly_the_region_s_blocks_reads_every_block_and_counts_its_reads() {
    use crate::failover::records::FIRST_SLOT_UNIT;
    use crate::storage::LoadRefusal;
    use crate::storage::warm_sim::{layout, sealed_suffix_block};
    let encoders = [suffix_block as SuffixEncoder, sealed_suffix_block];
    let lap = region() as usize;
    let blocks: Vec<SuffixEncoder> = (0..lap).map(|at| encoders[at % 2]).collect();
    let (store, media, _) = warm_volume_from(0, &blocks);
    let recorded = shard_now(&store);
    let placed: Vec<_> = (recorded.ancestry.as_slice().iter())
        .map(|suffix| (suffix.start, suffix.end))
        .collect();
    assert_eq!(
        placed,
        [(region(), 2 * region())],
        "premise: the record's one suffix ends at its start plus the region's blocks"
    );
    let named = recorded.checkpoint.expect("premise: a named checkpoint");
    assert_eq!(
        named.units, 2,
        "premise: the checkpoint of four entries is its counts unit and one data unit"
    );
    let (exit, target, outcome, control) = restart_observed(&store, &media);
    assert_eq!(
        outcome,
        Some(MetadataOutcome::Unloadable(LoadRefusal::OtherEncoding)),
        "the suffix of one whole lap is read and judged by its blocks"
    );
    assert_eq!(exit, Exit::Held { recovery: target });
    assert_eq!(control.accepted(Operation::Write), 0);
    let (reads, unit) = (accepted_reads(&control), IO_UNIT as u64);
    assert!(
        (reads.iter()).all(|&(start, len)| start % unit == 0 && len as usize == IO_UNIT),
        "each read is of one unit: {reads:?}"
    );
    let count = |at: u64| {
        reads
            .iter()
            .filter(|&&(start, _)| start == at * unit)
            .count()
    };
    let slot = FIRST_SLOT_UNIT + u64::from(named.slot) * u64::from(layout().slot_units);
    for at in FIRST_SLOT_UNIT..u64::from(block_unit(0)) {
        let named = (slot..slot + u64::from(named.units)).contains(&at);
        assert_eq!(
            count(at),
            usize::from(named),
            "unit {at}: each unit of the named checkpoint is read once"
        );
    }
    for (at, lsn) in (region()..2 * region()).enumerate() {
        let again = at % 2 == 1 || at == 2;
        assert_eq!(
            count(u64::from(block_unit(lsn))),
            1 + usize::from(again),
            "block {at} of the suffix"
        );
    }
    let above = |&&(start, _): &&(u64, u32)| start >= FIRST_SLOT_UNIT * unit;
    assert_eq!(
        reads.iter().filter(above).count(),
        named.units as usize + lap + lap / 2 + 1,
        "the slot's units, the lap's blocks and the second reads"
    );
}

/// The fixture uses undamaged blocks and places both the recorded suffix's start and the record's cut at `start`.
pub(crate) fn warm_volume_at(
    start: u64,
    (certified, end): (u64, u64),
    records: impl FnOnce(SuffixRecord, &[CaptureEntry]) -> Vec<SuffixRecord>,
) -> (Shared, Media, u32) {
    warm_volume_encoded(4, start, (certified, end), records, &[suffix_block])
}

fn warm_volume_encoded(
    count: u8,
    start: u64,
    (certified, end): (u64, u64),
    records: impl FnOnce(SuffixRecord, &[CaptureEntry]) -> Vec<SuffixRecord>,
    blocks: &[SuffixEncoder],
) -> (Shared, Media, u32) {
    let capturing = crate::storage::session_at(3, 0);
    let before = capturing.get();
    let (a, replace) = tenure_replacing(
        capturing,
        count,
        |n| content(n, n),
        Some((2, content(2, 0xee))),
    );
    let replace = replace.expect("the replacement's record");
    let new_unit = replacement_unit(&replace);
    let recorded = [Suffix {
        session: before,
        start,
        certified: start + certified,
        end: start + end,
    }];
    let records = records(replace, &a.entries);
    let store = shard_store_with(a.named, false, 4, (start, &recorded));
    let encoded: Vec<Vec<u8>> = (start..)
        .zip(blocks)
        .map(|(lsn, encode)| encode(before, lsn, &records))
        .collect();
    assert!(
        (encoded.windows(2)).all(|pair| pair[0][16..24] != pair[1][16..24]),
        "blocks in a row differ in encoding, since each stores the same records"
    );
    for (lsn, block) in (start..).zip(&encoded) {
        let at = block_unit(lsn) as usize * IO_UNIT;
        a.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(block);
    }
    (store, a.media, new_unit)
}

/// This host's driver over `media` on `registry`, issuing as `own` from controller 1.
pub(crate) fn host_over(registry: &Control, media: &Media, own: Pair) -> (Reserving, SimControl) {
    let (disk, control) = sim_attached(config_for(7), Rc::clone(media), facts(BUFFER));
    (
        crate::storage::gate_fixture::reserving_as(disk, registry, own, 1),
        control,
    )
}

/// The owner's packet arena and key entries, which an [`Endpoint`] borrows.
pub(crate) struct Wire {
    pub(super) packets: BufferArena<TestPlatform>,
    pub(super) entries: [crate::net::KeyEntry<'static>; 2],
}

impl Wire {
    pub(crate) fn new() -> Self {
        Self::holding(32)
    }

    /// A wire whose arena holds `packets` packets, of which [`pool`](Self::pool) keeps eight from data use.
    pub(crate) fn holding(packets: u32) -> Self {
        Self {
            packets: packet_arena(packets, 16384),
            entries: entries(),
        }
    }

    pub(crate) fn pool(&self) -> PacketPool<'_> {
        self.reserving(8)
    }

    /// The pool reserves `reserve` packets for control traffic.
    pub(crate) fn reserving(&self, reserve: u32) -> PacketPool<'_> {
        PacketPool::new(&self.packets, PoolKind::PacketReceive, reserve).expect("a packet pool")
    }
}

pub(crate) fn endpoint<'w, 'm>(
    wire: &'w Wire,
    receive: &'m PacketPool<'w>,
) -> Endpoint<'w, 'm, 'w, Mux<'w>> {
    let (_client, owner_end, _net) = network(64, 8400, 21, [Faults::default(); 2]);
    endpoint_on(wire, receive, owner_end)
}

/// The single-peer owner endpoint over `owner_end`, the owner's end of a link. Its one principal holds the PUT grant.
pub(crate) fn endpoint_on<'w, 'm>(
    wire: &'w Wire,
    receive: &'m PacketPool<'w>,
    owner_end: LinkEnd<'w>,
) -> Endpoint<'w, 'm, 'w, Mux<'w>> {
    Endpoint {
        config: composed_owner(),
        keys: Keys {
            principals: &PRINCIPALS[..1],
            entries: &wire.entries[..1],
            epoch: 1,
            put: &PRINCIPALS[..1],
        },
        transport: Mux::new(vec![owner_end]),
        receive,
        body_check_cpus: Vec::new(),
    }
}

pub(crate) fn attachment(storage: &Storage<TestPlatform>) -> Attachment<'_, TestPlatform> {
    Attachment {
        storage,
        clock: ScriptedClock::trusted(),
        depth: DEPTH,
        grant: HostGrant::UNSTATED,
        tick: TICK,
    }
}

/// The hand-over of a bring-up whose case reads no final status: `link`'s cell, the holder, shard and run of the
/// cases' restarting host, and a volume with no recovery attempt.
pub(crate) fn unread(link: &crate::host::link::Link) -> Handover<'_> {
    Handover {
        holder: crate::failover::takeover::tests::holder_of(crate::failover::restart::tests::host()),
        shard: crate::storage::store_tests::shard(),
        run: crate::host::link::tests::run(2),
        ended: None,
        status: &link.status,
        recovery: crate::failover::report::RecoveryStatus::NO_ATTEMPT,
        tries: 1,
        sink: Box::leak(Box::new(std::io::sink())),
    }
}

/// A turn clock that ticks `control`'s device once per owner poll and fails the test past 4,000 polls.
pub(crate) fn turns(control: &SimControl) -> impl FnMut() -> u64 {
    let turn = Cell::new(0_u64);
    move || {
        turn.set(turn.get() + 1);
        assert!(turn.get() < 4_000, "the bootstrap never ended");
        control.tick(64);
        turn.get() * 100
    }
}

/// Runs `body` with the recovery helpers inline, so the bootstrap's ticks do not depend on thread timing. The
/// storage fixture's helper restores the flag's prior value when `body` returns or unwinds.
pub(crate) use crate::storage::warm_sim::inline;

fn resident_units(storage: &Storage<TestPlatform>) -> Vec<u64> {
    let mut facts = Vec::new();
    storage.slot_facts_into(&mut facts).expect("a live pool");
    facts
        .iter()
        .filter(|fact| fact.resident)
        .map(|fact| fact.device_unit)
        .collect()
}

/// The device unit of the slot `storage`'s index binds `key` to, through a lookup, or `None` when it misses.
pub(crate) fn bound_unit(storage: &Storage<TestPlatform>, key: &[u8; 32]) -> Option<u64> {
    let mut reader = storage.register().expect("a registration");
    let lease = reader.lookup(key, 4, &mut WorkBudget::new(1 << 16)).ok()?;
    let mut facts = Vec::new();
    storage.slot_facts_into(&mut facts).expect("a live pool");
    Some(facts[lease.id().slot_index()].device_unit)
}

fn live<'a>(
    owner: &Owner<'_, 'a, '_, TestPlatform, Reserving, Mux<'a>>,
) -> (Readiness, MetadataOutcome) {
    (owner.readiness(), owner.volume_metadata_outcome())
}

/// NoEpochReuse: a restart of the volume the record names this host's at `E = 4`, with a named checkpoint and one
/// suffix, bumps to `E = 5` through `recover`; `bring_up` loads the checkpoint and replays the suffix with no device
/// write and reaches `Live` with every retained object restored.
#[test]
fn a_restart_recovers_at_the_next_attempt_and_loads_warm_to_live_with_no_device_write() {
    let (store, media, replacement) = warm_volume_with(false);
    assert_eq!(shard_now(&store).attempts, 4);
    let registry = own_holds();
    let (disk, control) = host_over(&registry, &media, own());
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let tenure = tenure(recovered(Role::Restart, &store, disk, &arena, &clock));
    assert_eq!(commands(&registry), ["report", "preempt", "report"]);
    assert_eq!(shard_now(&store).attempts, 5, "the restart's own bump");
    assert_eq!(tenure.authority.session().target().attempts, 5);

    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let owner = inline(|| {
        bring_up(
            (&HostGate::qualified(), &Source::INITIAL),
            tenure,
            attachment(&storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
            turns(&control),
            unread(&crate::host::link::Link::default()),
        )
    })
    .unwrap_or_else(|unbrought| panic!("the bring-up ended {:?}", unbrought.exit));
    assert_eq!(live(&owner), (Readiness::Live, MetadataOutcome::Open));
    assert_eq!(
        control.accepted(Operation::Write),
        0,
        "a warm attach writes nothing"
    );
    let units = resident_units(&storage);
    assert_eq!(
        units.len(),
        4,
        "the checkpoint's objects, one replaced by the suffix"
    );
    assert!(
        units.contains(&u64::from(replacement)),
        "the suffix's replacement of object 2 is resident"
    );
    assert_eq!(
        bound_unit(&storage, &object_key(2)),
        Some(u64::from(replacement)),
        "object 2's key binds the replacement"
    );
    for n in [1, 3, 4] {
        assert!(
            bound_unit(&storage, &object_key(n)).is_some_and(|unit| unit != u64::from(replacement)),
            "object {n} keeps its checkpoint binding"
        );
    }
}

/// FreshIsEmpty: a fresh first acquisition at `E = 0`, with a listing of the own attachment, runs Register, Acquire
/// and Report through `recover` and bumps to `E = 1`; `bring_up` formats the media and reaches `Live` with an empty
/// index.
#[test]
fn a_fresh_acquisition_recovers_at_attempt_one_and_reaches_live_with_an_empty_index() {
    let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let registry = shared_table(Vec::new());
    let (disk, control) = crate::host::fencer_tests::host(&registry, fresh_own(), 1);
    let arena = arena_with(16, 9);
    let clock = Driving::new(&control, []);
    let tenure = tenure(recovered(Role::Fresh, &store, disk, &arena, &clock));
    assert_eq!(commands(&registry), ["register", "acquire", "report"]);
    assert_eq!(fresh_tests::shard_now(&store).attempts, 1);

    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let owner = inline(|| {
        bring_up(
            (&HostGate::qualified(), &Source::INITIAL),
            tenure,
            attachment(&storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
            turns(&control),
            unread(&crate::host::link::Link::default()),
        )
    })
    .unwrap_or_else(|unbrought| panic!("the bring-up ended {:?}", unbrought.exit));
    assert_eq!(live(&owner), (Readiness::Live, MetadataOutcome::Open));
    assert!(
        resident_units(&storage).is_empty(),
        "a fresh tenure starts with an empty index"
    );
    assert_eq!(bound_unit(&storage, &object_key(1)), None);
}

/// FENCE-BEFORE-USE: the bring-up's start installs the tenure's coverage and leaves the owner unpolled: the volume
/// still reads `Detached`, which its first poll leaves, and its driver received no command after the sequence's
/// own.
#[test]
fn the_coverage_is_installed_before_the_first_owner_poll() {
    let (store, media) = warm_volume();
    let registry = own_holds();
    let (disk, control) = host_over(&registry, &media, own());
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let tenure = tenure(recovered(Role::Restart, &store, disk, &arena, &clock));
    let sequence = commands(&registry);

    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let started = start_up(
        &HostGate::qualified(),
        tenure,
        attachment(&storage),
        endpoint(&wire, &receive),
        &mut budget,
        None,
    );
    let mut owner = started.unwrap_or_else(|unbrought| panic!("{:?}", unbrought.exit));
    assert!(owner.coverage_mut().is_some(), "the coverage is installed");
    assert_eq!(
        owner.readiness(),
        Readiness::Detached,
        "no poll ran the bootstrap"
    );
    assert_eq!(
        commands(&registry),
        sequence,
        "no Report after the sequence's"
    );
    assert_eq!(
        control.accepted(Operation::Read) + control.accepted(Operation::Write),
        0,
        "no medium command"
    );
}

/// On `Basis::Report`, once the authority closes and the device drains its outstanding commands, the volume holds
/// the load, and that turn returns `Rising::Short` with `Exit::Held` at the tenure.
#[test]
fn a_report_basis_bring_up_under_a_closed_authority_ends_held_at_the_next_turn() {
    use crate::failover::serving::{Event, State};
    let (store, media) = warm_volume();
    let registry = own_holds();
    let (disk, control) = host_over(&registry, &media, own());
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let tenure = tenure(recovered(Role::Restart, &store, disk, &arena, &clock));
    let gate = HostGate::qualified();
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage),
        endpoint(&wire, &receive),
        &mut budget,
        None,
    );
    let mut owner = started.unwrap_or_else(|unbrought| panic!("{:?}", unbrought.exit));
    inline(|| {
        let mut time = 0;
        let mut now = || {
            control.tick(64);
            time += 100;
            time
        };
        for _ in 0..64 {
            if owner.authority_state() == State::Recovering {
                break;
            }
            assert_eq!(stepped(&gate, &mut owner, &mut now), Rising::Initializing);
        }
        assert_eq!(owner.authority_state(), State::Recovering, "premise");
        assert_eq!(owner.window_basis(), Some(crate::storage::Basis::Report));
        assert!(owner.readiness().initializing(), "premise: loading");
        owner.authority_event(Event::Close, 0);
        assert_eq!(owner.authority_state(), State::Closed, "premise: closed");
        let target = owner.tenure().target();
        let mut turned = stepped(&gate, &mut owner, &mut now);
        for _ in 0..64 {
            if turned != Rising::Initializing {
                break;
            }
            turned = stepped(&gate, &mut owner, &mut now);
        }
        assert_eq!(
            (turned, owner.readiness()),
            (
                Rising::Short(Exit::Held { recovery: target }),
                crate::storage::Readiness::Withheld
            ),
            "the volume holds the load of the closed authority once the device holds none of its commands, \
             and that turn ends the bring-up held"
        );
    });
}

#[test]
fn a_report_basis_bring_up_whose_last_reset_completes_behind_an_ended_authority_ends_held() {
    use crate::failover::serving::{Cause, Event, State};
    for end in [Event::Close, Event::Withdraw(Cause::Planned)] {
        let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
        let registry = shared_table(Vec::new());
        let (disk, control) = crate::host::fencer_tests::host(&registry, fresh_own(), 1);
        let arena = arena_with(16, 9);
        let clock = Driving::new(&control, []);
        let tenure = tenure(recovered(Role::Fresh, &store, disk, &arena, &clock));
        let gate = HostGate::qualified();
        let storage = storage(1);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let started = start_up(
            &gate,
            tenure,
            attachment(&storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
        );
        let mut owner = started.unwrap_or_else(|unbrought| panic!("{:?}", unbrought.exit));
        inline(|| {
            let mut time = 0;
            let mut now = || {
                control.tick(64);
                time += 100;
                time
            };
            let mut writes = Vec::new();
            for _ in 0..4_000 {
                let rising = stepped(&gate, &mut owner, &mut now);
                assert_eq!(rising, Rising::Initializing, "premise: the format runs");
                for command in control.held() {
                    if command.operation == Operation::Write && !writes.contains(&command.token) {
                        writes.push(command.token);
                    }
                }
                if writes.len() == 2 {
                    break;
                }
            }
            let last = *writes
                .get(1)
                .expect("premise: the second RESET was submitted");
            control.hold(last);
            assert_eq!(
                (owner.window_basis(), owner.authority_state()),
                (Some(crate::storage::Basis::Report), State::Recovering),
                "premise: a standing Report-basis authority"
            );
            owner.authority_event(end, 0);
            let closed = owner.authority_state() == State::Closed;
            assert!(
                closed || owner.authority_state() == State::Withdrawn,
                "premise: {end:?} ends the authority"
            );
            let held = Rising::Short(Exit::Held {
                recovery: owner.tenure().target(),
            });
            let waiting = if closed {
                Rising::Initializing
            } else {
                held.clone()
            };
            for _ in 0..4 {
                assert_eq!(
                    stepped(&gate, &mut owner, &mut now),
                    waiting,
                    "{end:?}: the device holds the second RESET"
                );
            }
            assert_eq!(
                owner.volume_metadata_outcome(),
                MetadataOutcome::Bootstrapping,
                "premise: {end:?}: the second RESET is outstanding"
            );
            control.release(last);
            let turned = stepped(&gate, &mut owner, &mut now);
            assert_eq!(
                owner.volume_metadata_outcome() == MetadataOutcome::Open,
                closed,
                "premise: {end:?}: the closed owner's turn polls and applies the RESET's terminal"
            );
            owner.poll(now());
            assert_eq!(
                owner.volume_metadata_outcome(),
                MetadataOutcome::Open,
                "premise: {end:?}: the second RESET's terminal applied"
            );
            let again = stepped(&gate, &mut owner, &mut now);
            assert_eq!(
                (turned, again),
                (held.clone(), held),
                "{end:?}: the turn behind the second RESET ends the bring-up held, and so does the next"
            );
            assert_ne!(owner.readiness(), Readiness::Live, "{end:?}");
        });
    }
}

/// `start_up` draws the owner's boot nonce from the operating system, so two starts carry two nonces, and
/// `start_up_with_nonce` gives the owner the nonce its caller fills.
#[test]
fn the_start_draws_the_boot_nonce_from_the_os_and_the_nonce_entry_takes_its_callers() {
    let started_with = |scripted: Option<[u8; 16]>| {
        let (store, media) = warm_volume();
        let registry = own_holds();
        let (disk, _control) = host_over(&registry, &media, own());
        let arena = arena_with(16, 9);
        let clock = Ticking::default();
        let tenure = tenure(recovered(Role::Restart, &store, disk, &arena, &clock));
        let storage = storage(1);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let gate = HostGate::qualified();
        let (attachment, endpoint) = (attachment(&storage), endpoint(&wire, &receive));
        let started = match scripted {
            Some(nonce) => {
                let fill = crate::entropy::fixed_draws(nonce);
                start_up_with_nonce(
                    &gate,
                    tenure,
                    attachment,
                    endpoint,
                    (&mut budget, None),
                    fill,
                )
            }
            None => start_up(&gate, tenure, attachment, endpoint, &mut budget, None),
        };
        let owner = started.unwrap_or_else(|unbrought| panic!("{:?}", unbrought.exit));
        owner.boot_nonce()
    };
    assert_eq!(started_with(Some([7; 16])), [7; 16]);
    assert_ne!(
        started_with(None),
        started_with(None),
        "each start draws its own nonce"
    );
}

/// The warm restart's tenure over `media` on `registry`, recovered over `arena` on `clock`, and its driver's control.
pub(crate) fn restarted<'a>(
    parts: (&Shared, &Control, &Media),
    arena: &'a BufferArena<TestPlatform>,
    clock: &'a Ticking,
) -> (Tenure<'a, TestPlatform, Reserving>, SimControl) {
    let mut attempts = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
    restarted_at(parts, arena, clock, (&mut attempts, 0))
}

/// [`restarted`] as an incarnation that starts at the turn time of `marks` and marks its recovery status, the
/// volume's.
pub(super) fn restarted_at<'a>(
    (store, registry, media): (&Shared, &Control, &Media),
    arena: &'a BufferArena<TestPlatform>,
    clock: &'a Ticking,
    marks: (&mut crate::failover::report::RecoveryStatus, u64),
) -> (Tenure<'a, TestPlatform, Reserving>, SimControl) {
    let own = crate::host::recover_tests::role_pair(Role::Restart, store);
    let (disk, control) = host_over(registry, media, own);
    let serving = Box::new(crate::storage::gate_fixture::ZeroClock);
    let recovery = crate::host::recover_tests::recovered_on(
        Role::Restart,
        store,
        disk,
        arena,
        clock,
        serving,
        marks,
    );
    (tenure(recovery), control)
}

/// Ends `custody` the way its caller must: a driver directly, a volume through its quiesced release, and an owner
/// through its close, polls on `control`'s ticks until nothing blocks it, and its shutdown.
pub(crate) fn release<'a>(
    custody: Custody<'_, 'a, '_, TestPlatform, Reserving, Mux<'a>>,
    control: &SimControl,
) -> Reserving {
    let mut at = None;
    release_from(custody, || {
        let next = match at {
            None => 1_000_000,
            Some(last) => {
                control.tick(64);
                last + 100
            }
        };
        at = Some(next);
        next
    })
}

/// For `Custody::Owner`, [`release_from`] closes the owner at the first reading of `now` and polls it at each later
/// reading while blockers remain. If a reading reaches or exceeds the first poll reading plus 1_000_000 (saturating
/// at `u64::MAX`), [`release_from`] panics before polling.
pub(super) fn release_from<'a, D: crate::storage::Disk>(
    custody: Custody<'_, 'a, '_, TestPlatform, D, Mux<'a>>,
    mut now: impl FnMut() -> u64,
) -> D {
    match custody {
        Custody::Driver { disk, .. } => disk,
        Custody::Volume { volume, .. } => {
            let (_, disk) = volume
                .release_driver()
                .unwrap_or_else(|kept| panic!("the volume kept {:?}", kept.1));
            disk
        }
        Custody::Owner(mut owner) => {
            owner.close(now());
            let mut first = None;
            while owner.blockers().is_some() {
                let at = now();
                let bound = first.get_or_insert(at).saturating_add(1_000_000);
                assert!(at < bound, "the owner's teardown never drained");
                owner.poll(at);
            }
            owner
                .shutdown()
                .unwrap_or_else(|kept| panic!("the owner kept {:?}", kept.1))
                .disk
        }
    }
}

/// `bring_up` of `tenure` over `storage` with `config` and attach `depth`, polled at `now_us`, ending short of `Live`:
/// its exit and the kind of custody it returned. The custody is released through its own teardown before it drops,
/// and a returned driver leaves the engine budget uncharged.
fn unbrought(
    tenure: Tenure<'_, TestPlatform, Reserving>,
    storage: &Storage<TestPlatform>,
    config: (OwnerConfig, u16),
    driven: (&SimControl, impl FnMut() -> u64),
) -> (Exit, &'static str) {
    let (exit, kind, _) = unbrought_reading(tenure, storage, config, driven);
    (exit, kind)
}

/// A same-host restart over `store`'s record, `media` and the reservation table `registry`, over the storage `make`
/// builds, whose bring-up ends short of `Live`: its exit and the volume's metadata outcome, which names a refused
/// warm load's refusal.
pub(crate) fn restart_short_of_live(
    (store, registry, media): (&Shared, &Control, &Media),
    make: fn() -> Storage<TestPlatform>,
) -> (Exit, Option<MetadataOutcome>) {
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let (acquired, control) = restarted((store, registry, media), &arena, &clock);
    let volume_storage = make();
    let (exit, _, outcome) = unbrought_reading(
        acquired,
        &volume_storage,
        (composed_owner(), DEPTH),
        (&control, turns(&control)),
    );
    (exit, outcome)
}

/// [`unbrought`], with the metadata outcome of the returned volume or owner, `None` for a returned driver.
fn unbrought_reading(
    tenure: Tenure<'_, TestPlatform, Reserving>,
    storage: &Storage<TestPlatform>,
    (config, depth): (OwnerConfig, u16),
    (control, now_us): (&SimControl, impl FnMut() -> u64),
) -> (Exit, &'static str, Option<MetadataOutcome>) {
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let endpoint = Endpoint {
        config,
        ..endpoint(&wire, &receive)
    };
    let attachment = Attachment {
        depth,
        ..attachment(storage)
    };
    let brought = inline(|| {
        bring_up(
            (&HostGate::qualified(), &Source::INITIAL),
            tenure,
            attachment,
            endpoint,
            &mut budget,
            None,
            now_us,
            unread(&crate::host::link::Link::default()),
        )
    });
    let Err(unbrought) = brought else {
        panic!("the bring-up reached Live");
    };
    let Unbrought {
        exit,
        custody,
        cause,
        ..
    } = *unbrought;
    // CAUSE-KEPT: a bring-up returns a typed cause for a refused volume attach alone, and the cause holds the
    // error its fault's text shows; every other end short of `Live` returns none.
    let attach = match &cause {
        Some(crate::host::cause::Cause::Open(crate::storage::OpenReason::Attach(error))) => {
            Some(Exit::Fault(format!("volume attach: {error:?}")))
        }
        Some(other) => panic!("the bring-up returned the cause {other:?}"),
        None => None,
    };
    let refused = matches!(&exit, Exit::Fault(text) if text.starts_with("volume attach:"));
    assert_eq!(attach.is_some(), refused, "{exit:?} {cause:?}");
    assert!(
        attach.is_none_or(|fault| fault == exit),
        "{exit:?} {cause:?}"
    );
    let (kind, outcome) = custody_reading(&custody);
    if kind == "driver" {
        assert_eq!(budget.used(), 0, "a returned driver charged nothing");
    }
    drop(release(custody, control));
    (exit, kind, outcome)
}

pub(crate) fn custody_reading<'a, D: crate::storage::Disk>(
    custody: &Custody<'_, 'a, '_, TestPlatform, D, Mux<'a>>,
) -> (&'static str, Option<MetadataOutcome>) {
    match custody {
        Custody::Driver { .. } => ("driver", None),
        Custody::Volume { volume, .. } => ("volume", Some(volume.metadata_outcome())),
        Custody::Owner(owner) => ("owner", Some(owner.volume_metadata_outcome())),
    }
}

/// One turn of a bring-up with `turn_up`'s signature: `turn_up` itself, or a control's altered copy.
type Turn = for<'o, 'a> fn(
    &HostGate,
    &mut Owner<'o, 'a, 'o, TestPlatform, Reserving, Mux<'a>>,
    &mut dyn FnMut() -> u64,
) -> Rising;

/// How a differential row drives the bring-up: `bring_up` whole, or `start_up` and then `Turn` until it ends.
#[derive(Clone, Copy)]
enum Drive {
    Whole,
    Turns(Turn),
}

/// What one driven bring-up ended in: its end, the owner's readiness and metadata outcome, the resident device units,
/// the clock reads (one per poll), the device's accepted writes (a format writes, a refused one does not) and the
/// reservation commands of the table after the sequence's.
type Ended = (
    Rising,
    (Readiness, MetadataOutcome),
    Vec<u64>,
    u64,
    usize,
    usize,
);

fn driven(
    tenure: Tenure<'_, TestPlatform, Reserving>,
    control: &SimControl,
    registry: &Control,
    drive: Drive,
) -> Ended {
    let gate = HostGate::qualified();
    let target = tenure.authority.session().target();
    let commands = registry.borrow().log.len();
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let reads = Cell::new(0_u64);
    let mut now = || {
        reads.set(reads.get() + 1);
        assert!(reads.get() < 4_000, "the bootstrap never ended");
        control.tick(64);
        reads.get() * 100
    };
    let (end, owner) = inline(|| match drive {
        Drive::Whole => {
            let brought = bring_up(
                (&gate, &Source::INITIAL),
                tenure,
                attachment(&storage),
                endpoint(&wire, &receive),
                &mut budget,
                None,
                &mut now,
                unread(&crate::host::link::Link::default()),
            );
            match brought {
                Ok(owner) => (Rising::Live, owner),
                Err(unbrought) => match unbrought.custody {
                    Custody::Owner(owner) => (Rising::Short(unbrought.exit), *owner),
                    _ => panic!("a bootstrap's short end returns the owner"),
                },
            }
        }
        Drive::Turns(turn) => {
            let started = start_up(
                &gate,
                tenure,
                attachment(&storage),
                endpoint(&wire, &receive),
                &mut budget,
                None,
            );
            let mut owner = started.unwrap_or_else(|unbrought| panic!("{:?}", unbrought.exit));
            assert_eq!(
                owner.tenure().target(),
                target,
                "the started owner holds the tenure's (g, owner, E)"
            );
            assert!(
                std::ptr::eq(owner.storage(), &storage),
                "the started owner holds the attachment's storage"
            );
            loop {
                match turn(&gate, &mut owner, &mut now) {
                    Rising::Initializing => {}
                    end => break (end, owner),
                }
            }
        }
    });
    let ended = (
        end,
        live(&owner),
        resident_units(&storage),
        reads.get(),
        control.accepted(Operation::Write),
        registry.borrow().log.len() - commands,
    );
    drop(release(Custody::Owner(Box::new(owner)), control));
    ended
}

/// `turn_up` over a `&mut dyn` clock, as a [`Turn`].
fn stepped<'o, 'a>(
    gate: &HostGate,
    owner: &mut Owner<'o, 'a, 'o, TestPlatform, Reserving, Mux<'a>>,
    now: &mut dyn FnMut() -> u64,
) -> Rising {
    turn_up(gate, owner, None, now)
}

/// Control: a turn that formats whenever the bootstrap initializes, ahead of the `Unformatted` reading `turn_up`
/// waits for. The volume rejects a format before that reading, so the bring-up stops on the first turn, before the
/// owner's first poll.
fn formats_early<'o, 'a>(
    gate: &HostGate,
    owner: &mut Owner<'o, 'a, 'o, TestPlatform, Reserving, Mux<'a>>,
    now: &mut dyn FnMut() -> u64,
) -> Rising {
    if owner.readiness().initializing() && owner.format().is_err() {
        return Rising::Short(Exit::Held {
            recovery: owner.tenure().target(),
        });
    }
    turn_up(gate, owner, None, now)
}

/// Control: a turn that returns `Initializing` from the poll that ended the bootstrap, so the next turn polls once
/// more before its initializing check.
fn polls_past_the_end<'o, 'a>(
    gate: &HostGate,
    owner: &mut Owner<'o, 'a, 'o, TestPlatform, Reserving, Mux<'a>>,
    now: &mut dyn FnMut() -> u64,
) -> Rising {
    let initializing = owner.readiness().initializing();
    owner.poll(now());
    if initializing {
        return Rising::Initializing;
    }
    turn_up(gate, owner, None, || 0)
}

/// The rows of the differential case: a warm restart to `Live`, a fresh tenure that formats its media to `Live`, a
/// damaged certified suffix that holds at the tenure, and an unrecorded holder at the first Report that retires.
#[derive(Debug, Clone, Copy)]
enum Case {
    Warm,
    Fresh,
    Damaged,
    Unrecorded,
}

/// Recovers `case`'s tenure and drives its bring-up by `drive`: what it ended in, and the tenure's `(g, owner, E)`.
fn bring_up_case(case: Case, drive: Drive) -> (Ended, Target) {
    let arena = arena_with(16, 9);
    let ticking = Ticking::default();
    if let Case::Fresh = case {
        let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
        let registry = shared_table(Vec::new());
        let (disk, control) = crate::host::fencer_tests::host(&registry, fresh_own(), 1);
        let clock = Driving::new(&control, []);
        let acquired = tenure(recovered(Role::Fresh, &store, disk, &arena, &clock));
        let target = acquired.authority.session().target();
        return (driven(acquired, &control, &registry, drive), target);
    }
    let (store, media, _) = warm_volume_with(matches!(case, Case::Damaged));
    let registry = own_holds();
    let (acquired, control) = restarted((&store, &registry, &media), &arena, &ticking);
    if let Case::Unrecorded = case {
        registry.borrow_mut().entries =
            vec![registrant(own(), 1, false), registrant(foreign(), 2, true)];
    }
    let target = acquired.authority.session().target();
    (driven(acquired, &control, &registry, drive), target)
}

/// `bring_up` and a bring-up driven turn by turn through `start_up` and `turn_up` end in the same state for the same
/// inputs: the same end (`Live`, `Held` at the tenure, `Retire` at the tenure), readiness, resident units, clock reads
/// (one per poll), device writes (the fresh case's one format) and reservation commands. The clock reads, device
/// writes and reservation commands of each case are pinned, so a change of `turn_up` that both arms share, such as a
/// poll past the bootstrap's end, changes a pinned count.
#[test]
fn a_bring_up_driven_turn_by_turn_ends_where_bring_up_ends() {
    for (case, pinned) in [
        (Case::Warm, (15, 0, 1)),
        (Case::Fresh, (44, 3, 1)),
        (Case::Damaged, (10, 0, 1)),
        (Case::Unrecorded, (3, 0, 1)),
    ] {
        let (whole, target) = bring_up_case(case, Drive::Whole);
        let (turns, _) = bring_up_case(case, Drive::Turns(stepped));
        assert_eq!(turns, whole, "{case:?}");
        assert_eq!(
            (whole.3, whole.4, whole.5),
            pinned,
            "{case:?}: reads, writes, commands"
        );
        let expected = match case {
            Case::Warm | Case::Fresh => Rising::Live,
            Case::Damaged => Rising::Short(Exit::Held { recovery: target }),
            Case::Unrecorded => Rising::Short(Exit::Retire(target)),
        };
        assert_eq!(turns.0, expected, "{case:?}");
        assert_eq!(
            turns.4 > 0,
            matches!(case, Case::Fresh),
            "{case:?}: only the fresh media formats"
        );
    }
}

/// Control: a turn that formats ahead of the `Unformatted` reading, and one that polls once past the bootstrap's
/// end, each end apart from `bring_up` in the differential case.
#[test]
fn control_a_turn_that_formats_early_or_polls_past_the_end_differs_from_bring_up() {
    let (whole, target) = bring_up_case(Case::Warm, Drive::Whole);
    assert_eq!(whole.0, Rising::Live);

    let (early, _) = bring_up_case(Case::Warm, Drive::Turns(formats_early));
    assert_eq!(
        (&early.0, early.3),
        (&Rising::Short(Exit::Held { recovery: target }), 0),
        "the refused format ends the first turn with no clock read"
    );
    assert_ne!(early, whole);

    let (past, _) = bring_up_case(Case::Warm, Drive::Turns(polls_past_the_end));
    assert_eq!(past.3, whole.3 + 1, "one clock read past bring_up's");
    assert_ne!(past, whole);
}

/// Root slot A's root of encoding version `0x8003`, which a volume an earlier build formatted carries.
pub(crate) const EARLIER_ROOT: &[u8] = include_bytes!("../sim/fixtures/root-empty-range.block");

/// Rewrites `media`, written under the warm fixtures' records layout, as a volume an earlier build formatted holds
/// the same units: every unit from the activation unit to the prefix's end moves down to unit 0, so slot `k` starts at
/// unit `1 + k·S`, the prefix's last units read zero, and root A's `0x8003` root takes unit 0.
pub(crate) fn earlier_format(media: &Media) {
    let from = crate::failover::records::ACTIVATION_UNIT as usize * IO_UNIT;
    let end = crate::storage::warm_sim::layout().units as usize * IO_UNIT;
    let mut bytes = media.borrow_mut();
    bytes.copy_within(from..end, 0);
    bytes[end - from..end].fill(0);
    bytes[..EARLIER_ROOT.len()].copy_from_slice(EARLIER_ROOT);
}

/// A same-host restart's bring-up over `store`'s record and `media`: its exit, the tenure's `(g, owner, E)`, the
/// volume's metadata outcome and the device writes the attach made.
pub(crate) fn restart_over(
    store: &Shared,
    media: &Media,
) -> (Exit, Target, Option<MetadataOutcome>, usize) {
    let (exit, target, outcome, control) = restart_observed(store, media);
    (exit, target, outcome, control.accepted(Operation::Write))
}

/// `restart_observed` returns the device control used during restart bring-up as its fourth field.
fn restart_observed(
    store: &Shared,
    media: &Media,
) -> (Exit, Target, Option<MetadataOutcome>, SimControl) {
    let registry = own_holds();
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let (acquired, control) = restarted((store, &registry, media), &arena, &clock);
    let target = acquired.authority.session().target();
    let volume_storage = storage(1);
    let (exit, _, outcome) = unbrought_reading(
        acquired,
        &volume_storage,
        (composed_owner(), DEPTH),
        (&control, turns(&control)),
    );
    (exit, target, outcome, control)
}

/// `accepted_reads` returns `(start, byte length)` pairs in acceptance order. It panics if the capture overflows or its read count differs from `control.accepted(Operation::Read)`.
fn accepted_reads(control: &SimControl) -> Vec<(u64, u32)> {
    let capture = control.capture();
    assert!(
        !capture.overflow,
        "the capture holds every accepted command"
    );
    let reads: Vec<(u64, u32)> = capture
        .events
        .iter()
        .filter_map(|event| match *event {
            Captured::Submitted {
                operation: Operation::Read,
                device,
                ..
            } => Some((device.start(), device.byte_len())),
            _ => None,
        })
        .collect();
    assert_eq!(reads.len(), control.accepted(Operation::Read));
    reads
}

pub(crate) fn cold_store() -> Shared {
    cold_store_at(4)
}

fn cold_store_at(attempts: u32) -> Shared {
    use crate::failover::records::VolumeRecord;
    use crate::failover::takeover::tests::{c_host, with_c};
    let record = crate::failover::records::ShardRecord {
        standby: Some(c_host()),
        ..crate::failover::restart::tests::shard_record(attempts)
    };
    assert_eq!(record.checkpoint, None, "the attach starts cold");
    let volume = VolumeRecord {
        layout: crate::storage::warm_sim::layout(),
        ..with_c()
    };
    crate::failover::restart::tests::store(record, volume)
}

/// A warm restart over a volume an earlier build formatted, whose record names a checkpoint with a data unit, reads
/// root A's whole `0x8003` root before any slot read, refuses `ForeignFormat` and parks as `Retire` at the tenure's
/// `(g, owner, E)`, the request `RB-retirement` serves; the attach writes nothing and the media stays as it was.
#[test]
fn a_warm_restart_over_a_volume_an_earlier_build_formatted_requests_its_retirement() {
    let (store, media) = warm_volume();
    earlier_format(&media);
    let before = media.borrow().clone();
    let (exit, target, outcome, writes) = restart_over(&store, &media);
    assert_eq!(
        format!("{outcome:?}"),
        "Some(ForeignFormat { slot: A, version: 32771 })",
        "the warm attach refuses the earlier format at its root gate"
    );
    assert_eq!(
        exit,
        Exit::Retire(target),
        "a stored-format refusal requests the retirement"
    );
    assert_eq!(writes, 0);
    assert!(*media.borrow() == before, "the media is unchanged");
}

/// A cold restart over a volume an earlier build formatted, whose record names no checkpoint, probes root A's whole
/// `0x8003` root, refuses `ForeignFormat` and parks as `Retire` at the tenure's `(g, owner, E)`, with no write.
#[test]
fn a_cold_restart_over_a_volume_an_earlier_build_formatted_requests_its_retirement() {
    let store = cold_store();
    let (_, media) = warm_volume();
    earlier_format(&media);
    let before = media.borrow().clone();
    let (exit, target, outcome, writes) = restart_over(&store, &media);
    assert_eq!(
        format!("{outcome:?}"),
        "Some(ForeignFormat { slot: A, version: 32771 })",
        "the cold probe refuses the earlier format"
    );
    assert_eq!(
        exit,
        Exit::Retire(target),
        "a stored-format refusal requests the retirement"
    );
    assert_eq!(writes, 0);
    assert!(*media.borrow() == before, "the media is unchanged");
}

#[test]
fn a_cold_restart_over_a_foreign_root_at_slot_b_alone_requests_its_retirement_and_writes_nothing() {
    use crate::storage::device::BlockWrite;
    use crate::storage::volume_fixture::{OneBlock, root_formats};
    let media = {
        let _facts = OneBlock::hold(BlockWrite::Sealed);
        warm_volume().1
    };
    let [Some(a), Some(b)] = root_formats(&media, IO_UNIT as u32) else {
        panic!("premise: the volume written on the sealed area holds two sealed roots");
    };
    assert_eq!(a, b, "premise: one format");
    for slot in [0, IO_UNIT] {
        assert_eq!(
            media.borrow()[slot + 8..slot + 10],
            crate::storage::RECOVERY_SEALED_VERSION.to_le_bytes(),
            "premise: the root at byte {slot} records the sealed version"
        );
    }
    media.borrow_mut()[..IO_UNIT].fill(0);
    assert_eq!(
        root_formats(&media, IO_UNIT as u32),
        [None, Some(b)],
        "premise: slot B alone holds a sealed root"
    );
    assert_eq!(
        facts(BUFFER).block_write,
        BlockWrite::Atomic,
        "premise: the restart reads the media under the atomic verdict"
    );
    let store = cold_store();
    let before = media.borrow().clone();
    let (exit, target, outcome, control) = restart_observed(&store, &media);
    let (reads, writes) = (accepted_reads(&control), control.accepted(Operation::Write));
    assert_eq!(
        outcome,
        Some(MetadataOutcome::ForeignFormat {
            slot: crate::storage::Slot::B,
            version: crate::storage::RECOVERY_SEALED_VERSION,
        }),
        "the cold probe refuses the root of another format at slot B"
    );
    assert_eq!(
        exit,
        Exit::Retire(target),
        "a stored-format refusal requests the retirement"
    );
    assert_eq!(writes, 0, "the device accepts no write");
    assert_eq!(
        reads,
        [(0, IO_UNIT as u32), (IO_UNIT as u64, IO_UNIT as u32)],
        "the two root probes, slot A then slot B, are the attach's reads"
    );
    assert!(*media.borrow() == before, "the media is unchanged");
}

/// The control of STORED-FORMAT-RETIRES: a cold restart over a volume this build formatted whose two roots' version
/// fields are damaged reads `Unsupported`, which shows no other format, and holds at the tenure's `(g, owner, E)`
/// with no retirement request and no write.
#[test]
fn a_cold_restart_over_a_damaged_root_version_holds_with_no_retirement_request() {
    let store = cold_store();
    let (_, media) = warm_volume();
    for slot in [0, IO_UNIT] {
        media.borrow_mut()[slot + 8] ^= 0x07;
    }
    let before = media.borrow().clone();
    let (exit, target, outcome, writes) = restart_over(&store, &media);
    assert_eq!(
        format!("{outcome:?}"),
        "Some(Unsupported { slot: A, version: 32771 })"
    );
    assert_eq!(exit, Exit::Held { recovery: target });
    assert_eq!(writes, 0);
    assert!(*media.borrow() == before, "the media is unchanged");
}

#[test]
fn a_withdrawn_authority_holds_over_a_volume_another_build_formatted() {
    for version in [0x8003, 0x8005] {
        retirement_over(MetadataOutcome::ForeignFormat {
            slot: crate::storage::Slot::A,
            version,
        });
    }
}

/// `short_of_live` applies STORED-FORMAT-RETIRES to a `ForeignFormat` outcome at slot B as at slot A. Under each
/// standing state a report-basis authority parks `Retire` at the tenure's `(g, owner, E)`, and a record-basis one
/// ends `Exit::Fault` with `SINGLE_REACH_FOREIGN`. A withdrawal with a flip request parks `Retire` at the flip's
/// target; a withdrawal with no flip request and a closed authority hold at the tenure.
#[test]
fn a_standing_authority_requests_the_retirement_over_a_foreign_root_at_slot_b() {
    for version in [0x8003, 0x8005] {
        retirement_over(MetadataOutcome::ForeignFormat {
            slot: crate::storage::Slot::B,
            version,
        });
    }
}

fn retirement_over(foreign: MetadataOutcome) {
    use crate::failover::report::tests::authority;
    use crate::failover::serving::{Cause, Deposing, State};
    let (store, _) = warm_volume();
    let target = Target::of(&shard_now(&store));
    let epoch = 2 * target.attempts;
    let tenure = authority(State::Closed, epoch, None).tenure;
    assert_eq!(tenure.0, target.generation, "premise: one generation");
    let held = Exit::Held { recovery: target };
    let MetadataOutcome::ForeignFormat { slot, version } = foreign else {
        panic!("premise: a foreign outcome: {foreign:?}");
    };
    let unsupported = MetadataOutcome::Unsupported { slot, version };
    let causes = [
        Cause::Flipped,
        Cause::LaterTenure,
        Cause::NewerFence { page: 0, fence: 9 },
        Cause::Status(Deposing::Conflict),
        Cause::Status(Deposing::PreemptAborted),
        Cause::RecordedHolder,
        Cause::Unheld,
        Cause::Unverified,
        Cause::Planned,
    ];
    for cause in causes {
        for state in [State::Withdrawn, State::Closed] {
            let withdrawn = authority(state, epoch, Some(cause));
            assert_eq!(
                short_of_live(&withdrawn, foreign, target),
                held,
                "{cause:?} {state:?}"
            );
        }
    }
    for state in [State::PreBoundary, State::Recovering, State::Serving] {
        let standing = authority(state, epoch, None);
        assert_eq!(
            short_of_live(&standing, foreign, target),
            Exit::Retire(target),
            "{state:?}"
        );
        assert_eq!(
            short_of_live(&standing, unsupported, target),
            held,
            "{state:?}: {unsupported:?}"
        );
    }
    let unbased = crate::storage::AuthorityReport {
        basis: None,
        ..authority(State::PreBoundary, epoch, None)
    };
    assert_eq!(
        short_of_live(&unbased, foreign, target),
        Exit::Retire(target),
        "PreBoundary with no basis"
    );
    let unread = MetadataOutcome::SlotUnreadable {
        slot: crate::storage::Slot::B,
    };
    let standing = authority(State::Recovering, epoch, None);
    assert_eq!(short_of_live(&standing, unread, target), held);
    let other = Target {
        attempts: target.attempts + 1,
        ..target
    };
    let requested = crate::storage::AuthorityReport {
        flip: Some(other),
        ..authority(State::Withdrawn, epoch, Some(Cause::ForceDetach))
    };
    assert_eq!(
        short_of_live(&requested, foreign, target),
        Exit::Retire(other)
    );
    let record = |report: crate::storage::AuthorityReport| crate::storage::AuthorityReport {
        basis: Some(crate::storage::Basis::Record),
        ..report
    };
    let fault = Exit::Fault(super::SINGLE_REACH_FOREIGN.to_owned());
    let closed = |flip, ahead| crate::storage::AuthorityReport {
        flip: Some(flip),
        ..authority(State::Closed, epoch + ahead, Some(Cause::ForceDetach))
    };
    let closed = [
        ("no flip", authority(State::Closed, epoch, None)),
        ("one tenure", closed(target, 0)),
        ("control: the flip names another tenure", closed(other, 0)),
        ("control: the report is another tenure's", closed(target, 2)),
    ];
    for (row, report) in closed {
        for report in [report, record(report)] {
            let exit = short_of_live(&report, foreign, target);
            assert_eq!(exit, held, "{row}: {report:?}");
        }
    }
    for state in [State::PreBoundary, State::Recovering, State::Serving] {
        let standing = record(authority(state, epoch, None));
        assert_eq!(
            short_of_live(&standing, foreign, target),
            fault,
            "{state:?}"
        );
        assert_eq!(short_of_live(&standing, unread, target), held, "{state:?}");
        assert_eq!(
            short_of_live(&standing, unsupported, target),
            held,
            "{state:?}: {unsupported:?}"
        );
    }
    for state in [State::Withdrawn, State::Closed] {
        let withdrawn = record(authority(state, epoch, Some(Cause::Flipped)));
        assert_eq!(
            short_of_live(&withdrawn, foreign, target),
            held,
            "{state:?}"
        );
    }
    assert_eq!(
        short_of_live(&record(requested), foreign, target),
        Exit::Retire(other),
        "a withdrawal's flip request parks ahead of the single-reach fault"
    );
}

#[test]
fn only_a_standing_authority_over_another_or_a_blank_device_parks_and_publishes_that_outcome() {
    use crate::failover::report::tests::authority;
    use crate::failover::report::{Ended, Metadata, Phase, RecordedRole, VolumeEntry};
    use crate::failover::serving::{Cause, State};
    use crate::host::Refusal;
    use crate::host::link::tests::run;
    use crate::host::recover::device_status;
    use crate::storage::{AuthorityReport, Basis, GateRefusal, LoadRefusal, Slot};
    let fixed = crate::host::recover_tests::inputs();
    let key = (fixed.holder(), fixed.shard(), run(2));
    let tenure = Target::of(&fresh_tests::shard_record(3));
    let (slot, version) = (Slot::B, 0x8003);
    let outcomes = [
        (MetadataOutcome::OtherDevice, Some(Metadata::OtherDevice)),
        (MetadataOutcome::BlankDevice, Some(Metadata::BlankDevice)),
        (MetadataOutcome::Bootstrapping, None),
        (MetadataOutcome::Unformatted, None),
        (MetadataOutcome::Open, None),
        (MetadataOutcome::SlotUnreadable { slot }, None),
        (MetadataOutcome::Unsupported { slot, version }, None),
        (MetadataOutcome::ForeignFormat { slot, version }, None),
        (MetadataOutcome::FormatMismatch, None),
        (MetadataOutcome::TiedRoots, None),
        (MetadataOutcome::StaleSession, None),
        (MetadataOutcome::Unfenced(GateRefusal::NotHolder), None),
        (MetadataOutcome::EntropyUnavailable, None),
        (MetadataOutcome::MetadataFailed, None),
        (MetadataOutcome::Collided, None),
        (MetadataOutcome::Unloadable(LoadRefusal::Unreadable), None),
    ];
    let _every: fn(MetadataOutcome) = |outcome| match outcome {
        MetadataOutcome::OtherDevice
        | MetadataOutcome::BlankDevice
        | MetadataOutcome::Bootstrapping
        | MetadataOutcome::Unformatted
        | MetadataOutcome::Open
        | MetadataOutcome::SlotUnreadable { .. }
        | MetadataOutcome::Unsupported { .. }
        | MetadataOutcome::ForeignFormat { .. }
        | MetadataOutcome::FormatMismatch
        | MetadataOutcome::TiedRoots
        | MetadataOutcome::StaleSession
        | MetadataOutcome::Unfenced(_)
        | MetadataOutcome::EntropyUnavailable
        | MetadataOutcome::MetadataFailed
        | MetadataOutcome::Collided
        | MetadataOutcome::Unloadable(_) => {}
    };
    let flip = Target {
        attempts: 4,
        ..tenure
    };
    let report = |state, flip| AuthorityReport {
        basis: Some(Basis::Record),
        flip,
        ..authority(state, 6, None)
    };
    for (outcome, read) in outcomes {
        for state in [
            State::PreBoundary,
            State::Recovering,
            State::Withdrawn,
            State::Closed,
        ] {
            let stands = matches!(state, State::PreBoundary | State::Recovering);
            let exit = short_of_live(&report(state, None), outcome, tenure);
            let row = format!("{outcome:?} under {state:?}");
            let Some(metadata) = read.filter(|_| stands) else {
                let foreign = matches!(outcome, MetadataOutcome::ForeignFormat { .. });
                let ends = match stands && foreign {
                    true => Exit::Fault(super::SINGLE_REACH_FOREIGN.to_owned()),
                    false => Exit::Held { recovery: tenure },
                };
                assert_eq!(exit, ends, "{row}");
                assert_eq!(device_status(key, &exit), None, "{row}");
                continue;
            };
            assert_eq!(
                exit,
                Exit::Refused(Refusal::Device { outcome, tenure }),
                "{row}"
            );
            assert!(exit.parks(), "{row}");
            let status = device_status(key, &exit).expect("a parked status");
            let epoch = crate::net::ownership::ActivatedEpoch::new(6);
            let entry = VolumeEntry {
                role: Some(RecordedRole::Owner),
                tenure: epoch.map(|epoch| (tenure.generation, epoch)),
                metadata: Some(metadata),
                phase: Some(Phase::Parked),
                ended: Some(Ended::Refused),
                ..VolumeEntry::unobserved(fixed.holder().volume, fixed.shard())
            };
            assert_eq!(status.entry, Some(entry), "{row}");
            assert_eq!(
                (status.phase, status.ended, status.tenure, status.target),
                (Phase::Parked, Some(Ended::Refused), None, Some(tenure)),
                "{row}"
            );
        }
        let withdrawn = AuthorityReport {
            withdrawal: Some(Cause::ForceDetach),
            ..report(State::Withdrawn, Some(flip))
        };
        assert_eq!(
            short_of_live(&withdrawn, outcome, tenure),
            Exit::Retire(flip),
            "{outcome:?}: a withdrawal's flip request ranks ahead"
        );
    }
    let unbumped = Target {
        attempts: 0,
        ..tenure
    };
    let ahead = Exit::Refused(Refusal::Device {
        outcome: MetadataOutcome::OtherDevice,
        tenure: unbumped,
    });
    assert_eq!(device_status(key, &ahead), None, "E = 0 names no tenure");
}

/// A restart's bring-up over a volume an earlier build formatted, driven by `turn` under a serving clock that moves
/// with the turns, so every owner poll sends a Report. The reservation table names C's recorded pair the holder from
/// the Report of turn `changed` on, which withdraws the authority with no flip request. Returns each turn's end with
/// the entry the owner builds after it over the shard view the store holds, the entry a status published between
/// two turns of the bring-up would carry, and the tenure's `(g, owner, E)`.
fn entries_over_an_earlier_format(
    changed: usize,
    turn: Turn,
) -> (Vec<(Rising, crate::failover::report::VolumeEntry)>, Target) {
    use crate::failover::records::{ShardRecord, VolumeRecord};
    use crate::failover::report::Observed;
    use crate::failover::takeover::tests::c_pair;
    use crate::storage::store::Key;
    struct Clock(Rc<Cell<u64>>);
    impl crate::storage::ServingClock for Clock {
        fn now_us(&self) -> Option<u64> {
            Some(self.0.get())
        }
    }
    let (store, media) = warm_volume();
    earlier_format(&media);
    let registry = own_holds();
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let (acquired, control) = restarted((&store, &registry, &media), &arena, &clock);
    let target = acquired.authority.session().target();
    let gate = HostGate::qualified();
    let volume_storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let time = Rc::new(Cell::new(0));
    let mut now = || {
        control.tick(64);
        time.set(time.get() + 100);
        assert!(time.get() < 400_000, "the bring-up never ended");
        time.get()
    };
    let entries = inline(|| {
        let started = start_up(
            &gate,
            acquired,
            attachment(&volume_storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
        );
        let mut owner = started.unwrap_or_else(|unbrought| panic!("{:?}", unbrought.exit));
        owner.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        let mut reads = crate::storage::store_tests::client(&store);
        let key = Key::Shard(shard_now(&store).shard);
        let mut entries = Vec::new();
        loop {
            if entries.len() + 1 == changed {
                registry.borrow_mut().entries =
                    vec![registrant(own(), 1, false), registrant(c_pair(), 2, true)];
            }
            let end = turn(&gate, &mut owner, &mut now);
            let shard = reads.read::<ShardRecord>(key).expect("the shard record");
            let active = shard.value().active;
            let volume = reads.read::<VolumeRecord>(Key::Volume(active)).ok();
            owner.observe_shard_view(active, Some(&shard), volume.as_ref(), None, time.get());
            let entry = owner.report_entry(time.get(), &Observed::UNAVAILABLE);
            let ended = end != Rising::Initializing;
            entries.push((end, entry.expect("an entry once the view names the volume")));
            if ended {
                break;
            }
        }
        drop(release(Custody::Owner(Box::new(owner)), &control));
        entries
    });
    (entries, target)
}

#[test]
fn a_bring_up_that_holds_over_a_volume_another_build_formatted_builds_no_entry_that_requests_its_retirement()
 {
    use crate::failover::report::Metadata;
    use crate::failover::serving::State;
    let foreign = Some(Metadata::ForeignFormat);
    let rows = [
        (3, false, Metadata::Bootstrapping),
        (4, false, Metadata::Bootstrapping),
        (5, false, Metadata::ForeignFormat),
        (6, true, Metadata::ForeignFormat),
    ];
    for (changed, retires, metadata) in rows {
        let (entries, target) = entries_over_an_earlier_format(changed, stepped);
        let ((end, last), earlier) = entries.split_last().expect("a turn");
        for (end, entry) in earlier {
            assert_eq!(*end, Rising::Initializing, "changed {changed}");
            assert!(
                entry.metadata != foreign && !entry.flip,
                "changed {changed}: {entry:?}"
            );
        }
        let (exit, serving) = match retires {
            true => (Exit::Retire(target), State::Recovering),
            false => (Exit::Held { recovery: target }, State::Withdrawn),
        };
        assert_eq!(*end, Rising::Short(exit), "changed {changed}");
        assert_eq!(
            (last.serving, last.metadata, last.flip),
            (Some(serving), Some(metadata), false),
            "changed {changed}"
        );
    }
    let (entries, target) = entries_over_an_earlier_format(6, polls_past_the_end);
    let read: Vec<_> = (entries.iter())
        .map(|(end, entry)| (end.clone(), entry.serving, entry.metadata))
        .collect();
    let held = Rising::Short(Exit::Held { recovery: target });
    assert_eq!(
        read[read.len() - 2..],
        [
            (Rising::Initializing, Some(State::Recovering), foreign),
            (held, Some(State::Withdrawn), foreign),
        ]
    );
}

/// HOST-LOSS-KEEPS-VOLUME, CUSTODY-RETURNS: a certified suffix block that does not decode refuses the warm load; the
/// bring-up holds at the tenure's `(g, owner, E)` with no flip and returns the owner, and the attach wrote nothing.
#[test]
fn a_damaged_suffix_holds_at_the_tenure_and_returns_the_owner() {
    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let (acquired, control) = restarted((&store, &registry, &media), &arena, &clock);
    let target = acquired.authority.session().target();
    let volume_storage = storage(1);
    let (exit, custody) = unbrought(
        acquired,
        &volume_storage,
        (OWNER, DEPTH),
        (&control, turns(&control)),
    );
    assert_eq!((exit, custody), (Exit::Held { recovery: target }, "owner"));
    assert_eq!(control.accepted(Operation::Write), 0);
}

/// The holder the bring-up's first Report finds decides its exit: an unrecorded holder that took the reservation
/// after the restart's Report #2 withdraws the authority with a flip request, which parks as `Retire` at the tenure's
/// `(g, owner, E)`; C's recorded pair holding, and a deposing status on that Report, withdraw it with no flip, which
/// holds there (HOST-LOSS-KEEPS-VOLUME). Each returns the owner, and no medium command follows the withdrawal.
#[test]
fn the_holder_at_the_first_bring_up_report_decides_retire_or_hold() {
    use crate::failover::takeover::tests::c_pair;
    use crate::storage::DeviceStatus;
    type Change = fn(&Control);
    let rows: [(&str, Change, bool); 3] = [
        (
            "unrecorded holder",
            |registry| {
                registry.borrow_mut().entries =
                    vec![registrant(own(), 1, false), registrant(foreign(), 2, true)];
            },
            true,
        ),
        (
            "recorded holder",
            |registry| {
                registry.borrow_mut().entries =
                    vec![registrant(own(), 1, false), registrant(c_pair(), 2, true)];
            },
            false,
        ),
        (
            "deposing status",
            |registry| registry.borrow_mut().report_status = Some(DeviceStatus::Nvme(0x83 << 1)),
            false,
        ),
    ];
    for (row, change, retires) in rows {
        let (store, media) = warm_volume();
        let registry = own_holds();
        let (arena, clock) = (arena_with(16, 9), Ticking::default());
        let (acquired, control) = restarted((&store, &registry, &media), &arena, &clock);
        let target = acquired.authority.session().target();
        change(&registry);
        let medium = registry.borrow().medium;
        let volume_storage = storage(1);
        let (exit, custody) = unbrought(
            acquired,
            &volume_storage,
            (OWNER, DEPTH),
            (&control, turns(&control)),
        );
        let expected = if retires {
            Exit::Retire(target)
        } else {
            Exit::Held { recovery: target }
        };
        assert_eq!((exit, custody), (expected, "owner"), "{row}");
        assert_eq!(registry.borrow().medium, medium, "{row}: no medium command");
    }
}

/// REQUEST-PARK names one volume: a bring-up that ends short of `Live` with a request to retire builds the request's
/// parked status only where the owner in custody names the hand-over's shard and volume. Each row restarts over the
/// same records and meets an unrecorded holder at its first Report, so each ends `Exit::Retire` at the tenure with
/// the owner in custody. In the second row two shards stand at one generation and epoch, the owner's and the
/// hand-over's: a status built over the hand-over's shard would carry the owner's `(g, a)`, which the other shard's
/// record can hold as well, so the zone loop's join by tenure would read it as that shard's request for a volume
/// this owner never examined. The exit and the custody are the same in every row.
///
/// The entry of the first row holds what the authority's report of the bring-up's last turn held of the Report
/// that withdrew it: the registrant judgment `foreign-holder`, and the read gate's refusal `foreign-higher`,
/// since the holder's key, of epoch 2, stands above the own key's epoch 1. An `ended_short` that builds the entry
/// from the tenure, the state, the flip and the withdrawal alone leaves both absent and fails that row. Sealed as
/// a host's report carries it, that entry fires two rows of the alarm catalog, each once: `retirement-requested`,
/// as before, and `registrant-foreign`, which reads the label beside the withdrawal.
#[test]
fn a_bring_up_builds_its_request_to_retire_only_for_the_shard_and_volume_its_owner_names() {
    use crate::failover::records::VolumeId;
    use crate::failover::report::{Refusal, Registrants};
    use crate::failover::takeover::tests::holder_on;
    use crate::net::ownership::Shard;
    type Named = for<'w> fn(Handover<'w>) -> Handover<'w>;
    let rows: [(&str, Named, bool); 3] = [
        ("the owner's shard and volume", |held| held, true),
        (
            "another shard",
            |held| Handover {
                shard: Shard::new(held.shard.get() + 1).unwrap(),
                ..held
            },
            false,
        ),
        (
            "another volume",
            |held| Handover {
                holder: holder_on(
                    VolumeId::new("vol-0fedcba9876543210").unwrap(),
                    held.holder.host,
                    held.holder.instance,
                ),
                ..held
            },
            false,
        ),
    ];
    for (row, named, built) in rows {
        let (store, media) = warm_volume();
        let registry = own_holds();
        let (arena, clock) = (arena_with(16, 9), Ticking::default());
        let (acquired, control) = restarted((&store, &registry, &media), &arena, &clock);
        let session = acquired.authority.session();
        let (target, shard, volume) = (session.target(), session.shard(), session.active());
        let tenure = (session.generation(), session.epoch());
        registry.borrow_mut().entries =
            vec![registrant(own(), 1, false), registrant(foreign(), 2, true)];
        let volume_storage = storage(1);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let link = crate::host::link::Link::default();
        let held = unread(&link);
        assert_eq!(
            (held.shard, held.holder.volume),
            (shard, volume),
            "{row}: the cases' hand-over names the owner's shard and volume"
        );
        let brought = inline(|| {
            bring_up(
                (&HostGate::qualified(), &Source::INITIAL),
                acquired,
                attachment(&volume_storage),
                endpoint(&wire, &receive),
                &mut budget,
                None,
                turns(&control),
                named(held),
            )
        });
        let Err(unbrought) = brought else {
            panic!("{row}: the bring-up reached Live");
        };
        let Unbrought {
            exit,
            custody,
            requested,
            ..
        } = *unbrought;
        assert_eq!(exit, Exit::Retire(target), "{row}");
        assert_eq!(custody_reading(&custody).0, "owner", "{row}");
        // The catalog rows that fire on the first row's entry, sealed as a host's report carries it: the request
        // pages, and so does the row that reads the registrant label beside a withdrawal.
        if let Some(entry) = requested.and_then(|status| status.entry) {
            let (firing, _) = crate::failover::report::alarm_tests::report_rows_firing(entry);
            let pages = ["retirement-requested", "registrant-foreign"];
            assert_eq!(
                firing,
                pages.map(|row| (row.to_owned(), 1)),
                "{row}: the rows over the parked entry"
            );
        }
        let names = requested.map(|status| {
            let entry = status.entry.expect("a request's status carries its entry");
            (
                status.shard,
                status.volume,
                entry.shard,
                entry.volume,
                entry.tenure,
                (entry.registrants, entry.refusal),
            )
        });
        let judged = (
            Some(Registrants::ForeignHolder),
            Some(Refusal::ForeignHigher),
        );
        let expected = built.then_some((shard, volume, shard, volume, Some(tenure), judged));
        assert_eq!(names, expected, "{row}");
        drop(release(custody, &control));
    }
}

/// A bring-up that parks on a request to retire holds no authority in `serving`. The serving machine moves from
/// `recovering` to `serving` on the volume's read-readiness alone, and the volume steps that only once it reads
/// `Live` (`authority_ready` in `storage/volume/authority.rs`). This rise gives the authority everything else it
/// serves on: the own pair holds alone, and a serving clock that moves with the turns sends a Report at each
/// owner poll. Over a volume another build formatted the rise still ends short, on the request that
/// STORED-FORMAT-RETIRES raises under an authority that stands, and at no turn does the owner read `serving`.
/// The entry of the request reads `recovering` beside the read gate's refusal `admission`, the refusal of a
/// machine that does not serve, and the one catalog row that fires on it is `retirement-by-format`: the rows
/// `serving-window-closed` and `registrant-ended`, which read `entries.refusal` and `entries.registrants` beside
/// `entries.serving` `serving`, read no parked entry of a bring-up's request. A volume that stepped its
/// machine's read-readiness short of `Live` fails the case: the rise then reads `serving`, and its parked entry
/// fires `serving-window-closed`.
#[test]
fn a_bring_up_that_parks_on_a_request_holds_no_authority_in_serving() {
    use crate::failover::report::Refusal;
    use crate::failover::serving::State;
    struct Clock(Rc<Cell<u64>>);
    impl crate::storage::ServingClock for Clock {
        fn now_us(&self) -> Option<u64> {
            Some(self.0.get())
        }
    }
    let (store, media) = warm_volume();
    earlier_format(&media);
    let registry = own_holds();
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let (acquired, control) = restarted((&store, &registry, &media), &arena, &clock);
    let target = acquired.authority.session().target();
    let gate = HostGate::qualified();
    let volume_storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let time = Rc::new(Cell::new(0));
    let mut now = || {
        control.tick(64);
        time.set(time.get() + 100);
        assert!(time.get() < 400_000, "the bring-up never ended");
        time.get()
    };
    let link = crate::host::link::Link::default();
    let entry = inline(|| {
        let started = start_up(
            &gate,
            acquired,
            attachment(&volume_storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
        );
        let mut owner = started.unwrap_or_else(|unbrought| panic!("{:?}", unbrought.exit));
        owner.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        let mut states = Vec::new();
        let exit = loop {
            let rising = stepped(&gate, &mut owner, &mut now);
            states.push(owner.authority_state());
            match rising {
                Rising::Initializing => {}
                Rising::Live => panic!("the rise over the earlier format reached Live"),
                Rising::Short(exit) => break exit,
            }
        };
        assert!(
            states.len() > 1,
            "premise: the rise took {} turns",
            states.len()
        );
        assert!(
            !states.contains(&State::Serving),
            "the authority served short of Live: {states:?}"
        );
        assert_eq!(exit, Exit::Retire(target));
        let unbrought = super::ended_short(owner, exit, unread(&link), time.get());
        let requested = unbrought.requested();
        drop(release(unbrought.custody, &control));
        let requested = requested.expect("the request's parked status");
        requested.entry.expect("the request's entry")
    });
    assert_eq!(
        (entry.serving, entry.flip, entry.refusal),
        (Some(State::Recovering), false, Some(Refusal::Admission))
    );
    let (firing, _) = crate::failover::report::alarm_tests::report_rows_firing(entry);
    assert_eq!(firing, [("retirement-by-format".to_owned(), 1)]);
}

/// LAPSE-UNVERIFIED before `Live`: the warm load's reads stay withheld while a non-holding unrecorded pair, deferred
/// beside the own holder, stays listed past its deferral window. The lapsing Report withdraws the authority with
/// `Cause::Unverified` and no flip request, and the bring-up ends `Held` at the tenure's `(g, owner, E)` with no
/// medium command after the withdrawal. The storage admits one metadata command and the withheld Read holds that
/// slot, so the count cannot rise while the Read is outstanding: the test releases it and polls the owner before it
/// compares the count, which is where a warm load the withdrawal left running submits its next Read. No owner poll
/// of this incarnation judges the pair; the next incarnation's sequence does.
#[test]
fn a_lapse_during_a_slow_bring_up_holds_at_the_tenure_with_no_flip() {
    use crate::failover::serving::{Cause, State};
    const WINDOW: u64 = 10_000;
    struct Clock(Rc<Cell<u64>>);
    impl crate::storage::ServingClock for Clock {
        fn now_us(&self) -> Option<u64> {
            Some(self.0.get())
        }
    }
    let (store, media) = warm_volume();
    let registry = own_holds();
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let (acquired, control) = restarted((&store, &registry, &media), &arena, &clock);
    let target = acquired.authority.session().target();
    let gate = HostGate::qualified();
    let volume_storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let endpoint = Endpoint {
        config: OWNER,
        ..endpoint(&wire, &receive)
    };
    let attachment = Attachment {
        depth: DEPTH,
        ..attachment(&volume_storage)
    };
    let time = Rc::new(Cell::new(0));
    let (end, mut owner, medium) = inline(|| {
        let mut owner = start_up(&gate, acquired, attachment, endpoint, &mut budget, None)
            .unwrap_or_else(|unbrought| panic!("{:?}", unbrought.exit));
        owner.set_deferral_window(WINDOW);
        owner.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        registry
            .borrow_mut()
            .entries
            .push(registrant(foreign(), 2, false));
        let mut medium = registry.borrow().medium;
        let mut now = || {
            for held in control.held() {
                if held.operation == Operation::Read && !held.posted {
                    control.hold(held.token);
                }
            }
            control.tick(64);
            time.set(time.get() + 100);
            assert!(time.get() < 40 * WINDOW, "the bring-up never ended");
            time.get()
        };
        let end = loop {
            if owner.authority_state() != State::Withdrawn {
                medium = registry.borrow().medium;
            }
            match stepped(&gate, &mut owner, &mut now) {
                Rising::Initializing => {}
                end => break end,
            }
        };
        (end, owner, medium)
    });
    assert_eq!(end, Rising::Short(Exit::Held { recovery: target }));
    let report = owner.authority_report();
    assert_eq!(
        (report.state, report.withdrawal, report.flip),
        (State::Withdrawn, Some(Cause::Unverified), None)
    );
    assert_eq!(
        owner.volume_metadata_outcome(),
        MetadataOutcome::Bootstrapping,
        "the warm load was still running"
    );
    let reads = || {
        let held = control.held();
        held.iter()
            .filter(|held| held.operation == Operation::Read)
            .count()
    };
    assert_eq!(reads(), 1, "the warm load's withheld Read is outstanding");
    for held in control.held() {
        control.release(held.token);
    }
    inline(|| {
        for _ in 0..4 {
            control.tick(64);
            time.set(time.get() + 100);
            owner.poll(time.get());
        }
    });
    assert_eq!(
        registry.borrow().medium,
        medium,
        "no medium command after the withdrawal"
    );
    assert_eq!(
        reads(),
        0,
        "the released Read ended, so the one metadata slot was free at the later polls"
    );
    let report = owner.authority_report();
    assert_eq!(
        (report.state, report.withdrawal, report.flip),
        (State::Withdrawn, Some(Cause::Unverified), None),
        "the polls after the release leave the withdrawal as it was"
    );
    drop(release(Custody::Owner(Box::new(owner)), &control));
}

/// CUSTODY-RETURNS: each refused step before the first poll returns the value that holds the driver, and each ends
/// `Fault` with no flip: a refused attach, and a storage whose facade another holder already issued, return the
/// driver itself and leave the storage's facade and attach as they were; a refused registration and a refused owner
/// start return the volume; a fencing of another tenure returns the owner.
#[test]
fn each_refused_bring_up_step_returns_the_custody_that_holds_the_driver() {
    let fault =
        |exit: &Exit, step: &str| matches!(exit, Exit::Fault(text) if text.starts_with(step));
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let warm = || {
        let (store, media) = warm_volume();
        restarted((&store, &own_holds(), &media), &arena, &clock)
    };

    let (acquired, control) = warm();
    let volume_storage = storage(1);
    let (exit, custody) = unbrought(
        acquired,
        &volume_storage,
        (OWNER, 0),
        (&control, turns(&control)),
    );
    assert!(fault(&exit, "volume attach"), "{exit:?}");
    assert_eq!(custody, "driver");
    assert!(
        !volume_storage.is_issued(),
        "a refused attach issues no facade"
    );

    let (acquired, control) = warm();
    let volume_storage = storage(1);
    let held = volume_storage
        .issue_cache()
        .expect("the storage's one facade");
    let (exit, custody) = unbrought(
        acquired,
        &volume_storage,
        (OWNER, DEPTH),
        (&control, turns(&control)),
    );
    assert!(fault(&exit, "storage"), "{exit:?}");
    assert_eq!(custody, "driver");
    assert!(
        held.register().is_ok(),
        "the other holder's facade still registers"
    );
    drop(held);

    let (acquired, control) = warm();
    let volume_storage = storage(1);
    let readers: Vec<_> = std::iter::from_fn(|| volume_storage.register().ok()).collect();
    assert!(!readers.is_empty());
    let (exit, custody) = unbrought(
        acquired,
        &volume_storage,
        (OWNER, DEPTH),
        (&control, turns(&control)),
    );
    drop(readers);
    assert!(fault(&exit, "storage: ReaderLimit"), "{exit:?}");
    assert_eq!(custody, "volume");

    let (acquired, control) = warm();
    let volume_storage = storage(1);
    let refusing = OwnerConfig {
        request_slots: 0,
        ..OWNER
    };
    let (exit, custody) = unbrought(
        acquired,
        &volume_storage,
        (refusing, DEPTH),
        (&control, turns(&control)),
    );
    assert!(fault(&exit, "owner start"), "{exit:?}");
    assert_eq!(custody, "volume");

    let fresh_store =
        fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let fresh_registry = shared_table(Vec::new());
    let (disk, fresh_control) = crate::host::fencer_tests::host(&fresh_registry, fresh_own(), 1);
    let fresh_clock = Driving::new(&fresh_control, []);
    let other = tenure(recovered(
        Role::Fresh,
        &fresh_store,
        disk,
        &arena,
        &fresh_clock,
    ));
    let (own_tenure, control) = warm();
    let mismatched = Tenure {
        fencing: other.fencing,
        ..own_tenure
    };
    let volume_storage = storage(1);
    let (exit, custody) = unbrought(
        mismatched,
        &volume_storage,
        (OWNER, DEPTH),
        (&control, turns(&control)),
    );
    assert!(fault(&exit, "coverage"), "{exit:?}");
    assert_eq!(custody, "owner");
}

/// A turn whose clock unwinds after two bootstrap polls ends the bring-up `Rerun(Unwound)` with the owner, whose
/// teardown then drains every read and command it still holds.
#[test]
fn a_turn_that_unwinds_returns_the_owner_for_its_teardown() {
    use crate::host::Rerun;
    let (store, media) = warm_volume();
    let registry = own_holds();
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let (acquired, control) = restarted((&store, &registry, &media), &arena, &clock);
    let turn = Cell::new(0_u64);
    let unwinding = || {
        turn.set(turn.get() + 1);
        assert!(turn.get() < 3, "a turn clock that unwinds");
        turn.get() * 100
    };
    let volume_storage = storage(1);
    let (exit, custody) = unbrought(
        acquired,
        &volume_storage,
        (OWNER, DEPTH),
        (&control, unwinding),
    );
    assert_eq!((exit, custody), (Exit::Rerun(Rerun::Unwound), "owner"));
    assert_eq!(turn.get(), 3, "two polls ran before the clock unwound");
}

/// A turn whose clock unwinds with a payload that panics as it drops ends the bring-up `Rerun(Unwound)` with the
/// owner, and that payload is dropped once.
#[test]
fn a_turn_whose_unwind_payload_panics_on_drop_returns_the_owner() {
    use crate::host::Rerun;
    use crate::storage::{Bomb, Dropped};
    let (store, media) = warm_volume();
    let registry = own_holds();
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let (acquired, control) = restarted((&store, &registry, &media), &arena, &clock);
    let dropped = Dropped::default();
    let turn = Cell::new(0_u64);
    let unwinding = || {
        turn.set(turn.get() + 1);
        if turn.get() == 3 {
            std::panic::panic_any(Bomb(dropped.clone()));
        }
        turn.get() * 100
    };
    let volume_storage = storage(1);
    let (exit, custody) = unbrought(
        acquired,
        &volume_storage,
        (OWNER, DEPTH),
        (&control, unwinding),
    );
    assert_eq!((exit, custody), (Exit::Rerun(Rerun::Unwound), "owner"));
    assert_eq!(*dropped.lock().unwrap(), ["bomb"]);
}

/// A fresh first acquisition whose Confirm reply is lost after the activation write ends the incarnation at `E = 1`
/// with no tenure, in both commit arms, and returns its driver. The next incarnation reads the same host-local
/// records; its role read finds the restart, whose record names no checkpoint, so its bootstrap reads the media the
/// fresh path left `Unformatted`, and `bring_up` formats it, under the restart's own bump to `E = 2`, and reaches
/// `Live` with an empty index.
#[test]
fn a_cold_restart_after_an_unconfirmed_fresh_tenure_formats_and_reaches_live() {
    use crate::failover::fresh::Refusals;
    use crate::host::fencer::Release;
    use crate::host::recover_tests::{ended, traced_recovery};
    use crate::host::{Rerun, role};
    use crate::storage::device::sim::media;
    use crate::storage::store::sim::Arm;
    use crate::storage::store_tests::{client, shard};
    for commit in [false, true] {
        let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
        let registry = shared_table(Vec::new());
        let shared = media(config_for(7).capacity);
        let log = fresh_tests::Log::default();
        let mut local = fresh_tests::records(&log);
        let (disk, control) = host_over(&registry, &shared, fresh_own());
        let arena = arena_with(16, 9);
        let driving = Driving::new(&control, []);
        for arm in [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Pass] {
            store.schedule(arm);
        }
        store.schedule(Arm::Timeout { commit });
        let fencer = fencer_of(disk, fresh_own(), &arena, &driving);
        let (recovery, _) = traced_recovery(
            Role::Fresh,
            &store,
            fencer,
            (&mut local, &[], &mut Refusals::default()),
        );
        let (exit, device) = ended(recovery);
        assert_eq!(exit, Exit::Rerun(Rerun::Unactivated), "commit {commit}");
        assert!(matches!(device, Release::Driver(_)), "commit {commit}");
        drop(device);
        assert!(!local.refused, "commit {commit}: nothing is retained");
        assert_eq!(fresh_tests::shard_now(&store).attempts, 1);
        assert!(
            control.accepted(Operation::Write) > 0,
            "the activation write"
        );
        let holder = fresh_tests::holder();
        assert_eq!(
            role(&mut client(&store), shard(), &holder),
            Ok(Role::Restart)
        );

        let (disk, control) = host_over(&registry, &shared, fresh_own());
        let clock = Ticking::default();
        let fencer = fencer_of(disk, fresh_own(), &arena, &clock);
        let (recovery, _) = traced_recovery(
            Role::Restart,
            &store,
            fencer,
            (&mut local, &[], &mut Refusals::default()),
        );
        let acquired = tenure(recovery);
        assert_eq!(acquired.authority.session().target().attempts, 2);
        let volume_storage = storage(1);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let owner = inline(|| {
            bring_up(
                (&HostGate::qualified(), &Source::INITIAL),
                acquired,
                attachment(&volume_storage),
                endpoint(&wire, &receive),
                &mut budget,
                None,
                turns(&control),
                unread(&crate::host::link::Link::default()),
            )
        })
        .unwrap_or_else(|unbrought| panic!("the bring-up ended {:?}", unbrought.exit));
        assert_eq!(live(&owner), (Readiness::Live, MetadataOutcome::Open));
        assert!(
            control.accepted(Operation::Write) > 0,
            "the format's RESET writes"
        );
        assert!(resident_units(&volume_storage).is_empty());
        assert_eq!(bound_unit(&volume_storage, &object_key(1)), None);
    }
}

/// `ebs_open_requests` returns the store requests of a blank-volume `ebs` open in issue order: first the recovery
/// client's requests, then the requests of the bring-up's store handle, which `bring_up` receives when `handle` is
/// true. A restart's volume is blank behind a fresh tenure whose Confirm reply was lost after its activation write.
fn ebs_open_requests(restart: bool, handle: bool) -> Vec<(bool, crate::storage::store::Key)> {
    use crate::failover::fresh::Refusals;
    use crate::host::Rerun;
    use crate::host::recover_tests::{ended, traced_recovery};
    use crate::host::renewal::Renewal;
    use crate::storage::device::sim::media;
    use crate::storage::store::Client;
    use crate::storage::store::sim::{Arm, MemLog, Recorder};
    let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let registry = shared_table(Vec::new());
    let blank = media(config_for(7).capacity);
    let log = fresh_tests::Log::default();
    let mut local = fresh_tests::records(&log);
    let arena = arena_with(16, 9);
    if restart {
        let (disk, control) = host_over(&registry, &blank, fresh_own());
        let driving = Driving::new(&control, []);
        for arm in [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Pass] {
            store.schedule(arm);
        }
        store.schedule(Arm::Timeout { commit: true });
        let fencer = fencer_of(disk, fresh_own(), &arena, &driving);
        let (recovery, _) = traced_recovery(
            Role::Fresh,
            &store,
            fencer,
            (&mut local, &[], &mut Refusals::default()),
        );
        let (exit, device) = ended(recovery);
        assert_eq!(exit, Exit::Rerun(Rerun::Unactivated), "premise");
        drop(device);
    }
    let role = if restart { Role::Restart } else { Role::Fresh };
    let (disk, control) = host_over(&registry, &blank, fresh_own());
    let driving = Driving::new(&control, []);
    let fencer = fencer_of(disk, fresh_own(), &arena, &driving);
    let (recovery, mut requests) = traced_recovery(
        role,
        &store,
        fencer,
        (&mut local, &[], &mut Refusals::default()),
    );
    let acquired = tenure(recovery);
    assert!(
        acquired.enrolled.is_none(),
        "{role:?}: a shared sequence enrolls nothing"
    );
    assert_eq!(
        acquired.authority.label(),
        crate::storage::Labeled::Shared,
        "{role:?}"
    );
    let recorder = Recorder::new(&store);
    let mut client = Client::open(recorder.clone(), MemLog::default()).unwrap();
    let mut renewal = Renewal::new(&mut client);
    let volume_storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let owner = inline(|| {
        bring_up(
            (&HostGate::qualified(), &Source::INITIAL),
            acquired,
            attachment(&volume_storage),
            endpoint(&wire, &receive),
            &mut budget,
            handle.then_some(&mut renewal),
            turns(&control),
            unread(&crate::host::link::Link::default()),
        )
    })
    .unwrap_or_else(|unbrought| panic!("{role:?}: the bring-up ended {:?}", unbrought.exit));
    assert_eq!(
        live(&owner),
        (Readiness::Live, MetadataOutcome::Open),
        "{role:?}"
    );
    assert!(
        control.accepted(Operation::Write) > 0,
        "{role:?}: the format's RESET writes"
    );
    drop(owner);
    requests.extend(crate::host::wait_tests::keyed(&recorder));
    requests
}

/// A shared first format and a shared restart on a blank volume, each brought up with a store handle, send the same
/// sequence of store reads and writes as the corresponding open with `handle` set to `false`.
#[test]
fn an_ebs_first_format_and_a_blank_restart_send_the_baseline_s_store_requests_with_a_store_handle()
{
    for restart in [false, true] {
        let baseline = ebs_open_requests(restart, false);
        assert_eq!(
            baseline,
            expected_ebs_open_requests(restart),
            "restart {restart}: the open sends the baseline's store requests"
        );
        assert_eq!(
            ebs_open_requests(restart, true),
            baseline,
            "restart {restart}: the handle adds no store request"
        );
    }
}

/// Each `(write, key)` pair is one expected store request of a blank-volume `ebs` open, in issue order; `true`
/// denotes a write.
fn expected_ebs_open_requests(restart: bool) -> Vec<(bool, crate::storage::store::Key)> {
    use crate::storage::store::Key;
    let shard = fresh_tests::shard_record(0).shard;
    let (record, volume) = (Key::Shard(shard), Key::Volume(fresh_tests::holder().volume));
    let recovery = match restart {
        false => [
            (false, volume),
            (false, record),
            (true, volume),
            (true, record),
            (true, record),
        ],
        true => [
            (false, volume),
            (false, record),
            (false, volume),
            (true, record),
            (false, volume),
        ],
    };
    let pages = [false, false, true, true]
        .into_iter()
        .zip([0, 1, 0, 1])
        .map(|(write, page)| (write, Key::Page(shard, page)));
    let close = (true, record);
    recovery.into_iter().chain(pages).chain([close]).collect()
}

/// What ends the warm load of a held bring-up: the suffix block of its volume, which holds bytes that fail their
/// check or fails its read, or, over an intact block, a plant of the load's marks or of its read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    Damaged,
    Unreadable,
    /// The marks fold as collided (`COLLIDED`).
    Collides,
    /// The first worker of the marks does not start (`SPAWN_REFUSED`).
    Unspawned,
    /// A destination job of the slot read panics (`RECOVERY_PANIC`), so the load ends ahead of its stage.
    Unstaged,
}

/// A same-host restart whose bring-up held on a refused warm load, as the incarnation's caller drives it beside the
/// host agent, and what the agent sealed after it.
struct HeldLoad {
    /// The `(g, owner, E)` of the tenure the restart acquired.
    renewed: Target,
    exit: Exit,
    /// What the returned owner reports of its refused load.
    load: Option<crate::failover::report::RefusedLoad>,
    /// The metadata outcome of the returned owner's volume, and whether its load reached its deciding result with
    /// its account recorded.
    ending: (MetadataOutcome, bool),
    /// The status the bring-up left in the link's cell as it returned, ahead of the agent's take.
    last: Option<crate::host::link::Status>,
    /// The final status the bring-up returned as not handed over.
    unpublished: Option<crate::host::link::Status>,
    /// The cold fallback's verdict the bring-up returned.
    verdict: Option<crate::host::fallback::Verdict>,
    /// What the volume's recovery status, as `recover` left it for the restart, reads at the bring-up's last turn.
    recovery: crate::failover::report::Recovery,
    /// Each report the agent sealed after the hand-over: its time since the hand-over's turn, its entries of the
    /// shard and its producer-missing gauge.
    reports: Vec<(
        u64,
        Vec<crate::failover::report::VolumeEntry>,
        crate::failover::report::Members,
    )>,
    /// The first of the agent's turns after the hand-over, by its time since the hand-over's turn, at which the
    /// host's health bit reads unhealthy.
    unhealthy_from: Option<u64>,
}

/// The period of the held load's agent, in microseconds: its turn, and a third of its report period.
const AGENT_US: u64 = 1_000;

/// A same-host restart over [`warm_volume`] whose warm load `block` ends, beside the production host
/// agent. The incarnation publishes `Starting`, which the agent takes; its restart runs through `recover`, which
/// bumps the record to the renewed tenure and marks the volume's recovery status from turn time 0; and `bring_up`
/// loads the volume, ends short of `Live` and hands over the final status
/// [`held_load_status`](crate::host::recover::held_load_status) builds, before the caller tears the owner down.
/// While `taken` is set the agent's caller holds the link's cell for a take throughout the bring-up, and lets go
/// as the bring-up returns. The agent then turns once a period for 40 periods, past the status staleness bound and
/// at the restart grace, with one sync of the bumped record after its first turn.
fn held_load(block: Block, taken: bool) -> HeldLoad {
    use crate::failover::arbiter::{ArbiterBounds, Clock, Partition};
    use crate::failover::detect::DetectBounds;
    use crate::failover::detect::host::WatchBounds;
    use crate::failover::report::{Phase, Reader, RecoveryStatus};
    use crate::failover::restart::tests::{host as a_host, volume_id};
    use crate::failover::sim::host;
    use crate::failover::takeover::tests::{c_host, holder_of};
    use crate::host::agent::tests::{boot_of, directory, keys, reader_key, reporting};
    use crate::host::agent::{Agent, Inputs, RESTART_GRACE_US, STALE_US, Synced};
    use crate::host::link::tests::run;
    use crate::host::link::{Link, Status};
    use crate::storage::RECOVERY_PANIC;
    use crate::storage::device::DeviceStatus;
    use crate::storage::device::sim::{Captured, Fault};
    use crate::storage::store_tests::shard;
    use crate::storage::warm_sim::{COLLIDED, SPAWN_REFUSED};
    const H: u64 = AGENT_US;

    let (store, media, _) = warm_volume_with(block == Block::Damaged);
    let registry = own_holds();
    let placement = [
        (a_host(), Partition(1)),
        (c_host(), Partition(9)),
        (host(21), Partition(2)),
        (host(22), Partition(3)),
    ];
    let bounds = WatchBounds {
        detect: DetectBounds {
            h: H,
            d: 3,
            tau: 0,
            jitter: 500,
            peer_grace: 2_000,
            exit_windows: 2,
            dwell: 3_000,
            hosts: 12,
        },
        arbiter: ArbiterBounds {
            h: H,
            holder_grace: 500,
            k: 2,
            rounds: 3,
            clock_age: 1_000_000,
            dwell: 2_000,
            hosts: 8,
        },
        shards: 16,
        per_tick: 4,
        self_suspect: 3,
        sync: None,
    };
    let mut agent = Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (a_host(), boot_of(a_host()), 1_000),
        bounds,
        keys(a_host()),
        reporting(a_host(), 3 * H),
    )
    .unwrap();
    let link = Link::default();
    let turn = |agent: &mut Agent, now: u64, synced: bool| {
        let statuses: Vec<Status> = std::iter::from_fn(|| link.status.take()).take(2).collect();
        let records = [shard_now(&store)];
        let listed = directory(1, &placement);
        let sync = synced.then_some(Synced {
            records: &records,
            directory: &listed,
        });
        let inputs = Inputs {
            statuses: &statuses,
            sync,
            clock: Clock::Trusted { sampled_at: now },
            ..Inputs::NONE
        };
        let out = agent.turn(now, inputs);
        assert!(out.refused.is_empty(), "{:?}", out.refused);
        out.report.map(|bytes| {
            let report = Reader::default().accept(&bytes, reader_key).unwrap();
            let own = report.entries.iter().filter(|entry| entry.shard == shard());
            (own.copied().collect(), report.host.producer_missing)
        })
    };
    turn(&mut agent, 0, true);
    let starting = Status::idle(shard(), volume_id(), run(2), Phase::Starting);
    assert!(link.status.publish(starting), "the Starting status");
    turn(&mut agent, H, false);

    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let marks = (&mut attempts, 0);
    let (acquired, control) = restarted_at((&store, &registry, &media), &arena, &clock, marks);
    let renewed = acquired.authority.session().target();
    let volume_storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let block_at = u64::from(block_unit(region())) * IO_UNIT as u64;
    let (faulted, at) = (Cell::new(false), Cell::new(0));
    let mut ticks = turns(&control);
    // The device fails the read of the suffix block once the load submitted it, ahead of the tick that runs it.
    let now_us = || {
        if block == Block::Unreadable && !faulted.get() {
            for event in &control.capture().events {
                if let Captured::Submitted {
                    token,
                    operation: Operation::Read,
                    device,
                    ..
                } = *event
                    && device.start() == block_at
                {
                    let failed = Fault::Status(DeviceStatus::Kernel(-5));
                    faulted.set(control.try_fault(token, failed).is_ok());
                }
            }
        }
        at.set(ticks());
        at.get()
    };
    let mut line = Vec::new();
    let held = Handover {
        holder: holder_of(a_host()),
        shard: shard(),
        run: run(2),
        ended: None,
        status: &link.status,
        recovery: attempts,
        tries: 8,
        sink: &mut line,
    };
    let taking = taken.then(|| link.status.hold());
    let plant = match block {
        Block::Collides => Some(&COLLIDED),
        Block::Unspawned => Some(&SPAWN_REFUSED),
        Block::Unstaged => Some(&RECOVERY_PANIC),
        Block::Damaged | Block::Unreadable => None,
    };
    let arm = |on: bool| {
        if let Some(plant) = plant {
            plant.with(|armed| armed.set(on));
        }
    };
    arm(true);
    let brought = inline(|| {
        bring_up(
            (&HostGate::qualified(), &Source::INITIAL),
            acquired,
            attachment(&volume_storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
            now_us,
            held,
        )
    });
    arm(false);
    drop(taking);
    assert!(
        line.is_empty(),
        "{block:?}: a load refused for another cause writes no line"
    );
    assert_eq!(faulted.get(), block == Block::Unreadable, "the fault");
    let Err(unbrought) = brought else {
        panic!("the bring-up reached Live");
    };
    let load = unbrought.refused_load();
    let Custody::Owner(owner) = &unbrought.custody else {
        panic!("the bring-up returned no owner");
    };
    let ending = (owner.volume_metadata_outcome(), owner.warm_decided());
    let last = *link.status.hold();
    let Unbrought {
        exit,
        custody,
        unpublished,
        verdict,
        ..
    } = *unbrought;
    drop(release(custody, &control));

    let handed = 2 * H;
    let (mut reports, mut unhealthy_from) = (Vec::new(), None);
    let after = (0..40)
        .map(|n| n * H)
        .chain([STALE_US + 3 * H, 10 * STALE_US, RESTART_GRACE_US]);
    for since in after {
        let sealed = turn(&mut agent, handed + since, since == H);
        reports.extend(sealed.map(|(entries, missing)| (since, entries, missing)));
        if unhealthy_from.is_none() && !agent.healthy(handed + since) {
            unhealthy_from = Some(since);
        }
    }
    HeldLoad {
        renewed,
        exit,
        load,
        ending,
        last,
        unpublished: unpublished.map(|status| *status),
        verdict: verdict.map(|decided| decided.verdict()),
        recovery: attempts.recovery(at.get()),
        reports,
        unhealthy_from,
    }
}

/// HELD-LOAD: a restart whose warm load is refused, for a certified suffix block the device cannot read or one
/// whose bytes fail their check, ends `Exit::Held` at the tenure its own bump wrote, and its incarnation hands over
/// one final status. The status has the form of a held restart's: phase `Held`, no status tenure, the exit label
/// and the held target. Every report the agent seals after it, the ones past the status staleness bound included,
/// holds one entry of the shard at the renewed tenure with the load's refusal, the account its stage recorded and a
/// served count of zero, and counts the owned role without a producer, since the process has ended. The shipped
/// alarm row `load-refused` fires once on that entry and reads the refusal's label. The host's health bit reads
/// unhealthy from the turn that takes the status, since the process of a shard with a standby on another host holds.
#[test]
fn a_bring_up_held_on_a_refused_warm_load_reports_its_entry_at_the_renewed_tenure() {
    use crate::failover::report::alarm_tests::{fired_on_entries, signal_on_entry};
    use crate::failover::report::{Ended, Members, Metadata, Phase, RefusedLoad, held_tenure};
    use crate::host::agent::STALE_US;
    use crate::storage::LoadRefusal;
    let rows = [
        (Block::Unreadable, LoadRefusal::Unreadable, "unreadable", 1),
        (Block::Damaged, LoadRefusal::StaleWrite, "stale-write", 0),
    ];
    for (block, refusal, label, unread) in rows {
        let held = held_load(block, false);
        let renewed = held.renewed;
        assert_eq!(held.exit, Exit::Held { recovery: renewed }, "{block:?}");
        assert_eq!(renewed.attempts, 5, "{block:?}: the restart's own bump");
        if block == Block::Damaged {
            falls_back_with_no_final_status(&held, refusal);
            continue;
        }
        assert_eq!(held.verdict, Some(Verdict::Hold(Held::Cause)), "{block:?}");
        assert!(
            (held.reports.iter()).any(|(since, ..)| *since > STALE_US),
            "{block:?}: a report past the staleness bound"
        );
        for (since, entries, missing) in &held.reports {
            let at = format!("{block:?}, {since} us after the hand-over");
            assert_eq!(entries.len(), 1, "{at}: one entry of the shard");
            let entry = &entries[0];
            assert_eq!(
                (entry.tenure, entry.phase, entry.ended),
                (held_tenure(renewed), Some(Phase::Held), Some(Ended::Held)),
                "{at}"
            );
            assert_eq!(
                (entry.metadata, entry.load_refusal, entry.served),
                (Some(Metadata::Unloadable), Some(refusal), Some(0)),
                "{at}"
            );
            let kept = entry
                .retention
                .expect("the account the load's stage recorded");
            assert_eq!(
                (kept.suffix_damage, kept.suffix_unread, kept.installed),
                (1, unread, Some(0)),
                "{at}"
            );
            assert!(entry.held_load() && entry.serving.is_none(), "{at}");
            assert_eq!(*missing, Members::Known { used: 1, limit: 1 }, "{at}");
        }
        let entry = held.reports[0].1[0];
        assert_eq!(fired_on_entries("load-refused", &[entry]), 1, "{block:?}");
        assert_eq!(
            signal_on_entry("load-refused", entry),
            serde_json::json!(label),
            "{block:?}"
        );
        assert_eq!(
            held.unhealthy_from,
            Some(0),
            "{block:?}: the host reads unhealthy from the turn that takes the final status"
        );
        let last = held.last.expect("the held load's final status");
        assert_eq!(
            (last.phase, last.tenure, last.target, last.ended),
            (Phase::Held, None, Some(renewed), Some(Ended::Held)),
            "{block:?}"
        );
        let load = RefusedLoad {
            metadata: Metadata::Unloadable,
            refusal: Some(refusal),
            cause: entry.load_cause,
            class: entry.clock_class,
            retention: entry.retention,
            served: 0,
        };
        assert_eq!(held.load, Some(load), "{block:?}");
    }
}

/// The control: under the plant `held-credit` of the agent's cases the gauge credits the final held entry of a
/// restart whose bump was not sent and of a held load, so the case above reads the held load's owned role produced
/// in the first report it checks and fails on its comparison of the gauge, whose left side is the gauge that
/// report sealed. The expected text opens with that comparison's label, the first report behind the hand-over, so
/// a failure at a later report alone does not pass.
#[test]
#[should_panic(
    expected = "Unreadable, 1000 us after the hand-over\n  left: Known { used: 0, limit: 1 }\n right: Known { used: 1, limit: 1 }"
)]
fn the_control_that_credits_a_final_held_entry_fails_the_held_load_case() {
    crate::host::agent::tests::planted(
        "held-credit",
        a_bring_up_held_on_a_refused_warm_load_reports_its_entry_at_the_renewed_tenure,
    );
}

fn falls_back_with_no_final_status(held: &HeldLoad, refusal: crate::storage::LoadRefusal) {
    use crate::storage::LoadCause;
    assert_eq!(held.verdict, Some(Verdict::Drop));
    assert_eq!(
        held.exit,
        Exit::Held {
            recovery: held.renewed
        }
    );
    assert_eq!((held.last, held.unpublished), (None, None));
    let load = held.load.expect("the refused load stays reportable");
    assert_eq!(
        (load.refusal, load.cause),
        (Some(refusal), Some(LoadCause::Saved))
    );
    assert!(
        load.retention.is_some(),
        "the load's account stays reportable"
    );
    assert!(!held.reports.is_empty());
    for (since, entries, _) in &held.reports {
        assert!(entries.is_empty(), "{since} us after: {entries:?}");
    }
    let grace = crate::host::agent::RESTART_GRACE_US;
    let unhealthy = held.unhealthy_from;
    assert!(
        unhealthy.is_none_or(|since| since >= grace),
        "no held status latches: {unhealthy:?}"
    );
}

/// A bring-up held on a refused warm load hands over its final status itself, with the recovery part of the
/// status `recover` marked for the restart that acquired the tenure (HELD-LOAD, STATUS-FOLLOWS-SEQUENCE). As the
/// bring-up returns, the link's cell holds one status of the incarnation's run: phase `Held`, no status tenure, the
/// held target, the exit label, and an entry with the load's refusal whose recovery part reads a completed
/// restart, the first attempt of the writer's boot, aged from the incarnation's start to the bring-up's last
/// turn. The bring-up returns no status as not handed over, and every report the agent seals
/// afterwards holds that entry as the bring-up published it.
#[test]
fn a_bring_up_held_on_a_refused_warm_load_hands_over_its_final_status_with_its_restart_s_recovery()
{
    use crate::failover::report::{Ended, Phase, Recovery, RecoveryKind, RecoveryOutcome};
    use crate::host::link::tests::run;
    use crate::storage::LoadRefusal;
    let rows = [
        (Block::Unreadable, LoadRefusal::Unreadable),
        (Block::Damaged, LoadRefusal::StaleWrite),
    ];
    for (block, refusal) in rows {
        let held = held_load(block, false);
        assert_eq!(held.unpublished, None, "{block:?}");
        if block == Block::Damaged {
            falls_back_with_no_final_status(&held, refusal);
            continue;
        }
        assert_eq!(held.verdict, Some(Verdict::Hold(Held::Cause)), "{block:?}");
        let last = held.last.expect("the status the bring-up handed over");
        assert_eq!(
            (last.run(), last.phase, last.tenure, last.target, last.ended),
            (
                run(2),
                Phase::Held,
                None,
                Some(held.renewed),
                Some(Ended::Held)
            ),
            "{block:?}"
        );
        let entry = last.entry.expect("the final status's entry");
        assert!(entry.held_load(), "{block:?}");
        assert_eq!(entry.load_refusal, Some(refusal), "{block:?}");
        let age_us = held.recovery.age_us;
        assert!(age_us.is_some_and(|age| age > 0), "{block:?}: {age_us:?}");
        let marked = Recovery {
            kind: Some(RecoveryKind::Restart),
            outcome: Some(RecoveryOutcome::Completed),
            attempts: Some(1),
            age_us,
            ..Recovery::UNAVAILABLE
        };
        assert_eq!(held.recovery, marked, "{block:?}: the restart's marks");
        assert_eq!(entry.recovery, marked, "{block:?}");
        assert!(!held.reports.is_empty(), "{block:?}");
        for (since, entries, _) in &held.reports {
            assert_eq!(entries[..], [entry], "{block:?}, {since} us after");
        }
    }
}

/// HELD-LOAD for a load that ends with no refusal: a restart whose warm load ends `Collided`, or `MetadataFailed`
/// behind the account its stage recorded, ends `Exit::Held` at the tenure its own bump wrote, and its incarnation
/// hands over one final status. The status has the form of a held restart's, and its entry reads the load's own
/// ending, no refusal, no cause, a served count of zero and the account of the fixture's intact load: no damage,
/// nothing unread, and nothing installed, since the load ended ahead of its commit. Every report the agent seals
/// after it holds that one
/// entry at the renewed tenure and counts the owned role without a producer. The shipped alarm rows `load-refused`,
/// `load-refused-clock` and `retention-damage` fire on no such entry. The agent took the incarnation's `Starting`
/// status ahead of the hold, so the host's health bit turns unhealthy one restart grace behind that take, as it
/// does in this order for a hold that hands over no final status.
#[test]
fn a_bring_up_held_on_a_collided_or_metadata_failed_load_hands_over_its_decided_account() {
    use crate::failover::report::alarm_tests::fired_on_entries;
    use crate::failover::report::{Ended, Members, Metadata, Phase, held_tenure};
    use crate::host::agent::{RESTART_GRACE_US, STALE_US};
    let silent = held_load(Block::Damaged, false);
    assert_eq!((silent.last, silent.unpublished), (None, None));
    assert_eq!(
        silent.unhealthy_from,
        Some(RESTART_GRACE_US),
        "a hold that hands over no final status turns the bit at the grace"
    );
    let rows = [
        (
            Block::Collides,
            MetadataOutcome::Collided,
            Metadata::Collided,
        ),
        (
            Block::Unspawned,
            MetadataOutcome::MetadataFailed,
            Metadata::MetadataFailed,
        ),
    ];
    for (block, ending, label) in rows {
        let held = held_load(block, false);
        let renewed = held.renewed;
        assert_eq!(held.exit, Exit::Held { recovery: renewed }, "{block:?}");
        assert_eq!(
            held.ending,
            (ending, true),
            "{block:?}: the load's own ending, behind a decided account"
        );
        assert_eq!(
            held.verdict,
            Some(Verdict::Hold(Held::Outcome)),
            "{block:?}"
        );
        let last = held
            .last
            .unwrap_or_else(|| panic!("{block:?}: the bring-up left the status cell empty"));
        assert_eq!(held.unpublished, None, "{block:?}");
        assert_eq!(
            (last.phase, last.tenure, last.target, last.ended),
            (Phase::Held, None, Some(renewed), Some(Ended::Held)),
            "{block:?}"
        );
        let entry = last.entry.expect("the final status's entry");
        assert!(entry.held_load(), "{block:?}: {entry:?}");
        assert_eq!(
            (entry.tenure, entry.phase, entry.ended),
            (held_tenure(renewed), Some(Phase::Held), Some(Ended::Held)),
            "{block:?}"
        );
        assert_eq!(
            (
                entry.metadata,
                entry.load_refusal,
                entry.load_cause,
                entry.served
            ),
            (Some(label), None, None, Some(0)),
            "{block:?}"
        );
        let kept = entry
            .retention
            .expect("the account the load's stage recorded");
        assert_eq!(
            (kept.first_damage, kept.installed, kept.omitted),
            (None, Some(0), Some(0)),
            "{block:?}"
        );
        assert_eq!(
            (
                kept.failed_units,
                kept.unread_units,
                kept.suffix_damage,
                kept.suffix_unread
            ),
            (0, 0, 0, 0),
            "{block:?}"
        );
        let load = held.load.expect("the owner reports the load it held on");
        assert_eq!(
            (load.metadata, load.refusal, load.cause),
            (label, None, None),
            "{block:?}"
        );
        assert_eq!((load.retention, load.served), (Some(kept), 0), "{block:?}");
        assert!(
            (held.reports.iter()).any(|(since, ..)| *since > STALE_US),
            "{block:?}: a report past the staleness bound"
        );
        for (since, entries, missing) in &held.reports {
            let at = format!("{block:?}, {since} us after the hand-over");
            assert_eq!(entries[..], [entry], "{at}");
            assert_eq!(*missing, Members::Known { used: 1, limit: 1 }, "{at}");
        }
        for row in ["load-refused", "load-refused-clock", "retention-damage"] {
            assert_eq!(fired_on_entries(row, &[entry]), 0, "{block:?}: {row}");
        }
        assert_eq!(
            held.unhealthy_from, silent.unhealthy_from,
            "{block:?}: the onset of a hold that hands over no final status"
        );
    }
}

/// The other side of HELD-LOAD for a load that ends with no refusal: a warm load that ends `MetadataFailed` ahead
/// of its stage has no decided account, and the bring-up held on it hands over nothing. A destination job of the
/// slot read panics, so the load ends before its stage records the account. The bring-up ends `Exit::Held` with
/// the owner returned, the owner reports no load, the link's cell stays empty, the bring-up returns no status as
/// not handed over, no report the agent seals afterwards holds an entry of the shard, and the host's health bit
/// turns unhealthy at the restart grace, as it does in this order for a hold on a damaged block, which hands over
/// no final status either. An owner that reported such a load without the test of its account would report one
/// here, with no account in it.
#[test]
fn a_bring_up_held_on_a_metadata_failed_load_ahead_of_its_account_hands_over_nothing() {
    use crate::host::agent::RESTART_GRACE_US;
    let held = held_load(Block::Unstaged, false);
    assert_eq!(
        held.exit,
        Exit::Held {
            recovery: held.renewed
        }
    );
    assert_eq!(
        held.ending,
        (MetadataOutcome::MetadataFailed, false),
        "the load's own ending, ahead of a decided account"
    );
    assert_eq!(held.load, None, "the owner reports no load");
    assert_eq!((held.last, held.unpublished), (None, None));
    assert!(!held.reports.is_empty());
    for (since, entries, _) in &held.reports {
        assert!(entries.is_empty(), "{since} us after: {entries:?}");
    }
    assert_eq!(held.unhealthy_from, Some(RESTART_GRACE_US));
}

/// A hand-over that fails on every try comes back with the bring-up. The agent's caller holds the link's cell for a
/// take while the bring-up runs, so each of its eight tries is refused: the bring-up returns the final status as
/// not handed over, the cell holds nothing, and no report the agent seals afterwards holds an entry of the shard.
#[test]
fn a_held_bring_up_whose_hand_over_fails_returns_the_final_status_unpublished() {
    use crate::failover::report::{Ended, Phase};
    use crate::storage::LoadRefusal;
    falls_back_with_no_final_status(&held_load(Block::Damaged, true), LoadRefusal::StaleWrite);
    let held = held_load(Block::Unreadable, true);
    assert_eq!(
        held.exit,
        Exit::Held {
            recovery: held.renewed
        }
    );
    assert_eq!(held.verdict, Some(Verdict::Hold(Held::Cause)));
    assert_eq!(held.last, None, "the cell holds nothing");
    let kept = held.unpublished.expect("the status the bring-up kept");
    assert_eq!(
        (kept.phase, kept.tenure, kept.target, kept.ended),
        (Phase::Held, None, Some(held.renewed), Some(Ended::Held))
    );
    let entry = kept.entry.expect("the final status's entry");
    assert_eq!(entry.load_refusal, Some(LoadRefusal::Unreadable));
    assert_eq!(entry.recovery, held.recovery);
    assert!(!held.reports.is_empty());
    for (since, entries, _) in &held.reports {
        assert!(entries.is_empty(), "{since} us after: {entries:?}");
    }
}

/// The control on the other side of HELD-LOAD: a bring-up that holds with no refused load over a root that reads
/// no unsupported version hands over no final status. C's recorded pair holds the reservation at the bring-up's
/// first Report, so the authority withdraws with no flip and the bring-up ends `Exit::Held` with the owner
/// returned; the owner reports no refused load, so `held_load_status` builds nothing for the hold, its root is
/// none of an unsupported version, the one hold with no refused load that hands a status over (EARLY-END), and
/// the bring-up leaves the link's cell empty and returns no status as not handed over.
#[test]
fn a_bring_up_held_with_no_refused_load_hands_over_no_final_status() {
    use crate::failover::report::{RecoveryKind, RecoveryStatus};
    use crate::failover::restart::tests::host as a_host;
    use crate::failover::takeover::tests::{c_pair, holder_of};
    use crate::host::link::tests::run;
    use crate::host::recover::held_load_status;
    use crate::storage::store_tests::shard;
    let (store, media) = warm_volume();
    let registry = own_holds();
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let (acquired, control) = restarted((&store, &registry, &media), &arena, &clock);
    let target = acquired.authority.session().target();
    registry.borrow_mut().entries =
        vec![registrant(own(), 1, false), registrant(c_pair(), 2, true)];
    let volume_storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let link = crate::host::link::Link::default();
    let brought = inline(|| {
        bring_up(
            (&HostGate::qualified(), &Source::INITIAL),
            acquired,
            attachment(&volume_storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
            turns(&control),
            unread(&link),
        )
    });
    let Err(unbrought) = brought else {
        panic!("the bring-up reached Live");
    };
    assert_eq!(unbrought.exit, Exit::Held { recovery: target });
    assert!(matches!(unbrought.custody, Custody::Owner(_)));
    assert_eq!(unbrought.refused_load(), None);
    assert_eq!(link.status.take(), None, "nothing handed over");
    assert_eq!(unbrought.unpublished, None);
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    attempts.start(RecoveryKind::Restart, 0);
    attempts.complete();
    let holder = holder_of(a_host());
    let last = held_load_status(
        (&holder, shard(), run(2)),
        (&unbrought.exit, unbrought.refused_load()),
        attempts,
        1,
    );
    assert_eq!(last, None);
    drop(release(unbrought.custody, &control));
}

/// How the authority changes in one turn of a rise over a root pair of an unsupported version.
#[derive(Debug, Clone, Copy)]
enum Change {
    /// The reservation table names C's recorded pair the holder from the turn's Report on, which withdraws the
    /// authority with no flip request.
    Preempted,
    /// The authority takes a close ahead of the turn.
    Closed,
}

/// What a stepped rise over a damaged root version ended in: its count of turns, the authority state and the root
/// outcome the owner in custody reads behind `ended_short`, the status the link's cell took, whether a status came
/// back as not handed over, the turn clock's last reading, the tenure's `(g, owner, E)`, and the exit and the
/// fallback's verdict the short rise holds behind `ended_short`.
type HeldUnsupported = (
    usize,
    (crate::failover::serving::State, MetadataOutcome),
    Option<crate::host::link::Status>,
    bool,
    u64,
    Target,
    (Exit, Option<crate::host::fallback::Verdict>),
);

/// How a case names the hand-over it ends a stepped rise with: an edit of the hand-over the cases share, which
/// names the shard and the volume of the rise's session.
type Named = for<'w> fn(Handover<'w>) -> Handover<'w>;

/// A cold restart's rise over a volume this build formatted whose two roots' version fields are damaged, driven by
/// [`turn_up`] under a serving clock that moves with the turns, so every owner poll sends a Report, and ended by
/// `ended_short` as a caller that drives the turns ends it, under the hand-over `named` gives. The turn clock
/// reads 100 microseconds a turn from
/// zero, the start of the one completed restart the handover's recovery status holds. `change` names a turn,
/// counted from one, and how the authority changes in it.
fn held_over_a_damaged_root_version(
    change: Option<(usize, Change)>,
    named: Named,
) -> HeldUnsupported {
    use crate::failover::report::{RecoveryKind, RecoveryStatus};
    use crate::failover::serving::Event;
    use crate::failover::takeover::tests::c_pair;
    struct Clock(Rc<Cell<u64>>);
    impl crate::storage::ServingClock for Clock {
        fn now_us(&self) -> Option<u64> {
            Some(self.0.get())
        }
    }
    let store = cold_store();
    let (_, media) = warm_volume();
    for slot in [0, IO_UNIT] {
        media.borrow_mut()[slot + 8] ^= 0x07;
    }
    let registry = own_holds();
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let (acquired, control) = restarted((&store, &registry, &media), &arena, &clock);
    let target = acquired.authority.session().target();
    let gate = HostGate::qualified();
    let volume_storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let time = Rc::new(Cell::new(0));
    let mut now = || {
        control.tick(64);
        time.set(time.get() + 100);
        assert!(time.get() < 400_000, "the bring-up never ended");
        time.get()
    };
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    attempts.start(RecoveryKind::Restart, 0);
    attempts.complete();
    let link = crate::host::link::Link::default();
    let (turns, read, unpublished, ended) = inline(|| {
        let started = start_up(
            &gate,
            acquired,
            attachment(&volume_storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
        );
        let mut owner = started.unwrap_or_else(|unbrought| panic!("{:?}", unbrought.exit));
        owner.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        let mut turns = 0;
        let exit = loop {
            turns += 1;
            match change {
                Some((at, Change::Preempted)) if at == turns => {
                    registry.borrow_mut().entries =
                        vec![registrant(own(), 1, false), registrant(c_pair(), 2, true)];
                }
                Some((at, Change::Closed)) if at == turns => {
                    let _ = owner.authority_event(Event::Close, time.get());
                }
                _ => {}
            }
            match stepped(&gate, &mut owner, &mut now) {
                Rising::Initializing => {}
                Rising::Live => panic!("the rise over the damaged roots reached Live"),
                Rising::Short(exit) => break exit,
            }
        };
        let handover = named(Handover {
            recovery: attempts,
            ..unread(&link)
        });
        let unbrought = super::ended_short(owner, exit, handover, time.get());
        let Custody::Owner(owner) = &unbrought.custody else {
            panic!("a rise that ended short keeps its owner");
        };
        let read = (owner.authority_state(), owner.volume_metadata_outcome());
        let unpublished = unbrought.unpublished.is_some();
        let ended = (unbrought.exit.clone(), unbrought.verdict());
        drop(release(unbrought.custody, &control));
        (turns, read, unpublished, ended)
    });
    (
        turns,
        read,
        link.status.take(),
        unpublished,
        time.get(),
        target,
        ended,
    )
}

/// A hold short of `Live` over a root of an unsupported version hands over the phase of the authority state the
/// owner reads as the rise ends (EARLY-END), and not one phase for every hold. The rise is stepped under a serving
/// clock that moves with its turns, and its last turn is the one that reads the roots. Where the authority stands,
/// the status the link's cell takes reads the phase `recovering`. Where the reservation table names another pair
/// the holder from that turn's Report on, the owner reads its authority withdrawn over the unsupported root, and
/// the status reads `withdrawn`. Where the authority takes a close ahead of that turn, the status reads `closing`.
/// Each status is the run's, carries no tenure, the label `held` and the tenure's `(g, owner, E)` as its target,
/// and its entry reads the role `owner`, no tenure, metadata `unsupported` and the recovery part of the completed
/// restart aged to the rise's last reading, with every other field absent; no status comes back as not handed
/// over. An `ended_short` that states `recovering` for every such hold, as one that reads no authority state does,
/// fails the two rows whose authority does not stand.
#[test]
fn a_hold_over_an_unsupported_root_hands_over_the_phase_of_its_authority_s_state() {
    use crate::failover::report::{
        Ended, Metadata, Phase, RecordedRole, Recovery, RecoveryKind, RecoveryOutcome, VolumeEntry,
    };
    use crate::failover::serving::State;
    use crate::host::link::Status;
    let (last_turn, ..) = held_over_a_damaged_root_version(None, |held| held);
    assert!(last_turn > 1, "premise: the rise took {last_turn} turns");
    let rows = [
        (None, State::Recovering, Phase::Recovering),
        (Some(Change::Preempted), State::Withdrawn, Phase::Withdrawn),
        (Some(Change::Closed), State::Closed, Phase::Closing),
    ];
    for (change, state, phase) in rows {
        let timed = change.map(|change| (last_turn, change));
        let (turns, read, last, unpublished, at, target, _) =
            held_over_a_damaged_root_version(timed, |held| held);
        assert_eq!(
            turns, last_turn,
            "premise: {change:?}: the turn of the roots"
        );
        assert!(
            read.0 == state && matches!(read.1, MetadataOutcome::Unsupported { .. }),
            "premise: {change:?}: the owner reads {read:?}"
        );
        let link = crate::host::link::Link::default();
        let held = unread(&link);
        let (volume, shard) = (held.holder.volume, held.shard);
        let completed = Recovery {
            kind: Some(RecoveryKind::Restart),
            outcome: Some(RecoveryOutcome::Completed),
            attempts: Some(1),
            age_us: Some(at),
            ..Recovery::UNAVAILABLE
        };
        let entry = VolumeEntry {
            volume,
            shard,
            metadata: Some(Metadata::Unsupported),
            recovery: completed,
            phase: Some(phase),
            ended: Some(Ended::Held),
            ..crate::failover::report::tests::bare(volume.as_str(), RecordedRole::Owner)
        };
        let status = Status {
            target: Some(target),
            entry: Some(entry),
            ended: Some(Ended::Held),
            ..Status::idle(shard, volume, held.run, phase)
        };
        assert_eq!(last, Some(status), "{change:?}");
        assert!(!unpublished, "{change:?}: the cell took the status");
        assert_eq!(at, 100 * turns as u64, "{change:?}: one reading a turn");
    }
}

/// A hand-over that names another shard or another volume than the owner's session offers no final status. The
/// rise is the one of the case above whose authority stands, stepped to its hold over the unsupported root and
/// ended by `ended_short`. Under the hand-over that names the session's shard and volume, the control, the cell
/// takes the final status of the hold. Under a hand-over whose holder stands on another volume, and under one
/// that names another shard, the rise ends as the control does, held at the tenure's `(g, owner, E)` with the
/// same verdict of the fallback and its owner in custody, while the cell takes nothing and no status comes back
/// as not handed over. An `ended_short` that builds its final status under the hand-over's names as the caller
/// gave them fails both rows: the cell then holds an entry of a volume, or of a shard, that the session which
/// held never examined.
#[test]
fn a_hold_over_an_unsupported_root_under_a_hand_over_of_another_volume_or_shard_offers_no_final_status()
 {
    use crate::failover::records::VolumeId;
    use crate::failover::serving::State;
    use crate::failover::takeover::tests::holder_on;
    use crate::net::ownership::Shard;
    let rows: [(&str, Named, bool); 3] = [
        ("the session's shard and volume", |held| held, true),
        (
            "another volume",
            |held| Handover {
                holder: holder_on(
                    VolumeId::new("vol-0fedcba9876543210").unwrap(),
                    held.holder.host,
                    held.holder.instance,
                ),
                ..held
            },
            false,
        ),
        (
            "another shard",
            |held| Handover {
                shard: Shard::new(held.shard.get() + 1).unwrap(),
                ..held
            },
            false,
        ),
    ];
    let mut ends = Vec::new();
    for (row, named, offered) in rows {
        let (_, read, last, unpublished, _, target, ended) =
            held_over_a_damaged_root_version(None, named);
        assert!(
            read.0 == State::Recovering && matches!(read.1, MetadataOutcome::Unsupported { .. }),
            "premise: {row}: the owner reads {read:?}"
        );
        assert_eq!(ended.0, Exit::Held { recovery: target }, "{row}");
        assert_eq!(
            (last.is_some(), unpublished),
            (offered, false),
            "{row}: the cell took {last:?}"
        );
        ends.push(ended);
    }
    assert!(
        ends.iter().all(|ended| *ended == ends[0]),
        "the exit and the fallback's verdict are the same under each hand-over: {ends:?}"
    );
}

/// A setup fault under a hand-over that names another volume than the tenure's session offers no final status
/// either. The storage is closed, so the volume's attach refuses and the bring-up ends on a fault ahead of its
/// first turn, with the driver in custody. Under the hand-over that names the session's volume, the control, the
/// cell takes the fault's final status. Under a holder on another volume the bring-up ends with the same exit and
/// the same custody, the cell takes nothing and no status comes back as not handed over. A `bring_up` that
/// builds the fault's status under the hand-over's names as the caller gave them fails the second row.
#[test]
fn a_setup_fault_under_a_hand_over_of_another_volume_offers_no_final_status() {
    use crate::failover::records::VolumeId;
    use crate::failover::takeover::tests::holder_on;
    let rows: [(&str, Named, bool); 2] = [
        ("the session's volume", |held| held, true),
        (
            "another volume",
            |held| Handover {
                holder: holder_on(
                    VolumeId::new("vol-0fedcba9876543210").unwrap(),
                    held.holder.host,
                    held.holder.instance,
                ),
                ..held
            },
            false,
        ),
    ];
    let mut exits = Vec::new();
    for (row, named, offered) in rows {
        let (store, media) = warm_volume();
        let registry = own_holds();
        let (arena, clock) = (arena_with(16, 9), Ticking::default());
        let (acquired, control) = restarted((&store, &registry, &media), &arena, &clock);
        let volume_storage = storage(1);
        volume_storage.close();
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let link = crate::host::link::Link::default();
        let brought = inline(|| {
            bring_up(
                (&HostGate::qualified(), &Source::INITIAL),
                acquired,
                attachment(&volume_storage),
                endpoint(&wire, &receive),
                &mut budget,
                None,
                turns(&control),
                named(unread(&link)),
            )
        });
        let Err(unbrought) = brought else {
            panic!("{row}: the bring-up reached Live");
        };
        assert!(
            matches!(unbrought.exit, Exit::Fault(_)),
            "premise: {row}: {:?}",
            unbrought.exit
        );
        assert_eq!(custody_reading(&unbrought.custody).0, "driver", "{row}");
        let last = link.status.take();
        assert_eq!(
            (last.is_some(), unbrought.unpublished.is_some()),
            (offered, false),
            "{row}: the cell took {last:?}"
        );
        exits.push(unbrought.exit.clone());
        drop(release(unbrought.custody, &control));
    }
    assert_eq!(
        exits[0], exits[1],
        "the fault is the same under each hand-over"
    );
}

struct Brought {
    ended: Option<(Exit, Option<Cause>)>,
    driver: bool,
    commands: Vec<&'static str>,
    issued: bool,
    readings: u64,
    published: bool,
}

fn brought_under(time: Source<'static>) -> Brought {
    let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let registry = shared_table(Vec::new());
    let (disk, control) = crate::host::fencer_tests::host(&registry, fresh_own(), 1);
    let arena = arena_with(16, 9);
    let clock = Driving::new(&control, []);
    let tenure = tenure(recovered(Role::Fresh, &store, disk, &arena, &clock));
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let link = crate::host::link::Link::default();
    let readings = Cell::new(0_u64);
    let mut turn = turns(&control);
    let brought = inline(|| {
        bring_up(
            (&HostGate::qualified(), &time),
            tenure,
            attachment(&storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
            || {
                readings.set(readings.get() + 1);
                turn()
            },
            unread(&link),
        )
    });
    let (ended, driver) = match &brought {
        Ok(owner) => {
            assert_eq!(live(owner), (Readiness::Live, MetadataOutcome::Open));
            (None, false)
        }
        Err(unbrought) => (
            Some((unbrought.exit.clone(), unbrought.cause.clone())),
            matches!(unbrought.custody, Custody::Driver { .. }) && unbrought.unpublished.is_none(),
        ),
    };
    Brought {
        ended,
        driver,
        commands: commands(&registry),
        issued: storage.is_issued(),
        readings: readings.get(),
        published: link.status.take().is_some(),
    }
}

const FRESH_COMMANDS: [&str; 3] = ["register", "acquire", "report"];

#[test]
fn an_owner_in_the_initial_time_namespace_brings_its_tenure_to_live() {
    for time in [Source::INITIAL, Source::SINGLE] {
        let brought = brought_under(time);
        assert_eq!(brought.ended, None);
        assert!(brought.issued && brought.readings > 0);
    }
}

#[test]
fn an_owner_in_another_time_namespace_ends_ahead_of_its_attach_with_its_driver() {
    let other = PROC_TIME_INIT_INO + 1;
    let brought = brought_under(Source::reading(other));
    let cause = Cause::TimeNamespace(Refused::Other { inode: other });
    let ended = (Exit::Rerun(Rerun::TimeNamespace), Some(cause));
    assert_eq!(brought.ended, Some(ended));
    assert!(brought.driver && !brought.issued && !brought.published);
    assert_eq!(
        (brought.readings, brought.commands),
        (0, FRESH_COMMANDS.to_vec())
    );
}

#[test]
fn an_owner_whose_time_namespace_is_unread_ends_the_same_way() {
    let kind = std::io::ErrorKind::InvalidData;
    let brought = brought_under(Source::unreadable(kind));
    let cause = Cause::TimeNamespace(Refused::Unverified { kind });
    let ended = (Exit::Rerun(Rerun::TimeNamespace), Some(cause));
    assert_eq!(brought.ended, Some(ended));
    assert!(brought.driver && !brought.issued && !brought.published);
    assert_eq!(
        (brought.readings, brought.commands),
        (0, FRESH_COMMANDS.to_vec())
    );
}

type ColdStart = (
    Rising,
    MetadataOutcome,
    usize,
    Option<crate::host::link::Status>,
);

fn cold_started(attempts: u32, media: &Media) -> ColdStart {
    let store = cold_store_at(attempts);
    assert_eq!(
        shard_now(&store).reach,
        crate::failover::records::Reach::Shared,
        "premise: the bring-up runs on the shared reach"
    );
    let registry = own_holds();
    let unit = crate::storage::volume_fixture::unit();
    let heap = TestPlatform::heap(4096);
    let arena =
        crate::storage::volume_fixture::pools_with(heap, (16, BUFFER), (9, BUFFER), unit, 2);
    let clock = Ticking::default();
    let (acquired, control) = restarted((&store, &registry, media), &arena, &clock);
    let volume_storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let link = crate::host::link::Link::default();
    let brought = inline(|| {
        bring_up(
            (&HostGate::qualified(), &Source::INITIAL),
            acquired,
            attachment(&volume_storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
            turns(&control),
            unread(&link),
        )
    });
    let (end, custody) = match brought {
        Ok(owner) => (Rising::Live, Custody::Owner(Box::new(owner))),
        Err(unbrought) => {
            let Unbrought { exit, custody, .. } = *unbrought;
            (Rising::Short(exit), custody)
        }
    };
    let outcome = custody_reading(&custody)
        .1
        .unwrap_or_else(|| panic!("attempt {attempts}: the bring-up attached no volume: {end:?}"));
    let writes = control.accepted(Operation::Write);
    drop(release(custody, &control));
    (end, outcome, writes, link.status.take())
}

fn copy_of(media: &Media) -> Media {
    Rc::new(std::cell::RefCell::new(media.borrow().clone()))
}

fn held_back(media: &Media, case: &str) -> crate::failover::report::VolumeEntry {
    use crate::failover::report::{Ended, Metadata, Phase};
    let before = media.borrow().clone();
    let (end, outcome, writes, status) = cold_started(4, media);
    assert!(
        matches!(end, Rising::Short(Exit::Held { .. })),
        "{case}: {end:?}"
    );
    assert_eq!(outcome, MetadataOutcome::Unformatted, "{case}");
    assert_eq!(writes, 0, "{case}");
    assert!(*media.borrow() == before, "{case}: a byte changed");
    let status = status.unwrap_or_else(|| panic!("{case}: the hold hands a final status over"));
    let entry = status.entry.expect("the final status holds an entry");
    assert_eq!(
        (entry.metadata, entry.phase, entry.ended),
        (
            Some(Metadata::Unformatted),
            Some(Phase::Recovering),
            Some(Ended::Held)
        ),
        "{case}"
    );
    let fired = crate::failover::report::alarm_tests::fired_on_entries;
    assert_eq!(fired("first-format-held", &[entry]), 1, "{case}");
    entry
}

/// A bring-up over a volume whose first format the guard holds back ends on the guard's hold while its authority
/// stands ([`held_back`], the control here) and on a request to retire where the authority withdrew with a flip
/// request ahead of the turn that judges the root. The cold restart is stepped one turn a call, as a caller that
/// steps its owner drives it. Once a turn has read the roots as unformatted, a recorded force detach withdraws
/// the authority, and the next turn ends `Exit::Retire` at the flip's target, which outranks the root's outcome.
/// `ended_short` then builds no EARLY-END status: the cell holds nothing, and neither an unpublished nor a
/// withheld final status comes back. It returns the request's parked status alone, for the park to publish:
/// its target is the flip's, and its entry reads metadata `unformatted`, the state `withdrawn`, the flip flag
/// and the withdrawal. No byte of the media changed.
#[test]
fn a_guarded_first_format_under_an_authority_that_withdrew_with_a_flip_ends_on_the_request_alone() {
    use crate::failover::report::{Ended, Metadata, Phase, Withdrawal};
    use crate::failover::serving::{Cause as Withdrew, Event, State};
    use crate::storage::device::sim::{Fill, media};
    use crate::storage::foreign_images::{Held, images};
    let guarded = {
        let _fill = Fill::RANDOM.hold();
        media(crate::storage::volume_fixture::MEDIA)
    };
    let image = (images(4096).into_iter())
        .find(|image| matches!(image.held, Held::Signature))
        .expect("an image the guard holds by its signature");
    image.written(&mut guarded.borrow_mut());
    held_back(&copy_of(&guarded), &image.name);
    let before = guarded.borrow().clone();
    let store = cold_store_at(4);
    let registry = own_holds();
    let unit = crate::storage::volume_fixture::unit();
    let heap = TestPlatform::heap(4096);
    let arena =
        crate::storage::volume_fixture::pools_with(heap, (16, BUFFER), (9, BUFFER), unit, 2);
    let clock = Ticking::default();
    let (acquired, control) = restarted((&store, &registry, &guarded), &arena, &clock);
    let target = acquired.authority.session().target();
    let volume_storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let link = crate::host::link::Link::default();
    let gate = HostGate::qualified();
    let mut now = turns(&control);
    let unbrought = inline(|| {
        let started = start_up(
            &gate,
            acquired,
            attachment(&volume_storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
        );
        let mut owner = started.unwrap_or_else(|unbrought| panic!("{:?}", unbrought.exit));
        let mut turned = 0;
        while owner.volume_metadata_outcome() != MetadataOutcome::Unformatted {
            turned += 1;
            assert!(turned < 4_000, "the bootstrap never read its roots");
            let rising = turn_up(&gate, &mut owner, None, &mut now);
            assert_eq!(rising, Rising::Initializing, "premise: turn {turned}");
        }
        let at = now();
        owner.authority_event(Event::Withdraw(Withdrew::ForceDetach), at);
        let end = turn_up(&gate, &mut owner, None, &mut now);
        let Rising::Short(exit) = end else {
            panic!("the turn behind the withdrawal ended {end:?}");
        };
        super::ended_short(owner, exit, unread(&link), at)
    });
    assert_eq!(unbrought.exit, Exit::Retire(target));
    assert!(
        unbrought.unpublished.is_none() && unbrought.withheld.is_none(),
        "no final status of a hold is built"
    );
    assert_eq!(link.status.take(), None, "no final status is offered");
    let requested = unbrought.requested.expect("the request's parked status");
    assert_eq!(
        (requested.phase, requested.ended, requested.target),
        (Phase::Parked, Some(Ended::Retire), Some(target))
    );
    let entry = requested.entry.expect("the request's entry");
    assert_eq!(
        (entry.metadata, entry.serving, entry.flip, entry.withdrawal),
        (
            Some(Metadata::Unformatted),
            Some(State::Withdrawn),
            true,
            Some(Withdrawal::ForceDetach)
        )
    );
    let fired = crate::failover::report::alarm_tests::fired_on_entries;
    assert_eq!(fired("first-format-held", &[entry]), 0, "the hold's row");
    assert_eq!(control.accepted(Operation::Write), 0);
    drop(release(unbrought.custody, &control));
    assert!(*guarded.borrow() == before, "a byte changed");
}

#[test]
fn a_cold_restart_over_each_image_of_other_data_holds_names_it_in_its_entry_and_writes_nothing() {
    use crate::storage::device::sim::{Fill, media};
    use crate::storage::foreign_images::{Held, images};
    let (mut held, mut formatted) = (0, 0);
    for image in images(4096) {
        let store = {
            let _fill = Fill::RANDOM.hold();
            media(crate::storage::volume_fixture::MEDIA)
        };
        image.written(&mut store.borrow_mut());
        match image.held {
            Held::Formats => {
                let (end, outcome, writes, status) = cold_started(4, &store);
                assert_eq!(
                    (end, outcome),
                    (Rising::Live, MetadataOutcome::Open),
                    "{}",
                    image.name
                );
                assert!(writes >= 2, "{}: both RESET roots", image.name);
                assert_eq!(status, None, "{}", image.name);
                formatted += 1;
            }
            Held::Pattern(..) | Held::Signature => {
                held_back(&store, &image.name);
                held += 1;
            }
        }
    }
    assert_eq!((held, formatted), (35, 12));
}

#[test]
fn a_cold_restart_formats_over_whole_sectors_of_seeded_words_that_zeros_follow_and_holds_a_boot_sector_and_a_raid_member()
 {
    use crate::storage::device::sim::{Fill, media};
    use crate::storage::foreign_images::{Held, dense_heads, images};
    use crate::storage::volume_fixture::{MEDIA, Unit};
    let seeded = || {
        let _fill = Fill::RANDOM.hold();
        media(MEDIA)
    };
    for unit in [4096_usize, 16_384] {
        let _unit = (unit != 4096).then(|| Unit::hold(unit as u32));
        let (mut held, mut formatted) = (Vec::new(), 0);
        for image in dense_heads(unit) {
            let name = format!("unit {unit}: {}", image.name);
            let store = seeded();
            image.written(&mut store.borrow_mut());
            match image.held {
                Held::Formats => {
                    let (end, outcome, writes, status) = cold_started(4, &store);
                    assert_eq!(
                        (end, outcome),
                        (Rising::Live, MetadataOutcome::Open),
                        "{name}"
                    );
                    assert!(writes >= 2, "{name}: both RESET roots");
                    assert_eq!(status, None, "{name}");
                    formatted += 1;
                }
                Held::Pattern(..) | Held::Signature => {
                    held_back(&store, &name);
                    held.push(image.name.clone());
                }
            }
        }
        assert_eq!(
            held,
            [
                "6 sectors of base64 text at slot A, then zeros",
                "7 sectors of base64 text at slot A, then zeros",
                "6 sectors of base64 text at slot B, then zeros",
                "7 sectors of base64 text at slot B, then zeros",
                "seeded boot code with four partitions, then zeros",
            ],
            "unit {unit}"
        );
        assert_eq!(formatted, 24, "unit {unit}");
    }

    let _unit = Unit::hold(16_384);
    let store = seeded();
    let raid = images(16_384)
        .into_iter()
        .find(|image| image.name.contains("RAID"));
    raid.expect("the RAID member")
        .moved(12_288)
        .written(&mut store.borrow_mut());
    held_back(&store, "a RAID member at the head of slot B");
}

fn landed(base: &Media, done: &Media, unit: usize, whole: [bool; 2]) -> Media {
    let media = copy_of(base);
    for slot in (0..2).filter(|&slot| whole[slot]) {
        let at = slot * unit;
        media.borrow_mut()[at..at + unit].copy_from_slice(&done.borrow()[at..at + unit]);
    }
    media
}

const LANDINGS: [[bool; 2]; 4] = [[false, false], [true, false], [false, true], [true, true]];

#[test]
fn a_shared_reach_first_format_cut_at_each_unit_landing_formats_or_opens_at_the_next_start_and_behind_a_second_cut()
 {
    use crate::storage::device::sim::{Fill, media};
    use crate::storage::volume_fixture::{MEDIA, Unit};
    let live = |attempts: u32, media: &Media, case: &str| {
        let (end, outcome, writes, status) = cold_started(attempts, media);
        assert_eq!(
            (end, outcome),
            (Rising::Live, MetadataOutcome::Open),
            "{case}"
        );
        assert_eq!(status, None, "{case}: no final status of a hold");
        writes
    };
    for unit in [4096_usize, 16_384] {
        let _unit = (unit != 4096).then(|| Unit::hold(unit as u32));
        assert_eq!(
            facts(BUFFER).block_write,
            crate::storage::device::BlockWrite::Atomic,
            "premise: the shared reach's area is atomic"
        );
        for (fill, head) in Fill::ALL
            .into_iter()
            .flat_map(|fill| [0, 512, 1024, 2048].map(|head| (fill, head)))
        {
            let _fill = fill.hold();
            let fresh = media(MEDIA);
            fresh.borrow_mut()[unit..][..head].fill(0);
            let first = copy_of(&fresh);
            let shape = format!("{unit} {fill:?}, {head} zero bytes at slot B");
            let writes = live(4, &first, &format!("{shape}: the first format"));
            assert!(writes >= 2, "{shape}: both RESET roots");
            for cut in LANDINGS {
                let case = format!("{shape}: slots whole {cut:?}");
                let state = landed(&fresh, &first, unit, cut);
                let second = copy_of(&state);
                live(5, &second, &case);
                for again in LANDINGS {
                    let twice = landed(&state, &second, unit, again);
                    live(6, &twice, &format!("{case}, then {again:?}"));
                }
            }
        }
    }
}

#[test]
fn a_shared_reach_first_format_torn_inside_slot_a_s_unit_is_held_back_with_no_write_and_fires_its_row()
 {
    use crate::storage::device::sim::{Fill, media};
    use crate::storage::volume_fixture::{MEDIA, Unit};
    let mut outcomes = Vec::new();
    for unit in [4096_usize, 16_384] {
        let _unit = (unit != 4096).then(|| Unit::hold(unit as u32));
        for fill in Fill::ALL {
            let _fill = fill.hold();
            let head = match fill {
                Fill::Zero => None,
                Fill::Seeded { zeroed, .. } => Some(zeroed),
            };
            let fresh = media(MEDIA);
            let first = copy_of(&fresh);
            let (end, ..) = cold_started(4, &first);
            assert_eq!(end, Rising::Live, "{unit} {fill:?}: the first format");
            let (mut held, mut formatted) = (0, 0);
            for block in 0..unit / 4096 {
                for sectors in 1..8 {
                    let case = format!("{unit} {fill:?}: block {block}, {sectors} sectors");
                    let torn = copy_of(&fresh);
                    let end = block * 4096 + sectors * 512;
                    torn.borrow_mut()[..end].copy_from_slice(&first.borrow()[..end]);
                    let kept = fresh.borrow()[end..(block + 1) * 4096]
                        .iter()
                        .any(|&byte| byte != 0);
                    if block == 0 && kept {
                        held_back(&torn, &case);
                        held += 1;
                    } else {
                        let (end, outcome, writes, _) = cold_started(5, &torn);
                        assert_eq!(
                            (end, outcome),
                            (Rising::Live, MetadataOutcome::Open),
                            "{case}"
                        );
                        assert!(writes >= 2, "{case}");
                        formatted += 1;
                    }
                }
            }
            outcomes.push((unit, head, held, formatted));
        }
    }
    assert_eq!(
        outcomes,
        [
            (4096, None, 0, 7),
            (4096, Some(0), 7, 0),
            (4096, Some(4096), 0, 7),
            (4096, Some(16_384), 0, 7),
            (4096, Some(512), 7, 0),
            (4096, Some(1024), 7, 0),
            (4096, Some(2048), 7, 0),
            (16_384, None, 0, 28),
            (16_384, Some(0), 7, 21),
            (16_384, Some(4096), 0, 28),
            (16_384, Some(16_384), 0, 28),
            (16_384, Some(512), 7, 21),
            (16_384, Some(1024), 7, 21),
            (16_384, Some(2048), 7, 21),
        ],
        "the unit, the fill's count of leading zero bytes (`None` for zeros throughout), and the tears that \
         are held back and that format again: a tear is held back where it leaves the slot's first sector, \
         which the RESET root's header fills, in the first 4,096-byte block beside a sector of seeded bytes. \
         A later sector of the RESET root is all zeros and is left out of both counts"
    );
}
