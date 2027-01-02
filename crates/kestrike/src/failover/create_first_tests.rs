use std::num::{NonZeroU16, NonZeroU32};

use crate::failover::attachments::InstanceId;
use crate::failover::poll_tests::volume as volume_of;
use crate::failover::reconcile::{ReconcileError, Reconciler};
use crate::failover::records::{
    CodecError, CoveragePage, ERA, Layout, LayoutRefusal, MIN_ERA, Namespace, Reach, Record,
    ShardRecord, SmallPages, VolumeRecord, VolumeState,
};
use crate::failover::sim::{host, instance_of_host, layout};
use crate::net::ownership::{Shard, ShardGeneration};
use crate::storage::page_coverage::page_len;
use crate::storage::store::sim::{Arm, AsProvisioner, MemLog, Recorder, Request, Shared};
use crate::storage::store::{Client, Item, Key, Store, StoreError, Version, Write};
use crate::storage::store_tests::{client, record, shard};

const REACHES: [Reach; 3] = [Reach::Shared, Reach::Instance, Reach::Attached];

fn creation(reach: Reach) -> ShardRecord {
    let generation = match reach {
        Reach::Shared => record().generation,
        Reach::Instance | Reach::Attached => ShardGeneration::new(1).unwrap(),
    };
    ShardRecord {
        generation,
        spare: None,
        reach,
        ..record()
    }
}

fn paged(reach: Reach, pages: u16, entries: usize) -> ShardRecord {
    ShardRecord {
        pages: NonZeroU16::new(pages).unwrap(),
        page_cap: NonZeroU32::new(u32::try_from(page_len(entries)).unwrap()).unwrap(),
        ..creation(reach)
    }
}

fn provisioner<S: Store>(store: S) -> Reconciler<AsProvisioner<S>, MemLog> {
    let client = Client::open(AsProvisioner(store), MemLog::default()).unwrap();
    Reconciler::new(client)
}

fn owner_s(record: &ShardRecord) -> Option<InstanceId> {
    (record.reach != Reach::Shared).then(|| instance_of_host(record.owner))
}

fn act(store: &Shared, record: ShardRecord) -> Result<ShardRecord, ReconcileError> {
    let named = owner_s(&record);
    let created = provisioner(store.clone()).create_first(record, layout(), ERA, named);
    created.map(|read| *read.value())
}

fn held(store: &Shared) -> Vec<(Key, Item)> {
    let sim = store.0.borrow();
    let item = |key: &Key| (*key, sim.current(key).cloned().unwrap());
    sim.keys().map(item).collect()
}

type Create = fn(
    Client<AsProvisioner<Recorder>, MemLog>,
    ShardRecord,
    Option<InstanceId>,
) -> Result<ShardRecord, ReconcileError>;

fn creates_in_the_act_s_order(create: Create) {
    let own = Some(instance_of_host(record().owner));
    for (reach, named) in [
        (Reach::Shared, None),
        (Reach::Shared, own),
        (Reach::Instance, own),
        (Reach::Attached, own),
    ] {
        let store = Shared::new();
        let trace = Recorder::new(&store);
        let record = creation(reach);
        let client = Client::open(AsProvisioner(trace.clone()), MemLog::default()).unwrap();
        let created = create(client, record, named);
        let mut first = volume_of(VolumeState::Fresh, record.owner);
        first.events[0].instance = named;
        let (shard, volume) = (Key::Shard(record.shard), Key::Volume(record.active));
        let create = |key, bytes| Request::Write(key, Write::Create(bytes));
        let page = |page| {
            create(
                Key::Page(record.shard, page),
                CoveragePage::default().encode(),
            )
        };
        let requests = [
            Request::Read(shard),
            create(volume, first.encode()),
            Request::Read(shard),
            page(0),
            page(1),
            create(shard, record.encode()),
        ];
        assert_eq!(created, Ok(record), "{reach:?} {named:?}");
        assert_eq!(
            trace.take(),
            requests,
            "{reach:?} {named:?}: the requests in the act's order"
        );
    }
}

#[test]
fn the_act_creates_the_volume_s_record_then_the_pages_then_the_shard_record_for_each_reach() {
    creates_in_the_act_s_order(|client, record, named| {
        let created = Reconciler::new(client).create_first(record, layout(), ERA, named);
        created.map(|read| *read.value())
    });
}

#[test]
#[should_panic(expected = "the requests in the act's order")]
fn negative_control_a_seed_that_creates_the_shard_record_ahead_of_the_volume_s_record() {
    creates_in_the_act_s_order(|mut client, record, named| {
        let mut volume = volume_of(VolumeState::Fresh, record.owner);
        volume.events[0].instance = named;
        let made = client.create_shard(record)?;
        client.create(Key::Volume(record.active), volume)?;
        Ok(*made.value())
    });
}

#[test]
fn a_stored_shard_record_of_another_creation_is_refused_conflict_behind_its_one_read() {
    let store = Shared::new();
    let record = creation(Reach::Shared);
    let another = ShardRecord {
        owner: host(15),
        ..record
    };
    let made = act(&store, record);
    let (trace, stood) = (Recorder::new(&store), held(&store));
    let refused = provisioner(trace.clone()).create_first(another, layout(), ERA, None);
    assert_eq!(made, Ok(record));
    assert_eq!(refused.map(drop), Err(ReconcileError::Conflict));
    let read = vec![Request::Read(Key::Shard(record.shard))];
    assert_eq!((trace.take(), held(&store)), (read, stood));
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Ending {
    Cut,
    Kept,
    Dropped,
}

const WRITES: [usize; 4] = [1, 3, 4, 5];

#[test]
fn a_cut_or_a_lost_reply_at_each_write_ends_as_a_rerun_and_another_shard_s_act_find_it() {
    let other = Shard::new(shard().get() + 1).unwrap();
    for reach in REACHES {
        for (written, at) in WRITES.into_iter().enumerate() {
            for ending in [Ending::Cut, Ending::Kept, Ending::Dropped] {
                let (store, record) = (Shared::new(), creation(reach));
                let (passes, arm) = match ending {
                    Ending::Cut => (at + 1, Arm::Unavailable),
                    Ending::Kept => (at, Arm::Timeout { commit: true }),
                    Ending::Dropped => (at, Arm::Timeout { commit: false }),
                };
                (0..passes).for_each(|_| store.schedule(Arm::Pass));
                store.schedule(arm);
                let first = act(&store, record);
                store.0.borrow_mut().unschedule();
                let left = held(&store);
                let rerun = act(&store, record);
                let behind = held(&store);
                let theirs = ShardRecord {
                    shard: other,
                    ..record
                };
                let theirs = act(&store, theirs);

                let case = format!("{reach:?}: {ending:?} at request {at}");
                let stood = written + usize::from(ending != Ending::Dropped);
                let recorded = Err(ReconcileError::VolumeRecorded(record.active));
                assert_eq!(left.len(), stood, "{case}: the records the first call left");
                if ending != Ending::Cut {
                    let unknown = Err(ReconcileError::Store(StoreError::Unknown));
                    assert_eq!(first, unknown, "{case}");
                }
                match stood {
                    0 => assert_eq!((rerun, behind.len()), (Ok(record), 4), "{case}"),
                    4 => assert_eq!((rerun, &behind), (Ok(record), &left), "{case}"),
                    _ => assert_eq!((rerun, &behind), (recorded, &left), "{case}"),
                }
                assert_eq!((theirs, held(&store)), (recorded, behind), "{case}");
            }
        }
    }
}

#[test]
fn each_record_the_store_would_refuse_is_refused_before_any_request() {
    let clean = creation(Reach::Shared);
    let unclean = ShardRecord {
        attempts: 1,
        ..clean
    };
    let floor = Layout {
        units: 18,
        ..layout()
    };
    let elsewhere = ShardRecord {
        namespace: Namespace::new([0x22; 16]).unwrap(),
        ..clean
    };
    let few = ReconcileError::Layout(LayoutRefusal::TooFewDeltaBlocks {
        units: 18,
        least: 24,
    });
    let format = StoreError::Codec(CodecError::Version);
    let single = ShardRecord {
        generation: record().generation,
        ..creation(Reach::Instance)
    };
    let ceiling = 7 * (1 << 19) - 1;
    let over = |entries| StoreError::Codec(CodecError::Coverage { entries, ceiling });
    let past = |cap| {
        StoreError::Codec(CodecError::PageCap {
            cap,
            limit: 409_600,
        })
    };
    let rows = [
        (
            "the ceiling's five pages, each above the store's limit",
            paged(Reach::Shared, 5, 734_003),
            layout(),
            past(35_232_163).into(),
        ),
        (
            "a page cap one byte above the store's limit",
            ShardRecord {
                page_cap: NonZeroU32::new(409_601).unwrap(),
                ..clean
            },
            layout(),
            past(409_601).into(),
        ),
        (
            "one page more than the ceiling's five",
            paged(Reach::Shared, 6, 734_003),
            layout(),
            over(4_404_018).into(),
        ),
        (
            "a page cap one entry above the ceiling's",
            paged(Reach::Shared, 5, 734_004),
            layout(),
            over(3_670_020).into(),
        ),
        (
            "the entries that fill the ceiling's table one at a time",
            paged(Reach::Shared, 2_048, 1_792),
            layout(),
            over(3_670_016).into(),
        ),
        (
            "an unclean record",
            unclean,
            layout(),
            ReconcileError::Unclean,
        ),
        ("a layout below the created floor", clean, floor, few),
        ("a format no create writes", single, layout(), format.into()),
        (
            "another namespace",
            elsewhere,
            layout(),
            StoreError::Namespace.into(),
        ),
        (
            "a withdrawn client",
            clean,
            layout(),
            StoreError::Withdrawn.into(),
        ),
    ];
    let store = Shared::new();
    let client = Client::open(AsProvisioner(store.clone()), MemLog::default()).unwrap();
    let mut provisioner = Reconciler::new(client);
    for (what, record, layout, refusal) in rows {
        let named = owner_s(&record);
        let refused = provisioner.create_first(record, layout, ERA, named);
        assert_eq!(refused.map(drop), Err(refusal), "{what}");
        assert_eq!(store.0.borrow().asked(), 0, "{what}: no request");
    }
}

#[test]
fn an_era_below_the_least_is_refused_conflict_before_any_request() {
    let store = Shared::new();
    let record = creation(Reach::Shared);
    let refused = provisioner(store.clone()).create_first(record, layout(), MIN_ERA - 1, None);
    assert_eq!(refused.map(drop), Err(ReconcileError::Conflict));
    assert_eq!(store.0.borrow().asked(), 0);
}

#[test]
fn a_single_reach_creation_that_names_no_instance_is_refused_conflict_before_any_request() {
    for reach in [Reach::Instance, Reach::Attached] {
        let store = Shared::new();
        let (record, mut provisioner) = (creation(reach), provisioner(store.clone()));
        let act = provisioner.create_first(record, layout(), ERA, None);
        let at = (record.owner, ERA);
        let first =
            provisioner.provision_first(record.shard, record.active, layout(), at, reach, None);
        let conflict = Err(ReconcileError::Conflict);
        assert_eq!(
            (act.map(drop), first.map(drop)),
            (conflict, conflict),
            "{reach:?}"
        );
        assert_eq!(store.0.borrow().asked(), 0, "{reach:?}");
    }
}

#[test]
fn a_page_under_20467_bytes_is_refused_ahead_of_any_request_where_the_shard_has_two_pages_or_more()
{
    let sized = |pages, cap| ShardRecord {
        pages: NonZeroU16::new(pages).unwrap(),
        page_cap: NonZeroU32::new(cap).unwrap(),
        ..creation(Reach::Shared)
    };
    for (pages, cap, entries) in [(2, 3_091, 64), (2, 20_466, 425), (2_400, 20_466, 425)] {
        let small = SmallPages {
            pages: NonZeroU16::new(pages).unwrap(),
            entries,
            least: 426,
        };
        let words = format!(
            "{pages} coverage pages of {entries} entries each, under the least of 426: raise the page size, or give the same room to fewer pages"
        );
        assert_eq!(small.to_string(), words);
        let refusal = StoreError::Codec(CodecError::SmallPages(small));
        let store = Shared::new();
        let first = act(&store, sized(pages, cap));
        assert_eq!(first, Err(refusal.into()), "{pages} pages of {cap} bytes");
        let shard = provisioner(store.clone()).create_shard_witnessed(sized(pages, cap));
        assert_eq!(shard.map(drop), Err(refusal.into()));
        assert_eq!(store.0.borrow().asked(), 0, "{pages} pages of {cap} bytes");
    }
    for (pages, cap) in [(1, 211), (2, 20_467), (2_400, 20_467)] {
        let record = sized(pages, cap);
        assert_eq!(act(&Shared::new(), record), Ok(record), "{pages} of {cap}");
    }
}

/// An empty page encodes to 19 bytes: a magic of 4, a version of 2, a fence of 8, a flag of 1 and a count of 4.
#[test]
fn a_shard_of_one_page_that_holds_no_empty_page_is_refused_ahead_of_any_request() {
    let sized = |cap| ShardRecord {
        page_cap: NonZeroU32::new(cap).unwrap(),
        ..paged(Reach::Shared, 1, 0)
    };
    let refusal = Err(StoreError::Codec(CodecError::Field).into());
    for (cap, expected) in [(1, refusal), (18, refusal), (19, Ok(sized(19)))] {
        let stores = [Shared::new(), Shared::new()];
        let first = act(&stores[0], sized(cap));
        let shard = provisioner(stores[1].clone()).create_shard_witnessed(sized(cap));
        let shard = shard.map(|read| *read.value());
        assert_eq!(
            (first, shard),
            (expected, expected),
            "one page of {cap} bytes"
        );
        let asked = stores.map(|store| store.0.borrow().asked() > 0);
        assert_eq!(asked, [expected.is_ok(); 2], "one page of {cap} bytes");
    }
}

#[test]
fn the_act_creates_a_record_whose_pages_hold_the_entries_of_the_ceiling() {
    let short = NonZeroU32::new(u32::try_from(page_len(734_004) - 1).unwrap());
    for reach in REACHES {
        let full = paged(reach, 5, 734_003);
        let a_byte_short_of_an_entry_more = ShardRecord {
            page_cap: short.unwrap(),
            ..full
        };
        for record in [full, a_byte_short_of_an_entry_more] {
            let store = Shared::new();
            let cap = record.page_cap;
            store.0.borrow_mut().limit = usize::try_from(cap.get()).unwrap();
            assert_eq!(act(&store, record), Ok(record), "{reach:?} {cap}");
            assert_eq!(held(&store).len(), 7, "{reach:?} {cap}");
        }
    }
}

#[test]
fn a_single_reach_record_past_the_ceiling_is_refused_under_the_admission_of_its_format() {
    for reach in [Reach::Instance, Reach::Attached] {
        let store = Shared::new();
        let entries = 3_670_016;
        let ceiling = entries - 1;
        let refusal = StoreError::Codec(CodecError::Coverage { entries, ceiling });
        let refused = act(&store, paged(reach, 2_048, 1_792));
        assert_eq!(refused, Err(refusal.into()), "{reach:?}");
        assert_eq!(store.0.borrow().asked(), 0, "{reach:?}");
    }
}

fn one_page(cap: u32) -> ShardRecord {
    ShardRecord {
        page_cap: NonZeroU32::new(cap).unwrap(),
        ..paged(Reach::Shared, 1, 0)
    }
}

fn under_the_floor(cap: u64) -> ReconcileError {
    StoreError::Codec(CodecError::PageFloor { cap, least: 3_091 }).into()
}

/// A reconciler whose client meets `store` with no principal between them, so a recorder there holds each request
/// that leaves the client. The principal's filter refuses a read of a volume record above the store, which a
/// recorder under the filter never holds.
fn unfiltered<S: Store>(store: S) -> Reconciler<S, MemLog> {
    Reconciler::new(Client::open(store, MemLog::default()).unwrap())
}

fn stored(store: &Shared, key: Key) -> Option<Item> {
    store.0.borrow().current(&key).cloned()
}

/// An empty page encodes to 19 bytes, and an entry to 48, so a page of 64 entries encodes to 19 + 48 x 64 = 3,091.
/// The entry of a new shard refuses one page under them over the record alone: the recorder at the client's edge
/// holds no request, the store holds no record, and the same client then creates the least page, which a withdrawn
/// client would refuse. The act's check of a record of another namespace withdraws the client
/// (`each_record_the_store_would_refuse_is_refused_before_any_request`), and the entry's refusal comes ahead of it.
/// Two pages keep the least of two pages.
#[test]
fn the_entry_of_a_new_shard_refuses_one_page_under_3091_bytes_ahead_of_any_request_and_any_latch() {
    let field: ReconcileError = StoreError::Codec(CodecError::Field).into();
    let elsewhere = ShardRecord {
        namespace: Namespace::new([0x22; 16]).unwrap(),
        ..one_page(211)
    };
    let two = NonZeroU16::new(2).unwrap();
    let small = SmallPages {
        pages: two,
        entries: 64,
        least: 426,
    };
    let rows = [
        (one_page(1), field),
        (one_page(18), field),
        (one_page(19), under_the_floor(19)),
        (one_page(211), under_the_floor(211)),
        (one_page(3_090), under_the_floor(3_090)),
        (elsewhere, under_the_floor(211)),
        (
            ShardRecord {
                pages: two,
                ..one_page(3_091)
            },
            StoreError::Codec(CodecError::SmallPages(small)).into(),
        ),
    ];
    for (asked, refusal) in rows {
        let store = Shared::new();
        let trace = Recorder::new(&store);
        let mut entry = unfiltered(trace.clone());
        let what = format!("{} of {} bytes", asked.pages, asked.page_cap);
        let refused = entry.create_new(asked, layout(), ERA, None);
        assert_eq!(
            (refused.map(drop), trace.take(), held(&store)),
            (Err(refusal), vec![], vec![]),
            "{what}"
        );
        let least = entry.create_new(one_page(3_091), layout(), ERA, None);
        assert_eq!(
            least.map(|read| *read.value()),
            Ok(one_page(3_091)),
            "the same client behind {what}"
        );
    }
}

/// The least page through the entry of a new shard, at the client's edge and under the provisioning principal.
/// Each store takes the act's requests in the act's order and then holds the volume's record, the one empty page
/// and the shard's record, each at its first version, and nothing else.
#[test]
fn the_entry_of_a_new_shard_creates_one_page_of_3091_bytes_by_the_act_s_writes_in_their_order() {
    let record = one_page(3_091);
    let first = volume_of(VolumeState::Fresh, record.owner);
    let (shard, volume) = (Key::Shard(record.shard), Key::Volume(record.active));
    let page = Key::Page(record.shard, 0);
    let create = |key, bytes| Request::Write(key, Write::Create(bytes));
    let requests = vec![
        Request::Read(shard),
        create(volume, first.encode()),
        Request::Read(shard),
        create(page, CoveragePage::default().encode()),
        create(shard, record.encode()),
    ];
    let stores = [Shared::new(), Shared::new()];
    let traces = [Recorder::new(&stores[0]), Recorder::new(&stores[1])];
    let edge = unfiltered(traces[0].clone()).create_new(record, layout(), ERA, None);
    let principal = provisioner(traces[1].clone()).create_new(record, layout(), ERA, None);
    let made = [edge, principal].map(|made| made.map(|read| (read.version(), *read.value())));
    assert_eq!(made, [Ok((Version::FIRST, record)); 2]);
    for (store, trace) in stores.iter().zip(traces) {
        let at_first = |value| {
            Some(Item {
                version: Version::FIRST,
                value,
            })
        };
        assert_eq!(trace.take(), requests);
        assert_eq!(stored(store, volume), at_first(first.encode()));
        assert_eq!(
            stored(store, page),
            at_first(CoveragePage::default().encode())
        );
        assert_eq!(stored(store, shard), at_first(record.encode()));
        assert_eq!(held(store).len(), 3);
    }
}

/// The act serves every rerun, so it takes one page of 211 bytes, under the least that the entry of a new shard
/// asks, in each history that a creation of that size leaves. Behind a create of the volume's record that was
/// dropped the store is empty and the rerun runs whole. Behind one that committed with its reply lost the volume's
/// record stands alone and the rerun returns `VolumeRecorded` with no write. Over a finished creation whose shard
/// record an owner's bump moved since, the rerun returns the stored record at its version behind its one read.
/// Another shard's act over that volume returns `VolumeRecorded` behind its read and its refused create. The
/// recorder of the last two stands at the client's edge, and each trace is taken behind its call.
#[test]
fn a_rerun_of_a_creation_of_one_page_of_211_bytes_ends_as_the_act_ends_a_rerun_of_any_page() {
    let record = one_page(211);
    let (shard, volume) = (Key::Shard(record.shard), Key::Volume(record.active));
    let recorded = ReconcileError::VolumeRecorded(record.active);
    let unknown = Err(ReconcileError::Store(StoreError::Unknown));
    let cut_at_the_volume_s_create = |commit| {
        let store = Shared::new();
        store.schedule(Arm::Pass);
        store.schedule(Arm::Timeout { commit });
        let first = act(&store, record);
        store.0.borrow_mut().unschedule();
        assert_eq!(first, unknown, "commit {commit}");
        store
    };

    let empty = cut_at_the_volume_s_create(false);
    assert_eq!(held(&empty), vec![]);
    assert_eq!(act(&empty, record), Ok(record));
    assert_eq!(held(&empty).len(), 3);
    assert_eq!(
        stored(&empty, shard).map(|item| item.value),
        Some(record.encode())
    );

    let alone = cut_at_the_volume_s_create(true);
    let left = held(&alone);
    assert_eq!(
        left.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
        [volume]
    );
    assert_eq!(act(&alone, record), Err(recorded));
    assert_eq!(held(&alone), left);

    let finished = Shared::new();
    assert_eq!(act(&finished, record), Ok(record));
    let mut owner = client(&finished);
    let read = owner.read::<ShardRecord>(shard).unwrap();
    assert_eq!(owner.bump(&read).map(drop), Ok(()));
    let bumped = ShardRecord {
        attempts: 1,
        ..record
    };
    let stood = held(&finished);
    let moved = stored(&finished, shard).unwrap();
    assert_eq!(moved.value, bumped.encode());
    assert_ne!(moved.version, Version::FIRST);
    let trace = Recorder::new(&finished);
    let rerun = unfiltered(trace.clone()).create_first(record, layout(), ERA, None);
    assert_eq!(
        rerun.map(|read| (read.version(), *read.value())),
        Ok((moved.version, bumped))
    );
    assert_eq!(
        (trace.take(), held(&finished)),
        (vec![Request::Read(shard)], stood.clone())
    );

    let theirs = ShardRecord {
        shard: Shard::new(record.shard.get() + 1).unwrap(),
        ..record
    };
    let first = VolumeRecord {
        shard: Some(theirs.shard),
        ..volume_of(VolumeState::Fresh, record.owner)
    };
    let asked = vec![
        Request::Read(Key::Shard(theirs.shard)),
        Request::Write(volume, Write::Create(first.encode())),
    ];
    let refused = unfiltered(trace.clone()).create_first(theirs, layout(), ERA, None);
    assert_eq!(refused.map(drop), Err(recorded));
    assert_eq!((trace.take(), held(&finished)), (asked, stood));
}
