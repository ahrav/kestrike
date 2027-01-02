//! Store-client tests over the simulated store: no adoption from an unknown outcome, the watermark against every
//! kill arm, one winner per flip, the flip's checkpoint clear, the volume-record cross-check, the client's guards
//! and the production class's classification.

use core::num::{NonZeroU16, NonZeroU32};
use std::path::PathBuf;

use super::store::dynamo::{Dynamo, Exchange, Fault, classify};
use super::store::sim::{Arm, Journal, MemLog, Point, Shared, hooked};
use super::store::{
    AT_ONCE, Bumped, Client, Item, Key, Outcome, ReadFailure, Refusal, Regression, Store,
    StoreError, Tallied, Unavailable, Version, Watermark, WatermarkLog, Write,
};
use super::store::{Enrolled, Read, Resends};
use crate::failover::flip::{VolumeMismatch, volume_state};
use crate::failover::records::{
    ATTEMPTS_MAX, Ancestry, CodecError, CoveragePage, CreationSource, Host, Layout, Lineage,
    NamedCheckpoint, PageFormat, Record, ShardRecord, SuccessorRule, Suffix, VolumeId,
    VolumeRecord, VolumeState,
};
use crate::net::ownership::{Shard, ShardGeneration};

pub(crate) const OWNER: u64 = 11;
pub(crate) const SPARE: u64 = 12;

/// The unknown-outcome arms: a timeout and a failure, each in the arm that commits and the one that does not.
pub(crate) const UNKNOWN: [Arm; 4] = [
    Arm::Timeout { commit: true },
    Arm::Timeout { commit: false },
    Arm::Failure { commit: true },
    Arm::Failure { commit: false },
];

/// Whether an unknown-outcome arm commits its write.
pub(crate) fn committed(arm: Arm) -> bool {
    matches!(
        arm,
        Arm::Timeout { commit: true } | Arm::Failure { commit: true }
    )
}

pub(crate) fn shard() -> Shard {
    Shard::new(7).unwrap()
}

thread_local! {
    pub(crate) static PAGES: std::cell::Cell<u16> = const { std::cell::Cell::new(2) };
    pub(crate) static PAGE_CAP: std::cell::Cell<u32> = const { std::cell::Cell::new(20_467) };
}

pub(crate) fn record() -> ShardRecord {
    ShardRecord {
        shard: shard(),
        generation: ShardGeneration::new(3).unwrap(),
        active: VolumeId::new("vol-0a").unwrap(),
        owner: Host::new(OWNER).unwrap(),
        attempts: 0,
        spare: Some((VolumeId::new("vol-0b").unwrap(), Host::new(SPARE).unwrap())),
        checkpoint: None,
        cut: 0,
        pages: NonZeroU16::new(PAGES.with(std::cell::Cell::get)).unwrap(),
        page_cap: NonZeroU32::new(PAGE_CAP.with(std::cell::Cell::get)).unwrap(),

        namespace: crate::storage::store::sim::NAMESPACE,

        ancestry: Default::default(),
        standby: None,
        reach: crate::failover::records::Reach::Shared,
        label: None,
        binding: None,
    }
}

/// A client over `store` with its own durable log.
pub(crate) fn client(store: &Shared) -> Client<Shared, MemLog> {
    Client::open(store.clone(), MemLog::default()).unwrap()
}

/// The store checks `read.version()` and treats `next.encode()` as opaque bytes.
pub(crate) fn overwrite(store: &Shared, read: &Read<ShardRecord>, next: &ShardRecord) {
    let write = Write::Exact {
        expect: read.version(),
        value: next.encode(),
    };
    let outcome = store.clone().write(&Key::Shard(next.shard), &write);
    assert!(matches!(outcome, Outcome::Committed(_)));
}

/// The single-reach form of `record`: `Reach::Instance`, with no spare and no standby.
pub(crate) fn instance_reach(record: ShardRecord) -> ShardRecord {
    ShardRecord {
        reach: crate::failover::records::Reach::Instance,
        spare: None,
        standby: None,
        ..record
    }
}

/// The helper writes `record` directly to an empty store. The client's create refuses a `Reach::Instance` or
/// `Reach::Attached` record at generation 2 or above.
pub(crate) fn planted(record: &ShardRecord) -> Shared {
    let mut store = Shared::new();
    let created = store.write(&Key::Shard(record.shard), &Write::Create(record.encode()));
    assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    store
}

/// A store holding [`record`] and its pages.
pub(crate) fn seeded() -> Shared {
    let store = Shared::new();
    client(&store).create_shard(record()).unwrap();
    store
}

pub(crate) fn seed_shard(store: &Shared, shard: ShardRecord) {
    if shard.names_own_session() && shard.creatable() {
        client(store).create_shard(shard).unwrap();
        return;
    }
    let mut raw = store.clone();
    for page in 0..shard.pages.get() {
        let empty = Write::Create(CoveragePage::default().encode());
        let created = raw.write(&Key::Page(shard.shard, page), &empty);
        assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    }
    let created = raw.write(&Key::Shard(shard.shard), &Write::Create(shard.encode()));
    assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
}

pub(crate) fn ending_at(record: ShardRecord, end: u64) -> ShardRecord {
    let session = crate::net::ownership::session_of(record.generation.get() as u32, 2);
    let named = NamedCheckpoint {
        slot: 0,
        session,
        capture: 1,
        units: 1,
    };
    let cut = match record.attempts {
        0 => end,
        _ => end.saturating_sub(16),
    };
    let suffix = Suffix {
        session,
        start: cut,
        certified: cut,
        end,
    };
    let chain = &[suffix][..usize::from(record.attempts != 0)];
    ShardRecord {
        checkpoint: Some(named),
        cut,
        ancestry: Ancestry::new(chain).unwrap(),
        ..record
    }
}

pub(crate) fn plant_chain(store: &Shared, record: &ShardRecord) {
    let bytes = record.encode();
    assert_eq!(
        ShardRecord::decode(&bytes),
        Ok(*record),
        "premise: the planted bytes decode"
    );
    let key = Key::Shard(record.shard);
    let mut raw = store.clone();
    let held = raw.read(&key).expect("premise: the store answers");
    let expect = held.expect("premise: a stored shard record").version;
    let planted = raw.write(
        &key,
        &Write::Exact {
            expect,
            value: bytes,
        },
    );
    assert!(matches!(planted, Outcome::Committed(_)), "{planted:?}");
}

pub(crate) const NARROW_LIMIT: u64 = 0xFFFF_FFFE;

/// While it lives, `ShardRecord::storable` and `ShardRecord::within_limit` of this thread judge a record as a build
/// does whose journal ends at [`NARROW_LIMIT`] and whose shard writes end at format 4.
pub(crate) struct NarrowWriter(());

pub(crate) fn narrow_writer() -> NarrowWriter {
    crate::failover::records::NARROW_WRITER.with(|plant| plant.set(true));
    NarrowWriter(())
}

impl Drop for NarrowWriter {
    fn drop(&mut self) {
        crate::failover::records::NARROW_WRITER.with(|plant| plant.set(false));
    }
}

/// The fixtures' shard record at `session`'s shard and generation, so a store seeded with it holds the record of the shard that session's owner announces.
pub(crate) fn record_under(session: &crate::storage::Session) -> ShardRecord {
    ShardRecord {
        shard: session.shard(),
        generation: session.generation(),
        ..record()
    }
}

pub(crate) fn seeded_under(session: &crate::storage::Session) -> Shared {
    let store = Shared::new();
    client(&store).create_shard(record_under(session)).unwrap();
    store
}

fn naming_record(session: &crate::storage::Session) -> ShardRecord {
    let target = session.target();
    instance_reach(ShardRecord {
        shard: session.shard(),
        generation: target.generation,
        owner: target.owner,
        attempts: target.attempts,
        active: session.active(),
        ..record()
    })
}

pub(crate) fn naming_store(session: &crate::storage::Session) -> Shared {
    planted(&naming_record(session))
}

pub(crate) fn labeled_read(
    session: &crate::storage::Session,
    label: Option<crate::failover::records::Label>,
) -> Read<ShardRecord> {
    let store = planted(&ShardRecord {
        label,
        ..naming_record(session)
    });
    client(&store)
        .read(Key::Shard(session.shard()))
        .expect("the planted record reads")
}

pub(crate) fn format_fixture<P: crate::storage::Platform, D: crate::storage::Disk>(
    volume: &mut crate::storage::Volume<'_, '_, P, D>,
) -> Result<(), crate::storage::MetadataOutcome> {
    use crate::failover::records::{Label, LabelState};
    if volume.label() == crate::storage::Labeled::Shared {
        return volume.format_from(crate::storage::volume_fixture::fixture_format);
    }
    let id = crate::entropy::nonce_from(crate::storage::volume_fixture::fixture_format)
        .expect("the fixture's ID is nonzero");
    let label = Label {
        state: LabelState::Pending,
        id: crate::storage::FormatId(id),
    };
    let read = labeled_read(volume.tenure(), Some(label));
    volume.format_under(&read)
}

pub(crate) fn replay_fixture<P: crate::storage::Platform, D: crate::storage::Disk>(
    volume: &mut crate::storage::Volume<'_, '_, P, D>,
) -> Result<crate::storage::Readiness, crate::storage::ReadinessError> {
    use crate::failover::records::{Label, LabelState};
    let feed = volume.storage().feed_contract();
    if volume.label() == crate::storage::Labeled::Shared {
        return volume.begin_replay(feed, 0);
    }
    let label = volume.format_id().map(|id| Label {
        state: LabelState::Committed,
        id,
    });
    let read = labeled_read(volume.tenure(), label);
    volume.begin_replay_under(&read, feed, 0)
}

/// One attempt: read the shard record, refuse unless `host` owns it, and bump `E`.
pub(crate) fn attempt(
    client: &mut Client<Shared, MemLog>,
    host: u64,
) -> Result<Bumped, StoreError> {
    let read = client.read::<ShardRecord>(Key::Shard(shard()))?;
    if read.value().owner.get() != host {
        return Err(StoreError::Refused(Refusal::Condition));
    }
    client.bump(&read)
}

/// Whether two attempts adopted one `(g, n)`: the `NoEpochReuse` kill condition.
pub(crate) fn reuses(adopted: &[(ShardGeneration, u32)]) -> bool {
    (1..adopted.len()).any(|at| adopted[..at].contains(&adopted[at]))
}

/// Asserts that the [`Arm::Unavailable`] scheduled before a refusal is still pending, so the refusal issued no
/// request: a read through the store consumes it.
#[track_caller]
fn unused_arm(store: &Shared) {
    assert_eq!(
        store.clone().read(&Key::Shard(shard())),
        Err(Unavailable),
        "a request consumed the scheduled arm"
    );
}

/// Asserts that `client`'s next call refuses because a regression withdrew it.
#[track_caller]
pub(crate) fn withdrawn<S: Store, L: WatermarkLog>(client: &mut Client<S, L>) {
    assert_eq!(
        client.read::<ShardRecord>(Key::Shard(shard())).map(|_| ()),
        Err(StoreError::Withdrawn)
    );
}

/// Asserts that `client`'s read of `key` raises the regression alarm and withdraws it.
#[track_caller]
fn regresses<S: Store, L: WatermarkLog>(client: &mut Client<S, L>, key: Key) {
    let result = match key {
        Key::Page(..) => client.read::<CoveragePage>(key).map(|_| ()),
        _ => client.read::<ShardRecord>(key).map(|_| ()),
    };
    assert_eq!(result, Err(StoreError::Regression(Regression::Value(key))));
    withdrawn(client);
}

/// The `(g, owner, E)` of the shard record of `shard` that `store` holds now, read from the store directly, for a
/// caller that reserves at the record's current target.
pub(crate) fn target_now(store: &Shared, shard: Shard) -> crate::failover::retire::Target {
    let item = store
        .0
        .borrow()
        .current(&Key::Shard(shard))
        .cloned()
        .unwrap();
    crate::failover::retire::Target::of(&ShardRecord::decode(&item.value).unwrap())
}

/// The shard record `store` holds now, read without consuming a scheduled arm.
pub(crate) fn stored(store: &Shared) -> (Version, ShardRecord) {
    let item = store
        .0
        .borrow()
        .current(&Key::Shard(shard()))
        .cloned()
        .unwrap();
    (item.version, ShardRecord::decode(&item.value).unwrap())
}

pub(crate) fn plant_page(store: &Shared, key: Key, value: &CoveragePage) {
    let expect = (store.0.borrow().current(&key)).map(|item| item.version);
    let write = Write::Exact {
        expect: expect.expect("the store holds the page"),
        value: value.encode(),
    };
    let planted = store.clone().write(&key, &write);
    assert!(matches!(planted, Outcome::Committed(_)), "{planted:?}");
}

pub(crate) fn page(store: &Shared, page: u16) -> CoveragePage {
    let item = store
        .0
        .borrow()
        .current(&Key::Page(shard(), page))
        .cloned()
        .unwrap();
    CoveragePage::decode(&item.value).unwrap()
}

/// Root and the test's effective user alone can rename or remove an entry along the scratch base path. Mode
/// `0o700` reserves entry creation in the returned directory for its owner.
pub(crate) fn fresh_directory(name: &str) -> std::path::PathBuf {
    let base = crate::scratch::temp_base(crate::bind::fixture::euid());
    crate::scratch::own_dir(&base, name, 0o700)
}

/// The re-read control: after an unknown bump, re-read and take the attempt the record shows consumed, `E - 1`.
pub(crate) fn reread_and_proceed(
    client: &mut Client<Shared, MemLog>,
) -> Option<(ShardGeneration, u32)> {
    let read = client.read::<ShardRecord>(Key::Shard(shard())).ok()?;
    read.value()
        .attempts
        .checked_sub(1)
        .map(|n| (read.value().generation, n))
}

/// The step and the caller each make one conditional write over the version the caller read. At `AfterRead` the
/// step's write lands between the caller's read and its write, and at `BeforeWrite` before the caller's write is
/// forwarded: either way the caller's write is refused and the step's commits. At `AfterWrite` the step runs after
/// the caller's write replied, so the caller's commits and the step's is refused. A hook on another key never runs
/// its step, and the caller's write commits.
#[test]
fn each_hook_point_orders_the_hooked_write_differently() {
    use std::cell::Cell;
    use std::rc::Rc;
    let key = Key::Shard(shard());
    for (point, on, caller_wins) in [
        (Point::AfterRead, key, false),
        (Point::BeforeWrite, key, false),
        (Point::AfterWrite, key, true),
        (Point::AfterRead, Key::Page(shard(), 0), true),
        (Point::BeforeWrite, Key::Page(shard(), 0), true),
        (Point::AfterWrite, Key::Page(shard(), 0), true),
    ] {
        let named = on == key;
        let store = seeded();
        let read = |store: &mut dyn Store| store.read(&key).unwrap().expect("the record").version;
        let before = read(&mut store.clone());
        let write = |expect| Write::Exact {
            expect,
            value: b"written".to_vec(),
        };
        let step: Rc<Cell<Option<Outcome>>> = Rc::default();
        let (inner, stepped) = (store.clone(), Rc::clone(&step));
        let mut hook = hooked(&store, on, point, move || {
            stepped.set(Some(inner.clone().write(&key, &write(before))));
        });
        let seen = read(&mut hook);
        assert_eq!(
            seen, before,
            "{point:?}: the caller reads the seeded version"
        );
        assert_eq!(
            step.get().is_some(),
            named && point == Point::AfterRead,
            "{point:?}: only AfterRead runs at the read"
        );
        let caller = hook.write(&key, &write(seen));
        let committed = Outcome::Committed(before.next().expect("a next version"));
        let refused = |outcome: Outcome| matches!(outcome, Outcome::NotCommitted(_));
        assert_eq!(
            step.get().is_some(),
            named,
            "{point:?}: the step runs only on its key"
        );
        if caller_wins {
            assert_eq!(caller, committed, "{point:?}");
            assert!(
                !named || step.get().is_some_and(refused),
                "{point:?}: {:?}",
                step.get()
            );
        } else {
            assert!(refused(caller), "{point:?}: {caller:?}");
            assert_eq!(step.get(), Some(committed), "{point:?}");
        }
    }
}

/// A timeout or a failure, in the arm that commits and the one that does not, makes the bump return
/// [`StoreError::Unknown`], produces no witness and leaves the watermark where the read put it. A second attempt then
/// bumps by its own acknowledged write and is the only holder of its attempt; the re-read control, which takes the
/// attempt the re-read shows consumed, shares that attempt in both arms.
#[test]
fn unknown_outcome_adopts_nothing() {
    for arm in UNKNOWN {
        let store = seeded();
        let mut first = client(&store);
        let read = first.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let before = first.watermark().clone();
        store.schedule(arm);
        assert_eq!(first.bump(&read), Err(StoreError::Unknown), "{arm:?}");
        assert_eq!(first.watermark(), &before, "{arm:?}: nothing adopted");

        let second = attempt(&mut client(&store), OWNER).unwrap();
        assert_eq!(second.shard(), shard());
        let committed = matches!(
            arm,
            Arm::Timeout { commit: true } | Arm::Failure { commit: true }
        );
        assert_eq!(
            second.attempt(),
            u32::from(committed),
            "{arm:?}: the second attempt's own n"
        );
        let adopted = [(second.generation(), second.attempt())];
        let control = [adopted[0], reread_and_proceed(&mut first).unwrap()];
        assert!(
            reuses(&control),
            "{arm:?}: the re-read control shares attempt {control:?}"
        );
    }
}

/// Each kill arm puts a result below the watermark of a client that observed the later value, or makes an
/// exact-version write commit at a version other than the one after its read's: that client refuses with the
/// regression alarm and is withdrawn. A lost write, an absent record the watermark holds, a page fence lowered by a
/// double win, a reused version, a checkpoint older than the adopted one and another checkpoint with the adopted
/// one's `(session, capture)` each regress.
///
/// One case violates before any re-read and is reported by the reference check as a `NoEpochReuse`
/// kill-condition hit: a lost write that a second attempt overwrites.
#[test]
fn watermark_regression_refuses() {
    let key = Key::Shard(shard());

    let store = seeded();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(key).unwrap();
    store.schedule(Arm::LostWrite);
    owner.bump(&read).unwrap();
    regresses(&mut owner, key);

    // A flip commits, then a stale bump wins over its failed condition.
    let store = seeded();
    let mut reconciler = client(&store);
    let read = reconciler.read::<ShardRecord>(key).unwrap();
    let mut owner = client(&store);
    let stale = owner.read::<ShardRecord>(key).unwrap();
    reconciler.flip(&read).unwrap();
    store.schedule(Arm::DoubleWin);
    assert_eq!(
        owner.bump(&stale),
        Err(StoreError::Regression(Regression::Value(key)))
    );
    withdrawn(&mut owner);
    regresses(&mut reconciler, key);

    let store = seeded();
    let mut owner = client(&store);
    attempt(&mut owner, OWNER).unwrap();
    store.schedule(Arm::StaleCurrentRead);
    regresses(&mut owner, key);

    // A lost write that a flip overwrites at the same version: an equal version with a different value.
    let store = seeded();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(key).unwrap();
    let mut reconciler = client(&store);
    let before = reconciler.read::<ShardRecord>(key).unwrap();
    store.schedule(Arm::LostWrite);
    let bumped = owner.bump(&read).unwrap();
    reconciler.flip(&before).unwrap();
    let (version, flipped) = stored(&store);
    assert_eq!(version, read.version().next().unwrap());
    assert!(
        (flipped.generation, flipped.attempts) > (bumped.generation(), bumped.attempt()),
        "premise: the flipped record's (g, E) is not below the bump's"
    );
    regresses(&mut owner, key);

    // The same steps without the lost write: the bump commits and the flip, taken from a fresh read, commits at the
    // next version with a higher `(g, E)`. The owner's reads succeed, so the owner is not withdrawn.
    let store = seeded();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(key).unwrap();
    owner.bump(&read).unwrap();
    let mut reconciler = client(&store);
    let fresh = reconciler.read::<ShardRecord>(key).unwrap();
    reconciler.flip(&fresh).unwrap();
    assert_eq!(stored(&store).0, fresh.version().next().unwrap());
    for _ in 0..2 {
        assert!(
            owner.read::<ShardRecord>(key).is_ok(),
            "a higher version with a higher value is accepted"
        );
    }

    // Two bumps from one read, the second winning over its failed condition.
    let store = seeded();
    let (mut a, mut b) = (client(&store), client(&store));
    let (read_a, read_b) = (
        a.read::<ShardRecord>(key).unwrap(),
        b.read::<ShardRecord>(key).unwrap(),
    );
    a.bump(&read_a).unwrap();
    store.schedule(Arm::DoubleWin);
    assert_eq!(
        b.bump(&read_b),
        Err(StoreError::Regression(Regression::Value(key)))
    );
    withdrawn(&mut b);
    assert!(a.read::<ShardRecord>(key).is_ok());

    // A lost create: the record the watermark holds is absent.
    for key in [Key::Shard(shard()), Key::Page(shard(), 0)] {
        let store = Shared::new();
        let mut creator = client(&store);
        store.schedule(Arm::LostWrite);
        match key {
            Key::Page(..) => creator.create(key, CoveragePage::default()).map(|_| ()),
            _ => creator.create(key, record()).map(|_| ()),
        }
        .unwrap();
        assert!(
            store.0.borrow().current(&key).is_none(),
            "premise: the store holds no record of {key:?}"
        );
        regresses(&mut creator, key);
    }

    let page = Key::Page(shard(), 0);
    let store = seeded();
    let mut writer = client(&store);
    let read = writer.read::<CoveragePage>(page).unwrap();
    let fenced = CoveragePage {
        fence: 9,
        ..read.value().clone()
    };
    writer.replace(&read, fenced).unwrap();
    store.schedule(Arm::StaleCurrentRead);
    regresses(&mut writer, page);

    // A stale page writer's lower fence wins over its failed condition.
    let store = seeded();
    let (mut a, mut b) = (client(&store), client(&store));
    let (read_a, read_b) = (
        a.read::<CoveragePage>(page).unwrap(),
        b.read::<CoveragePage>(page).unwrap(),
    );
    let fence = |fence| CoveragePage {
        fence,
        ..CoveragePage::default()
    };
    let raised = a.replace(&read_a, fence(9)).unwrap();
    store.schedule(Arm::DoubleWin);
    assert_eq!(
        b.replace(&read_b, fence(5)).map(|_| ()),
        Err(StoreError::Regression(Regression::Value(page)))
    );
    withdrawn(&mut b);
    let item = store.0.borrow().current(&page).cloned().unwrap();
    assert!(
        item.version > raised.version(),
        "premise: the lower fence is stored at a higher version"
    );
    regresses(&mut a, page);

    // A lost checkpoint publish, then a replace from the retained read: the commit lands at the version the
    // watermark already holds, a reused version.
    let store = seeded();
    let mut owner = client(&store);
    let retained = owner.read::<ShardRecord>(key).unwrap();
    let publish = |session, capture| ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            slot: 0,
            session,
            capture,
            units: 1,
        }),
        ..*retained.value()
    };
    store.schedule(Arm::LostWrite);
    owner.replace(&retained, publish((3 << 32) | 5, 1)).unwrap();
    assert_eq!(
        owner
            .replace(&retained, publish((3 << 32) | 4, 9))
            .map(|_| ()),
        Err(StoreError::Regression(Regression::Value(key)))
    );
    withdrawn(&mut owner);

    // A lost bump, then a second bump from the same retained read at the reused version.
    let store = seeded();
    let mut owner = client(&store);
    let retained = owner.read::<ShardRecord>(key).unwrap();
    store.schedule(Arm::LostWrite);
    owner.bump(&retained).unwrap();
    assert_eq!(
        owner.bump(&retained),
        Err(StoreError::Regression(Regression::Value(key)))
    );
    withdrawn(&mut owner);

    // A stale writer names, beside the checkpoint the first client adopted, no checkpoint, an earlier capture of
    // its session, or the same capture with another slot or unit count.
    let named = |capture| NamedCheckpoint {
        slot: 0,
        session: (3 << 32) | 5,
        capture,
        units: 1,
    };
    for stale in [
        None,
        Some(named(1)),
        Some(NamedCheckpoint {
            slot: 1,
            ..named(2)
        }),
        Some(NamedCheckpoint {
            units: 2,
            ..named(2)
        }),
    ] {
        let store = seeded();
        let (mut a, mut b) = (client(&store), client(&store));
        let (read_a, read_b) = (
            a.read::<ShardRecord>(key).unwrap(),
            b.read::<ShardRecord>(key).unwrap(),
        );
        let published = ShardRecord {
            checkpoint: Some(named(2)),
            ..*read_a.value()
        };
        a.replace(&read_a, published).unwrap();
        store.schedule(Arm::DoubleWin);
        let written = ShardRecord {
            checkpoint: stale,
            ..*read_b.value()
        };
        assert_eq!(
            b.replace(&read_b, written).map(|_| ()),
            Err(StoreError::Regression(Regression::Value(key))),
            "{stale:?}"
        );
        withdrawn(&mut b);
        assert_eq!(
            stored(&store).1.checkpoint,
            stale,
            "premise: the stale record is stored"
        );
        assert_eq!(
            a.read::<ShardRecord>(key).map(|_| ()),
            Err(StoreError::Regression(Regression::Checkpoint(shard()))),
            "{stale:?}"
        );
        withdrawn(&mut a);
    }

    let store = seeded();
    let mut first = client(&store);
    let read = first.read::<ShardRecord>(key).unwrap();
    store.schedule(Arm::LostWrite);
    let lost = first.bump(&read).unwrap();
    let second = attempt(&mut client(&store), OWNER).unwrap();
    let adopted = [
        (lost.generation(), lost.attempt()),
        (second.generation(), second.attempt()),
    ];
    assert!(
        first.read::<ShardRecord>(key).is_ok(),
        "no result falls below the first attempt's watermark"
    );
    assert!(
        reuses(&adopted),
        "the reference check reports the kill-condition hit"
    );
}

/// A store holding, under `key`, bytes no record codec decodes at the first version and `value` at the second, as
/// a record first written in a format this build does not read and then rewritten leaves it.
fn undecodable_then(key: Key, value: Vec<u8>) -> Shared {
    let store = Shared::new();
    let garbage = Write::Create(vec![0xFF; 8]);
    let rewrite = Write::Exact {
        expect: Version::FIRST,
        value,
    };
    for write in [garbage, rewrite] {
        assert!(matches!(
            store.0.borrow_mut().write(&key, &write),
            Outcome::Committed(_)
        ));
    }
    store
}

/// A stale current read that returns a version below the watermark's regresses when the older bytes do not
/// decode: the version alone shows the result is older than one the client observed.
#[test]
fn a_stale_read_below_the_held_version_regresses_when_its_bytes_do_not_decode() {
    let key = Key::Shard(shard());
    let store = undecodable_then(key, record().encode());
    let mut host = client(&store);
    let read = host.read::<ShardRecord>(key).unwrap();
    assert_eq!(Some(read.version()), Version::FIRST.next());
    store.schedule(Arm::StaleCurrentRead);
    regresses(&mut host, key);

    let page = Key::Page(shard(), 0);
    let store = undecodable_then(page, CoveragePage::default().encode());
    let mut host = client(&store);
    let read = host.read::<CoveragePage>(page).unwrap();
    assert_eq!(Some(read.version()), Version::FIRST.next());
    store.schedule(Arm::StaleCurrentRead);
    regresses(&mut host, page);
}

/// A mark is raised only over bytes that decoded. Undecodable bytes at the mark's version are another value at
/// that version, so the read regresses and withdraws the client. The client's create raises the mark; a refused
/// second create makes [`GarblesAfterRefusal`] return undecodable bytes at the same version.
#[test]
fn an_undecodable_read_at_the_held_version_regresses() {
    for key in [Key::Shard(shard()), Key::Page(shard(), 0)] {
        let garbling = GarblesAfterRefusal {
            store: Shared::new(),
            garbled: key,
            refused: false,
        };
        let mut host = Client::open(garbling, MemLog::default()).unwrap();
        let create = |host: &mut Client<GarblesAfterRefusal, MemLog>| match key {
            Key::Page(..) => host
                .create(key, CoveragePage::default())
                .map(|read| read.version()),
            _ => host.create(key, record()).map(|read| read.version()),
        };
        assert_eq!(create(&mut host), Ok(Version::FIRST));
        assert_eq!(
            create(&mut host),
            Err(StoreError::Refused(Refusal::Condition))
        );
        regresses(&mut host, key);
    }
}

/// Undecodable bytes at a version above the mark may be a later write in a format this build does not read.
#[test]
fn an_undecodable_read_above_the_held_version_refuses_as_codec_and_stays_admitted() {
    let items = [
        (Key::Shard(shard()), record().encode()),
        (Key::Page(shard(), 0), CoveragePage::default().encode()),
    ];
    for (key, value) in items {
        let store = Shared::new();
        let garbage = Write::Exact {
            expect: Version::FIRST,
            value: vec![0xFF; 8],
        };
        let mut host = client(&store);
        let read = |host: &mut Client<Shared, MemLog>| match key {
            Key::Page(..) => host.read::<CoveragePage>(key).map(|read| read.version()),
            _ => host.read::<ShardRecord>(key).map(|read| read.version()),
        };
        let write = |write: &Write| {
            assert!(matches!(
                store.0.borrow_mut().write(&key, write),
                Outcome::Committed(_)
            ));
        };
        write(&Write::Create(value));
        assert_eq!(read(&mut host), Ok(Version::FIRST));
        write(&garbage);
        assert!(matches!(read(&mut host), Err(StoreError::Codec(_))));
        assert!(
            matches!(read(&mut host), Err(StoreError::Codec(_))),
            "the client stays admitted"
        );
    }
}

/// The sibling without the held mark: a client that never observed the record reads the same undecodable first
/// version as a codec refusal and stays admitted.
#[test]
fn an_undecodable_read_under_no_mark_refuses_as_codec_and_stays_admitted() {
    let key = Key::Shard(shard());
    let store = undecodable_then(key, record().encode());
    let mut host = client(&store);
    store.schedule(Arm::StaleCurrentRead);
    assert!(matches!(
        host.read::<ShardRecord>(key),
        Err(StoreError::Codec(_))
    ));
    assert!(host.read::<ShardRecord>(key).is_ok());
}

/// Two reconcilers that read one generation each flip it, with and without a currency proof committed between the
/// reads and the flips. At most one flip commits and at least one refuses on its condition; exactly one commits
/// unless the proof moved the version the flips expect.
#[test]
fn dual_flip_one_winner() {
    for proof_between in [false, true] {
        let store = seeded();
        let (mut a, mut b) = (client(&store), client(&store));
        let (read_a, read_b) = (
            a.read::<ShardRecord>(Key::Shard(shard())).unwrap(),
            b.read::<ShardRecord>(Key::Shard(shard())).unwrap(),
        );
        if proof_between {
            let mut owner = client(&store);
            let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            owner.replace(&read, *read.value()).unwrap();
        }
        let results = [a.flip(&read_a), b.flip(&read_b)];
        let wins = results.iter().filter(|result| result.is_ok()).count();
        let expected = usize::from(!proof_between);
        assert_eq!(wins, expected, "proof {proof_between}: {results:?}");
        assert!(results.contains(&Err(StoreError::Refused(Refusal::Condition))));
        let (_, now) = stored(&store);
        assert_eq!(now.generation.get(), 3 + wins as u64);
    }
}

/// A flip of a shard record naming a standby, the spare's host or another non-owner host, clears the standby: the
/// flipped record names the spare active under its host at the next generation with no standby, and encodes format
/// 2, which a format-2 reader reads.
#[test]
fn a_flip_clears_the_named_standby() {
    for standby in [SPARE, SPARE + 1] {
        let store = Shared::new();
        let named = ShardRecord {
            standby: Some(Host::new(standby).unwrap()),
            ..record()
        };
        let mut reconciler = client(&store);
        let read = reconciler.create_shard(named).unwrap();
        reconciler.flip(&read).unwrap();
        let after = stored(&store).1;
        assert_eq!(after.generation.get(), named.generation.get() + 1);
        assert_eq!(Some((after.active, after.owner)), named.spare);
        assert_eq!(after.standby, None);
        assert_eq!(
            after.encode().len(),
            crate::failover::records::SHARD_LEN,
            "standby {standby}"
        );
    }
}

/// A flip of a shard record naming a checkpoint commits `ck := none` with the next generation, the spare active
/// under its host, `E = 0`, no spare, no cut and no ancestry, and keeps the shard, `B`, `C_page` and the namespace.
#[test]
fn flip_clears_named_checkpoint() {
    let store = seeded();
    let mut owner = client(&store);
    attempt(&mut owner, OWNER).unwrap();
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let named = NamedCheckpoint {
        slot: 1,
        session: (3 << 32) | 2,
        capture: 1,
        units: 4,
    };
    let next = ShardRecord {
        checkpoint: Some(named),
        cut: 9,
        ancestry: Ancestry::new(&[Suffix {
            session: named.session,
            start: 9,
            certified: 12,
            end: 12,
        }])
        .unwrap(),
        ..*read.value()
    };
    owner.replace(&read, next).unwrap();
    let mut reconciler = client(&store);
    let read = reconciler.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let flipped = reconciler.flip(&read).unwrap();
    let seen = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    assert_eq!(
        seen.value().checkpoint,
        None,
        "the owner's adopted checkpoint binds only its own generation"
    );
    let after = stored(&store).1;
    assert_eq!(
        after,
        ShardRecord {
            generation: ShardGeneration::new(4).unwrap(),
            active: VolumeId::new("vol-0b").unwrap(),
            owner: Host::new(SPARE).unwrap(),
            attempts: 0,
            spare: None,
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            ..*read.value()
        }
    );
    assert_eq!(after.namespace, read.value().namespace);
    assert_eq!(
        (flipped.shard(), flipped.generation()),
        (shard(), after.generation)
    );
}

#[test]
fn a_write_over_a_stored_wide_record_refuses_before_any_request_and_a_flip_stores_format_2() {
    let _narrow = crate::storage::store_tests::narrow_writer();
    let key = Key::Shard(shard());
    let store = seeded();
    attempt(&mut client(&store), OWNER).unwrap();
    let past = ending_at(stored(&store).1, NARROW_LIMIT + 9);
    plant_chain(&store, &past);
    let version = || {
        let value = store.0.borrow().current(&key).unwrap().value.clone();
        u16::from_be_bytes([value[4], value[5]])
    };
    assert_eq!(version(), 5, "premise: the stored record is in format 5");
    let mut writer = client(&store);
    let read = writer.read::<ShardRecord>(key).unwrap();
    assert_eq!(*read.value(), past);
    let asked = store.0.borrow().asked();
    let unwritten = Err(StoreError::Codec(CodecError::Field));
    let target = crate::failover::retire::Target::of(read.value());
    let standby = Host::new(13).unwrap();
    assert_eq!(writer.bump(&read).map(drop), unwritten, "the bump");
    assert_eq!(
        writer.replace(&read, *read.value()).map(drop),
        unwritten,
        "a replace that keeps every field"
    );
    assert_eq!(
        writer.designate(&read, target, standby).map(drop),
        unwritten,
        "the designation"
    );
    assert_eq!(
        (store.0.borrow().asked(), version()),
        (asked, 5),
        "no request reached the store"
    );
    let empty = Shared::new();
    let created = client(&empty).create_shard(past).map(drop);
    assert_eq!(
        (created, empty.0.borrow().asked()),
        (unwritten, 0),
        "a create of the wide record sends no request"
    );
    writer.flip(&read).unwrap();
    let after = stored(&store).1;
    assert_eq!(
        (version(), after.generation.get(), after.cut),
        (2, 4, 0),
        "the flip's record holds no cut and no suffix, and is stored in format 2"
    );
    assert_eq!(after.ancestry, Ancestry::default());
}

/// A client that creates a shard record naming a checkpoint adopts that checkpoint at the record's generation: a
/// later result at the same generation that clears it, names an earlier capture, or names the same capture with
/// another slot is a checkpoint regression.
#[test]
fn create_adopts_the_named_checkpoint() {
    let key = Key::Shard(shard());
    let named = |capture| NamedCheckpoint {
        slot: 0,
        session: (3 << 32) | 2,
        capture,
        units: 1,
    };
    for later in [
        None,
        Some(named(1)),
        Some(NamedCheckpoint {
            slot: 1,
            ..named(2)
        }),
    ] {
        let store = Shared::new();
        let mut creator = client(&store);
        let created = creator
            .create_shard(ShardRecord {
                attempts: 1,
                checkpoint: Some(named(2)),
                ..record()
            })
            .unwrap();
        let overwritten = ShardRecord {
            checkpoint: later,
            ..*created.value()
        };
        let exact = Write::Exact {
            expect: created.version(),
            value: overwritten.encode(),
        };
        assert!(matches!(
            store.0.borrow_mut().write(&key, &exact),
            Outcome::Committed(_)
        ));
        assert_eq!(
            creator.read::<ShardRecord>(key).map(|_| ()),
            Err(StoreError::Regression(Regression::Checkpoint(shard()))),
            "{later:?}"
        );
        withdrawn(&mut creator);
    }
}

/// A client whose acknowledged bump carries a named checkpoint adopts it at the record's generation: when a stale
/// bump later restores an older checkpoint over its failed condition, the client's next read is a checkpoint
/// regression.
#[test]
fn bump_adopts_the_named_checkpoint() {
    let key = Key::Shard(shard());
    let named = |capture| NamedCheckpoint {
        slot: 0,
        session: (3 << 32) | 2,
        capture,
        units: 1,
    };
    let store = seeded();
    crate::failover::takeover::tests::rewrite(&store, |seeded| ShardRecord {
        attempts: 1,
        checkpoint: Some(named(1)),
        ..seeded
    });
    let mut stale = client(&store);
    let old = stale.read::<ShardRecord>(key).unwrap();
    let mut publisher = client(&store);
    let read = publisher.read::<ShardRecord>(key).unwrap();
    publisher
        .replace(
            &read,
            ShardRecord {
                checkpoint: Some(named(2)),
                ..*read.value()
            },
        )
        .unwrap();
    let mut owner = client(&store);
    attempt(&mut owner, OWNER).unwrap();
    store.schedule(Arm::DoubleWin);
    assert_eq!(
        stale.bump(&old),
        Err(StoreError::Regression(Regression::Value(key)))
    );
    assert_eq!(stored(&store).1.checkpoint, Some(named(1)));
    assert_eq!(
        owner.read::<ShardRecord>(key).map(|_| ()),
        Err(StoreError::Regression(Regression::Checkpoint(shard())))
    );
    withdrawn(&mut owner);
}

/// After a flip, the old volume's record still showing active refuses; the spare's fresh record reads as active;
/// a retired or deleted record of the old volume reads as its own state; a retired record the shard record still
/// names active refuses.
#[test]
fn volume_record_active_mismatch_refuses() {
    let store = seeded();
    let mut reconciler = client(&store);
    let layout = Layout {
        units: 64,
        slots: 3,
        slot_units: 2,
        entries: 41,
    };
    let volume = |name, state| VolumeRecord {
        volume: VolumeId::new(name).unwrap(),
        state,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout,
        next: 0,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: Vec::new(),
        shard: None,
    };
    let (old, spare) = (
        volume("vol-0a", VolumeState::Active),
        volume("vol-0b", VolumeState::Fresh),
    );
    for volume in [&old, &spare] {
        reconciler
            .create(Key::Volume(volume.volume), volume.clone())
            .unwrap();
    }
    let before = reconciler.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    assert_eq!(volume_state(before.value(), &old), Ok(VolumeState::Active));
    assert_eq!(volume_state(before.value(), &spare), Ok(VolumeState::Fresh));
    reconciler.flip(&before).unwrap();

    let mut host = client(&store);
    let after = host.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let old_read = host.read::<VolumeRecord>(Key::Volume(old.volume)).unwrap();
    assert_eq!(
        volume_state(after.value(), old_read.value()),
        Err(VolumeMismatch::ActiveElsewhere)
    );
    assert_eq!(volume_state(after.value(), &spare), Ok(VolumeState::Active));
    let mut retired = old_read.value().clone();
    retired.state = VolumeState::Retired;
    reconciler.replace(&old_read, retired.clone()).unwrap();
    assert_eq!(
        volume_state(after.value(), &retired),
        Ok(VolumeState::Retired)
    );
    assert_eq!(
        volume_state(
            after.value(),
            &VolumeRecord {
                state: VolumeState::Deleted,
                ..retired.clone()
            }
        ),
        Ok(VolumeState::Deleted)
    );
    let named = ShardRecord {
        active: old.volume,
        ..*after.value()
    };
    assert_eq!(
        volume_state(&named, &retired),
        Err(VolumeMismatch::RetiredNamedActive)
    );
}

/// Under every contract arm the client adopts only values its own acknowledged writes committed, and every value
/// the store holds afterwards came from one commit of one requested write: a delayed write applies once when its
/// condition still holds, two reordered writes apply in the reverse of their order, a duplicate delivery fails its
/// condition, an unavailable store commits nothing, a stale read's compare-and-swap fails, and a value over the
/// size limit is rejected uncommitted.
#[test]
fn contract_arms_adopt_only_acknowledged_values() {
    let key = Key::Shard(shard());
    let store = seeded();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(key).unwrap();
    store.schedule(Arm::Delay);
    assert_eq!(owner.bump(&read), Err(StoreError::Unknown));
    assert_eq!(
        stored(&store).1.attempts,
        0,
        "the delayed bump is held until the next request"
    );
    assert_eq!(
        owner.bump(&read),
        Err(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(
        stored(&store).1.attempts,
        1,
        "the delayed bump applied at the next request"
    );

    // A bump and a proof on one read value: the reordered proof applies first, and the bump on the same read
    // version then fails its condition.
    let store = seeded();
    let (mut a, mut b) = (client(&store), client(&store));
    let (read_a, read_b) = (
        a.read::<ShardRecord>(key).unwrap(),
        b.read::<ShardRecord>(key).unwrap(),
    );
    store.schedule(Arm::Delay);
    store.schedule(Arm::Reorder);
    assert_eq!(a.bump(&read_a), Err(StoreError::Unknown));
    let proof = *read_b.value();
    assert_eq!(
        b.replace(&read_b, proof).map(|_| ()),
        Err(StoreError::Unknown)
    );
    client(&store).read::<ShardRecord>(key).unwrap();
    let (version, now) = stored(&store);
    assert_eq!(
        (version.get(), now.attempts),
        (read_b.version().get() + 1, 0),
        "the reordered proof applied first"
    );

    let store = seeded();
    let mut owner = client(&store);
    store.schedule(Arm::Pass);
    store.schedule(Arm::Duplicate);
    let witness = attempt(&mut owner, OWNER).unwrap();
    client(&store).read::<ShardRecord>(key).unwrap();
    assert_eq!(
        (witness.attempt(), stored(&store).1.attempts),
        (0, 1),
        "the duplicate delivery fails its condition"
    );
    assert_eq!(
        store.0.borrow().drained,
        [Outcome::NotCommitted(Refusal::Condition)],
        "one redelivery"
    );
    assert_eq!(
        store.0.borrow().commit_count(&key),
        2,
        "the create and one bump commit; the redelivery does not"
    );

    let store = seeded();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(key).unwrap();
    store.schedule(Arm::Unavailable);
    assert_eq!(
        owner.read::<ShardRecord>(key).map(|_| ()),
        Err(StoreError::Unavailable)
    );
    store.schedule(Arm::Unavailable);
    assert_eq!(owner.bump(&read), Err(StoreError::Unknown));
    assert_eq!(
        stored(&store).1.attempts,
        0,
        "an unavailable store commits nothing"
    );

    // A read that overlaps a bump: the bump is held and applies during the read, which misses it.
    let store = seeded();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(key).unwrap();
    store.schedule(Arm::Delay);
    assert_eq!(owner.bump(&read), Err(StoreError::Unknown));
    let mut lagging = client(&store);
    store.schedule(Arm::StaleRead);
    let stale = lagging.read::<ShardRecord>(key).unwrap();
    assert_eq!(stored(&store).1.attempts, 1);
    assert_eq!(stale.value().attempts, 0);
    let proof = lagging.replace(&stale, *stale.value());
    assert_eq!(
        proof.map(|_| ()),
        Err(StoreError::Refused(Refusal::Condition))
    );
    let store = seeded();
    store.0.borrow_mut().limit = 64;
    let mut owner = client(&store);
    let read = owner.read::<CoveragePage>(Key::Page(shard(), 1)).unwrap();
    let full = CoveragePage {
        entries: vec![0; 64],
        ..read.value().clone()
    };
    assert_eq!(
        owner.replace(&read, full).map(|_| ()),
        Err(StoreError::Refused(Refusal::Rejected))
    );
    let unchanged = owner.read::<CoveragePage>(Key::Page(shard(), 1)).unwrap();
    assert_eq!(unchanged.version(), read.version());
}

/// A bump held at the store while a later write on the same read value commits and is acknowledged fails its
/// condition on the proof's version when it applies, leaves the proof's commit current and adopts nothing.
#[test]
fn held_write_overtaken_fails_its_condition() {
    let key = Key::Shard(shard());
    let store = seeded();
    let (mut a, mut b) = (client(&store), client(&store));
    let read_a = a.read::<ShardRecord>(key).unwrap();
    store.schedule(Arm::Hold);
    assert_eq!(a.bump(&read_a), Err(StoreError::Unknown));
    let read_b = b.read::<ShardRecord>(key).unwrap();
    let proof = *read_b.value();
    let committed = b.replace(&read_b, proof).unwrap();
    let released = store.release();
    assert_eq!(released, [Outcome::NotCommitted(Refusal::Condition)]);
    assert_eq!(stored(&store), (committed.version(), proof));
}

/// The old owner keeps its read across a flip. Its stale `E` bump and its stale currency proof each refuse on
/// their condition before the successor bumps `E`; the record keeps the flipped generation and `E = 0`, and the old
/// owner holds no witness and stays admitted.
#[test]
fn stale_owner_refused_after_flip() {
    let key = Key::Shard(shard());
    let store = seeded();
    let mut owner = client(&store);
    let stale = owner.read::<ShardRecord>(key).unwrap();
    let mut reconciler = client(&store);
    let read = reconciler.read::<ShardRecord>(key).unwrap();
    reconciler.flip(&read).unwrap();
    let flipped = stored(&store);
    assert_eq!(
        owner.bump(&stale),
        Err(StoreError::Refused(Refusal::Condition))
    );
    let proof = *stale.value();
    assert_eq!(
        owner.replace(&stale, proof).map(|_| ()),
        Err(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(stored(&store), flipped);
    assert_eq!((flipped.1.generation.get(), flipped.1.attempts), (4, 0));
    assert!(owner.read::<ShardRecord>(key).is_ok());
}

/// A reconciler reads the shard record, another replaces its spare, and the reconciler's flip on the stale read
/// refuses on its condition: the record's version moved past the read's.
#[test]
fn stale_spare_flip_refuses() {
    let key = Key::Shard(shard());
    let store = seeded();
    let mut reconciler = client(&store);
    let stale = reconciler.read::<ShardRecord>(key).unwrap();
    let mut other = client(&store);
    let read = other.read::<ShardRecord>(key).unwrap();
    let replaced = ShardRecord {
        spare: Some((VolumeId::new("vol-0c").unwrap(), Host::new(13).unwrap())),
        ..*read.value()
    };
    other.replace(&read, replaced).unwrap();
    let before = stored(&store);
    assert_eq!(
        reconciler.flip(&stale),
        Err(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(stored(&store), before);
    assert_eq!(before.1.spare, replaced.spare);
}

/// A bump on a read older than the client's own checkpoint publish refuses on its condition and leaves the
/// published record.
#[test]
fn bump_on_a_read_before_a_publish_refuses() {
    let key = Key::Shard(shard());
    let store = seeded();
    let mut owner = client(&store);
    let old = owner.read::<ShardRecord>(key).unwrap();
    let named = NamedCheckpoint {
        slot: 0,
        session: (3 << 32) | 2,
        capture: 1,
        units: 4,
    };
    let published = ShardRecord {
        checkpoint: Some(named),
        ..*old.value()
    };
    let committed = owner.replace(&old, published).unwrap();
    assert_eq!(
        owner.bump(&old),
        Err(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(stored(&store), (committed.version(), published));
}

/// The client's guards refuse before any request: a successor that changes an immutable field, `(g, active,
/// owner, E)`, admits no ancestry or clears the named checkpoint; a value that does not name its key; and a bump at
/// `E = ATTEMPTS_MAX`. A scheduled `Unavailable` arm left for the next read shows no request was made. A stored
/// record that names another key or does not decode refuses on read. The bump one below `ATTEMPTS_MAX` commits one
/// write, and the refused bump at the limit leaves the store's commit count, its stored record and the caller's
/// watermark as they were and the caller in service.
#[test]
fn client_guards_refuse_before_any_request() {
    let key = Key::Shard(shard());
    let store = seeded();
    let mut owner = client(&store);
    let named = NamedCheckpoint {
        slot: 0,
        session: (3 << 32) | 1,
        capture: 1,
        units: 1,
    };
    let read = owner.read::<ShardRecord>(key).unwrap();
    let read = owner
        .replace(
            &read,
            ShardRecord {
                checkpoint: Some(named),
                ..*read.value()
            },
        )
        .unwrap();
    let before = owner.watermark().clone();
    let current = *read.value();
    let refused: [(ShardRecord, SuccessorRule); 5] = [
        (
            ShardRecord {
                pages: NonZeroU16::new(3).unwrap(),
                ..current
            },
            SuccessorRule::Pages,
        ),
        (
            ShardRecord {
                attempts: 1,
                ..current
            },
            SuccessorRule::Tenure,
        ),
        (
            ShardRecord {
                owner: Host::new(SPARE).unwrap(),
                ..current
            },
            SuccessorRule::Tenure,
        ),
        (
            ShardRecord {
                ancestry: Ancestry::new(&[Suffix::default()]).unwrap(),
                ..current
            },
            SuccessorRule::Ancestry,
        ),
        (
            ShardRecord {
                checkpoint: None,
                ..current
            },
            SuccessorRule::Checkpoint,
        ),
    ];
    for (next, field) in refused {
        store.schedule(Arm::Unavailable);
        assert_eq!(
            owner.replace(&read, next).map(|_| ()),
            Err(StoreError::Successor(field))
        );
        assert_eq!(owner.watermark(), &before);
        assert_eq!(
            owner.read::<ShardRecord>(key).map(|_| ()),
            Err(StoreError::Unavailable)
        );
    }

    let other = ShardRecord {
        shard: Shard::new(8).unwrap(),
        ..record()
    };
    let commits = store
        .0
        .borrow()
        .commit_count(&Key::Shard(Shard::new(9).unwrap()));
    assert_eq!(
        owner
            .create(Key::Shard(Shard::new(9).unwrap()), other)
            .map(|_| ()),
        Err(StoreError::Codec(CodecError::Field))
    );
    assert_eq!(
        store
            .0
            .borrow()
            .commit_count(&Key::Shard(Shard::new(9).unwrap())),
        commits
    );
    assert_eq!(
        owner
            .create(Key::Shard(Shard::new(9).unwrap()), CoveragePage::default())
            .map(|_| ()),
        Err(StoreError::Codec(CodecError::Field)),
        "a page names only a page key"
    );
    for (value, error) in [
        (other.encode(), CodecError::Field),
        (b"garbage".to_vec(), CodecError::Length),
        (vec![0; record().encode().len()], CodecError::Magic),
    ] {
        let store = seeded();
        let version = stored(&store).0;
        let write = Write::Exact {
            expect: version,
            value,
        };
        Store::write(&mut store.clone(), &key, &write);
        assert_eq!(
            client(&store).read::<ShardRecord>(key).map(|_| ()),
            Err(StoreError::Codec(error))
        );
    }

    // The record names a standby or none, and the refused caller is the owner that bumped or a new client.
    for standby in [None, Some(Host::new(SPARE).unwrap())] {
        for fresh in [false, true] {
            let store = Shared::new();
            let mut owner = client(&store);
            let last = ShardRecord {
                attempts: ATTEMPTS_MAX - 1,
                standby,
                ..record()
            };
            owner.create_shard(last).unwrap();
            let read = owner.read::<ShardRecord>(key).unwrap();
            let commits = store.0.borrow().commit_count(&key);
            let bumped = owner.bump(&read).unwrap();
            let exhausted = ShardRecord {
                attempts: ATTEMPTS_MAX,
                ..last
            };
            assert_eq!(bumped.attempt(), ATTEMPTS_MAX - 1);
            assert_eq!(*bumped.committed().value(), exhausted);
            assert_eq!(
                store.0.borrow().commit_count(&key),
                commits + 1,
                "the bump one below the limit commits one write"
            );
            let mut caller = if fresh { client(&store) } else { owner };
            let read = caller.read::<ShardRecord>(key).unwrap();
            assert_eq!(*read.value(), exhausted);
            let before = stored(&store);
            assert_eq!(before.1, exhausted);
            let mark = caller.watermark().clone();
            store.schedule(Arm::Unavailable);
            assert_eq!(
                caller.bump(&read),
                Err(StoreError::AttemptsExhausted),
                "standby {standby:?}, new client {fresh}"
            );
            assert_eq!(store.0.borrow().commit_count(&key), commits + 1);
            assert_eq!(stored(&store), before, "the stored record is unchanged");
            assert_eq!(caller.watermark(), &mark, "the watermark is unchanged");
            assert_eq!(
                caller.read::<ShardRecord>(key).map(|_| ()),
                Err(StoreError::Unavailable)
            );
            assert_eq!(
                caller.read::<ShardRecord>(key).map(|read| *read.value()),
                Ok(exhausted),
                "the refused caller is not withdrawn"
            );
        }
    }
}

/// A watermark the log fails to record withdraws the client. Each acknowledged write, a bump, a flip, a
/// checkpoint publish and a shard's creation, returns [`StoreError::Log`] and no value or
/// witness, the log keeps the watermark it held, and the next call refuses. A read of a value the watermark already
/// holds records nothing, so it succeeds while the log fails.
#[test]
fn log_failure_withdraws_and_adopts_nothing() {
    let key = Key::Shard(shard());
    type Commit =
        fn(&mut Client<Shared, MemLog>, &super::store::Read<ShardRecord>) -> Result<(), StoreError>;
    let commits: [(&str, Commit); 3] = [
        ("bump", |owner, read| owner.bump(read).map(|_| ())),
        ("flip", |owner, read| owner.flip(read).map(|_| ())),
        ("publish", |owner, read| {
            let named = NamedCheckpoint {
                slot: 0,
                session: (3 << 32) | 1,
                capture: 1,
                units: 1,
            };
            let next = ShardRecord {
                checkpoint: Some(named),
                ..*read.value()
            };
            owner.replace(read, next).map(|_| ())
        }),
    ];
    for (name, commit) in commits {
        let store = seeded();
        let log = MemLog::default();
        let mut owner = Client::open(store.clone(), log.clone()).unwrap();
        let read = owner.read::<ShardRecord>(key).unwrap();
        let held = log.held();
        log.fail.set(true);
        assert!(owner.read::<ShardRecord>(key).is_ok());
        assert_eq!(commit(&mut owner, &read), Err(StoreError::Log), "{name}");
        assert!(stored(&store).0 > read.version(), "{name} committed");
        assert_eq!(log.held(), held, "{name}");
        log.fail.set(false);
        withdrawn(&mut owner);
    }
    let store = Shared::new();
    let log = MemLog::default();
    let mut creator = Client::open(store.clone(), log.clone()).unwrap();
    log.fail.set(true);
    assert_eq!(
        creator.create_shard(record()).map(|_| ()),
        Err(StoreError::Log)
    );
    assert_eq!(
        stored(&store),
        (Version::FIRST, record()),
        "the create committed"
    );
    assert_eq!(log.held(), Watermark::default());
    log.fail.set(false);
    withdrawn(&mut creator);
}

/// A file log that fails to record withdraws the client: once the log's directory is gone, the acknowledged bump
/// returns [`StoreError::Log`] and the next call refuses.
#[test]
fn file_log_failure_withdraws() {
    use super::store::{FileLog, Watermark, WatermarkLog};

    let directory = fresh_directory("watermark-fail");
    let path = directory.join("mark");
    FileLog::new(path.clone())
        .unwrap()
        .record(&Watermark::default())
        .unwrap();
    let store = seeded();
    let mut owner = Client::open(store.clone(), FileLog::new(path).unwrap()).unwrap();
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(owner.bump(&read), Err(StoreError::Log));
    assert_eq!(
        owner.read::<ShardRecord>(Key::Shard(shard())).map(|_| ()),
        Err(StoreError::Withdrawn)
    );
}

/// Exact-version writes chain on the [`super::store::Read`] an acknowledged create or replace returns, with no read
/// between them: each commits at the version after the one before, and the store holds the last value.
#[test]
fn writes_chain_on_acknowledged_values() {
    let store = Shared::new();
    let mut owner = client(&store);
    let created = owner.create(Key::Shard(shard()), record()).unwrap();
    let first = ShardRecord {
        spare: None,
        ..record()
    };
    let proved = owner.replace(&created, first).unwrap();
    let second = ShardRecord {
        spare: Some((VolumeId::new("vol-0c").unwrap(), Host::new(SPARE).unwrap())),
        ..record()
    };
    assert_ne!(second, first);
    let again = owner.replace(&proved, second).unwrap();
    assert_eq!(
        [created.version(), proved.version(), again.version()].map(Version::get),
        [1, 2, 3]
    );
    assert_eq!(stored(&store), (again.version(), second));
}

/// A class that reports a create committed at a version other than the first, or an exact-version write committed
/// at a version other than the one after its condition's, is refused with the regression alarm and withdraws the
/// client.
#[test]
fn misreported_commit_version_regresses() {
    struct Misreports(Shared, u64);
    impl Store for Misreports {
        fn namespace(&self) -> crate::failover::records::Namespace {
            self.0.namespace()
        }

        fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
            self.0.read(key)
        }
        fn write(&mut self, key: &Key, write: &Write) -> Outcome {
            match self.0.write(key, write) {
                Outcome::Committed(version) => {
                    Outcome::Committed(Version::new(version.get() + self.1).unwrap())
                }
                outcome => outcome,
            }
        }

        fn request_us(&self) -> Option<u64> {
            self.0.request_us()
        }
    }
    let key = Key::Shard(shard());
    let mut creator = Client::open(Misreports(Shared::new(), 1), MemLog::default()).unwrap();
    assert_eq!(
        creator.create(key, record()).map(|_| ()),
        Err(StoreError::Regression(Regression::Value(key)))
    );
    assert_eq!(
        creator.read::<ShardRecord>(key).map(|_| ()),
        Err(StoreError::Withdrawn)
    );
    let mut owner = Client::open(Misreports(seeded(), 1), MemLog::default()).unwrap();
    let read = owner.read::<ShardRecord>(key).unwrap();
    assert_eq!(
        owner.bump(&read).map(|bumped| bumped.attempt()),
        Err(StoreError::Regression(Regression::Value(key)))
    );
    assert_eq!(
        owner.read::<ShardRecord>(key).map(|_| ()),
        Err(StoreError::Withdrawn)
    );
}

/// The three error codes the store qualification recorded, each with its refusal.
const DYNAMO_RECORDED: [(&str, Refusal); 3] = [
    ("ConditionalCheckFailedException", Refusal::Condition),
    ("ValidationException", Refusal::Rejected),
    ("AccessDeniedException", Refusal::Denied),
];

const DYNAMO_THROTTLED: [&str; 3] = [
    "ProvisionedThroughputExceededException",
    "RequestLimitExceeded",
    "ThrottlingException",
];

const DYNAMO_OTHERS: [&str; 3] = [
    "InternalServerError",
    "LimitExceededException",
    "UnrecordedException",
];

/// `code` bare and after each namespace a code arrives under: the table service's, three of its request layer's
/// and one no service uses.
fn dynamo_forms(code: &str) -> Vec<String> {
    let namespaces = [
        "com.amazonaws.dynamodb.v20120810",
        "com.amazon.coral.validate",
        "com.amazon.coral.service",
        "com.amazon.coral.availability",
        "com.example.unrecorded",
    ];
    let mut forms = vec![code.to_owned()];
    forms.extend(namespaces.map(|namespace| format!("{namespace}#{code}")));
    forms
}

/// The table behind [`TableExchange`].
#[derive(Default)]
struct DynamoTable {
    items: std::collections::BTreeMap<String, Item>,
    /// The reply to the next write, which then commits nothing.
    reply: Option<Result<Version, Fault>>,
    faults: std::collections::VecDeque<Fault>,
    nested: Option<Box<dyn FnOnce()>>,
    /// Every write call received, with its key.
    writes: Vec<(String, Write)>,
    /// The read calls received.
    gets: usize,
}

/// The exchange under the Dynamo tests, over a table the test keeps a handle to: it applies the conditional writes
/// it is given and records every call.
#[derive(Clone, Default)]
struct TableExchange(std::rc::Rc<std::cell::RefCell<DynamoTable>>);

impl TableExchange {
    fn reply_next_write(&self, reply: Result<Version, Fault>) {
        self.0.borrow_mut().reply = Some(reply);
    }

    fn writes(&self) -> usize {
        self.0.borrow().writes.len()
    }

    /// The item held under the shard record's key.
    fn held(&self) -> Option<Item> {
        self.0.borrow().items.get("shard#7").cloned()
    }
}

impl Exchange for TableExchange {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        let (fault, nested) = {
            let mut table = self.0.borrow_mut();
            table.gets += 1;
            (table.faults.pop_front(), table.nested.take())
        };
        if let Some(nested) = nested {
            nested();
        }
        match fault {
            Some(fault) => Err(fault),
            None => Ok(self.0.borrow().items.get(key).cloned()),
        }
    }

    fn write(&mut self, key: &str, write: &Write) -> Result<Version, Fault> {
        let mut table = self.0.borrow_mut();
        table.writes.push((key.to_owned(), write.clone()));
        if let Some(reply) = table.reply.take() {
            return reply;
        }
        let held = table.items.get(key).map(|item| item.version);
        let (version, value) = match (write, held) {
            (Write::Create(value), None) => (Version::FIRST, value),
            (Write::Exact { expect, value }, Some(held)) if held == *expect => {
                (expect.next().unwrap(), value)
            }
            _ => return Err(Fault::Error("ConditionalCheckFailedException".into())),
        };
        table.items.insert(
            key.into(),
            Item {
                version,
                value: value.clone(),
            },
        );
        Ok(version)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        super::store::sim::NAMESPACE
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

/// The production class maps each error code the store qualification recorded to its outcome, bare or after a `#`
/// namespace, each throttling code to throttled, and every other code and a transport failure to unknown. It makes one exchange call per request, the
/// write it was given under the key's text, a create of an empty value included, and no read for a write.
/// It maps [`Fault::Unsent`] to `NotCommitted` with [`Refusal::Unsent`].
#[test]
fn dynamo_classifies_recorded_errors() {
    let committed = Version::new(5).unwrap();
    let mut replies = vec![
        (Ok(committed), Outcome::Committed(committed)),
        (Err(Fault::Transport), Outcome::Unknown),
        (Err(Fault::Unsent), Outcome::NotCommitted(Refusal::Unsent)),
    ];
    for (code, refusal) in DYNAMO_RECORDED {
        for form in dynamo_forms(code) {
            assert_eq!(classify(&form), Outcome::NotCommitted(refusal), "{form}");
            replies.push((Err(Fault::Error(form)), Outcome::NotCommitted(refusal)));
        }
    }
    for code in DYNAMO_THROTTLED {
        for form in dynamo_forms(code) {
            assert_eq!(classify(&form), Outcome::Throttled, "{form}");
            replies.push((Err(Fault::Error(form)), Outcome::Throttled));
        }
    }
    for code in DYNAMO_OTHERS {
        for form in dynamo_forms(code) {
            assert_eq!(classify(&form), Outcome::Unknown, "{form}");
            replies.push((Err(Fault::Error(form)), Outcome::Unknown));
        }
    }

    let key = Key::Shard(shard());
    let exact = Write::Exact {
        expect: Version::new(4).unwrap(),
        value: vec![0xA5, 0x5A, 0x01],
    };
    for write in [Write::Create(vec![1]), Write::Create(Vec::new()), exact] {
        for (reply, outcome) in &replies {
            let table = TableExchange::default();
            table.reply_next_write(reply.clone());
            assert_eq!(
                Dynamo(table.clone()).write(&key, &write),
                *outcome,
                "{reply:?}"
            );
            let seen = table.0.borrow();
            assert_eq!(
                seen.writes,
                vec![("shard#7".to_owned(), write.clone())],
                "one attempt per request, with the write it was given: {reply:?}"
            );
            assert_eq!(seen.gets, 0, "a write makes no read call: {reply:?}");
            assert!(
                seen.items.is_empty(),
                "the scripted reply committed nothing"
            );
        }
    }

    let table = TableExchange::default();
    let mut store = Dynamo(table.clone());
    table.0.borrow_mut().faults.push_back(Fault::Transport);
    assert_eq!(store.read(&key), Err(Unavailable));
    assert_eq!(table.0.borrow().gets, 1, "one call per read");
}

#[test]
fn dynamo_gives_a_coded_read_fault_the_cause_other_and_a_transport_or_unsent_fault_the_cause_lost()
{
    let mut faults = vec![
        (Fault::Transport, ReadFailure::Lost),
        (Fault::Unsent, ReadFailure::Lost),
    ];
    let recorded = DYNAMO_RECORDED.iter().map(|(code, _)| *code);
    for code in recorded.chain(DYNAMO_OTHERS) {
        let coded = |form| (Fault::Error(form), ReadFailure::Other);
        faults.extend(dynamo_forms(code).into_iter().map(coded));
    }
    let key = Key::Shard(shard());
    for (fault, cause) in faults {
        let table = TableExchange::default();
        let mut store = Dynamo(table.clone());
        table.0.borrow_mut().faults.push_back(fault.clone());
        assert_eq!(store.read_cause(&key), Err(cause), "{fault:?}");
        assert_eq!(table.0.borrow().gets, 1, "{fault:?}");
        table.0.borrow_mut().faults.push_back(fault.clone());
        assert_eq!(store.read(&key), Err(Unavailable), "{fault:?}");
        assert_eq!(table.0.borrow().gets, 2, "{fault:?}");
        assert_eq!(store.read_cause(&key), Ok(None), "{fault:?}");
    }
}

#[test]
fn a_lost_read_takes_one_second_send_from_the_caller_s_count_and_each_failed_send_is_tallied() {
    let key = Key::Shard(shard());
    let throttled = Fault::Error("com.amazonaws.dynamodb.v20120810#ThrottlingException".into());
    let cases = [
        (vec![Fault::Transport], 1, 0, 2, true),
        (vec![Fault::Transport], 3, 2, 2, true),
        (vec![Fault::Unsent, Fault::Transport], 3, 2, 2, false),
        (vec![Fault::Transport], 0, 0, 1, false),
        (vec![throttled], 3, 3, 1, false),
        (vec![], 3, 3, 1, true),
    ];
    for (faults, before, behind, sends, read) in cases {
        let (mut client, table, _) = over_dynamo();
        let created = client.create(key, record()).unwrap();
        let failed = faults.len() as u64;
        table.0.borrow_mut().faults = faults.iter().cloned().collect();
        let (result, left) = read_resent(&mut client, key, before);
        let expected = if read {
            Ok(created)
        } else {
            Err(StoreError::Unavailable)
        };
        assert_eq!(result, expected, "{faults:?} at {before}");
        assert_eq!(left, behind, "{faults:?} at {before}");
        assert_eq!(table.0.borrow().gets, sends, "{faults:?} at {before}");
        let tallied = client.outcomes().total(Tallied::Unavailable);
        assert_eq!(tallied, failed, "{faults:?} at {before}");
    }
}

#[test]
fn a_lost_read_keeps_its_cause_across_another_client_s_refused_read_inside_its_send() {
    let (mut first, table, _) = over_dynamo();
    let key = Key::Shard(shard());
    let created = first.create(key, record()).unwrap();
    let mut second = Client::open(Dynamo(table.clone()), MemLog::default()).unwrap();
    let throttled = Fault::Error("com.amazonaws.dynamodb.v20120810#ThrottlingException".into());
    let inside = std::rc::Rc::new(std::cell::RefCell::new(None));
    let seen = inside.clone();
    {
        let mut table = table.0.borrow_mut();
        table.faults = [Fault::Transport, throttled].into();
        table.nested = Some(Box::new(move || {
            *seen.borrow_mut() = Some(read_resent(&mut second, key, 1));
        }));
    }
    assert_eq!(read_resent(&mut first, key, 1), (Ok(created), 0));
    let refused = (Err(StoreError::Unavailable), 1);
    assert_eq!(inside.borrow_mut().take(), Some(refused));
    assert_eq!(table.0.borrow().gets, 3);
}

type OverDynamo = Client<Dynamo<TableExchange>, MemLog>;

fn read_resent(
    client: &mut OverDynamo,
    key: Key,
    left: u32,
) -> (Result<Read<ShardRecord>, StoreError>, u32) {
    let mut unread = || None;
    let mut resends = Resends::timed(left, (0, 2), &mut unread);
    let read = client.read_resent::<ShardRecord>(key, &mut resends);
    (read, resends.left())
}

/// A client over the production class and a fresh table, with handles on the table and on the client's log.
fn over_dynamo() -> (OverDynamo, TableExchange, MemLog) {
    let table = TableExchange::default();
    let log = MemLog::default();
    let client = Client::open(Dynamo(table.clone()), log.clone()).unwrap();
    (client, table, log)
}

/// What one client write over the production class did.
#[derive(Debug, PartialEq, Eq)]
struct DynamoWrite {
    /// The call's result, with a success reduced to the version it committed.
    result: Result<Version, StoreError>,
    /// The write calls the client made for it.
    writes: usize,
    /// Whether the client holds the watermark it held before the call.
    client_mark_kept: bool,
    /// Whether the client's log holds the watermark it held before the call.
    log_mark_kept: bool,
    /// Whether the table holds the shard item it held before the call.
    item_kept: bool,
}

/// Runs `call` on `client` with `reply` scripted for its write, and reads what it did.
fn dynamo_write(
    (client, table, log): (&mut OverDynamo, &TableExchange, &MemLog),
    reply: Option<Fault>,
    call: impl FnOnce(&mut OverDynamo) -> Result<Version, StoreError>,
) -> DynamoWrite {
    let mark = client.watermark().clone();
    let logged = log.held();
    assert_eq!(
        mark, logged,
        "premise: the client and its log hold one watermark before the call"
    );
    let item = table.held();
    let writes = table.writes();
    if let Some(fault) = reply {
        table.reply_next_write(Err(fault));
    }
    let result = call(client);
    DynamoWrite {
        result,
        writes: table.writes() - writes,
        client_mark_kept: *client.watermark() == mark,
        log_mark_kept: log.held() == logged,
        item_kept: table.held() == item,
    }
}

fn dynamo_bump(
    created: &Read<ShardRecord>,
) -> impl FnOnce(&mut OverDynamo) -> Result<Version, StoreError> + '_ {
    move |client| {
        client
            .bump(created)
            .map(|bumped| bumped.committed().version())
    }
}

fn dynamo_create(client: &mut OverDynamo) -> Result<Version, StoreError> {
    client
        .create(Key::Shard(shard()), record())
        .map(|created| created.version())
}

/// A client over the production class adopts nothing from a write the class reports unknown or refused. A bump of
/// the shard record and a create of it, under a transport failure and under every code but the recorded three,
/// bare or after a namespace, return [`StoreError::Unknown`] after one write call; under a recorded code they
/// return that code's refusal. The client and its log hold the watermark they held before, the table holds the item
/// it held, and the client still reads the record it created. With no fault the same create commits at the first
/// version and the same bump at the second, each in one write call, and each raises both watermarks: the client's
/// shard mark then holds the committed version with the committed record's `(g, E)`.
/// Under [`Fault::Unsent`] both writes return [`StoreError::Refused`] with [`Refusal::Unsent`].
#[test]
fn a_client_over_dynamo_adopts_nothing_from_an_unknown_or_refused_write() {
    let key = Key::Shard(shard());
    let mut replies = vec![
        (Fault::Transport, StoreError::Unknown),
        (Fault::Unsent, StoreError::Refused(Refusal::Unsent)),
    ];
    for code in DYNAMO_OTHERS.into_iter().chain(DYNAMO_THROTTLED) {
        for form in dynamo_forms(code) {
            replies.push((Fault::Error(form), StoreError::Unknown));
        }
    }
    for (code, refusal) in DYNAMO_RECORDED {
        for form in dynamo_forms(code) {
            replies.push((Fault::Error(form), StoreError::Refused(refusal)));
        }
    }
    for (fault, error) in replies {
        let adopts_nothing = DynamoWrite {
            result: Err(error),
            writes: 1,
            client_mark_kept: true,
            log_mark_kept: true,
            item_kept: true,
        };
        let (mut client, table, log) = over_dynamo();
        let created = client.create_shard(record()).unwrap();
        let seen = dynamo_write(
            (&mut client, &table, &log),
            Some(fault.clone()),
            dynamo_bump(&created),
        );
        assert_eq!(seen, adopts_nothing, "a bump under {fault:?}");
        assert_eq!(
            client.read::<ShardRecord>(key),
            Ok(created),
            "the client reads the record it created after {fault:?}"
        );

        let (mut client, table, log) = over_dynamo();
        let seen = dynamo_write(
            (&mut client, &table, &log),
            Some(fault.clone()),
            dynamo_create,
        );
        assert_eq!(seen, adopts_nothing, "a create under {fault:?}");
        assert_eq!(
            *client.watermark(),
            Watermark::default(),
            "no mark after {fault:?}"
        );
    }

    let committed = |version: u64| DynamoWrite {
        result: Ok(Version::new(version).unwrap()),
        writes: 1,
        client_mark_kept: false,
        log_mark_kept: false,
        item_kept: false,
    };
    let (mut client, table, log) = over_dynamo();
    let seen = dynamo_write((&mut client, &table, &log), None, dynamo_create);
    assert_eq!(seen, committed(1), "a create with no fault");
    let generation = record().generation.get();
    assert_eq!(
        client.watermark().shard_mark(shard()),
        Some((Version::FIRST, (generation, 0))),
        "the create raises the shard's mark to the first version with the record's (g, 0)"
    );
    let (mut client, table, log) = over_dynamo();
    let created = client.create_shard(record()).unwrap();
    let seen = dynamo_write((&mut client, &table, &log), None, dynamo_bump(&created));
    assert_eq!(seen, committed(2), "a bump with no fault");
    assert_eq!(
        client.watermark().shard_mark(shard()),
        Some((Version::new(2).unwrap(), (generation, 1))),
        "the bump raises the shard's mark to the second version with (g, 1)"
    );
    assert_eq!(
        *client.watermark(),
        log.held(),
        "the client and its log hold the raised watermark"
    );
}

/// The watermark round-trips through its encoding with page marks and an adopted checkpoint, refuses truncated,
/// extended, bit-flipped and zeroed bytes, and survives the file log's replace at a path whose staging name differs
/// from it. A log with no file reports `NotFound`.
#[test]
fn watermark_round_trips_through_its_file_log() {
    use super::store::{FileLog, Watermark, WatermarkLog};

    let store = seeded();
    let mut owner = client(&store);
    attempt(&mut owner, OWNER).unwrap();
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let named = NamedCheckpoint {
        slot: 2,
        session: (3 << 32) | 2,
        capture: 7,
        units: 9,
    };
    let published = ShardRecord {
        checkpoint: Some(named),
        ..*read.value()
    };
    owner.replace(&read, published).unwrap();
    let read = owner.read::<CoveragePage>(Key::Page(shard(), 1)).unwrap();
    let fenced = CoveragePage {
        fence: 5,
        ..read.value().clone()
    };
    owner.replace(&read, fenced).unwrap();
    let mark = owner.watermark().clone();
    let bytes = mark.encode().unwrap();
    assert_eq!(
        bytes.len(),
        128 * (1 + 64),
        "a header and the 64-slot minimum"
    );
    assert_eq!(Watermark::decode(&bytes), Ok(mark.clone()));
    assert_eq!(
        Watermark::decode(&bytes[..bytes.len() - 1]),
        Err(CodecError::Length)
    );
    let mut extended = bytes.clone();
    extended.push(0);
    assert_eq!(Watermark::decode(&extended), Err(CodecError::Length));
    for at in [20, 128 + 20, 256 + 127, 128 * 64 + 1] {
        let mut flipped = bytes.clone();
        flipped[at] ^= 1;
        assert_eq!(
            Watermark::decode(&flipped),
            Err(CodecError::Checksum),
            "a bit flip at byte {at} of the header, a mark or a free slot"
        );
    }
    for slot in [1, 2, 64] {
        let mut zeroed = bytes.clone();
        zeroed[128 * slot..128 * (slot + 1)].fill(0);
        assert_eq!(
            Watermark::decode(&zeroed),
            Err(CodecError::Checksum),
            "zeroed slot {slot}"
        );
    }
    let mut freed = bytes.clone();
    freed.copy_within(128 * 3..128 * 4, 128 * 2);
    assert_eq!(
        Watermark::decode(&freed),
        Err(CodecError::Checksum),
        "a slot moved to another index"
    );

    let directory = fresh_directory("watermark");
    let refused = [
        ("mark.tmp", true),
        ("mark.TMP", true),
        ("mark.Tmp", true),
        (".tmp", true),
        ("mark.t\u{ad}mp", true),
        ("mark.tmp\u{200b}", true),
        ("mark.tmp.", true),
        ("", false),
        ("..", false),
        ("mark/", false),
        ("mark/.", false),
    ];
    let seen = refused.map(|(name, _)| {
        let path = match name {
            "" => PathBuf::new(),
            name => directory.join(name),
        };
        let log = FileLog::new(path).map(|_| ()).map_err(|error| {
            let text = error.to_string();
            let named = text.contains(&format!("{name:?}")) && text.contains("\".tmp\"");
            (error.kind(), named)
        });
        (name, log)
    });
    assert_eq!(
        seen,
        refused.map(|(name, staging)| (name, Err((std::io::ErrorKind::InvalidInput, staging)))),
        "(the path's last name, (the refusal, the error names the staging name and the suffix))"
    );
    for name in ["mark", "mark.next"] {
        let mut log = FileLog::new(directory.join(name)).unwrap();
        assert_eq!(
            log.load().map_err(|error| error.kind()),
            Err(std::io::ErrorKind::NotFound)
        );
        log.record(&Watermark::default()).unwrap();
        assert_eq!(log.load().unwrap(), Watermark::default());
        log.record(&mark).unwrap();
        assert_eq!(log.load().unwrap(), mark);
        let reopened =
            Client::open(store.clone(), FileLog::new(directory.join(name)).unwrap()).unwrap();
        assert_eq!(reopened.watermark(), &mark);
    }
    std::fs::write(directory.join("mark"), b"WMRK").unwrap();
    assert_eq!(
        FileLog::new(directory.join("mark"))
            .unwrap()
            .load()
            .map_err(|error| error.kind()),
        Err(std::io::ErrorKind::InvalidData)
    );
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn file_log_refuses_a_path_that_an_open_by_path_cannot_take() {
    use super::store::{FileLog, Watermark, WatermarkLog};

    let directory = fresh_directory("watermark-long");
    let limit = libc::PATH_MAX as usize;
    let room = |parent: &std::path::Path| limit.saturating_sub(parent.as_os_str().len() + 1);
    let mut parent = directory.clone();
    while room(&parent) > 250 {
        parent.push("d".repeat(200));
    }
    std::fs::create_dir_all(&parent).unwrap();
    let of = |bytes: usize| parent.join("w".repeat(bytes - (limit - room(&parent))));
    let (longest, past) = (of(limit - 1), of(limit));
    let mark = Watermark::default();

    let mut log = FileLog::new(longest.clone()).unwrap();
    let recorded = log.record(&mark).map_err(|error| error.kind());
    let loaded = log.load().map_err(|error| error.kind());
    let reloaded = log.reload().map_err(|error| error.kind());
    let refused = FileLog::new(past.clone())
        .map(drop)
        .map_err(|error| error.kind());
    let written = crate::bind::Mappings::write_kept(&past, &mark.encode().unwrap())
        .map(drop)
        .map_err(|error| error.kind());
    let opened = std::fs::File::open(&past)
        .map(drop)
        .map_err(|error| error.raw_os_error());
    std::fs::remove_dir_all(&directory).unwrap();

    assert_eq!(
        (longest.as_os_str().len(), recorded, loaded, reloaded),
        (limit - 1, Ok(()), Ok(mark.clone()), Ok(mark)),
        "(the bytes of the longest path, its record, its load, its reload)"
    );
    assert_eq!(
        (past.as_os_str().len(), refused, written, opened),
        (
            limit,
            Err(std::io::ErrorKind::InvalidInput),
            Ok(()),
            Err(Some(libc::ENAMETOOLONG))
        ),
        "(the bytes of the path one byte longer, a log at it, the record writer at it, an open of it)"
    );
}

#[test]
fn file_log_refuses_a_name_with_a_nul_byte_at_its_construction() {
    use super::store::FileLog;
    use std::os::unix::ffi::OsStrExt;

    let directory = fresh_directory("watermark-nul");
    let kind = |name: &[u8]| {
        FileLog::new(directory.join(std::ffi::OsStr::from_bytes(name)))
            .map(drop)
            .map_err(|error| error.kind())
    };
    let logs = [
        kind(b"water\0mark"),
        kind(b"\0"),
        kind(b"watermark"),
        kind(b"absent/water\0mark"),
        kind(b"absent/watermark"),
    ];
    let entries = std::fs::read_dir(&directory)
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
        .len();
    std::fs::remove_dir_all(&directory).unwrap();

    let refused = Err(std::io::ErrorKind::InvalidInput);
    let unopened = Err(std::io::ErrorKind::NotFound);
    assert_eq!(
        (logs, entries),
        ([refused, refused, Ok(()), refused, unopened], 0),
        "(a log at a name with a NUL byte inside, at a name of one NUL byte, at a plain name, at a name with a \
         NUL byte under an absent parent, at a plain name under that parent; the directory's entries)"
    );
}

/// The file log raises a mark by rewriting its slot in place: across a fence of every page and repeated proofs the
/// file keeps its length until the marks outgrow its free slots, when the log replaces it whole with twice as many
/// slots as marks, and after every call the log loads the client's watermark. A raise before the log's first record
/// records the watermark whole, and a mark after a free slot refuses the load.
#[test]
fn file_log_raises_each_mark_in_place() {
    use super::store::{FileLog, Watermark, WatermarkLog};

    let directory = fresh_directory("watermark-raise");
    let path = directory.join("mark");
    FileLog::new(path.clone())
        .unwrap()
        .record(&Watermark::default())
        .unwrap();
    let store = Shared::new();
    let mut owner = Client::open(store.clone(), FileLog::new(path.clone()).unwrap()).unwrap();
    let held = |owner: &Client<Shared, FileLog>| {
        assert_eq!(
            &FileLog::new(path.clone()).unwrap().load().unwrap(),
            owner.watermark()
        );
        std::fs::metadata(&path).unwrap().len()
    };
    let pages = 100;
    let created = owner
        .create_shard(ShardRecord {
            pages: NonZeroU16::new(pages).unwrap(),
            ..record()
        })
        .unwrap();
    assert_eq!(held(&owner), 128 * (1 + 64), "the 64-slot minimum");
    for (at, page) in (0..pages).rev().enumerate() {
        let marks = at + 2;
        let slots = if marks <= 64 { 64 } else { 130 };
        let read = owner
            .read::<CoveragePage>(Key::Page(shard(), page))
            .unwrap();
        assert_eq!(held(&owner), 128 * (1 + slots), "{marks} marks");
        let fenced = CoveragePage {
            fence: 5,
            ..read.value().clone()
        };
        owner.replace(&read, fenced).unwrap();
        assert_eq!(held(&owner), 128 * (1 + slots), "{marks} marks");
    }
    let mut proved = created;
    for _ in 1..=3 {
        let next = *proved.value();
        proved = owner.replace(&proved, next).unwrap();
        assert_eq!(held(&owner), 128 * (1 + 130));
    }

    let mark = owner.watermark().clone();
    let fresh = directory.join("fresh");
    FileLog::new(fresh.clone())
        .unwrap()
        .raise(&mark, &[Key::Shard(shard())])
        .unwrap();
    assert_eq!(FileLog::new(fresh).unwrap().load().unwrap(), mark);

    let mut bytes = Watermark::encode(&mark).unwrap();
    let free = Watermark::default().encode().unwrap();
    bytes[128 * 2..128 * 3].copy_from_slice(&free[128 * 2..128 * 3]);
    assert_eq!(Watermark::decode(&bytes), Err(CodecError::Flag));
    std::fs::remove_dir_all(&directory).unwrap();
}

/// A bump rewrites one slot of the file log. A crash during it leaves that slot's previous or new bytes, and the
/// file holding either loads, the previous as the watermark before the bump and the new as the one after. A slot
/// holding bytes of both refuses the load.
#[test]
fn file_log_crash_leaves_previous_or_new_slot() {
    use std::os::unix::fs::MetadataExt;

    use super::store::{FileLog, Watermark, WatermarkLog};

    let directory = fresh_directory("watermark-crash");
    let path = directory.join("mark");
    FileLog::new(path.clone())
        .unwrap()
        .record(&Watermark::default())
        .unwrap();
    let store = seeded();
    let mut owner = Client::open(store.clone(), FileLog::new(path.clone()).unwrap()).unwrap();
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let (previous, before) = (std::fs::read(&path).unwrap(), owner.watermark().clone());
    let inode = std::fs::metadata(&path).unwrap().ino();
    owner.bump(&read).unwrap();
    let (next, after) = (std::fs::read(&path).unwrap(), owner.watermark().clone());
    drop(owner);
    assert_ne!(before, after);
    assert_eq!(
        std::fs::metadata(&path).unwrap().ino(),
        inode,
        "the bump writes the recorded file in place"
    );
    let changed: Vec<usize> = (0..previous.len() / 128)
        .filter(|&slot| previous[128 * slot..][..128] != next[128 * slot..][..128])
        .collect();
    assert_eq!(changed, [1], "the bump rewrites the shard record's slot");
    let load = || FileLog::new(path.clone()).unwrap().load();
    for (bytes, expected) in [(&previous, &before), (&next, &after)] {
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(&load().unwrap(), expected);
    }
    let at = 128 * changed[0];
    let mut torn = previous.clone();
    torn[at..at + 32].copy_from_slice(&next[at..at + 32]);
    std::fs::write(&path, &torn).unwrap();
    assert_eq!(
        load().map_err(|error| error.kind()),
        Err(std::io::ErrorKind::InvalidData)
    );
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn file_log_reload_replaces_the_file_and_keeps_the_new_one_for_in_place_raises() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    use super::store::{FileLog, Watermark, WatermarkLog};

    let directory = fresh_directory("watermark-reload");
    let path = directory.join("mark");
    let reload = |path: &std::path::Path| {
        FileLog::new(path.to_path_buf())
            .unwrap()
            .reload()
            .map_err(|error| error.kind())
    };
    assert_eq!(reload(&path), Err(std::io::ErrorKind::NotFound));
    FileLog::new(path.clone())
        .unwrap()
        .record(&Watermark::default())
        .unwrap();
    let store = seeded();
    let read = Client::open(store.clone(), FileLog::new(path.clone()).unwrap())
        .unwrap()
        .read::<ShardRecord>(Key::Shard(shard()))
        .unwrap();
    let (held, read_file) = (
        std::fs::read(&path).unwrap(),
        std::fs::File::open(&path).unwrap(),
    );
    let mut owner = Client::open(store.clone(), FileLog::new(path.clone()).unwrap()).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), held);
    assert_eq!(
        read_file.metadata().unwrap().nlink(),
        0,
        "the file the open read"
    );
    let inode = std::fs::metadata(&path).unwrap().ino();
    owner.bump(&read).unwrap();
    let next = std::fs::read(&path).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().ino(), inode);
    let changed: Vec<usize> = (0..held.len() / 128)
        .filter(|&slot| held[128 * slot..][..128] != next[128 * slot..][..128])
        .collect();
    assert_eq!(changed, [1], "the bump rewrites the shard record's slot");
    assert_eq!(
        &FileLog::new(path.clone()).unwrap().load().unwrap(),
        owner.watermark()
    );
    drop(owner);

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(reload(&path), Err(std::io::ErrorKind::InvalidData));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let link = directory.join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(reload(&link).is_err(), "a linked log");
    let fifo_path = directory.join("fifo");
    let fifo = std::ffi::CString::new(fifo_path.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    assert_eq!(reload(&fifo_path), Err(std::io::ErrorKind::InvalidData));
    assert_eq!(std::fs::read(&path).unwrap(), next);
    std::fs::remove_dir_all(&directory).unwrap();
}

/// `create_shard` refuses a shard record that does not encode before it creates any page: a spare equal to the
/// active volume returns [`StoreError::Codec`], no page commits, and a scheduled `Unavailable` arm waits for the
/// next read.
#[test]
fn create_shard_checks_its_record_first() {
    let store = Shared::new();
    let mut creator = client(&store);
    let onto_active = ShardRecord {
        spare: Some((record().active, Host::new(SPARE).unwrap())),
        ..record()
    };
    store.schedule(Arm::Unavailable);
    assert_eq!(
        creator.create_shard(onto_active).map(|_| ()),
        Err(StoreError::Codec(CodecError::Field))
    );
    assert_eq!(store.0.borrow().commit_count(&Key::Page(shard(), 0)), 0);
    assert_eq!(
        creator.read::<ShardRecord>(Key::Shard(shard())).map(|_| ()),
        Err(StoreError::Unavailable)
    );
}

/// A store holding, under `page`, bytes no page codec decodes at the first version and the empty page at the
/// second, as a page first written in a format this build does not read and then rewritten leaves it.
fn undecodable_then_empty(page: Key) -> Shared {
    let store = Shared::new();
    let garbage = Write::Create(vec![0xFF; 8]);
    let rewrite = Write::Exact {
        expect: Version::FIRST,
        value: CoveragePage::default().encode(),
    };
    for write in [garbage, rewrite] {
        assert!(matches!(
            store.0.borrow_mut().write(&page, &write),
            Outcome::Committed(_)
        ));
    }
    store
}

/// `create_shard`'s `# Errors` section gives [`StoreError::Regression`] when a page whose create is refused reads
/// below the mark the client holds for it. The check read that returns the page's first version under a mark at
/// the second is below the mark by its version alone, also when the older bytes do not decode: the call returns
/// [`Regression::Value`], withdraws the client and leaves the shard record uncreated.
#[test]
fn create_shard_regresses_on_a_page_below_its_held_mark_whose_bytes_do_not_decode() {
    let page = Key::Page(shard(), 0);
    let store = undecodable_then_empty(page);
    let mut host = client(&store);
    let read = host.read::<CoveragePage>(page).unwrap();
    assert_eq!(Some(read.version()), Version::FIRST.next());
    // The page's create takes the first arm and its check read the second.
    store.schedule(Arm::Pass);
    store.schedule(Arm::StaleCurrentRead);
    assert_eq!(
        host.create_shard(record()).map(drop),
        Err(StoreError::Regression(Regression::Value(page)))
    );
    withdrawn(&mut host);
    assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), 0);
}

/// The sibling without the held mark: a client that never observed the page finds the same undecodable first
/// version as a page another writer changed, refuses on the page's condition and stays admitted.
#[test]
fn create_shard_refuses_an_undecodable_page_it_holds_no_mark_for() {
    let page = Key::Page(shard(), 0);
    let store = undecodable_then_empty(page);
    let mut host = client(&store);
    // The page's create takes the first arm and its check read the second.
    store.schedule(Arm::Pass);
    store.schedule(Arm::StaleCurrentRead);
    assert_eq!(
        host.create_shard(record()).map(drop),
        Err(StoreError::Refused(Refusal::Condition))
    );
    assert!(host.read::<CoveragePage>(page).is_ok());
    assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), 0);
}

/// A store that, once it has refused a write of the record `garbled` names, returns that record at its current
/// version with bytes no record codec decodes: the store reused a version for another value.
struct GarblesAfterRefusal {
    store: Shared,
    garbled: Key,
    refused: bool,
}

impl Store for GarblesAfterRefusal {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        let item = self.store.read(key)?;
        if !self.refused || *key != self.garbled {
            return Ok(item);
        }
        Ok(item.map(|item| Item {
            version: item.version,
            value: vec![0xFF; 8],
        }))
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let outcome = self.store.write(key, write);
        self.refused |= *key == self.garbled && matches!(outcome, Outcome::NotCommitted(_));
        outcome
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

/// Every mark the client holds was raised over bytes that decoded, so a check read that returns undecodable bytes
/// at the mark's own version holds another value at an equal version: `create_shard` returns
/// [`Regression::Value`], withdraws the client and leaves the shard record uncreated.
#[test]
fn create_shard_regresses_on_an_undecodable_page_at_its_held_mark() {
    let page = Key::Page(shard(), 0);
    let store = Shared::new();
    let garbling = GarblesAfterRefusal {
        store: store.clone(),
        garbled: page,
        refused: false,
    };
    let mut host = Client::open(garbling, MemLog::default()).unwrap();
    host.create(page, CoveragePage::default()).unwrap();
    assert_eq!(
        host.create_shard(record()).map(drop),
        Err(StoreError::Regression(Regression::Value(page)))
    );
    withdrawn(&mut host);
    assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), 0);
}

/// The sibling without the held mark: a client that holds no mark for the page finds the undecodable bytes as a
/// page another writer changed, refuses on the page's condition and stays admitted.
#[test]
fn create_shard_refuses_an_undecodable_current_page_it_holds_no_mark_for() {
    let page = Key::Page(shard(), 0);
    let store = Shared::new();
    client(&store)
        .create(page, CoveragePage::default())
        .unwrap();
    let garbling = GarblesAfterRefusal {
        store: store.clone(),
        garbled: page,
        refused: false,
    };
    let mut host = Client::open(garbling, MemLog::default()).unwrap();
    assert_eq!(
        host.create_shard(record()).map(drop),
        Err(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(
        host.read::<ShardRecord>(Key::Shard(shard())).map(drop),
        Err(StoreError::Absent)
    );
}

/// `create_shard` passes a refused page create only for an empty page at [`Version::FIRST`]: a fenced page, a page
/// with an entry, and an empty page past its first version each refuse the call on the page's condition, through a
/// client that holds no mark for the page, and the call leaves the shard record uncreated, the page as it found
/// it and the client's watermark empty.
#[test]
fn create_shard_refuses_a_written_page() {
    let page = Key::Page(shard(), 1);
    let written = [
        CoveragePage {
            fence: 1,
            ..CoveragePage::default()
        },
        CoveragePage {
            entries: vec![1],
            ..CoveragePage::default()
        },
        CoveragePage {
            saturated: true,
            ..CoveragePage::default()
        },
    ];
    for found in written {
        let store = Shared::new();
        client(&store).create(page, found.clone()).unwrap();
        let read = client(&store).read::<CoveragePage>(page).unwrap();
        assert_eq!(
            (read.value(), read.version()),
            (&found, Version::FIRST),
            "premise: the store holds the written page at its first version"
        );
        let mut creator = client(&store);
        assert_eq!(
            creator.create_shard(record()).map(drop),
            Err(StoreError::Refused(Refusal::Condition)),
            "{found:?}"
        );
        assert_eq!(
            *creator.watermark(),
            Watermark::default(),
            "the client's watermark is empty after the refused call: {found:?}"
        );
        assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), 0);
        assert_eq!(
            store.0.borrow().commit_count(&page),
            1,
            "the refused call leaves the page as it found it: {found:?}"
        );
    }
    let store = Shared::new();
    let mut host = client(&store);
    let read = host.create(page, CoveragePage::default()).unwrap();
    host.replace(&read, CoveragePage::default()).unwrap();
    let read = client(&store).read::<CoveragePage>(page).unwrap();
    assert_eq!(read.value(), &CoveragePage::default());
    assert!(
        read.version() > Version::FIRST,
        "premise: the empty page is past its first version"
    );
    let mut creator = client(&store);
    assert_eq!(
        creator.create_shard(record()).map(drop),
        Err(StoreError::Refused(Refusal::Condition)),
        "an empty page past its first version was written"
    );
    assert_eq!(
        *creator.watermark(),
        Watermark::default(),
        "the client's watermark is empty after the refusal on the rewritten page"
    );
    assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), 0);
    assert_eq!(
        store.0.borrow().commit_count(&page),
        2,
        "the refused call leaves the page as it found it"
    );
}

/// The passing sibling of [`create_shard_refuses_a_written_page`]: a page created empty at [`Version::FIRST`], as a
/// call that crashed after its page creates leaves it, passes through a new client, one that holds no mark for the
/// page. The call commits the shard record once, writes nothing over the page it passed, and leaves the client the
/// watermark of a client that created the shard record alone.
#[test]
fn create_shard_passes_an_empty_first_version_page_it_holds_no_mark_for() {
    let page = Key::Page(shard(), 1);
    let store = Shared::new();
    client(&store)
        .create(page, CoveragePage::default())
        .unwrap();
    let read = client(&store).read::<CoveragePage>(page).unwrap();
    assert_eq!(
        (read.value(), read.version()),
        (&CoveragePage::default(), Version::FIRST),
        "premise: the store holds the empty page at its first version"
    );
    assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), 0);
    let mut creator = client(&store);
    let created = creator.create_shard(record()).unwrap();
    assert_eq!(created.version(), Version::FIRST);
    let mut control = client(&Shared::new());
    control.create(Key::Shard(shard()), record()).unwrap();
    assert_eq!(
        creator.watermark(),
        control.watermark(),
        "the client holds the watermark of a client that created the shard record alone"
    );
    assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), 1);
    assert_eq!(
        store.0.borrow().commit_count(&page),
        1,
        "the call writes nothing over the page it passed"
    );
}

/// The bytes of a page stored in format `version`, built by hand from the layout: the magic, the version, the
/// fence, the saturation flag, the length of the entry bytes and the bytes. A case that plants them holds a page
/// in the format it names, whatever the encoder writes.
pub(crate) fn stored_page(version: u16, fence: u64, saturated: bool, entries: &[u8]) -> Vec<u8> {
    let mut bytes = b"PAGE".to_vec();
    bytes.extend(version.to_be_bytes());
    bytes.extend(fence.to_be_bytes());
    bytes.push(u8::from(saturated));
    bytes.extend((entries.len() as u32).to_be_bytes());
    bytes.extend(entries);
    bytes
}

/// An empty page blocks nothing under either page format, so `create_shard` passes the empty page of format 1 that
/// a build of that format created at [`Version::FIRST`], as it passes its own: it commits the shard record and
/// leaves the page's bytes as it found them. A page of format 1 that is not blank at its first version refuses the
/// call on the page's condition, as a written page of format 2 does: one that holds an entry, one under a fence
/// and one that reads saturated, each with the other two fields as the blank page has them. A predicate that read
/// the entry bytes alone would pass the last two.
#[test]
fn create_shard_passes_an_empty_first_version_page_of_format_1_and_refuses_a_written_one() {
    let page = Key::Page(shard(), 1);
    let rows = [
        (0, false, Vec::new(), true),
        (0, false, vec![1], false),
        (3, false, Vec::new(), false),
        (0, true, Vec::new(), false),
    ];
    for (fence, saturated, entries, passes) in rows {
        let store = Shared::new();
        let found = stored_page(1, fence, saturated, &entries);
        let planted = store.clone().write(&page, &Write::Create(found.clone()));
        assert!(matches!(planted, Outcome::Committed(_)), "{planted:?}");
        let created = client(&store).create_shard(record()).map(drop);
        let refused = Err(StoreError::Refused(Refusal::Condition));
        assert_eq!(created, if passes { Ok(()) } else { refused });
        let store = store.0.borrow();
        assert_eq!(
            store.commit_count(&Key::Shard(shard())),
            usize::from(passes)
        );
        assert_eq!(
            (
                store.current(&page).unwrap().value.clone(),
                store.commit_count(&page)
            ),
            (found, 1),
            "the call leaves the page as it found it"
        );
    }
}

/// PAGE-WRITES: a create of a page that names format 1 returns `Version` before any request, a replacement that
/// names format 1 over a page of format 2 breaks the page's successor rule before any request, and the same page
/// under format 2 commits. A writer that carried a format-1 page's format into the value it writes would otherwise
/// store format 1, which this build declares it never writes.
#[test]
fn a_page_that_names_format_1_is_refused_before_any_request() {
    let key = Key::Page(shard(), 0);
    let named = |format| CoveragePage {
        fence: 3,
        format,
        ..CoveragePage::default()
    };
    let refused = Err(StoreError::Codec(CodecError::Version));
    let store = Shared::new();
    let mut writer = client(&store);
    let created = writer.create(key, named(PageFormat::Prefix));
    assert_eq!(created.map(drop), refused);
    assert_eq!(store.0.borrow().requests(&key), 0);
    let read = writer.create(key, named(PageFormat::Hashed)).unwrap();
    let sent = store.0.borrow().requests(&key);
    let next = CoveragePage {
        fence: 4,
        ..named(PageFormat::Prefix)
    };
    let blocked = Err(StoreError::Successor(SuccessorRule::Blocked));
    assert_eq!(writer.replace(&read, next).map(drop), blocked);
    assert_eq!(store.0.borrow().requests(&key), sent);
    let next = CoveragePage {
        fence: 4,
        ..named(PageFormat::Hashed)
    };
    let written = writer.replace(&read, next.clone()).unwrap();
    assert_eq!(written.value(), &next);
    assert_eq!(page(&store, 0), next);
}

/// PAGE-WRITES: a replacement names the format of the page it replaces, so no caller of `replace` or `replace_all`
/// changes a stored page's format. Page 0 of a shard of two pages stands in format 1, planted as bytes. Each row
/// offers a page of format 2 over it, alone and in a batch beside a write of page 1 that the rule takes. The
/// page's successor rule refuses the offer both times, no request names page 0, the page stands as planted, and
/// page 1's write commits. The key `0, 1, ..., 31` lies on page 0 of 2 under format 1 and on page 1 under format
/// 2. The two rows under a tenure's fence, an activated session, offer the stored page's twin in format 2. A client
/// that took the saturated twin would leave a page that the next tenure's fence takes beside its valid sibling,
/// and behind that fence the versions of that key, which the stored page blocks and format 2 places on page 1,
/// would be admitted. The twin with the entry would hold that key on a page it does not lie on under format 2,
/// which the next start refuses as `Withdraw::Malformed`. The three rows under fence 3 hold the rule alone: 3 is
/// no activated session, and each of their stored pages is a format-1 page of a two-page shard that is not empty,
/// which a tenure's fence refuses as `Withdraw::Placement`, by the table of the formats, ahead of its test of the
/// fence. The last row is the offer of a writer outside a tenure that names format 2 of its own, a seal over an
/// empty page. A rule that compared the fence, the saturation and the entries alone took all six. A replacement
/// that keeps the format it read passes the rule and is refused by the encoder, as `Version`, with no request
/// either. The fence's own write converts a page that the table of the formats takes, which
/// `storage::cache::coverage::format_tests` holds.
#[test]
fn a_replacement_that_names_another_format_than_its_basis_is_refused_before_any_request() {
    // One entry in the page's layout: the key, then the interval's two bounds as little-endian words.
    let mut entry: Vec<u8> = (0u8..32).collect();
    entry.extend(3u64.to_le_bytes());
    entry.extend(5u64.to_le_bytes());
    let seal: u64 = 3 << 32;
    let tenure: u64 = seal + 2;
    assert!(
        crate::storage::Session::is_activated(tenure) && !crate::storage::Session::is_activated(3)
    );
    let rows = [
        (
            "an entry under a tenure's fence by its twin",
            (tenure, false, entry.clone()),
            (tenure, false, entry.clone()),
        ),
        (
            "a saturated page under a tenure's fence by its twin",
            (tenure, true, vec![]),
            (tenure, true, vec![]),
        ),
        (
            "a saturated page by its twin",
            (3, true, vec![]),
            (3, true, vec![]),
        ),
        (
            "an entry by its twin",
            (3, false, entry.clone()),
            (3, false, entry.clone()),
        ),
        (
            "an entry by a saturated page",
            (3, false, entry.clone()),
            (3, true, vec![]),
        ),
        (
            "an empty page by a sealed one",
            (0, false, vec![]),
            (seal, false, vec![]),
        ),
    ];
    let (zero, one) = (Key::Page(shard(), 0), Key::Page(shard(), 1));
    for (row, (fence, saturated, entries), offered) in rows {
        let store = Shared::new();
        let found = stored_page(1, fence, saturated, &entries);
        let planted = store.clone().write(&zero, &Write::Create(found.clone()));
        assert!(
            matches!(planted, Outcome::Committed(_)),
            "{row}: {planted:?}"
        );
        let mut writer = client(&store);
        let beside = writer.create(one, CoveragePage::default()).unwrap();
        let read = writer.read::<CoveragePage>(zero).unwrap();
        assert_eq!(read.value().format, PageFormat::Prefix, "{row}");
        let next = CoveragePage {
            fence: offered.0,
            saturated: offered.1,
            entries: offered.2,
            format: PageFormat::Hashed,
        };
        let sent = store.0.borrow().requests(&zero);
        let blocked = StoreError::Successor(SuccessorRule::Blocked);
        assert_eq!(
            writer.replace(&read, next.clone()).map(drop),
            Err(blocked),
            "{row}"
        );
        let kept = CoveragePage {
            fence: seal.max(read.value().fence),
            ..read.value().clone()
        };
        let version = StoreError::Codec(CodecError::Version);
        assert_eq!(writer.replace(&read, kept).map(drop), Err(version), "{row}");
        let fenced = CoveragePage {
            fence: 4,
            ..CoveragePage::default()
        };
        let written = writer.replace_all([(&read, next), (&beside, fenced.clone())]);
        let written: Vec<_> = (written.into_iter())
            .map(|written| written.map(|read| read.value().clone()))
            .collect();
        assert_eq!(written, [Err(blocked), Ok(fenced)], "{row}");
        let store = store.0.borrow();
        assert_eq!(
            store.requests(&zero),
            sent,
            "{row}: no request names the page"
        );
        let held = store.current(&zero).unwrap().value.clone();
        assert_eq!((held, store.commit_count(&zero)), (found, 1), "{row}");
    }
}

/// A write arm scheduled on a read fails the test.
#[test]
#[should_panic(expected = "scheduled on a read")]
fn write_arm_on_a_read_panics() {
    let store = seeded();
    store.schedule(Arm::DoubleWin);
    let _ = client(&store).read::<ShardRecord>(Key::Shard(shard()));
}

/// A stale-read arm scheduled on a write fails the test.
#[test]
#[should_panic(expected = "scheduled on a write")]
fn stale_arm_on_a_write_panics() {
    let store = seeded();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    store.schedule(Arm::StaleRead);
    let _ = owner.bump(&read);
}

fn tenure_session(record: &ShardRecord, epoch: u32) -> u64 {
    crate::net::ownership::session_of(record.generation.get() as u32, epoch)
}

fn suffix(record: &ShardRecord, epoch: u32, start: u64, certified: u64, end: u64) -> Suffix {
    Suffix {
        session: tenure_session(record, epoch),
        start,
        certified,
        end,
    }
}

/// [`record`] after two attempts, naming a checkpoint at the cut and each attempt's suffix after it.
fn manifest() -> ShardRecord {
    let record = ShardRecord {
        attempts: 2,
        ..record()
    };
    ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            slot: 1,
            session: tenure_session(&record, 2),
            capture: 1,
            units: 4,
        }),
        cut: 10,
        ancestry: Ancestry::new(&[
            suffix(&record, 2, 10, 14, 14),
            suffix(&record, 4, 14, 15, 16),
        ])
        .unwrap(),
        ..record
    }
}

/// Bumps `E` and appends the ancestry of `next` that the bumped tenure's session may write.
fn append_tenure(owner: &mut Client<Shared, MemLog>, next: &ShardRecord) {
    attempt(owner, OWNER).unwrap();
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let held = read.value().ancestry.as_slice().len();
    let ancestry = Ancestry::new(&next.ancestry.as_slice()[..=held]).unwrap();
    let written = ShardRecord {
        checkpoint: next.checkpoint,
        cut: next.cut,
        ancestry,
        ..*read.value()
    };
    owner.replace(&read, written).unwrap();
}

/// A store holding [`manifest`], written by the owner's bumps, its publish and each tenure's append.
fn published() -> Shared {
    let store = seeded();
    let mut owner = client(&store);
    let manifest = manifest();
    append_tenure(&mut owner, &manifest);
    append_tenure(&mut owner, &manifest);
    assert_eq!(stored(&store).1, manifest);
    store
}

fn volume_with(pairs: Vec<crate::failover::records::RecordedPair>) -> VolumeRecord {
    use crate::failover::records::{AttachmentEvent, EventKind};
    VolumeRecord {
        volume: VolumeId::new("vol-0a").unwrap(),
        state: VolumeState::Active,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout: Layout {
            units: 64,
            slots: 3,
            slot_units: 2,
            entries: 41,
        },
        next: pairs.len().max(1) as u32,
        forced: false,
        fence: 0,
        events: (1..=pairs.len().max(1) as u64)
            .map(|host| AttachmentEvent {
                seq: host as u32 - 1,
                kind: EventKind::Attach,
                host: Host::new(host).unwrap(),
                era: crate::failover::records::ERA,
                instance: None,
            })
            .collect(),
        shard: None,
        pairs,
    }
}

fn recorded(host: u64) -> crate::failover::records::RecordedPair {
    use crate::failover::identity::{Epoch, Exhid, Incarnation, Key as ReservationKey};
    crate::failover::records::RecordedPair {
        host: Host::new(host).unwrap(),
        pair: crate::failover::evidence::Pair {
            exhid: Exhid::new([host as u8; 16]).unwrap(),
            key: ReservationKey::new(
                Epoch::new(2).unwrap(),
                Incarnation::new(host as u32).unwrap(),
            ),
        },
        attach: host as u32 - 1,
        limits: None,
    }
}

pub(crate) fn other_namespace() -> crate::failover::records::Namespace {
    crate::failover::records::Namespace::new([0x22; 16]).unwrap()
}

/// A shard record of another store instance withdraws the client that reads it: after another client's bump raises
/// the record, a client that read it before the store's namespace changed refuses its next read and keeps its
/// watermark, so the check runs before the watermark observes the raised value, and a client reopened over the same
/// log refuses the same way. A shard create under another namespace refuses before any request with no commit.
#[test]
fn a_record_of_another_store_instance_withdraws_the_client() {
    let key = Key::Shard(shard());
    let store = seeded();
    let log = MemLog::default();
    let mut reader = Client::open(store.clone(), log.clone()).unwrap();
    reader.read::<ShardRecord>(key).unwrap();
    let observed = reader.watermark().clone();
    assert_ne!(observed, Watermark::default());
    attempt(&mut client(&store), OWNER).unwrap();
    let commits = store.0.borrow().commit_count(&key);
    store.0.borrow_mut().namespace = other_namespace();
    assert_eq!(
        reader.read::<ShardRecord>(key).map(drop),
        Err(StoreError::Namespace),
        "a record of another store instance is read"
    );
    assert_eq!(
        reader.watermark(),
        &observed,
        "the refused value is observed"
    );
    withdrawn(&mut reader);
    let mut reopened = Client::open(store.clone(), log).unwrap();
    assert_eq!(
        reopened.read::<ShardRecord>(key).map(drop),
        Err(StoreError::Namespace),
        "a reopened client reads a record of another store instance"
    );
    assert_eq!(reopened.watermark(), &observed);
    withdrawn(&mut reopened);
    let mut provisioner = client(&store);
    store.schedule(Arm::Unavailable);
    assert_eq!(
        provisioner.create_shard(record()).map(drop),
        Err(StoreError::Namespace)
    );
    assert_eq!(provisioner.alarm(), super::store::Alarm::Namespace);
    withdrawn(&mut provisioner);
    unused_arm(&store);
    let mut creator = client(&store);
    store.schedule(Arm::Unavailable);
    assert_eq!(
        creator.create(key, record()).map(drop),
        Err(StoreError::Namespace)
    );
    assert_eq!(creator.alarm(), super::store::Alarm::Namespace);
    withdrawn(&mut creator);
    unused_arm(&store);
    assert_eq!(store.0.borrow().commit_count(&key), commits);
    store.0.borrow_mut().namespace = super::store::sim::NAMESPACE;
    client(&store).read::<ShardRecord>(key).unwrap();

    let receipt = crate::failover::loss::tests::receipt();
    let replacement = Key::Replacement(receipt.request.shard);
    client(&store).create(replacement, receipt.clone()).unwrap();
    store.0.borrow_mut().namespace = other_namespace();
    let mut reader = client(&store);
    assert_eq!(
        reader
            .read::<crate::failover::loss::Receipt>(replacement)
            .map(drop),
        Err(StoreError::Namespace),
        "a receipt of another store instance is read"
    );
    withdrawn(&mut reader);
    let mut creator = client(&store);
    store.schedule(Arm::Unavailable);
    assert_eq!(
        creator.create(replacement, receipt).map(drop),
        Err(StoreError::Namespace)
    );
    assert_eq!(creator.alarm(), super::store::Alarm::Namespace);
    withdrawn(&mut creator);
    unused_arm(&store);
    assert_eq!(store.0.borrow().commit_count(&replacement), 1);
}

/// An exact-version shard write from a read taken before the store's namespace changed refuses before any request
/// and withdraws the client. `Client::replace`, `Client::bump`, and `Client::flip` count as writes, as does removing
/// the spare in `Client::retire`.
#[test]
fn shard_writes_refuse_a_store_of_another_namespace() {
    use crate::failover::retire::{Retirement, Role, Target, Trigger};
    type Write =
        fn(&mut Client<Shared, MemLog>, &super::store::Read<ShardRecord>) -> Result<(), StoreError>;
    fn retire(
        client: &mut Client<Shared, MemLog>,
        read: &super::store::Read<ShardRecord>,
    ) -> Result<(), StoreError> {
        let (spare, _) = read.value().spare.unwrap();
        let target = Target::of(read.value());
        let request = Retirement::new(
            read.value().shard,
            spare,
            Role::Spare,
            target,
            Trigger::Events,
        )
        .unwrap();
        client.retire(read, &request).map(drop)
    }
    let writes: [(&str, Write); 4] = [
        ("replace", |c, r| {
            c.replace(
                r,
                ShardRecord {
                    spare: None,
                    ..*r.value()
                },
            )
            .map(drop)
        }),
        ("bump", |c, r| c.bump(r).map(drop)),
        ("flip", |c, r| c.flip(r).map(drop)),
        ("retire the spare", retire),
    ];
    let key = Key::Shard(shard());
    for (what, write) in writes {
        let store = seeded();
        let mut owner = client(&store);
        let read = owner.read::<ShardRecord>(key).unwrap();
        let commits = store.0.borrow().commit_count(&key);
        store.0.borrow_mut().namespace = other_namespace();
        store.schedule(Arm::Unavailable);
        assert_eq!(
            write(&mut owner, &read),
            Err(StoreError::Namespace),
            "{what}"
        );
        assert_eq!(owner.alarm(), super::store::Alarm::Namespace, "{what}");
        unused_arm(&store);
        withdrawn(&mut owner);
        assert_eq!(store.0.borrow().commit_count(&key), commits, "{what}");
    }
}

/// A volume record names no namespace, so no check of the value tells its store instance. Two stores of two
/// namespaces hold one volume key at one version and value, and the reads of the two compare equal. A client of
/// the second store refuses the first store's read with no request sent and withdraws, whether the first store's
/// client holds the read from its own acknowledged create or from a read of the store, and the second store
/// commits nothing. The first store's own client then commits the same read. That holds over every other namespace;
/// three pairs are its examples. In the first the first store stays as the double made it and the second store's
/// namespace differs from it in every byte. In the other two the namespaces differ in the last byte alone and in the
/// first byte alone, so an instance that kept a part of a namespace's sixteen bytes takes one of those pairs for
/// one store.
#[test]
fn a_read_that_names_no_namespace_is_refused_through_a_client_of_another_store_instance() {
    let volume = volume_with(Vec::new());
    let key = Key::Volume(volume.volume);
    let next = VolumeRecord {
        shard: Some(shard()),
        ..volume.clone()
    };
    let base = other_namespace();
    let beside = |byte: usize| {
        let mut bytes = base.bytes();
        bytes[byte] ^= 1;
        crate::failover::records::Namespace::new(bytes).unwrap()
    };
    let pairs = [
        ("every byte", None, base),
        ("the last byte alone", Some(base), beside(15)),
        ("the first byte alone", Some(base), beside(0)),
    ];
    let origins = [
        ("its own acknowledged create", false),
        ("its read of the store", true),
    ];
    type Crossing = fn(
        &mut Client<Shared, MemLog>,
        &super::store::Read<VolumeRecord>,
        VolumeRecord,
    ) -> Result<(), StoreError>;
    let calls: [(&str, Crossing); 2] = [
        ("replace", |client, read, next| {
            client.replace(read, next).map(drop)
        }),
        ("replace_all", |client, read, next| {
            let mut written = client.replace_all([(read, next)]);
            assert_eq!(written.len(), 1, "one result for one pair");
            written.remove(0).map(drop)
        }),
    ];
    for ((pair, from, to), (call, write)) in pairs
        .into_iter()
        .flat_map(|pair| calls.map(|call| (pair, call)))
    {
        let seen = origins.map(|(origin, reread)| {
            let (first, second) = (Shared::new(), Shared::new());
            if let Some(from) = from {
                first.0.borrow_mut().namespace = from;
            }
            second.0.borrow_mut().namespace = to;
            let (mut own, mut other) = (client(&first), client(&second));
            let created = own.create(key, volume.clone()).unwrap();
            let read = if reread {
                own.read::<VolumeRecord>(key).unwrap()
            } else {
                created
            };
            let held = other.create(key, volume.clone()).unwrap();
            assert!(
                read == held,
                "premise, {origin}: both stores hold the key at one version and value"
            );
            let asked = second.0.borrow().asked();
            let refused = write(&mut other, &read, next.clone());
            let sent = second.0.borrow().asked() - asked;
            let crossed = (
                refused,
                other.alarm(),
                sent,
                second.0.borrow().commit_count(&key),
            );
            let through_own = write(&mut own, &read, next.clone());
            (
                origin,
                crossed,
                (through_own, first.0.borrow().commit_count(&key)),
            )
        });
        let refused = (
            Err(StoreError::Namespace),
            super::store::Alarm::Namespace,
            0,
            1,
        );
        assert_eq!(
            seen,
            origins.map(|(origin, _)| (origin, refused, (Ok(()), 2))),
            "two namespaces that differ in {pair}, {call}, for each origin of the first store's read: the second \
             store's client on it, its alarm behind it, the requests it sent and the commits of the key in the \
             second store; then the first store's own client on the same read and the commits of the key in the \
             first store"
        );
    }
}

/// A directory's instance holds its device and its inode apart, each in full: a directory of the same inode on
/// another device, one of another inode on the same device, one whose device and inode are exchanged, and one
/// that differs in the highest bit of its device or of its inode each differ from it.
#[test]
fn a_directory_s_instance_tells_its_device_and_its_inode_apart() {
    use super::store::Instance;
    let instance = Instance::directory(1, 7);
    assert_eq!(instance, Instance::directory(1, 7));
    for other in [
        Instance::directory(2, 7),
        Instance::directory(1, 8),
        Instance::directory(7, 1),
        Instance::directory(1 | (1 << 63), 7),
        Instance::directory(1, 7 | (1 << 63)),
    ] {
        assert_ne!(instance, other);
    }
}

/// An instance holds its class: the directory of device 1 and inode 7 and the namespace whose sixteen bytes are
/// those two words, big-endian, are two instances, so a read of a store directory never passes for a read of a
/// table whose namespace holds the directory's bytes.
#[test]
fn a_directory_s_instance_differs_from_the_instance_of_a_namespace_of_its_sixteen_bytes() {
    use super::store::Instance;
    let mut bytes = [0; 16];
    bytes[..8].copy_from_slice(&1u64.to_be_bytes());
    bytes[8..].copy_from_slice(&7u64.to_be_bytes());
    let namespace = crate::failover::records::Namespace::new(bytes).unwrap();
    assert_ne!(Instance::directory(1, 7), Instance::of(namespace));
}

/// Under each unknown-outcome arm, a bump, a consolidating publish and a certified raise leave the stored value
/// exactly the prior or the next value, leave the watermark unchanged, and the next bump keeps every manifest
/// field.
#[test]
fn unknown_writes_conserve_the_manifest() {
    type Write = fn(&ShardRecord) -> ShardRecord;
    let writes: [(&str, Write); 3] = [
        ("bump", |r| ShardRecord {
            attempts: r.attempts + 1,
            ..*r
        }),
        ("publish", |r| ShardRecord {
            checkpoint: Some(NamedCheckpoint {
                session: tenure_session(r, 4),
                capture: 0,
                ..r.checkpoint.unwrap()
            }),
            cut: 14,
            ancestry: Ancestry::new(&[suffix(r, 4, 14, 16, 16)]).unwrap(),
            ..*r
        }),
        ("certify", |r| ShardRecord {
            ancestry: Ancestry::new(&[suffix(r, 2, 10, 14, 14), suffix(r, 4, 14, 16, 18)]).unwrap(),
            ..*r
        }),
    ];
    for (name, write) in writes {
        for arm in UNKNOWN {
            let store = published();
            let mut owner = client(&store);
            let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            let before = owner.watermark().clone();
            let (prior, next) = (*read.value(), write(read.value()));
            store.schedule(arm);
            let result = match name {
                "bump" => owner.bump(&read).map(drop),
                _ => owner.replace(&read, next).map(drop),
            };
            assert_eq!(result, Err(StoreError::Unknown), "{name} {arm:?}");
            assert_eq!(owner.watermark(), &before, "{name} {arm:?}");
            let (_, now) = stored(&store);
            let expected = if committed(arm) { next } else { prior };
            assert_eq!(now, expected, "{name} {arm:?}");
            let mut again = client(&store);
            let bumped = attempt(&mut again, OWNER).unwrap();
            let kept = bumped.committed().value();
            assert_eq!(
                ShardRecord {
                    attempts: expected.attempts,
                    ..*kept
                },
                expected,
                "{name} {arm:?}: the bump keeps every manifest field"
            );
        }
    }
}

/// A replace of a shard record over the simulated store.
type Replace = fn(
    &mut Client<Shared, MemLog>,
    &Read<ShardRecord>,
    ShardRecord,
) -> Result<Read<ShardRecord>, StoreError>;

/// Asserts that `replace` refuses `next` over `read` by `rule` before any request: the unavailable arm scheduled
/// before the call is still pending after it.
#[track_caller]
fn refuses_by_rule(
    store: &Shared,
    owner: &mut Client<Shared, MemLog>,
    read: &Read<ShardRecord>,
    next: ShardRecord,
    rule: SuccessorRule,
    replace: Replace,
) {
    store.schedule(Arm::Unavailable);
    assert_eq!(
        replace(owner, read, next).map(drop),
        Err(StoreError::Successor(rule)),
        "{next:?}"
    );
    unused_arm(store);
}

/// Negative control for the manifest successor rule: a replace without [`Record::succeeds`] issues its request for
/// a successor that lowers the cut under an unchanged checkpoint, so the call returns the scheduled unknown outcome
/// where the rule refuses `Checkpoint` before any request.
#[test]
#[should_panic(expected = "left: Err(Unknown)\n right: Err(Successor(Checkpoint))")]
fn negative_control_a_replace_without_the_successor_rule_issues_a_request_for_a_lowered_cut() {
    let store = published();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let lowered = ShardRecord {
        cut: 9,
        ..*read.value()
    };
    refuses_by_rule(
        &store,
        &mut owner,
        &read,
        lowered,
        SuccessorRule::Checkpoint,
        Client::replace_without_successor_rule,
    );
}

/// Each manifest successor rule refuses through [`Client::replace`] before any request, with the commit count
/// unchanged.
#[test]
fn immutable_manifest_fields_refuse_before_any_request() {
    let key = Key::Shard(shard());
    let store = published();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(key).unwrap();
    let current = *read.value();
    let commits = store.0.borrow().commit_count(&key);
    let refused = [
        (
            ShardRecord {
                namespace: other_namespace(),
                ..current
            },
            SuccessorRule::Namespace,
        ),
        (ShardRecord { cut: 9, ..current }, SuccessorRule::Checkpoint),
        (
            ShardRecord { cut: 11, ..current },
            SuccessorRule::Checkpoint,
        ),
        (
            ShardRecord {
                checkpoint: None,
                cut: 0,
                ancestry: Ancestry::default(),
                ..current
            },
            SuccessorRule::Checkpoint,
        ),
        (
            ShardRecord {
                ancestry: Ancestry::default(),
                ..current
            },
            SuccessorRule::Ancestry,
        ),
        (
            ShardRecord {
                ancestry: Ancestry::new(&[
                    suffix(&current, 2, 10, 13, 14),
                    suffix(&current, 4, 14, 15, 16),
                ])
                .unwrap(),
                ..current
            },
            SuccessorRule::Ancestry,
        ),
        (
            ShardRecord {
                generation: ShardGeneration::new(4).unwrap(),
                ..current
            },
            SuccessorRule::Tenure,
        ),
        (
            ShardRecord {
                attempts: ATTEMPTS_MAX + 1,
                ..current
            },
            SuccessorRule::Tenure,
        ),
        (
            ShardRecord {
                attempts: 1 << 31,
                ..current
            },
            SuccessorRule::Tenure,
        ),
        (
            ShardRecord {
                attempts: u32::MAX,
                ..current
            },
            SuccessorRule::Tenure,
        ),
    ];
    for (next, rule) in refused {
        refuses_by_rule(&store, &mut owner, &read, next, rule, Client::replace);
    }
    let unstorable = ShardRecord {
        ancestry: Ancestry::new(&[
            suffix(&current, 2, 10, 14, 14),
            suffix(&current, 4, 14, 15, crate::storage::LSN_LIMIT + 2),
        ])
        .unwrap(),
        ..current
    };
    let asked = store.0.borrow().asked();
    assert_eq!(
        owner.replace(&read, unstorable).map(drop),
        Err(StoreError::Codec(CodecError::Field)),
        "the client refuses a successor whose suffix ends past LSN_LIMIT + 1"
    );
    assert_eq!(
        (
            store.0.borrow().asked(),
            store.0.borrow().commit_count(&key)
        ),
        (asked, commits),
        "no request reached the store"
    );
    attempt(&mut owner, OWNER).unwrap();
    let bumped = owner.read::<ShardRecord>(key).unwrap();
    let commits = store.0.borrow().commit_count(&key);
    let current = *bumped.value();
    let overlapping = ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            session: tenure_session(&current, 6),
            capture: 0,
            ..current.checkpoint.unwrap()
        }),
        cut: 16,
        ancestry: Ancestry::new(&[suffix(&current, 6, 15, 17, 17)]).unwrap(),
        ..current
    };
    store.schedule(Arm::Unavailable);
    assert_eq!(
        owner.replace(&bumped, overlapping).map(drop),
        Err(StoreError::Successor(SuccessorRule::Ancestry)),
        "a later session appended inside the history the cut drops"
    );
    unused_arm(&store);
    assert_eq!(store.0.borrow().commit_count(&key), commits);
    let later = ShardRecord {
        ancestry: Ancestry::new(&[suffix(&current, 6, 16, 17, 17)]).unwrap(),
        ..overlapping
    };
    let appended = owner.replace(&bumped, later).unwrap();
    let consolidated = ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            capture: 1,
            ..later.checkpoint.unwrap()
        }),
        cut: 17,
        ancestry: Ancestry::default(),
        ..later
    };
    let consolidated = owner.replace(&appended, consolidated).unwrap();
    let inside = |record: &ShardRecord, epoch| ShardRecord {
        ancestry: Ancestry::new(&[suffix(record, epoch, 16, 18, 18)]).unwrap(),
        ..*record
    };
    let commits = store.0.borrow().commit_count(&key);
    store.schedule(Arm::Unavailable);
    assert_eq!(
        owner
            .replace(&consolidated, inside(consolidated.value(), 6))
            .map(drop),
        Err(StoreError::Successor(SuccessorRule::Ancestry)),
        "a continuation inside the history the checkpoint covers"
    );
    unused_arm(&store);
    attempt(&mut owner, OWNER).unwrap();
    let next_tenure = owner.read::<ShardRecord>(key).unwrap();
    store.schedule(Arm::Unavailable);
    assert_eq!(
        owner
            .replace(&next_tenure, inside(next_tenure.value(), 8))
            .map(drop),
        Err(StoreError::Successor(SuccessorRule::Ancestry)),
        "a later session inside the history the checkpoint covers"
    );
    unused_arm(&store);
    assert_eq!(store.0.borrow().commit_count(&key), commits + 1);
}

/// The longest `Shared` shard record, which names a standby, and the maximal volume record commit; a successor of
/// the full chain that drops its oldest suffix to append a fifth refuses with `Ancestry` before any request and keeps the
/// stored record; and a store whose limit is one byte short of the shard record rejects the write.
#[test]
fn records_at_their_caps_commit_under_the_item_limit() {
    use crate::failover::attachments::InstanceId;
    use crate::failover::records::{
        ERA, EventKind, MAX_CHAIN, MAX_EVENTS, MAX_REGISTRANTS, SHARD_MAX, VOLUME_MAX,
    };
    let named = ShardRecord {
        standby: Some(Host::new(SPARE).unwrap()),
        ..record()
    };
    let store = Shared::new();
    client(&store).create_shard(named).unwrap();
    let mut owner = client(&store);
    let current = ShardRecord {
        attempts: MAX_CHAIN as u32,
        ..named
    };
    let full: Vec<_> = (0..MAX_CHAIN as u64)
        .map(|at| {
            suffix(
                &current,
                2 + 2 * at as u32,
                10 + 4 * at,
                12 + 4 * at,
                14 + 4 * at,
            )
        })
        .collect();
    let next = ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            slot: 1,
            session: tenure_session(&current, 2),
            capture: 1,
            units: 4,
        }),
        cut: 10,
        ancestry: Ancestry::new(&full).unwrap(),
        ..current
    };
    assert_eq!(next.encode().len(), SHARD_MAX);
    for _ in 0..MAX_CHAIN {
        append_tenure(&mut owner, &next);
    }
    assert_eq!(stored(&store).1, next);
    attempt(&mut owner, OWNER).unwrap();
    let at_cap = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let (version, held) = stored(&store);
    let commits = store.0.borrow().commit_count(&Key::Shard(shard()));
    let mut five = full.clone();
    five.push(suffix(&current, 10, 26, 26, 28));
    let truncated = ShardRecord {
        ancestry: Ancestry::new(&five[1..]).unwrap(),
        ..held
    };
    store.schedule(Arm::Unavailable);
    assert_eq!(
        owner.replace(&at_cap, truncated).map(drop),
        Err(StoreError::Successor(SuccessorRule::Ancestry)),
        "a chain at its cap truncates its oldest suffix"
    );
    unused_arm(&store);
    assert_eq!(stored(&store), (version, held));
    assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), commits);
    let mut volume = volume_with((1..=MAX_REGISTRANTS as u64).map(recorded).collect());
    for host in MAX_REGISTRANTS as u64 + 1..=MAX_EVENTS as u64 {
        volume.push(EventKind::Attach, Host::new(host).unwrap(), ERA);
    }
    for event in &mut volume.events {
        event.instance = InstanceId::new(&format!("i-{:017x}", event.host.get()));
    }
    assert_eq!(volume.encode().len(), 947);
    let key = Key::Volume(volume.volume);
    let unnamed = owner.create(key, volume.clone()).unwrap();
    assert_eq!(
        *client(&store).read::<VolumeRecord>(key).unwrap().value(),
        volume
    );
    let named_volume = VolumeRecord {
        shard: Some(shard()),
        ..volume
    };
    assert_eq!(named_volume.encode().len(), 951);
    owner.replace(&unnamed, named_volume.clone()).unwrap();
    assert_eq!(
        *client(&store).read::<VolumeRecord>(key).unwrap().value(),
        named_volume
    );
    let limits = crate::failover::records::StatedLimits {
        slots: core::num::NonZeroU64::new(64).unwrap(),
        payload_units: core::num::NonZeroU64::new(4096).unwrap(),
        reserve_units: core::num::NonZeroU64::new(1).unwrap(),
        chunk_len: NonZeroU32::new(65536).unwrap(),
        encoding: crate::storage::device::BlockWrite::Atomic,
        largest_units: NonZeroU32::new(17).unwrap(),
        admitted: true,
    };
    let mut stating = VolumeRecord {
        volume: VolumeId::new("vol-0e").unwrap(),
        ..named_volume.clone()
    };
    for pair in &mut stating.pairs {
        pair.limits = Some(limits);
    }
    assert_eq!(stating.encode().len(), VOLUME_MAX);
    let key = Key::Volume(stating.volume);
    owner.create(key, stating.clone()).unwrap();
    assert_eq!(
        *client(&store).read::<VolumeRecord>(key).unwrap().value(),
        stating
    );
    let narrow = Shared::new();
    narrow.0.borrow_mut().limit = SHARD_MAX - 1;
    let paged = ShardRecord {
        page_cap: NonZeroU32::new(SHARD_MAX as u32 - 1).unwrap(),
        ..named
    };
    assert_eq!(paged.encode().len(), SHARD_MAX);
    assert_eq!(
        client(&narrow).create_shard(paged).map(drop),
        Err(StoreError::Refused(Refusal::Rejected))
    );
}

/// Eight recorded pairs commit at the volume record's maximum; a ninth refuses through [`Client::replace`] before
/// any request, with zero commits past the create, and no pair leaves without a fence raise.
#[test]
fn recorded_pairs_at_their_cap_refuse_another_attach_and_keep_every_pair() {
    use crate::failover::records::MAX_REGISTRANTS;
    let store = Shared::new();
    let mut reconciler = client(&store);
    let volume = volume_with((1..=MAX_REGISTRANTS as u64).map(recorded).collect());
    let key = Key::Volume(volume.volume);
    let read = reconciler.create(key, volume.clone()).unwrap();
    let mut ninth = volume.clone();
    ninth.push(
        crate::failover::records::EventKind::Attach,
        Host::new(9).unwrap(),
        crate::failover::records::ERA,
    );
    ninth.pairs.push(recorded(9));
    store.schedule(Arm::Unavailable);
    assert_eq!(
        reconciler.replace(&read, ninth).map(drop),
        Err(StoreError::Codec(CodecError::Length))
    );
    unused_arm(&store);
    let mut dropped = volume.clone();
    dropped.pairs.remove(0);
    assert_eq!(
        reconciler.replace(&read, dropped.clone()).map(drop),
        Err(StoreError::Successor(SuccessorRule::Pairs))
    );
    assert_eq!(store.0.borrow().commit_count(&key), 1);
    dropped.fence = crate::net::ownership::session_of(1, 2);
    reconciler.replace(&read, dropped).unwrap();
    assert_eq!(store.0.borrow().commit_count(&key), 2);
}

/// A volume record holding an attachment event of an era below [`MIN_ERA`] fails [`Client::create`] and
/// [`Client::replace`] before any request, with the commit count unchanged, and one at the floor commits.
///
/// [`MIN_ERA`]: crate::failover::records::MIN_ERA
#[test]
fn an_event_below_the_era_floor_refuses_before_any_request() {
    use crate::failover::records::MIN_ERA;
    let store = Shared::new();
    let mut reconciler = client(&store);
    let mut old = volume_with(Vec::new());
    old.events[0].era = MIN_ERA - 1;
    let key = Key::Volume(old.volume);
    store.schedule(Arm::Unavailable);
    assert_eq!(
        reconciler.create(key, old.clone()).map(drop),
        Err(StoreError::Codec(CodecError::Field))
    );
    unused_arm(&store);
    old.events[0].era = MIN_ERA;
    let read = reconciler.create(key, old.clone()).unwrap();
    let mut next = old;
    next.push(next.events[0].kind, next.events[0].host, MIN_ERA - 1);
    store.schedule(Arm::Unavailable);
    assert_eq!(
        reconciler.replace(&read, next).map(drop),
        Err(StoreError::Codec(CodecError::Field))
    );
    unused_arm(&store);
    assert_eq!(store.0.borrow().commit_count(&key), 1);
}

/// A [`MemLog`] that counts the log writes made through it.
#[derive(Clone, Default)]
pub(crate) struct Counted {
    pub(crate) log: MemLog,
    pub(crate) writes: std::rc::Rc<std::cell::Cell<usize>>,
}

impl WatermarkLog for Counted {
    fn load(&self) -> std::io::Result<Watermark> {
        self.log.load()
    }

    fn record(&mut self, mark: &Watermark) -> std::io::Result<()> {
        self.writes.set(self.writes.get() + 1);
        self.log.record(mark)
    }
}

/// The keys of the shard's first `pages` coverage pages, after creating the shard with that many pages.
fn paged(store: &Shared, pages: u16) -> Vec<Key> {
    client(store)
        .create_shard(ShardRecord {
            pages: NonZeroU16::new(pages).unwrap(),
            ..record()
        })
        .unwrap();
    (0..pages).map(|page| Key::Page(shard(), page)).collect()
}

/// Raises `key`'s page to its next version through a client of its own, so another client's next read of it
/// raises its mark.
pub(crate) fn advance(store: &Shared, key: Key) {
    let mut writer = client(store);
    let read = writer.read::<CoveragePage>(key).unwrap();
    let next = CoveragePage {
        fence: read.value().fence + 1,
        ..read.value().clone()
    };
    writer.replace(&read, next).unwrap();
}

/// A batched read or write makes every mark its results raised durable with one log write before it returns, and a
/// batch that raises no mark writes nothing.
#[test]
fn batched_calls_make_their_raised_marks_durable_with_one_log_write() {
    let store = Shared::new();
    let keys = paged(&store, 4);
    let log = Counted::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    let opened = log.writes.get();
    let reads: Vec<_> = owner
        .read_all::<CoveragePage>(&keys)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    assert_eq!(log.writes.get(), opened + 1, "four new marks, one write");
    assert_eq!(&log.log.held(), owner.watermark());
    assert!(
        owner
            .read_all::<CoveragePage>(&keys)
            .iter()
            .all(Result::is_ok)
    );
    assert_eq!(log.writes.get(), opened + 1, "unchanged marks, no write");
    let written = owner.replace_all(reads.iter().map(|read| {
        let next = CoveragePage {
            fence: 5,
            ..read.value().clone()
        };
        (read, next)
    }));
    assert!(written.iter().all(Result::is_ok));
    assert_eq!(log.writes.get(), opened + 2, "four raised marks, one write");
    assert_eq!(&log.log.held(), owner.watermark());
}

/// Each 16-key `read_all_resent` call persists its raised marks in one journal write before returning. A refused
/// key fails alone. Each key after a regressed key returns `Withdrawn` and raises no mark.
#[test]
fn a_call_of_sixteen_shard_records_logs_its_raised_marks_beside_a_refused_key_and_ahead_of_a_regression()
 {
    fn call(
        survey: &mut Client<Shared, Journal>,
        keys: &[Key],
    ) -> Vec<Result<Version, StoreError>> {
        let mut clock = || None;
        let mut resends = Resends::timed(16, (0, 10_000_000), &mut clock);
        let bytes = crate::failover::records::SINGLE_REACH_LEN;
        let read = survey.read_all_resent::<ShardRecord>(keys, bytes, &mut resends);
        read.into_iter()
            .map(|read| read.map(|read| read.version()))
            .collect()
    }
    let store = Shared::new();
    let shards: Vec<Shard> = (1..=16).map(|number| Shard::new(number).unwrap()).collect();
    for &shard in &shards {
        seed_shard(&store, ShardRecord { shard, ..record() });
    }
    let keys: Vec<Key> = shards.iter().map(|&shard| Key::Shard(shard)).collect();
    let bump = |at: usize| {
        let mut owner = client(&store);
        let read = owner.read::<ShardRecord>(keys[at]).unwrap();
        owner.bump(&read).unwrap();
    };
    let journal = Journal::default();
    let mut survey = Client::open(store.clone(), journal.clone()).unwrap();
    let first = Version::FIRST;
    let second = first.next().unwrap();
    assert_eq!(call(&mut survey, &keys), vec![Ok(first); 16]);
    journal.take();

    bump(2);
    bump(9);
    (0..5).for_each(|_| store.schedule(Arm::Pass));
    store.schedule(Arm::Unavailable);
    let mut expected = vec![Ok(first); 16];
    (expected[2], expected[9]) = (Ok(second), Ok(second));
    expected[5] = Err(StoreError::Unavailable);
    assert_eq!(call(&mut survey, &keys), expected, "the refused key alone");
    let writes = journal.take();
    assert_eq!(writes.len(), 1, "one log write at the call's return");
    let (raised, mark) = &writes[0];
    assert_eq!(raised.as_deref(), Some(&[keys[2], keys[9]][..]));
    let version = |mark: &Watermark, at: usize| mark.shard_mark(shards[at]).map(|held| held.0);
    assert_eq!([version(mark, 2), version(mark, 9)], [Some(second); 2]);
    assert_eq!(&journal.log.held(), survey.watermark());

    [1, 4, 12].into_iter().for_each(bump);
    (0..9).for_each(|_| store.schedule(Arm::Pass));
    store.schedule(Arm::StaleCurrentRead);
    let mut expected = vec![Ok(first); 9];
    [1, 2, 4]
        .into_iter()
        .for_each(|at| expected[at] = Ok(second));
    expected.push(Err(StoreError::Regression(Regression::Value(keys[9]))));
    expected.resize(16, Err(StoreError::Withdrawn));
    assert_eq!(call(&mut survey, &keys), expected, "a regression at key 9");
    assert_eq!(survey.alarm(), super::store::Alarm::Regression);
    let writes = journal.take();
    assert_eq!(writes.len(), 1, "one log write behind the regression");
    let (raised, mark) = &writes[0];
    assert_eq!(raised.as_deref(), Some(&[keys[1], keys[4]][..]));
    let held = journal.log.held();
    assert_eq!([version(&held, 1), version(&held, 4)], [Some(second); 2]);
    assert_eq!(
        version(mark, 12),
        Some(first),
        "a key behind the regression"
    );
}

/// `Grouped` records each `read_all` and `write_all` call's keys and the value of `taken` at entry.
struct Grouped {
    store: Shared,
    calls: GroupedCalls,
    taken: std::rc::Rc<std::cell::Cell<usize>>,
    reversed: bool,
}

type GroupedCalls = std::rc::Rc<std::cell::RefCell<Vec<(Vec<Key>, usize)>>>;

impl Grouped {
    fn over(store: &Shared, reversed: bool) -> Self {
        Self {
            store: store.clone(),
            calls: std::rc::Rc::default(),
            taken: std::rc::Rc::default(),
            reversed,
        }
    }

    fn order(&self, len: usize) -> Vec<usize> {
        let mut order: Vec<usize> = (0..len).collect();
        if self.reversed {
            order.reverse();
        }
        order
    }
}

impl Store for Grouped {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.store.read(key)
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        let call = (keys.to_vec(), self.taken.get());
        self.calls.borrow_mut().push(call);
        let mut items = vec![Err(Unavailable); keys.len()];
        let mut served = Vec::new();
        for at in self.order(keys.len()) {
            if served.contains(&keys[at]) {
                advance(&self.store, keys[at]);
            }
            served.push(keys[at]);
            items[at] = self.store.read(&keys[at]);
        }
        items
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.store.write(key, write)
    }

    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        let keys = writes.iter().map(|(key, _)| *key).collect();
        self.calls.borrow_mut().push((keys, self.taken.get()));
        let mut outcomes = vec![Outcome::Unknown; writes.len()];
        for at in self.order(writes.len()) {
            outcomes[at] = self.store.write(&writes[at].0, &writes[at].1);
        }
        outcomes
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

/// A call that names page 0 twice reaches the store as two calls with one write of page 0 each, and the first pair
/// commits under either order in which the store applies a call's writes.
#[test]
fn a_key_named_twice_in_one_call_is_written_in_two_store_calls_and_its_first_pair_commits() {
    for reversed in [false, true] {
        let store = Shared::new();
        let keys = paged(&store, 3);
        let grouped = Grouped::over(&store, reversed);
        let calls = std::rc::Rc::clone(&grouped.calls);
        let mut owner = Client::open(grouped, MemLog::default()).unwrap();
        let reads: Vec<_> = owner
            .read_all::<CoveragePage>(&keys)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        calls.borrow_mut().clear();
        let fenced = |read: &Read<CoveragePage>, by: u64| CoveragePage {
            fence: read.value().fence + by,
            ..read.value().clone()
        };
        let (first, second) = (fenced(&reads[0], 1), fenced(&reads[0], 2));
        let written = owner.replace_all([
            (&reads[1], fenced(&reads[1], 1)),
            (&reads[0], first.clone()),
            (&reads[2], fenced(&reads[2], 1)),
            (&reads[0], second),
        ]);
        let results: Vec<Result<(), StoreError>> =
            written.into_iter().map(|result| result.map(drop)).collect();
        let condition = Err(StoreError::Refused(Refusal::Condition));
        assert_eq!(results, [Ok(()), Ok(()), Ok(()), condition], "{reversed}");
        assert_eq!(page(&store, 0), first, "{reversed}");
        assert_eq!(owner.alarm(), super::store::Alarm::Clear, "{reversed}");
        let issued: Vec<Vec<Key>> = (calls.borrow().iter())
            .map(|(keys, _)| keys.clone())
            .collect();
        assert_eq!(
            issued,
            [vec![keys[1], keys[0], keys[2]], vec![keys[0]]],
            "{reversed}"
        );
    }
}

/// A call that reads page 0 twice reaches the store as two calls with one read of page 0 each, and both reads
/// return the same version under either order in which the store serves a call's reads.
#[test]
fn a_key_named_twice_in_one_call_is_read_in_two_store_calls() {
    for reversed in [false, true] {
        let store = Shared::new();
        let keys = paged(&store, 3);
        let grouped = Grouped::over(&store, reversed);
        let calls = std::rc::Rc::clone(&grouped.calls);
        let mut owner = Client::open(grouped, MemLog::default()).unwrap();
        let read = owner.read_all::<CoveragePage>(&[keys[1], keys[0], keys[2], keys[0]]);
        let versions: Vec<_> = (read.iter())
            .map(|result| result.as_ref().map(Read::version).map_err(|&error| error))
            .collect();
        assert!(
            versions.iter().all(Result::is_ok),
            "{reversed}: {versions:?}"
        );
        assert_eq!(versions[1], versions[3], "{reversed}");
        assert_eq!(owner.alarm(), super::store::Alarm::Clear, "{reversed}");
        let issued: Vec<Vec<Key>> = (calls.borrow().iter())
            .map(|(keys, _)| keys.clone())
            .collect();
        assert_eq!(
            issued,
            [vec![keys[1], keys[0], keys[2]], vec![keys[0]]],
            "{reversed}"
        );
    }
}

/// For 40 page writes, `replace_all` enters its three store calls after the caller's iterator has yielded 16, 32,
/// and 40 pairs, respectively.
#[test]
fn a_batch_takes_its_pairs_from_the_caller_one_group_at_a_time() {
    let store = Shared::new();
    let keys = paged(&store, 40);
    let grouped = Grouped::over(&store, false);
    let (calls, taken) = (
        std::rc::Rc::clone(&grouped.calls),
        std::rc::Rc::clone(&grouped.taken),
    );
    let mut owner = Client::open(grouped, MemLog::default()).unwrap();
    let reads: Vec<_> = owner
        .read_all::<CoveragePage>(&keys)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    calls.borrow_mut().clear();
    let written = owner.replace_all(reads.iter().map(|read| {
        taken.set(taken.get() + 1);
        let next = CoveragePage {
            fence: 5,
            ..read.value().clone()
        };
        (read, next)
    }));
    assert!(written.iter().all(Result::is_ok));
    let seen: Vec<(usize, usize)> = (calls.borrow().iter())
        .map(|(keys, taken)| (keys.len(), *taken))
        .collect();
    assert_eq!(seen, [(AT_ONCE, 16), (AT_ONCE, 32), (8, 40)]);
}

#[test]
fn a_regression_in_the_first_store_call_of_a_batch_withdraws_the_pairs_of_the_next_with_no_request()
{
    let store = Shared::new();
    let keys = paged(&store, 17);
    let grouped = Grouped::over(&store, false);
    let calls = std::rc::Rc::clone(&grouped.calls);
    let mut owner = Client::open(grouped, MemLog::default()).unwrap();
    let reads: Vec<_> = owner
        .read_all::<CoveragePage>(&keys)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    calls.borrow_mut().clear();
    advance(&store, keys[0]);
    store.schedule(Arm::DoubleWin);
    let asked = store.0.borrow().requests(&keys[16]);
    let written = owner.replace_all(reads.iter().map(|read| {
        let next = CoveragePage {
            fence: 5,
            ..read.value().clone()
        };
        (read, next)
    }));
    let results: Vec<Result<(), StoreError>> =
        written.into_iter().map(|result| result.map(drop)).collect();
    let mut expected = vec![Err(StoreError::Regression(Regression::Value(keys[0])))];
    expected.extend([Err(StoreError::Unknown); 15]);
    expected.push(Err(StoreError::Withdrawn));
    assert_eq!(results, expected);
    let sizes: Vec<usize> = calls.borrow().iter().map(|(keys, _)| keys.len()).collect();
    assert_eq!(sizes, [AT_ONCE], "one store call of writes");
    assert_eq!(store.0.borrow().requests(&keys[16]), asked);
}

#[test]
fn a_read_group_that_is_not_sent_counts_no_unavailable_read() {
    let store = Shared::new();
    let keys = paged(&store, 2);
    let mut owner = client(&store);
    advance(&store, keys[0]);
    owner.read::<CoveragePage>(keys[0]).unwrap();
    store.schedule(Arm::StaleCurrentRead);
    let asked = store.0.borrow().requests(&keys[1]);
    let results =
        owner.read_until::<CoveragePage>(&[keys[0], keys[0], keys[1]], usize::MAX, |read| {
            matches!(read, Err(StoreError::Withdrawn))
        });
    let results: Vec<Result<(), StoreError>> =
        results.into_iter().map(|result| result.map(drop)).collect();
    let regression = Err(StoreError::Regression(Regression::Value(keys[0])));
    assert_eq!(results, [regression, Err(StoreError::Withdrawn)]);
    assert_eq!(store.0.borrow().requests(&keys[1]), asked);
    let unavailable = owner.outcomes().total(super::store::Tallied::Unavailable);
    assert_eq!(unavailable, 0, "the keys of the group that was not sent");
}

#[test]
fn a_single_call_makes_its_raised_mark_durable_with_one_log_write() {
    let store = seeded();
    let key = Key::Shard(shard());
    let log = Counted::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    let opened = log.writes.get();
    let read = owner.read::<ShardRecord>(key).unwrap();
    assert_eq!(log.writes.get(), opened + 1, "a new mark, one write");
    assert!(owner.read::<ShardRecord>(key).is_ok());
    assert_eq!(log.writes.get(), opened + 1, "an unchanged mark, no write");
    owner.bump(&read).unwrap();
    assert_eq!(log.writes.get(), opened + 2, "a raised mark, one write");
    assert_eq!(&log.log.held(), owner.watermark());
    let failing = MemLog::default();
    let mut reader = Client::open(store, failing.clone()).unwrap();
    let held = failing.held();
    failing.fail.set(true);
    assert_eq!(
        reader.read::<ShardRecord>(key).map(|_| ()),
        Err(StoreError::Log),
        "a raised mark the log fails to record returns no value"
    );
    assert_eq!(failing.held(), held);
    failing.fail.set(false);
    withdrawn(&mut reader);
}

/// A regression inside a batch withdraws the client: the results before it return with their raised marks durable,
/// and every later key returns [`StoreError::Withdrawn`].
#[test]
fn a_regression_inside_a_batch_keeps_the_earlier_results_and_withdraws() {
    let store = Shared::new();
    let keys = paged(&store, 3);
    advance(&store, keys[1]);
    let log = MemLog::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    owner.read::<CoveragePage>(keys[1]).unwrap();
    advance(&store, keys[0]);
    store.schedule(Arm::Pass);
    store.schedule(Arm::StaleCurrentRead);
    let results = owner.read_all::<CoveragePage>(&keys);
    assert_eq!(
        results[0].as_ref().map(|read| read.version()),
        Ok(Version::new(2).unwrap())
    );
    assert_eq!(
        results[1].as_ref().map(|_| ()),
        Err(&StoreError::Regression(Regression::Value(keys[1])))
    );
    assert_eq!(results[2].as_ref().map(|_| ()), Err(&StoreError::Withdrawn));
    assert_eq!(&log.held(), owner.watermark(), "page 0's raise is durable");
    assert_eq!(
        owner.alarm(),
        super::store::Alarm::Regression,
        "the batch's successful log write keeps the regression"
    );
    withdrawn(&mut owner);
}

/// A failed log write withdraws the client and fails every result of the batch that raised a mark, reads and
/// acknowledged writes alike; a result whose mark was already held returns its value.
#[test]
fn a_failed_log_write_fails_every_batched_result_that_raised_a_mark() {
    let store = Shared::new();
    let keys = paged(&store, 2);
    let log = MemLog::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    owner.read::<CoveragePage>(keys[1]).unwrap();
    advance(&store, keys[0]);
    let held = log.held();
    log.fail.set(true);
    let results = owner.read_all::<CoveragePage>(&keys);
    assert_eq!(results[0].as_ref().map(|_| ()), Err(&StoreError::Log));
    assert!(results[1].is_ok(), "page 1's mark was held");
    assert_eq!(log.held(), held);
    log.fail.set(false);
    withdrawn(&mut owner);

    let log = MemLog::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    let reads: Vec<_> = owner
        .read_all::<CoveragePage>(&keys)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    log.fail.set(true);
    let written = owner.replace_all(reads.iter().map(|read| {
        let next = CoveragePage {
            fence: 9,
            ..read.value().clone()
        };
        (read, next)
    }));
    assert!(written.iter().all(|result| result == &Err(StoreError::Log)));
    for at in 0..2 {
        assert_eq!(page(&store, at).fence, 9, "page {at} committed");
    }
    log.fail.set(false);
    withdrawn(&mut owner);
}

/// A file-log raise of marks the file holds rewrites their slots in place with one sync; a crash during it leaves
/// each slot's previous or new bytes, and every such mix loads. A raise that brings several new marks replaces the
/// file whole, so the marks still fill a prefix of its slots.
#[test]
fn file_log_raises_held_marks_in_place_and_records_new_marks_whole() {
    use std::os::unix::fs::MetadataExt;

    use super::store::FileLog;

    let directory = fresh_directory("watermark-batch");
    let path = directory.join("mark");
    FileLog::new(path.clone())
        .unwrap()
        .record(&Watermark::default())
        .unwrap();
    let store = Shared::new();
    let keys = paged(&store, 4);
    let mut owner = Client::open(store.clone(), FileLog::new(path.clone()).unwrap()).unwrap();
    let inode = || std::fs::metadata(&path).unwrap().ino();
    let load = || FileLog::new(path.clone()).unwrap().load().unwrap();
    let opened = inode();
    let reads: Vec<_> = owner
        .read_all::<CoveragePage>(&keys)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    assert_ne!(inode(), opened, "four new marks replace the file whole");
    assert_eq!(&load(), owner.watermark());
    let (previous, before, recorded) = (
        std::fs::read(&path).unwrap(),
        owner.watermark().clone(),
        inode(),
    );
    let written = owner.replace_all(reads.iter().map(|read| {
        let next = CoveragePage {
            fence: 5,
            ..read.value().clone()
        };
        (read, next)
    }));
    assert!(written.iter().all(Result::is_ok));
    assert_eq!(inode(), recorded, "held marks rise in place");
    let (next, after) = (std::fs::read(&path).unwrap(), owner.watermark().clone());
    drop(owner);
    let changed: Vec<usize> = (0..previous.len() / 128)
        .filter(|&slot| previous[128 * slot..][..128] != next[128 * slot..][..128])
        .collect();
    assert_eq!(changed.len(), keys.len(), "one slot per raised mark");
    for subset in 0..1usize << changed.len() {
        let mut bytes = previous.clone();
        for (bit, &slot) in changed.iter().enumerate() {
            if subset >> bit & 1 == 1 {
                bytes[128 * slot..][..128].copy_from_slice(&next[128 * slot..][..128]);
            }
        }
        std::fs::write(&path, &bytes).unwrap();
        let loaded = load();
        if subset == 0 {
            assert_eq!(loaded, before);
        } else if subset + 1 == 1 << changed.len() {
            assert_eq!(loaded, after);
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// A batch that reads one key twice and then fails its log write fails both results: the second read observed the
/// mark the first raised, and the log holds neither.
#[test]
fn a_failed_log_write_fails_every_result_of_a_raised_key_in_the_batch() {
    let store = Shared::new();
    let keys = paged(&store, 1);
    advance(&store, keys[0]);
    let log = MemLog::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    let held = log.held();
    log.fail.set(true);
    let results = owner.read_all::<CoveragePage>(&[keys[0], keys[0]]);
    assert_eq!(
        results
            .iter()
            .map(|result| result.as_ref().map(|_| ()))
            .collect::<Vec<_>>(),
        [Err(&StoreError::Log), Err(&StoreError::Log)]
    );
    assert_eq!(log.held(), held);
    log.fail.set(false);
    withdrawn(&mut owner);
}

/// [`Client::read_until`] ends its reads at the result its caller refuses. The caller refuses the third of eighteen
/// pages, whose first sixteen are one store call: the thirteen behind it in that call each receive one request,
/// whose answer the client drops, the two of the next call receive none, the results of the three keys shown
/// return, and one log write records the marks the second and third reads raised, the first page's mark being held
/// from an earlier read (the first row). A client that reads every key ahead of its caller fails the two last
/// counts, and one that reads a key a call fails the thirteen.
/// Where that one log write fails, each result of a raised key answers the log's error, the refused one among them,
/// the held page's result returns its value, the log keeps what it held and the client is withdrawn (the second
/// row). A read that returns no value is shown to the caller as any result is: the caller refuses it, the
/// error returns in its place, and with no mark raised no log write is made (the third row).
#[test]
fn read_until_ends_at_the_refused_result_and_records_the_marks_raised_with_one_log_write() {
    let log_error = Err(StoreError::Log);
    let unavailable = Err(StoreError::Unavailable);
    for (row, fails, faulted, answered, writes) in [
        ("the log records", false, false, &[Ok(()); 3][..], 1),
        (
            "the log fails",
            true,
            false,
            &[Ok(()), log_error, log_error],
            1,
        ),
        (
            "an error is refused",
            false,
            true,
            &[Ok(()), unavailable],
            0,
        ),
    ] {
        let store = Shared::new();
        let keys = paged(&store, 18);
        let log = Counted::default();
        let mut owner = Client::open(store.clone(), log.clone()).unwrap();
        owner.read::<CoveragePage>(keys[0]).unwrap();
        let (opened, held) = (log.writes.get(), log.log.held());
        let asked = |key: &Key| store.0.borrow().requests(key);
        let unread: Vec<u64> = keys.iter().map(asked).collect();
        if faulted {
            store.schedule(Arm::Pass);
            store.schedule(Arm::Unavailable);
        }
        log.log.fail.set(fails);
        let mut shown = 0;
        let results = owner.read_until::<CoveragePage>(&keys, usize::MAX, |read| {
            shown += 1;
            read.is_err() || shown == 3
        });
        log.log.fail.set(false);
        assert_eq!(
            results
                .iter()
                .map(|result| result.as_ref().map(|_| ()).map_err(|&error| error))
                .collect::<Vec<_>>(),
            answered,
            "{row}: the results of the keys read"
        );
        assert_eq!(
            shown,
            answered.len(),
            "{row}: the results shown to the caller"
        );
        for at in shown..keys.len() {
            let (requests, place) = match at < AT_ONCE {
                true => (
                    1,
                    "in the refused result's store call, receives one request",
                ),
                false => (0, "in the next store call, receives no request"),
            };
            assert_eq!(
                asked(&keys[at]),
                unread[at] + requests,
                "{row}: key {at}, {place}"
            );
        }
        assert_eq!(log.writes.get(), opened + writes, "{row}: the log writes");
        if fails {
            assert_eq!(log.log.held(), held, "{row}: the log keeps what it held");
            withdrawn(&mut owner);
        } else {
            assert_eq!(&log.log.held(), owner.watermark(), "{row}");
        }
    }
}

/// A regression in the middle of a batched write withdraws the client: the earlier write returns with its mark
/// durable, the regressed write returns the regression, and the later write, issued in the same store call,
/// commits at the store and returns [`StoreError::Unknown`] with its mark left at the read's version.
#[test]
fn a_regression_inside_a_write_batch_keeps_the_earlier_results_and_withdraws() {
    struct Misreports(Shared, Key);
    impl Store for Misreports {
        fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
            self.0.read(key)
        }
        fn write(&mut self, key: &Key, write: &Write) -> Outcome {
            match self.0.write(key, write) {
                Outcome::Committed(version) if *key == self.1 => {
                    Outcome::Committed(Version::new(version.get() + 1).unwrap())
                }
                outcome => outcome,
            }
        }
        fn namespace(&self) -> crate::failover::records::Namespace {
            self.0.namespace()
        }

        fn request_us(&self) -> Option<u64> {
            self.0.request_us()
        }
    }
    let store = Shared::new();
    let keys = paged(&store, 3);
    let log = MemLog::default();
    let mut owner = Client::open(Misreports(store.clone(), keys[1]), log.clone()).unwrap();
    let reads: Vec<_> = owner
        .read_all::<CoveragePage>(&keys)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    let written = owner.replace_all(reads.iter().map(|read| {
        let next = CoveragePage {
            fence: 5,
            ..read.value().clone()
        };
        (read, next)
    }));
    assert_eq!(
        written[0].as_ref().map(|read| read.version()),
        Ok(Version::new(2).unwrap())
    );
    assert_eq!(
        written[1].as_ref().map(|_| ()),
        Err(&StoreError::Regression(Regression::Value(keys[1])))
    );
    assert_eq!(written[2].as_ref().map(|_| ()), Err(&StoreError::Unknown));
    assert_eq!(
        page(&store, 2).fence,
        5,
        "page 2's write reached the store with its call"
    );
    assert_eq!(&log.held(), owner.watermark(), "page 0's raise is durable");
    assert_eq!(
        owner.alarm(),
        super::store::Alarm::Regression,
        "the batch's successful log write keeps the regression"
    );
}

/// The boundary of the in-place raise: two new marks record the file whole, and one new mark with held marks rises
/// in place, where every mix of the written slots' previous and new bytes loads.
#[test]
fn file_log_records_two_new_marks_whole_and_raises_one_new_mark_in_place() {
    use std::os::unix::fs::MetadataExt;

    use super::store::FileLog;

    let directory = fresh_directory("watermark-boundary");
    let path = directory.join("mark");
    FileLog::new(path.clone())
        .unwrap()
        .record(&Watermark::default())
        .unwrap();
    let store = Shared::new();
    let keys = paged(&store, 3);
    let mut owner = Client::open(store.clone(), FileLog::new(path.clone()).unwrap()).unwrap();
    let inode = || std::fs::metadata(&path).unwrap().ino();
    let load = || FileLog::new(path.clone()).unwrap().load().unwrap();
    let opened = inode();
    assert!(
        owner
            .read_all::<CoveragePage>(&keys[..2])
            .iter()
            .all(Result::is_ok)
    );
    assert_ne!(inode(), opened, "two new marks replace the file whole");
    assert_eq!(&load(), owner.watermark());
    advance(&store, keys[0]);
    advance(&store, keys[1]);
    let (previous, before, recorded) = (
        std::fs::read(&path).unwrap(),
        owner.watermark().clone(),
        inode(),
    );
    assert!(
        owner
            .read_all::<CoveragePage>(&keys)
            .iter()
            .all(Result::is_ok)
    );
    assert_eq!(
        inode(),
        recorded,
        "one new mark and two held marks rise in place"
    );
    let (next, after) = (std::fs::read(&path).unwrap(), owner.watermark().clone());
    drop(owner);
    let changed: Vec<usize> = (0..previous.len() / 128)
        .filter(|&slot| previous[128 * slot..][..128] != next[128 * slot..][..128])
        .collect();
    assert_eq!(changed.len(), 3, "two held slots and the next free slot");
    for subset in 0..1usize << changed.len() {
        let mut bytes = previous.clone();
        for (bit, &slot) in changed.iter().enumerate() {
            if subset >> bit & 1 == 1 {
                bytes[128 * slot..][..128].copy_from_slice(&next[128 * slot..][..128]);
            }
        }
        std::fs::write(&path, &bytes).unwrap();
        let loaded = load();
        if subset == 0 {
            assert_eq!(loaded, before);
        } else if subset + 1 == 1 << changed.len() {
            assert_eq!(loaded, after);
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// [`published`] over a record that names [`SPARE`] as its standby.
pub(crate) fn published_standby() -> Shared {
    let store = Shared::new();
    let named = ShardRecord {
        standby: Some(Host::new(SPARE).unwrap()),
        ..record()
    };
    client(&store).create_shard(named).unwrap();
    let mut owner = client(&store);
    append_tenure(&mut owner, &manifest());
    append_tenure(&mut owner, &manifest());
    store
}

/// The takeover of [`published_standby`]'s record by its standby [`SPARE`] under the read's own target.
fn take_over(
    client: &mut Client<Shared, MemLog>,
    read: &super::store::Read<ShardRecord>,
) -> Result<Bumped, StoreError> {
    client.take_over(
        read,
        crate::failover::retire::Target::of(read.value()),
        Host::new(SPARE).unwrap(),
    )
}

/// The takeover CAS writes the read record with the standby as owner, `E + 1` and no standby, and keeps the shard,
/// `g`, the active volume, the named checkpoint, its cut, the ancestry, the spare, `B`, `C_page` and the namespace;
/// its witness names the successor, so the session it activates is the successor's tenure `(g, 2E + 2)`. A second
/// takeover over the same read refuses on its condition, and the unknown arms adopt nothing and leave the stored
/// value at the prior or the next value. A takeover of a record one attempt below `ATTEMPTS_MAX` commits one write,
/// which leaves `E = ATTEMPTS_MAX`.
#[test]
fn a_takeover_keeps_the_manifest_and_changes_only_owner_attempts_and_standby() {
    let store = published_standby();
    let mut successor = client(&store);
    let read = successor.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let prior = *read.value();
    let taken = take_over(&mut successor, &read).unwrap();
    let expected = ShardRecord {
        owner: Host::new(SPARE).unwrap(),
        attempts: prior.attempts + 1,
        standby: None,
        ..prior
    };
    assert_eq!(*taken.committed().value(), expected);
    assert_eq!(stored(&store).1, expected);
    assert_eq!(
        (taken.owner(), taken.attempt()),
        (expected.owner, prior.attempts)
    );
    let session = crate::storage::Session::activate(taken).unwrap();
    assert_eq!(
        session.get(),
        tenure_session(&prior, 2 * prior.attempts + 2)
    );
    assert_eq!(
        session.target(),
        crate::failover::retire::Target::of(&expected)
    );
    assert_eq!(
        take_over(&mut client(&store), &read).map(drop),
        Err(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(stored(&store).1, expected);

    for arm in UNKNOWN {
        let store = published_standby();
        let mut successor = client(&store);
        let read = successor.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let prior = *read.value();
        let before = successor.watermark().clone();
        store.schedule(arm);
        assert_eq!(
            take_over(&mut successor, &read).map(drop),
            Err(StoreError::Unknown),
            "{arm:?}"
        );
        assert_eq!(successor.watermark(), &before, "{arm:?}");
        let next = ShardRecord {
            owner: Host::new(SPARE).unwrap(),
            attempts: prior.attempts + 1,
            standby: None,
            ..prior
        };
        assert_eq!(
            stored(&store).1,
            if committed(arm) { next } else { prior },
            "{arm:?}"
        );
    }

    let key = Key::Shard(shard());
    let store = Shared::new();
    let last = ShardRecord {
        attempts: ATTEMPTS_MAX - 1,
        standby: Some(Host::new(SPARE).unwrap()),
        ..record()
    };
    client(&store).create_shard(last).unwrap();
    let mut successor = client(&store);
    let read = successor.read::<ShardRecord>(key).unwrap();
    let commits = store.0.borrow().commit_count(&key);
    let taken = take_over(&mut successor, &read).unwrap();
    let expected = ShardRecord {
        owner: Host::new(SPARE).unwrap(),
        attempts: ATTEMPTS_MAX,
        standby: None,
        ..last
    };
    assert_eq!(*taken.committed().value(), expected);
    assert_eq!(store.0.borrow().commit_count(&key), commits + 1);
    assert_eq!(stored(&store).1, expected);
}

/// A takeover over a read taken before the owner published a newer checkpoint at the same `(g, owner, E)` and
/// standby refuses on its exact-version condition, and the store keeps the owner's record: the CAS conditions on the
/// version, not only on the target.
#[test]
fn a_takeover_on_a_read_before_a_publish_refuses() {
    let key = Key::Shard(shard());
    let store = published_standby();
    let mut successor = client(&store);
    let old = successor.read::<ShardRecord>(key).unwrap();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(key).unwrap();
    let named = read.value().checkpoint.unwrap();
    let republished = ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            capture: named.capture + 1,
            ..named
        }),
        ..*read.value()
    };
    let committed = owner.replace(&read, republished).unwrap();
    assert_eq!(
        crate::failover::retire::Target::of(&republished),
        crate::failover::retire::Target::of(old.value())
    );
    assert_eq!(
        take_over(&mut successor, &old).map(drop),
        Err(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(stored(&store), (committed.version(), republished));
}

/// A takeover refuses before any request for a host the record does not name as standby, an attached owner included,
/// as `Stale(Target)`, and for a read of another store instance as `Namespace`, which withdraws the client, so its
/// next takeover refuses `Withdrawn`. The scheduled unavailable arms stay unused and the commit count is unchanged.
#[test]
fn a_takeover_refuses_an_unnamed_host_and_another_store_instance_before_any_request() {
    let key = Key::Shard(shard());
    let store = published_standby();
    let mut successor = client(&store);
    let read = successor.read::<ShardRecord>(key).unwrap();
    let target = crate::failover::retire::Target::of(read.value());
    let commits = store.0.borrow().commit_count(&key);
    for unnamed in [SPARE + 1, OWNER] {
        store.schedule(Arm::Unavailable);
        assert_eq!(
            successor
                .take_over(&read, target, Host::new(unnamed).unwrap())
                .map(drop),
            Err(StoreError::Stale(crate::failover::retire::Stale::Target)),
            "{unnamed}"
        );
        unused_arm(&store);
    }
    store.0.borrow_mut().namespace = other_namespace();
    store.schedule(Arm::Unavailable);
    assert_eq!(
        take_over(&mut successor, &read).map(drop),
        Err(StoreError::Namespace)
    );
    assert_eq!(successor.alarm(), super::store::Alarm::Namespace);
    unused_arm(&store);
    assert_eq!(
        take_over(&mut successor, &read).map(drop),
        Err(StoreError::Withdrawn)
    );
    assert_eq!(store.0.borrow().commit_count(&key), commits);
}

/// A withdrawn client refuses each tenure writer `Withdrawn` before its own refusal. In service, the same client and
/// read refuse each call on its own rule before any request: a bump at `ATTEMPTS_MAX` `AttemptsExhausted`; a takeover
/// there by a host the record does not name, and one by the named standby at an earlier target, `Stale(Target)`; a
/// designation of the owner `Stale(Target)`; a flip of the record, which names no spare, `Flip(NoSpare)`; and the
/// retirement of the active volume at an earlier target `Stale(Target)`. After the client is withdrawn, each call
/// returns `Withdrawn`. Each group leaves its scheduled unavailable arm unused and no write commits.
#[test]
fn a_withdrawn_client_refuses_each_tenure_writer_before_its_own_refusal() {
    use crate::failover::flip::FlipRefusal;
    use crate::failover::retire::{Retirement, Role, Stale, Target, Trigger};
    let key = Key::Shard(shard());
    let store = Shared::new();
    let (owner, spare) = (Host::new(OWNER).unwrap(), Host::new(SPARE).unwrap());
    client(&store)
        .create_shard(ShardRecord {
            attempts: ATTEMPTS_MAX,
            spare: None,
            standby: Some(spare),
            ..record()
        })
        .unwrap();
    let mut writer = client(&store);
    let read = writer.read::<ShardRecord>(key).unwrap();
    let target = Target::of(read.value());
    let earlier = Target {
        attempts: ATTEMPTS_MAX - 1,
        ..target
    };
    let unnamed = Host::new(SPARE + 1).unwrap();
    let retirement = Retirement::new(
        read.value().shard,
        read.value().active,
        Role::Active,
        earlier,
        Trigger::Events,
    )
    .unwrap();
    let calls = |writer: &mut Client<Shared, MemLog>| {
        [
            writer.bump(&read).map(drop),
            writer.take_over(&read, target, unnamed).map(drop),
            writer.take_over(&read, earlier, spare).map(drop),
            writer.designate(&read, target, owner).map(drop),
            writer.flip(&read).map(drop),
            writer.retire(&read, &retirement).map(drop),
            writer
                .supersede(&read, read.value().active, owner)
                .map(drop),
        ]
    };
    let commits = store.0.borrow().commit_count(&key);
    let stale = Err(StoreError::Stale(Stale::Target));
    store.schedule(Arm::Unavailable);
    assert_eq!(
        calls(&mut writer),
        [
            Err(StoreError::AttemptsExhausted),
            stale,
            stale,
            stale,
            Err(StoreError::Flip(FlipRefusal::NoSpare)),
            stale,
            Err(StoreError::Flip(FlipRefusal::Shared)),
        ]
    );
    unused_arm(&store);
    store.0.borrow_mut().namespace = other_namespace();
    assert_eq!(
        writer.read::<ShardRecord>(key).map(drop),
        Err(StoreError::Namespace)
    );
    store.schedule(Arm::Unavailable);
    assert_eq!(calls(&mut writer), [Err(StoreError::Withdrawn); 7]);
    unused_arm(&store);
    assert_eq!(store.0.borrow().commit_count(&key), commits);
}

fn bumped_witness(store: &Shared) -> (Client<Shared, MemLog>, Enrolled, crate::storage::Session) {
    let mut writer = client(store);
    let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let bumped = writer.bump(&read).unwrap();
    let enrolled = bumped.enrolled();
    let session = crate::storage::Session::activate(bumped).expect("a session");
    (writer, enrolled, session)
}

#[test]
fn the_label_writes_refuse_before_any_request_and_a_withdrawn_client_refuses_first() {
    use crate::failover::records::{Label, LabelState};
    use crate::failover::retire::{Stale, Target};
    use crate::storage::FormatId;
    let (own, other) = (FormatId([1; 16]), FormatId([2; 16]));
    let labelled = |attempts: u32, label: Option<Label>| ShardRecord {
        attempts,
        label,
        ..instance_reach(record())
    };
    let pending = Some(Label {
        state: LabelState::Pending,
        id: own,
    });
    let committed = Some(Label {
        state: LabelState::Committed,
        id: own,
    });
    let key = Key::Shard(shard());
    let stale = Err(StoreError::Stale(Stale::Target));
    for held in [None, pending, committed] {
        let store = planted(&labelled(1, held));
        let (mut writer, enrolled, session) = bumped_witness(&store);
        let elsewhere = ShardRecord {
            active: VolumeId::new("vol-0c").unwrap(),
            ..labelled(1, held)
        };
        let (_, foreign, _) = bumped_witness(&planted(&elsewhere));
        assert_eq!(
            Target::of(foreign.read().value()),
            session.target(),
            "premise: the foreign witness names the session's (g, owner, E) on another active volume"
        );
        let calls = |writer: &mut Client<Shared, MemLog>| {
            [
                writer.label_pending(&foreign, &session, own).map(drop),
                writer.label_commit(&foreign, &session, own).map(drop),
                writer.label_commit(&enrolled, &session, other).map(drop),
            ]
        };
        let commits = store.0.borrow().commit_count(&key);
        store.schedule(Arm::Unavailable);
        assert_eq!(
            calls(&mut writer),
            [stale; 3],
            "{held:?}: a witness of another tenure, and a commit of another ID"
        );
        if held == committed {
            let over = writer.label_pending(&enrolled, &session, other);
            assert_eq!(
                over.map(drop),
                stale,
                "a pending write over a committed label"
            );
        }
        if held.is_none() {
            let unlabelled = writer.label_commit(&enrolled, &session, own);
            assert_eq!(unlabelled.map(drop), stale, "a commit over no label");
        }
        unused_arm(&store);
        store.0.borrow_mut().namespace = other_namespace();
        assert_eq!(
            writer.read::<ShardRecord>(key).map(drop),
            Err(StoreError::Namespace)
        );
        store.schedule(Arm::Unavailable);
        assert_eq!(calls(&mut writer), [Err(StoreError::Withdrawn); 3]);
        unused_arm(&store);
        assert_eq!(store.0.borrow().commit_count(&key), commits, "{held:?}");
    }
}

#[test]
fn a_confirmed_shard_witness_holds_the_committed_version_and_a_refused_or_lost_write_returns_none()
{
    let key = Key::Shard(shard());
    let store = planted(&instance_reach(record()));
    let mut confirming = client(&store);
    let read = confirming.read::<ShardRecord>(key).unwrap();
    let commits = store.0.borrow().commit_count(&key);
    let witness = confirming.confirm_shard(&read).unwrap();
    let stored = client(&store).read::<ShardRecord>(key).unwrap();
    assert_ne!(stored.version(), read.version(), "the store committed");
    assert_eq!(
        (
            witness.read().version(),
            *witness.read().value(),
            store.0.borrow().commit_count(&key)
        ),
        (stored.version(), *read.value(), commits + 1),
        "the witness holds the version of the store's one commit, over the value it read"
    );
    assert_eq!(
        confirming.confirm_shard(&read).map(drop),
        Err(StoreError::Refused(Refusal::Condition)),
        "a confirmation at the version the first one moved is refused and returns no witness"
    );
    assert_eq!(store.0.borrow().commit_count(&key), commits + 1);
    let store = planted(&instance_reach(record()));
    let commits = store.0.borrow().commit_count(&key);
    let contender = store.clone();
    let hook = hooked(&store, key, Point::AfterWrite, move || {
        let seen = client(&contender).read::<ShardRecord>(key).unwrap();
        let moved = ShardRecord {
            attempts: seen.value().attempts + 1,
            ..*seen.value()
        };
        let write = Write::Exact {
            expect: seen.version(),
            value: moved.encode(),
        };
        let outcome = contender.clone().write(&key, &write);
        assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
    });
    let mut confirming = Client::open(hook, MemLog::default()).unwrap();
    let read = confirming.read::<ShardRecord>(key).unwrap();
    let witness = confirming.confirm_shard(&read).unwrap();
    let landed: Vec<_> = (store.0.borrow().versions(&key)[commits..].iter())
        .map(|item| item.version)
        .collect();
    assert_eq!(
        landed.len(),
        2,
        "premise: the contender commits behind the confirming write and ahead of its reply"
    );
    assert_eq!(
        (witness.read().version(), *witness.read().value()),
        (landed[0], *read.value()),
        "the witness holds the version of its own commit while the store holds a later one"
    );
    let stored = client(&store).read::<ShardRecord>(key).unwrap();
    assert_eq!(
        (stored.version(), stored.value().attempts),
        (landed[1], read.value().attempts + 1),
        "the store holds the contender's record, which differs from the one the witness holds"
    );
    for arm in UNKNOWN {
        let store = planted(&instance_reach(record()));
        let mut confirming = client(&store);
        let read = confirming.read::<ShardRecord>(key).unwrap();
        let commits = store.0.borrow().commit_count(&key);
        store.schedule(arm);
        assert_eq!(
            confirming.confirm_shard(&read).map(drop),
            Err(StoreError::Unknown),
            "{arm:?}: a lost reply returns no witness"
        );
        assert_eq!(
            store.0.borrow().commit_count(&key),
            commits + usize::from(committed(arm)),
            "{arm:?}: the arm's own commit"
        );
    }
}

#[test]
fn each_label_write_refuses_its_own_guard_before_any_request_and_a_moved_version_refuses_its_condition()
 {
    use crate::failover::records::{Label, LabelState};
    use crate::failover::retire::Stale;
    use crate::storage::FormatId;
    let own = FormatId([1; 16]);
    let key = Key::Shard(shard());
    let label = |state| Some(Label { state, id: own });
    let single = |attempts: u32, label: Option<Label>| ShardRecord {
        attempts,
        label,
        ..instance_reach(record())
    };
    let shared = ShardRecord {
        attempts: 1,
        ..record()
    };
    let zero = planted(&single(0, None));
    let mut confirming = client(&zero);
    let read = confirming.read::<ShardRecord>(key).unwrap();
    let at_zero = confirming.confirm_shard(&read).unwrap();
    let (_, _, session) = bumped_witness(&planted(&single(0, None)));
    let commits = zero.0.borrow().commit_count(&key);
    zero.schedule(Arm::Unavailable);
    assert_eq!(
        confirming.label_pending(&at_zero, &session, own).map(drop),
        Err(StoreError::Stale(Stale::Target)),
        "a pending write at E = 0 refuses at the tenure check: no session names E = 0"
    );
    unused_arm(&zero);
    assert_eq!(zero.0.borrow().commit_count(&key), commits, "E = 0");
    for (case, planted_record, commit) in [
        ("a pending write on a shared record", shared, false),
        (
            "a commit of the same ID over its committed label",
            single(1, label(LabelState::Committed)),
            true,
        ),
    ] {
        let store = planted(&planted_record);
        let (mut writer, enrolled, session) = bumped_witness(&store);
        let commits = store.0.borrow().commit_count(&key);
        store.schedule(Arm::Unavailable);
        let result = match commit {
            false => writer.label_pending(&enrolled, &session, own),
            true => writer.label_commit(&enrolled, &session, own),
        };
        assert_eq!(
            result.map(drop),
            Err(StoreError::Stale(Stale::Target)),
            "{case}"
        );
        unused_arm(&store);
        assert_eq!(store.0.borrow().commit_count(&key), commits, "{case}");
    }
    let store = planted(&single(1, None));
    let (mut writer, first, session) = bumped_witness(&store);
    let marked = writer.label_pending(&first, &session, own).unwrap();
    assert_eq!(
        *marked.read().value(),
        single(2, label(LabelState::Pending)),
        "the pending write changes only the label"
    );
    let commits = store.0.borrow().commit_count(&key);
    assert_eq!(
        writer.label_pending(&first, &session, own).map(drop),
        Err(StoreError::Refused(Refusal::Condition)),
        "a pending write over a witness whose version moved"
    );
    let committed = writer.label_commit(&marked, &session, own).unwrap();
    assert_eq!(
        *committed.read().value(),
        single(2, label(LabelState::Committed)),
        "the commit changes only the label"
    );
    assert_eq!(
        writer.label_commit(&marked, &session, own).map(drop),
        Err(StoreError::Refused(Refusal::Condition)),
        "a commit over a witness whose version moved"
    );
    assert_eq!(store.0.borrow().commit_count(&key), commits + 1);
    assert_eq!(
        *writer.read::<ShardRecord>(key).unwrap().value(),
        single(2, label(LabelState::Committed)),
        "the stored record is the commit's"
    );
}

/// A takeover whose nomination target or standby the read does not hold refuses `Stale(Target)` before any
/// request: another `E`, owner or `g`, a record without a standby and one naming another standby. A read at
/// `ATTEMPTS_MAX` refuses `AttemptsExhausted`, for a record created at the limit and for one a committed bump
/// brought there. The scheduled unavailable arm stays unused, no write commits, the stored record and the
/// successor's watermark are unchanged, and the successor still reads the record.
#[test]
fn a_takeover_refuses_a_record_that_moved_before_any_request() {
    use crate::failover::retire::{Stale, Target};
    let key = Key::Shard(shard());
    let spare = Host::new(SPARE).unwrap();
    let prior = ShardRecord {
        attempts: 2,
        standby: Some(spare),
        ..record()
    };
    let stale = StoreError::Stale(Stale::Target);
    let other = Host::new(13).unwrap();
    let cases = [
        (
            Target {
                attempts: 3,
                ..Target::of(&prior)
            },
            prior,
            stale,
        ),
        (
            Target {
                owner: other,
                ..Target::of(&prior)
            },
            prior,
            stale,
        ),
        (
            Target {
                generation: ShardGeneration::new(prior.generation.get() + 1).unwrap(),
                ..Target::of(&prior)
            },
            prior,
            stale,
        ),
        (
            Target::of(&prior),
            ShardRecord {
                standby: None,
                ..prior
            },
            stale,
        ),
        (
            Target::of(&prior),
            ShardRecord {
                standby: Some(other),
                ..prior
            },
            stale,
        ),
        (
            Target {
                attempts: ATTEMPTS_MAX,
                ..Target::of(&prior)
            },
            ShardRecord {
                attempts: ATTEMPTS_MAX,
                ..prior
            },
            StoreError::AttemptsExhausted,
        ),
    ];
    let created = cases.map(|(target, value, error)| (target, value, error, false));
    let (target, value, error) = cases[cases.len() - 1];
    assert_eq!(error, StoreError::AttemptsExhausted);
    for (target, value, error, bumped) in created.into_iter().chain([(target, value, error, true)])
    {
        let store = Shared::new();
        if bumped {
            let mut owner = client(&store);
            let below = ShardRecord {
                attempts: value.attempts - 1,
                ..value
            };
            owner.create_shard(below).unwrap();
            let read = owner.read::<ShardRecord>(key).unwrap();
            owner.bump(&read).unwrap();
        } else {
            client(&store).create_shard(value).unwrap();
        }
        let mut successor = client(&store);
        let read = successor.read::<ShardRecord>(key).unwrap();
        assert_eq!(*read.value(), value);
        let commits = store.0.borrow().commit_count(&key);
        let before = stored(&store);
        let mark = successor.watermark().clone();
        store.schedule(Arm::Unavailable);
        assert_eq!(
            successor.take_over(&read, target, spare).map(drop),
            Err(error),
            "{target:?} {value:?} bumped {bumped}"
        );
        unused_arm(&store);
        assert_eq!(store.0.borrow().commit_count(&key), commits);
        assert_eq!(stored(&store), before, "{target:?} {value:?}");
        assert_eq!(successor.watermark(), &mark, "{target:?} {value:?}");
        assert_eq!(
            successor.read::<ShardRecord>(key).map(|read| *read.value()),
            Ok(value),
            "the refused successor is not withdrawn: {target:?} {value:?}"
        );
    }
}

/// The designation write names the standby by an exact-version write that keeps every other field, the tenure,
/// checkpoint and ancestry included, and makes a takeover CAS over the earlier read fail its condition. A read
/// holding another target, `E = 0`, or the designated host as owner refuses `Stale(Target)` before any request, the
/// scheduled unavailable arm unused and no write committed.
#[test]
fn a_designation_changes_only_the_standby_and_refuses_a_moved_record_before_any_request() {
    use crate::failover::retire::{Stale, Target};
    let key = Key::Shard(shard());
    let (spare, other) = (Host::new(SPARE).unwrap(), Host::new(13).unwrap());
    let store = published_standby();
    let mut successor = client(&store);
    let earlier = successor.read::<ShardRecord>(key).unwrap();
    let prior = *earlier.value();
    let designated = client(&store)
        .designate(&earlier, Target::of(&prior), other)
        .unwrap();
    let expected = ShardRecord {
        standby: Some(other),
        ..prior
    };
    assert_eq!(
        (*designated.value(), stored(&store).1),
        (expected, expected)
    );
    assert_eq!(
        take_over(&mut successor, &earlier).map(drop),
        Err(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(stored(&store).1, expected);

    let prior = ShardRecord {
        attempts: 2,
        ..record()
    };
    let cases = [
        (
            Target {
                attempts: 3,
                ..Target::of(&prior)
            },
            prior,
            spare,
        ),
        (
            Target::of(&record()),
            ShardRecord {
                attempts: 0,
                ..prior
            },
            spare,
        ),
        (Target::of(&prior), prior, prior.owner),
    ];
    for (target, value, standby) in cases {
        let store = Shared::new();
        client(&store).create_shard(value).unwrap();
        let mut reconciler = client(&store);
        let read = reconciler.read::<ShardRecord>(key).unwrap();
        let commits = store.0.borrow().commit_count(&key);
        store.schedule(Arm::Unavailable);
        assert_eq!(
            reconciler.designate(&read, target, standby).map(drop),
            Err(StoreError::Stale(Stale::Target)),
            "{target:?} {value:?}"
        );
        unused_arm(&store);
        assert_eq!(store.0.borrow().commit_count(&key), commits);
    }
}

/// Moves `storage`'s readiness from `Detached` to `Loading`, as an attach gate's pass does.
pub(crate) fn start_loading(
    storage: &crate::storage::Storage<crate::storage::test_platform::TestPlatform>,
) -> Result<crate::storage::Readiness, crate::storage::ReadinessError> {
    storage
        .readiness
        .apply(crate::storage::readiness::Event::Attach)
}
/// An in-place raise into a log file the path no longer names reports `NotFound` and withdraws the client while
/// the file keeps a link under another name, and a later load of the path reads none of the raise: nothing once
/// the file was renamed aside, the replacing file's watermark once another log's file took the path, after a rename
/// aside or over a file that keeps a second link.
#[test]
fn file_log_raise_into_a_file_the_path_no_longer_names_reports_not_found() {
    use super::store::FileLog;

    let directory = fresh_directory("watermark-renamed-aside");
    let (path, other, aside) = (
        directory.join("mark"),
        directory.join("other"),
        directory.join("aside"),
    );
    let load = || {
        FileLog::new(path.clone())
            .unwrap()
            .load()
            .map_err(|error| error.kind())
    };
    let replace = || {
        FileLog::new(other.clone())
            .unwrap()
            .record(&Watermark::default())
            .unwrap();
        std::fs::rename(&other, &path).unwrap();
    };
    let mut unreported = Vec::new();
    for case in [
        "renamed aside",
        "renamed aside and replaced",
        "linked and replaced",
    ] {
        FileLog::new(path.clone())
            .unwrap()
            .record(&Watermark::default())
            .unwrap();
        let store = seeded();
        let mut owner = Client::open(store.clone(), FileLog::new(path.clone()).unwrap()).unwrap();
        let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let held = owner.watermark().clone();
        assert_eq!(
            load().as_ref(),
            Ok(&held),
            "{case}: the read's raise is durable"
        );
        let survivor = match case {
            "renamed aside" => {
                std::fs::rename(&path, &aside).unwrap();
                Err(std::io::ErrorKind::NotFound)
            }
            "renamed aside and replaced" => {
                std::fs::rename(&path, &aside).unwrap();
                replace();
                Ok(Watermark::default())
            }
            _ => {
                std::fs::hard_link(&path, &aside).unwrap();
                replace();
                Ok(Watermark::default())
            }
        };
        let displaced = std::fs::read(&aside).unwrap();
        let raised = owner.bump(&read).map(|_| ());
        if raised != Err(StoreError::Log) {
            unreported.push((case, raised, load()));
            std::fs::remove_file(&path).ok();
            std::fs::remove_file(&aside).unwrap();
            continue;
        }
        withdrawn(&mut owner);
        assert_eq!(load(), survivor, "{case}: the path holds none of the raise");
        assert_eq!(
            std::fs::read(&aside).unwrap(),
            displaced,
            "{case}: the file under the other name holds none of the raise"
        );
        std::fs::remove_file(&path).ok();
        std::fs::remove_file(&aside).unwrap();
    }
    std::fs::remove_dir_all(&directory).unwrap();
    assert!(
        unreported.is_empty(),
        "raises into a file the path no longer names, with the path's later load: {unreported:?}"
    );
}

/// A log file that another writer cut by one byte, or lengthened by one slot, behind the client's open takes no
/// in-place raise: the read that raises a new mark answers the log's error, the client stands withdrawn under the
/// log's alarm, the file keeps the bytes the change left, and a later load refuses it. The new mark's slot is the
/// first of the table, so it lies inside the file at either length.
#[test]
fn file_log_raise_into_a_file_of_another_length_fails_the_read_and_writes_nothing() {
    use super::store::{Alarm, FileLog};

    let directory = fresh_directory("watermark-resized");
    let path = directory.join("mark");
    let mut seen = Vec::new();
    for length in [8_319, 8_448] {
        FileLog::new(path.clone())
            .unwrap()
            .record(&Watermark::default())
            .unwrap();
        let mut owner = Client::open(seeded(), FileLog::new(path.clone()).unwrap()).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        assert_eq!(
            file.metadata().unwrap().len(),
            8_320,
            "a header and 64 slots of 128 bytes each"
        );
        file.set_len(length).unwrap();
        let left = std::fs::read(&path).unwrap();
        let mut read = || owner.read::<ShardRecord>(Key::Shard(shard())).map(drop);
        let reads = [read(), read()];
        let kept = std::fs::read(&path).unwrap() == left;
        let loaded = FileLog::new(path.clone()).unwrap().load();
        let loaded = loaded.map(drop).map_err(|error| error.kind());
        seen.push((length, reads, owner.alarm(), kept, loaded));
    }
    std::fs::remove_dir_all(&directory).unwrap();
    let refused = |length| {
        let reads = [Err(StoreError::Log), Err(StoreError::Withdrawn)];
        let loaded = Err(std::io::ErrorKind::InvalidData);
        (length, reads, Alarm::Log, true, loaded)
    };
    assert_eq!(
        seen,
        [refused(8_319), refused(8_448)],
        "each length: the raising read and the next, the alarm, whether the file kept its bytes, and a later load"
    );
}

/// `create_shard` checks a page whose create is refused against the mark the client holds for it. A fence raise
/// that was acknowledged and never applied leaves the empty first version under a mark at the second, and a
/// fenced create that was lost and then made empty by another client leaves the first version under a mark of
/// another value: each returns [`Regression::Value`], withdraws the client and leaves the shard record uncreated.
#[test]
fn create_shard_regresses_on_a_page_below_its_held_mark() {
    let page = Key::Page(shard(), 1);
    let fenced = CoveragePage {
        fence: 1,
        ..CoveragePage::default()
    };

    let store = Shared::new();
    let mut host = client(&store);
    let read = host.create(page, CoveragePage::default()).unwrap();
    store.schedule(Arm::LostWrite);
    host.replace(&read, fenced.clone()).unwrap();
    let lost_raise = (store, host);

    let store = Shared::new();
    let mut host = client(&store);
    store.schedule(Arm::LostWrite);
    host.create(page, fenced).unwrap();
    client(&store)
        .create(page, CoveragePage::default())
        .unwrap();
    let reused_version = (store, host);

    for (store, mut host) in [lost_raise, reused_version] {
        assert_eq!(
            store.0.borrow().current(&page).map(|item| item.version),
            Some(Version::FIRST)
        );
        assert_eq!(
            host.create_shard(record()).map(drop),
            Err(StoreError::Regression(Regression::Value(page)))
        );
        withdrawn(&mut host);
        assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), 0);
    }
}

/// The sibling without the fault: a client that holds the mark of the empty page it created at the first version
/// passes that page, and `create_shard` creates the shard record.
#[test]
fn create_shard_passes_an_empty_page_at_its_held_mark() {
    let page = Key::Page(shard(), 1);
    let store = Shared::new();
    let mut host = client(&store);
    host.create(page, CoveragePage::default()).unwrap();
    let created = host.create_shard(record()).unwrap();
    assert_eq!(created.version(), Version::FIRST);
    assert_eq!(store.0.borrow().commit_count(&page), 1);
    assert!(host.read::<CoveragePage>(page).is_ok());
}

/// A store that loses the record `lost` names once it has refused a write of it: the write is judged against the
/// record the store holds, and every later read finds the record absent.
struct LosesAfterRefusal {
    store: Shared,
    lost: Key,
    refused: bool,
}

impl Store for LosesAfterRefusal {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if self.refused && *key == self.lost {
            return Ok(None);
        }
        self.store.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let outcome = self.store.write(key, write);
        self.refused |= *key == self.lost && matches!(outcome, Outcome::NotCommitted(_));
        outcome
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

/// `create_shard` judges the page it finds after a refused create against the mark the client holds, as a read
/// does: a page the client holds a mark for that the check read finds absent is a lost record, so the call returns
/// [`Regression::Value`], withdraws the client and leaves the shard record uncreated, as [`Client::read`] of the same
/// absent page does.
#[test]
fn create_shard_regresses_on_an_absent_page_it_holds_a_mark_for() {
    let page = Key::Page(shard(), 1);
    for through_read in [true, false] {
        let store = Shared::new();
        let losing = LosesAfterRefusal {
            store: store.clone(),
            lost: page,
            refused: false,
        };
        let mut host = Client::open(losing, MemLog::default()).unwrap();
        host.create(page, CoveragePage::default()).unwrap();
        let result = if through_read {
            assert_eq!(
                host.create(page, CoveragePage::default()).map(drop),
                Err(StoreError::Refused(Refusal::Condition))
            );
            host.read::<CoveragePage>(page).map(drop)
        } else {
            host.create_shard(record()).map(drop)
        };
        assert_eq!(
            result,
            Err(StoreError::Regression(Regression::Value(page))),
            "through a read: {through_read}"
        );
        withdrawn(&mut host);
        assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), 0);
    }
}

/// A page create that succeeds found the page absent. Pages are never deleted, so for a page the client holds a
/// mark for that absence is a lost record, the same loss `create_shard` reports when its create is refused and the
/// check read finds the page absent. Here the client's log holds the mark of a page it created, and the store it
/// reopens over holds nothing. `create_shard` returns [`Regression::Value`], withdraws the client and creates no
/// shard record. The same call on a store that kept the page creates the shard.
#[test]
fn create_shard_regresses_on_a_page_it_holds_a_mark_for_that_its_create_finds_absent() {
    let page = Key::Page(shard(), 1);
    for lost in [false, true] {
        let (store, log) = (Shared::new(), MemLog::default());
        Client::open(store.clone(), log.clone())
            .unwrap()
            .create(page, CoveragePage::default())
            .unwrap();
        let store = if lost { Shared::new() } else { store };
        let mut host = Client::open(store.clone(), log).unwrap();
        let created = host.create_shard(record()).map(drop);
        if lost {
            assert_eq!(
                created,
                Err(StoreError::Regression(Regression::Value(page))),
                "a shard created over a page the store lost"
            );
            withdrawn(&mut host);
            assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), 0);
        } else {
            assert_eq!(created, Ok(()), "premise: the store kept the page");
        }
    }
}

/// The sibling without the held mark: a client that holds no mark for the page its refused create names, and then
/// finds absent, has seen no record lost, so `create_shard` refuses on the page's condition and the client stays
/// admitted.
#[test]
fn create_shard_refuses_an_absent_page_it_holds_no_mark_for() {
    let page = Key::Page(shard(), 1);
    let store = Shared::new();
    client(&store)
        .create(page, CoveragePage::default())
        .unwrap();
    let losing = LosesAfterRefusal {
        store: store.clone(),
        lost: page,
        refused: false,
    };
    let mut host = Client::open(losing, MemLog::default()).unwrap();
    assert_eq!(
        host.create_shard(record()).map(drop),
        Err(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(
        host.read::<ShardRecord>(Key::Shard(shard())).map(drop),
        Err(StoreError::Absent)
    );
}

/// A [`MemLog`] whose record unwinds while `unwind` is set, leaving the held watermark.
#[derive(Clone, Default)]
struct Unwinding {
    log: MemLog,
    unwind: std::rc::Rc<std::cell::Cell<bool>>,
}

impl WatermarkLog for Unwinding {
    fn load(&self) -> std::io::Result<Watermark> {
        self.log.load()
    }

    fn record(&mut self, mark: &Watermark) -> std::io::Result<()> {
        assert!(!self.unwind.get(), "the log write unwinds");
        self.log.record(mark)
    }
}

/// A log write that unwinds is a failed record of the raised watermark (WATERMARK): once the caller catches the
/// unwind, the client is withdrawn, so no later call returns a value whose mark the log does not hold.
#[test]
fn a_log_write_that_unwinds_withdraws_the_client() {
    let store = seeded();
    let key = Key::Shard(shard());
    let mut writer = client(&store);
    let first = writer.read::<ShardRecord>(key).unwrap();
    writer.bump(&first).unwrap();
    let log = Unwinding::default();
    let mut reader = Client::open(store.clone(), log.clone()).unwrap();
    let held = log.log.held();
    log.unwind.set(true);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        reader.read::<ShardRecord>(key).map(|read| read.version())
    }));
    log.unwind.set(false);
    assert!(unwound.is_err(), "the raise unwound");
    assert_eq!(log.log.held(), held, "the unwound write recorded nothing");
    assert_eq!(reader.alarm(), super::store::Alarm::Log);
    assert_eq!(
        reader.read::<ShardRecord>(key).map(|read| read.version()),
        Err(StoreError::Withdrawn),
        "the log does not hold the mark the unwound read raised"
    );
}

/// A batched log write that unwinds withdraws the client as a single one does (WATERMARK): after the caller catches
/// the unwind out of [`Client::read_all`], a later read refuses.
#[test]
fn a_batched_log_write_that_unwinds_withdraws_the_client() {
    let store = seeded();
    let key = Key::Shard(shard());
    let log = Unwinding::default();
    let mut reader = Client::open(store.clone(), log.clone()).unwrap();
    log.unwind.set(true);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        reader.read_all::<ShardRecord>(&[key]).len()
    }));
    log.unwind.set(false);
    assert!(unwound.is_err(), "the raise unwound");
    assert_eq!(reader.alarm(), super::store::Alarm::Log);
    assert_eq!(
        reader.read::<ShardRecord>(key).map(|read| read.version()),
        Err(StoreError::Withdrawn),
        "the log does not hold the mark the unwound batch raised"
    );
}

/// A batch log write that unwinds after a later element regressed keeps `Regression`, the first cause: page 0's
/// read raises a mark, page 1 reads below its mark, and the log write that would record page 0's mark unwinds.
#[test]
fn a_batched_log_write_that_unwinds_after_a_regression_keeps_the_first_cause() {
    let store = Shared::new();
    let keys = paged(&store, 2);
    advance(&store, keys[1]);
    let log = Unwinding::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    owner.read::<CoveragePage>(keys[1]).unwrap();
    advance(&store, keys[0]);
    let held = log.log.held();
    store.schedule(Arm::Pass);
    store.schedule(Arm::StaleCurrentRead);
    log.unwind.set(true);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        owner.read_all::<CoveragePage>(&keys).len()
    }));
    log.unwind.set(false);
    let payload = unwound.expect_err("the log write unwound");
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"the log write unwinds")
    );
    assert_eq!(log.log.held(), held, "the unwound write recorded nothing");
    assert_eq!(owner.alarm(), super::store::Alarm::Regression);
    assert_eq!(owner.outcomes(), super::store::Tally::default());
    withdrawn(&mut owner);
}

/// A [`Shared`] store whose read or write of the key `unwind` holds unwinds before it reaches the store.
struct UnwindingStore {
    store: Shared,
    unwind: std::rc::Rc<std::cell::Cell<Option<Key>>>,
}

impl Store for UnwindingStore {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        assert!(self.unwind.get() != Some(*key), "the store read unwinds");
        self.store.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        assert!(self.unwind.get() != Some(*key), "the store write unwinds");
        self.store.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

/// `Client`: "Whenever a call returns while the client is not withdrawn, the watermark it checks results against
/// equals the one its log holds." A batch read whose first read raised a mark in memory and whose second read
/// unwinds never reaches its log write, so once the caller catches the unwind the client is withdrawn and no later
/// call returns the first key's value. The sibling reads the same batch with no unwind: the log holds the raised
/// mark and the later read returns the value.
#[test]
fn a_batch_read_that_unwinds_after_a_raise_withdraws_the_client() {
    for unwinds in [false, true] {
        let store = Shared::new();
        let keys = paged(&store, 2);
        let log = MemLog::default();
        let unwind = std::rc::Rc::new(std::cell::Cell::new(None));
        let reading = UnwindingStore {
            store: store.clone(),
            unwind: std::rc::Rc::clone(&unwind),
        };
        let mut reader = Client::open(reading, log.clone()).unwrap();
        let held = log.held();
        unwind.set(unwinds.then_some(keys[1]));
        let batch = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            reader.read_all::<CoveragePage>(&keys).len()
        }));
        unwind.set(None);
        let later = reader.read::<CoveragePage>(keys[0]).map(drop);
        if !unwinds {
            assert_eq!(batch.ok(), Some(2), "the batch returned");
            assert_ne!(log.held(), held, "the log holds the raised marks");
            assert_eq!(later, Ok(()));
            assert_eq!(reader.alarm(), super::store::Alarm::Clear);
            continue;
        }
        assert!(batch.is_err(), "the second read unwound");
        assert_eq!(log.held(), held, "the unwound batch recorded nothing");
        assert_eq!(reader.alarm(), super::store::Alarm::Log);
        assert_eq!(
            later,
            Err(StoreError::Withdrawn),
            "the log does not hold the mark the unwound batch raised"
        );
    }
}

/// The step as the batch read above (WATERMARK): its first read raised a mark in memory and the caller it shows that
/// result to unwinds, ahead of the log write, so once the unwind is caught the client is withdrawn and no later call
/// returns the key's value. The sibling is shown the same results with no unwind: the log holds the raised marks and
/// the later read returns the value.
#[test]
fn a_read_step_whose_caller_unwinds_after_a_raise_withdraws_the_client() {
    for unwinds in [false, true] {
        let store = Shared::new();
        let keys = paged(&store, 2);
        let log = MemLog::default();
        let mut reader = Client::open(store.clone(), log.clone()).unwrap();
        let held = log.held();
        let step = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let shown = |read: Result<&CoveragePage, StoreError>| {
                assert!(read.is_ok() && !unwinds, "the caller unwinds");
                false
            };
            reader.read_until(&keys, usize::MAX, shown).len()
        }));
        let later = reader.read::<CoveragePage>(keys[0]).map(drop);
        if !unwinds {
            assert_eq!(step.ok(), Some(2), "the step returned");
            assert_ne!(log.held(), held, "the log holds the raised marks");
            assert_eq!(later, Ok(()));
            assert_eq!(reader.alarm(), super::store::Alarm::Clear);
            continue;
        }
        assert!(step.is_err(), "the caller unwound on the first result");
        assert_eq!(log.held(), held, "the unwound step recorded nothing");
        assert_eq!(
            reader.alarm(),
            super::store::Alarm::Log,
            "the unwound step withdraws the client"
        );
        assert_eq!(
            later,
            Err(StoreError::Withdrawn),
            "the log does not hold the mark the unwound step raised"
        );
    }
}

#[test]
fn a_read_whose_check_refuses_leaves_the_log_as_it_stood_and_withdraws_the_client() {
    use super::store::Alarm;
    let mut seen = Vec::new();
    for verdict in ["admits", "refuses", "unwinds"] {
        let store = Shared::new();
        let keys = paged(&store, 1);
        let log = MemLog::default();
        let mut reader = Client::open(store.clone(), log.clone()).unwrap();
        let held = log.held();
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let check = |_: &CoveragePage| match verdict {
                "admits" => Ok(()),
                "refuses" => Err("refused"),
                _ => panic!("the caller's check unwinds"),
            };
            reader.read_where(keys[0], check).map(|read| read.map(drop))
        }));
        let alarm = reader.alarm();
        let later = reader.read::<CoveragePage>(keys[0]).map(drop);
        seen.push((verdict, read.ok(), alarm, later, log.held() == held));
    }
    assert_eq!(
        seen,
        [
            ("admits", Some(Ok(Ok(()))), Alarm::Clear, Ok(()), false),
            (
                "refuses",
                Some(Ok(Err("refused"))),
                Alarm::Log,
                Err(StoreError::Withdrawn),
                true
            ),
            (
                "unwinds",
                None,
                Alarm::Log,
                Err(StoreError::Withdrawn),
                true
            ),
        ],
        "a read whose check admits, refuses and unwinds: the read, the alarm behind it, the next read of the \
         key, and whether the log holds the watermark it held ahead of both reads"
    );
}

/// The batch write as the batch read above (WATERMARK): the first acknowledged write raised its mark in memory and
/// the second write unwinds before the log write, so the client is withdrawn once the caller catches the unwind.
/// The sibling writes the same batch with no unwind and the log holds both raised marks.
#[test]
fn a_batch_write_that_unwinds_after_a_raise_withdraws_the_client() {
    for unwinds in [false, true] {
        let store = Shared::new();
        let keys = paged(&store, 2);
        let log = MemLog::default();
        let unwind = std::rc::Rc::new(std::cell::Cell::new(None));
        let writing = UnwindingStore {
            store: store.clone(),
            unwind: std::rc::Rc::clone(&unwind),
        };
        let mut writer = Client::open(writing, log.clone()).unwrap();
        let reads: Vec<_> = writer
            .read_all::<CoveragePage>(&keys)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        let held = log.held();
        unwind.set(unwinds.then_some(keys[1]));
        let batch = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let writes = reads.iter().map(|read| {
                let next = CoveragePage {
                    fence: 5,
                    ..read.value().clone()
                };
                (read, next)
            });
            writer.replace_all(writes).len()
        }));
        unwind.set(None);
        let later = writer.read::<CoveragePage>(keys[0]).map(drop);
        if !unwinds {
            assert_eq!(batch.ok(), Some(2), "the batch returned");
            assert_ne!(log.held(), held, "the log holds the raised marks");
            assert_eq!(later, Ok(()));
            assert_eq!(writer.alarm(), super::store::Alarm::Clear);
            continue;
        }
        assert!(batch.is_err(), "the second write unwound");
        assert_eq!(log.held(), held, "the unwound batch recorded nothing");
        assert_eq!(writer.alarm(), super::store::Alarm::Log);
        assert_eq!(
            later,
            Err(StoreError::Withdrawn),
            "the log does not hold the mark the unwound batch raised"
        );
    }
}

/// A [`Shared`] store whose [`Store::instance`] unwinds at one call: `unwind` counts the calls down to it, and at
/// zero none unwinds. Every other call hands the store's instance on, and `calls` counts them all.
struct UnwindingInstance {
    store: Shared,
    unwind: std::rc::Rc<std::cell::Cell<u32>>,
    calls: std::rc::Rc<std::cell::Cell<u32>>,
}

/// The count-down to the call of `instance` that unwinds, and the count of the calls made.
type Instances = (
    std::rc::Rc<std::cell::Cell<u32>>,
    std::rc::Rc<std::cell::Cell<u32>>,
);

impl UnwindingInstance {
    /// A client over `store` and `log` whose store's `instance` unwinds at its call `at`.
    fn client(store: &Shared, log: &MemLog, at: u32) -> (Client<Self, MemLog>, Instances) {
        let unwind = std::rc::Rc::new(std::cell::Cell::new(at));
        let calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let unwinding = Self {
            store: store.clone(),
            unwind: std::rc::Rc::clone(&unwind),
            calls: std::rc::Rc::clone(&calls),
        };
        let client = Client::open(unwinding, log.clone()).unwrap();
        (client, (unwind, calls))
    }
}

impl Store for UnwindingInstance {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.store.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.store.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.store.namespace()
    }

    fn instance(&self) -> super::store::Instance {
        self.calls.set(self.calls.get() + 1);
        let left = self.unwind.get();
        self.unwind.set(left.saturating_sub(1));
        assert!(left != 1, "the store's instance unwinds");
        self.store.instance()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

/// The version of the shard's durable floor in `mark`.
fn shard_floor(mark: &Watermark) -> Option<Version> {
    mark.shard_mark(shard()).map(|(version, _)| version)
}

/// `Client`: "Whenever a call returns while the client is not withdrawn, the watermark it checks results against
/// equals the one its log holds." A single read, a paired read, the client's own create and its own
/// exact-version write each run once for every call of [`Store::instance`] they make, with the double unwinding
/// at that call. At the catch, ahead of any further call, the shard's floor in the log is the one in memory and
/// the alarm is clear (WATERMARK): no floor stands in memory that the log does not hold. The next single read
/// then answers the version the store holds and leaves it in the log, or `Absent` where the unwound create sent
/// no request. A client that raised the floor and then asked for the instance holds, at the catch, a floor that
/// its log lacks, and its next read finds the floor equal and writes no log.
#[test]
fn a_store_instance_that_unwinds_leaves_no_mark_the_log_does_not_hold() {
    use super::store::Alarm;
    type Call = fn(&mut Client<UnwindingInstance, MemLog>, Key) -> Result<Version, StoreError>;
    let rows: [(&str, bool, Call); 4] = [
        ("a read", true, |client, key| {
            client.read::<ShardRecord>(key).map(|read| read.version())
        }),
        ("a paired read", true, |client, _| {
            let (_, paired) = client.read_view(record().active, shard(), 0);
            paired.map(|read| read.version())
        }),
        ("an own create", false, |client, key| {
            client.create(key, record()).map(|read| read.version())
        }),
        ("an own exact-version write", true, |client, key| {
            let read = client.read::<ShardRecord>(key)?;
            let next = ShardRecord {
                spare: None,
                ..*read.value()
            };
            client.replace(&read, next).map(|read| read.version())
        }),
    ];
    let key = Key::Shard(shard());
    let world = |stored: bool, at: u32| {
        let store = Shared::new();
        if stored {
            let mut seed = client(&store);
            seed.create(key, record()).unwrap();
            let volume = volume_with(Vec::new());
            seed.create(Key::Volume(volume.volume), volume).unwrap();
        }
        let log = MemLog::default();
        let (own, instances) = UnwindingInstance::client(&store, &log, at);
        (store, log, own, instances)
    };
    for (row, stored, call) in rows {
        let (_, _, mut own, (_, calls)) = world(stored, 0);
        call(&mut own, key).unwrap();
        let made = calls.get();
        assert!(made > 0, "{row}: the call asks the store for its instance");
        for at in 1..=made {
            let (store, log, mut own, (unwind, _)) = world(stored, at);
            let unwound =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| call(&mut own, key)));
            assert!(
                unwound.is_err() && unwind.get() == 0,
                "{row}: the store's instance unwound at its call {at}"
            );
            let caught = (
                shard_floor(&log.held()) == shard_floor(own.watermark()),
                own.alarm(),
            );
            let kept = Version::new(store.0.borrow().commit_count(&key) as u64);
            let next = own.read::<ShardRecord>(key).map(|read| read.version());
            let behind = (next, shard_floor(&log.held()), own.alarm());
            assert_eq!(
                (caught, behind),
                (
                    (true, Alarm::Clear),
                    (kept.ok_or(StoreError::Absent), kept, Alarm::Clear)
                ),
                "{row}, the store's instance unwinding at its call {at} of {made}: at the catch, whether the \
                 shard's floor in the log is the one in memory, and the alarm; then the next single read, the \
                 floor in the log and the alarm, against the version the store holds"
            );
        }
    }
}

/// Inside a batch the store's instance is asked for a later group behind an earlier group's raises, and the
/// batch's guard answers an unwind there (WATERMARK). A batch read and a batch write of seventeen pages, two
/// store calls each, run once for every call of [`Store::instance`] they make, with the double unwinding at that
/// call. At each catch, ahead of any further call, the client is withdrawn under the log alarm, and the next
/// read returns no value. At one call at least the unwind finds marks in memory that the log lacks: the guard
/// runs behind a raise.
#[test]
fn a_store_instance_that_unwinds_inside_a_batch_withdraws_the_client() {
    use super::store::Alarm;
    type Batch = fn(&mut Client<UnwindingInstance, MemLog>, &[Key]) -> usize;
    let rows: [(&str, Batch); 2] = [
        ("a batch read", |client, keys| {
            client.read_all::<CoveragePage>(keys).len()
        }),
        ("a batch write", |client, keys| {
            let reads = client.read_all::<CoveragePage>(keys);
            let reads: Vec<_> = reads.into_iter().map(Result::unwrap).collect();
            let writes = reads.iter().map(|read| {
                let next = CoveragePage {
                    fence: 5,
                    ..read.value().clone()
                };
                (read, next)
            });
            client.replace_all(writes).len()
        }),
    ];
    let world = |at: u32| {
        let store = Shared::new();
        let keys = paged(&store, 17);
        let log = MemLog::default();
        let (own, instances) = UnwindingInstance::client(&store, &log, at);
        (keys, log, own, instances)
    };
    for (row, batch) in rows {
        let (keys, _, mut own, (_, calls)) = world(0);
        assert_eq!(batch(&mut own, &keys), 17, "{row}: one result a page");
        let made = calls.get();
        let mut behind_a_raise = 0;
        for at in 1..=made {
            let (keys, log, mut own, (unwind, _)) = world(at);
            let unwound =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| batch(&mut own, &keys)));
            assert!(
                unwound.is_err() && unwind.get() == 0,
                "{row}: the store's instance unwound at its call {at}"
            );
            let (alarm, held) = (own.alarm(), log.held() == *own.watermark());
            let next = own.read::<CoveragePage>(keys[0]).map(drop);
            assert_eq!(
                (alarm, next),
                (Alarm::Log, Err(StoreError::Withdrawn)),
                "{row}, the store's instance unwinding at its call {at} of {made}: the alarm at the catch, \
                 and the next read of the first key"
            );
            behind_a_raise += u32::from(!held);
        }
        assert!(
            behind_a_raise > 0,
            "{row}: no unwind of {made} found a mark in memory that the log lacks"
        );
    }
}

/// The store's answer is compared with the mark whichever call of [`Store::instance`] unwinds (WATERMARK). The
/// client asks for the instance ahead of its request, so the unwind sends no request and loses no answer: the
/// older version that the store answers with next is turned down by the read that receives it, and the
/// regression alarm is latched. A client that asked between the answer and the compare would lose that answer
/// with its alarm clear and read the current version next.
#[test]
fn an_older_answer_is_turned_down_where_the_store_s_instance_unwinds() {
    use super::store::Alarm;
    let key = Key::Shard(shard());
    let store = seeded();
    attempt(&mut client(&store), OWNER).unwrap();
    let log = MemLog::default();
    let (mut own, (unwind, _)) = UnwindingInstance::client(&store, &log, 0);
    let held = own.read::<ShardRecord>(key).map(|read| read.version());
    assert_eq!(
        (held, shard_floor(&log.held())),
        (Ok(Version::new(2).unwrap()), Version::new(2)),
        "premise: the client holds the record's second version, and its log the floor"
    );
    let asked = store.0.borrow().requests(&key);
    store.schedule(Arm::StaleCurrentRead);
    unwind.set(1);
    let mut read = || {
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            own.read::<ShardRecord>(key).map(|read| read.version())
        }));
        let sent = store.0.borrow().requests(&key) - asked;
        (read.ok(), own.alarm(), sent)
    };
    let seen = [read(), read()];
    let regressed = Err(StoreError::Regression(Regression::Value(key)));
    assert_eq!(
        seen,
        [
            (None, Alarm::Clear, 0),
            (Some(regressed), Alarm::Regression, 1),
        ],
        "two reads behind a stale arm, the store's instance unwinding at its next call: each read's result, or \
         none where it unwound, the alarm behind it and the requests of the key sent so far"
    );
}

/// Behind the store's acknowledgment of an exact-version write the client calls the store at no place, so no
/// unwind leaves the shard's floor below the version the store acknowledged (WATERMARK): the write raises the
/// floor and records it, and the older version that the store answers with next is turned down, whichever call
/// of [`Store::instance`] unwinds meanwhile. A client that asked for the instance behind the acknowledgment and
/// unwound there would keep the earlier floor and take the stale answer for the current record.
#[test]
fn a_stale_answer_behind_an_acknowledged_write_is_turned_down_where_the_store_s_instance_unwinds() {
    use super::store::Alarm;
    let key = Key::Shard(shard());
    let store = seeded();
    let log = MemLog::default();
    let (mut own, (unwind, _)) = UnwindingInstance::client(&store, &log, 0);
    let read = own.read::<ShardRecord>(key).unwrap();
    let next = ShardRecord {
        spare: None,
        ..*read.value()
    };
    unwind.set(2);
    let written = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        own.replace(&read, next).map(|read| read.version())
    }));
    assert_eq!(
        store.0.borrow().commit_count(&key),
        2,
        "premise: the store committed the write"
    );
    let behind_the_write = (
        written.ok(),
        own.alarm(),
        shard_floor(own.watermark()),
        shard_floor(&log.held()),
    );
    store.schedule(Arm::StaleCurrentRead);
    let mut read = || {
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            own.read::<ShardRecord>(key).map(|read| read.version())
        }));
        (read.ok(), own.alarm())
    };
    let reads = [read(), read()];
    let second = Version::new(2);
    let regressed = Err(StoreError::Regression(Regression::Value(key)));
    assert_eq!(
        (behind_the_write, reads),
        (
            (second.map(Ok), Alarm::Clear, second, second),
            [(None, Alarm::Clear), (Some(regressed), Alarm::Regression)]
        ),
        "a write with the store's instance unwinding at its second call from the write on: the write's result, \
         the alarm, and the shard's floor in memory and in the log; then two reads behind a stale arm: each \
         read's result, or none where it unwound, and the alarm. No read answers a version below the one the \
         store acknowledged"
    );
}

#[test]
fn the_store_double_counts_every_request_of_a_key_whatever_its_arm_and_outcome() {
    let store = seeded();
    let (key, other) = (Key::Shard(shard()), Key::Page(shard(), 0));
    let requests = |key: &Key| store.0.borrow().requests(key);
    let (before, untouched) = (requests(&key), requests(&other));
    let mut raw = store.clone();
    assert!(Store::read(&mut raw, &key).is_ok());
    store.schedule(Arm::Unavailable);
    assert!(Store::read(&mut raw, &key).is_err());
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let stale = Write::Exact {
        expect: item.version.next().unwrap(),
        value: item.value.clone(),
    };
    let refused = Outcome::NotCommitted(Refusal::Condition);
    assert_eq!(Store::write(&mut raw, &key, &stale), refused);
    let exact = Write::Exact {
        expect: item.version,
        value: item.value,
    };
    store.schedule(Arm::Hold);
    assert_eq!(Store::write(&mut raw, &key, &exact), Outcome::Unknown);
    assert_eq!(store.release().len(), 1);
    assert_eq!(requests(&key), before + 4, "a released write counts once");
    assert_eq!(requests(&other), untouched);
    assert_eq!(store.0.borrow().versions(&key).len(), 2);
}

/// A write arm passes the actor's reads by and takes its next write, behind any request arm the actor holds.
#[test]
fn a_faulted_write_arm_passes_reads_by_and_takes_its_actors_next_write() {
    use super::store::sim::{ActorFaults, Faulted};
    let store = seeded();
    let faults = std::rc::Rc::new(std::cell::RefCell::new(ActorFaults::default()));
    let reach = |actor| Faulted {
        inner: store.clone(),
        actor,
        faults: faults.clone(),
    };
    let key = Key::Shard(shard());
    let rewrite = || {
        let item = store.0.borrow().current(&key).cloned().unwrap();
        Write::Exact {
            expect: item.version,
            value: item.value,
        }
    };
    faults
        .borrow_mut()
        .arm_write(1, Arm::Timeout { commit: true });
    assert!(
        reach(1).read(&key).is_ok(),
        "a timeout arm on a read would panic"
    );
    assert_eq!(faults.borrow().queued(1), 1);
    assert!(matches!(
        reach(2).write(&key, &rewrite()),
        Outcome::Committed(_)
    ));
    assert_eq!(reach(1).write(&key, &rewrite()), Outcome::Unknown);
    assert_eq!(faults.borrow().queued(1), 0);
    assert_eq!(
        store.0.borrow().versions(&key).len(),
        3,
        "the unknown write committed"
    );

    faults.borrow_mut().arm(3, Arm::Unavailable);
    faults
        .borrow_mut()
        .arm_write(3, Arm::Timeout { commit: false });
    assert_eq!(
        reach(3).read(&key),
        Err(Unavailable),
        "the request arm goes first"
    );
    assert_eq!(reach(3).write(&key, &rewrite()), Outcome::Unknown);
    assert_eq!(
        store.0.borrow().versions(&key).len(),
        3,
        "the lost write did not commit"
    );
}

/// A `BeforeWrite` hook under a faulted actor runs another actor's requests before the faulted write: they take
/// no arm of the first actor's, which its own write then takes.
#[test]
fn a_hooked_store_keeps_an_actors_arm_from_the_requests_its_hook_makes() {
    use super::store::sim::{ActorFaults, Faulted, Point, hooked};
    let store = seeded();
    let key = Key::Shard(shard());
    let rewrite = move |store: &super::store::sim::Shared| {
        let item = store.0.borrow().current(&key).cloned().unwrap();
        Write::Exact {
            expect: item.version,
            value: item.value,
        }
    };
    let faults = std::rc::Rc::new(std::cell::RefCell::new(ActorFaults::default()));
    let other = store.clone();
    let then = move || {
        let mut b = other.clone();
        assert!(b.read(&key).is_ok(), "B's read takes no arm");
        let write = rewrite(&other);
        assert!(
            matches!(b.write(&key, &write), Outcome::Committed(_)),
            "B commits"
        );
    };
    let mut a = Faulted {
        inner: hooked(&store, key, Point::BeforeWrite, then),
        actor: 1,
        faults: faults.clone(),
    };
    faults
        .borrow_mut()
        .arm_write(1, Arm::Timeout { commit: false });
    let stale = rewrite(&store);
    let versions = store.0.borrow().versions(&key).len();
    assert_eq!(a.write(&key, &stale), Outcome::Unknown);
    assert_eq!(
        store.0.borrow().versions(&key).len(),
        versions + 1,
        "B's write alone committed"
    );
    assert_eq!(faults.borrow().queued(1), 0);
}

/// A hook's step that schedules an arm on the shared store while a faulted actor's request runs leaves that arm
/// queued: the actor's request takes its own arm, and the next request on the store takes the step's arm, at each
/// hook point. The actor's write arm commits and the step's arm does not, so the version the write commits shows
/// that it took its own arm, also at `BeforeWrite`, where the step's arm is scheduled first.
#[test]
fn a_hooks_step_keeps_the_arm_it_schedules_past_the_faulted_request() {
    use super::store::sim::{ActorFaults, Faulted};
    let key = Key::Shard(shard());
    for point in [Point::AfterRead, Point::BeforeWrite, Point::AfterWrite] {
        let store = seeded();
        let faults = std::rc::Rc::new(std::cell::RefCell::new(ActorFaults::default()));
        let other = store.clone();
        let mut a = Faulted {
            inner: hooked(&store, key, point, move || other.schedule(Arm::Unavailable)),
            actor: 1,
            faults: faults.clone(),
        };
        let own = if point == Point::AfterRead {
            Arm::Unavailable
        } else {
            Arm::Timeout { commit: true }
        };
        faults.borrow_mut().arm(1, own);
        if point == Point::AfterRead {
            assert_eq!(
                a.read(&key),
                Err(Unavailable),
                "{point:?}: A's read takes its arm"
            );
        } else {
            let item = store.0.borrow().current(&key).cloned().unwrap();
            let write = Write::Exact {
                expect: item.version,
                value: item.value,
            };
            let versions = store.0.borrow().versions(&key).len();
            assert_eq!(
                a.write(&key, &write),
                Outcome::Unknown,
                "{point:?}: A's write takes its arm"
            );
            assert_eq!(
                store.0.borrow().versions(&key).len(),
                versions + 1,
                "{point:?}: A's write took its own committing arm"
            );
        }
        assert_eq!(faults.borrow().queued(1), 0);
        assert_eq!(
            store.clone().read(&key),
            Err(Unavailable),
            "{point:?}: the next request takes the step's arm"
        );
        assert!(
            store.clone().read(&key).is_ok(),
            "{point:?}: the step scheduled one arm"
        );
    }
}

/// Each actor's arms reach only that actor's requests, and an outage window stops the actor's requests before the
/// store counts them. `Faulted` withdraws the scheduled arm when `AsReconciler` denies the write before it reaches
/// the store.
#[test]
fn a_faulted_store_scopes_each_arm_and_outage_to_its_own_actor() {
    use super::store::sim::{ActorFaults, AsReconciler, Faulted};
    let store = seeded();
    let faults = std::rc::Rc::new(std::cell::RefCell::new(ActorFaults::default()));
    let reach = |actor| Faulted {
        inner: store.clone(),
        actor,
        faults: faults.clone(),
    };
    let key = Key::Shard(shard());
    let requests = || store.0.borrow().requests(&key);
    let rewrite = || {
        let item = store.0.borrow().current(&key).cloned().unwrap();
        Write::Exact {
            expect: item.version,
            value: item.value,
        }
    };
    faults.borrow_mut().arm(1, Arm::Timeout { commit: false });
    assert_eq!(
        reach(2).write(&key, &rewrite()),
        Outcome::Committed(Version::FIRST.next().unwrap())
    );
    assert_eq!(faults.borrow().queued(1), 1);
    assert_eq!(reach(1).write(&key, &rewrite()), Outcome::Unknown);
    assert_eq!(
        (
            faults.borrow().queued(1),
            store.0.borrow().versions(&key).len()
        ),
        (0, 2)
    );

    faults.borrow_mut().outage(Some(3), 10, 20);
    faults.borrow_mut().set_now(10);
    let before = requests();
    assert_eq!(reach(3).read(&key), Err(Unavailable));
    assert_eq!(reach(3).write(&key, &rewrite()), Outcome::Unknown);
    assert_eq!(
        requests(),
        before,
        "an outage stops the request before the store"
    );
    assert!(reach(4).read(&key).is_ok());
    faults.borrow_mut().set_now(20);
    assert!(reach(3).read(&key).is_ok());

    faults.borrow_mut().arm(5, Arm::Unavailable);
    let mut reconciler = Faulted {
        inner: AsReconciler(store.clone()),
        actor: 5,
        faults: faults.clone(),
    };
    let page = Key::Page(shard(), 0);
    let denied = Outcome::NotCommitted(Refusal::Denied);
    assert_eq!(reconciler.write(&page, &Write::Create(Vec::new())), denied);
    assert!(
        store.clone().read(&key).is_ok(),
        "the denied write's arm was withdrawn"
    );
}

fn single_reach(reach: crate::failover::records::Reach) -> ShardRecord {
    ShardRecord {
        spare: None,
        reach,
        ..record()
    }
}

fn single_reach_store(reach: crate::failover::records::Reach) -> Shared {
    let store = Shared::new();
    let shared = single_reach(crate::failover::records::Reach::Shared);
    client(&store).create_shard(shared).unwrap();
    crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord { reach, ..record });
    store
}

/// A plain replace of a single-reach record that changes its reach, its label or its binding refuses `Tenure`
/// before any request, and the bump keeps all three as read.
#[test]
fn a_plain_replace_of_reach_label_or_binding_refuses_tenure_before_any_request() {
    use crate::failover::attachments::InstanceId;
    use crate::failover::records::{Execution, Label, LabelState, Reach, TenureBinding};
    use crate::storage::FormatId;
    let key = Key::Shard(shard());
    for reach in [Reach::Instance, Reach::Attached] {
        let store = single_reach_store(reach);
        let mut owner = client(&store);
        let read = owner.read::<ShardRecord>(key).unwrap();
        let current = *read.value();
        assert_eq!(current.reach, reach);
        let commits = store.0.borrow().commit_count(&key);
        let label = Label {
            state: LabelState::Pending,
            id: FormatId([7; 16]),
        };
        let binding = TenureBinding {
            instance: InstanceId::new("i-0123456789abcdef0").unwrap(),
            execution: Execution::new([9; 8]),
        };
        let changed = [
            ShardRecord {
                reach: Reach::Shared,
                ..current
            },
            ShardRecord {
                label: Some(label),
                ..current
            },
            ShardRecord {
                binding: Some(binding),
                ..current
            },
        ];
        for next in changed {
            refuses_by_rule(
                &store,
                &mut owner,
                &read,
                next,
                SuccessorRule::Tenure,
                Client::replace,
            );
        }
        assert_eq!(store.0.borrow().commit_count(&key), commits);
        crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
            attempts: 1,
            label: Some(label),
            binding: Some(binding),
            ..record
        });
        let mut owner = client(&store);
        let read = owner.read::<ShardRecord>(key).unwrap();
        let bumped = owner.bump(&read).unwrap();
        let kept = *bumped.committed().value();
        assert_eq!(
            (kept.reach, kept.label, kept.binding, kept.attempts),
            (reach, Some(label), Some(binding), 2)
        );
    }
}

/// A single-reach record with a standby or a spare, and a `Shared` record with a label, refuse `Codec(Field)` at
/// the create before any request.
#[test]
fn a_record_with_no_encoding_refuses_its_codec_error_before_any_request() {
    use crate::failover::records::{Execution, Label, LabelState, Reach, TenureBinding};
    use crate::storage::FormatId;
    let key = Key::Shard(shard());
    let designated = ShardRecord {
        standby: Some(Host::new(SPARE).unwrap()),
        ..single_reach(Reach::Instance)
    };
    let spared = ShardRecord {
        reach: Reach::Attached,
        ..record()
    };
    let labelled = ShardRecord {
        label: Some(Label {
            state: LabelState::Committed,
            id: FormatId([3; 16]),
        }),
        ..single_reach(Reach::Shared)
    };
    let bound = ShardRecord {
        binding: Some(TenureBinding {
            instance: crate::failover::attachments::InstanceId::new("i-0123456789abcdef0").unwrap(),
            execution: Execution::new([4; 8]),
        }),
        ..single_reach(Reach::Shared)
    };
    for value in [designated, spared, labelled, bound] {
        let store = Shared::new();
        store.schedule(Arm::Unavailable);
        assert_eq!(
            client(&store).create_shard(value).map(drop),
            Err(StoreError::Codec(CodecError::Field)),
            "{value:?}"
        );
        unused_arm(&store);
        assert_eq!(store.0.borrow().commit_count(&key), 0);
    }
}

/// For a single-reach record with a pending or committed label and `attempts == 0`, `create_shard` returns
/// `StoreError::Codec(CodecError::Field)` before issuing a store request, and a read of such stored bytes returns
/// the same error. The same label at `attempts == 1` decodes, and a bump keeps it.
#[test]
fn a_label_at_attempt_zero_refuses_its_codec_error_at_the_create_and_at_the_read() {
    use crate::failover::records::{Label, LabelState, Reach};
    use crate::storage::FormatId;
    let key = Key::Shard(shard());
    for reach in [Reach::Instance, Reach::Attached] {
        for state in [LabelState::Pending, LabelState::Committed] {
            let labelled = ShardRecord {
                attempts: 0,
                label: Some(Label {
                    state,
                    id: FormatId([3; 16]),
                }),
                ..single_reach(reach)
            };
            let store = Shared::new();
            store.schedule(Arm::Unavailable);
            assert_eq!(
                client(&store).create_shard(labelled).map(drop),
                Err(StoreError::Codec(CodecError::Field)),
                "{reach:?} {state:?}"
            );
            unused_arm(&store);
            let store = planted(&labelled);
            let stored = store.0.borrow().current(&key).cloned();
            assert_eq!(
                client(&store).read::<ShardRecord>(key).map(drop),
                Err(StoreError::Codec(CodecError::Field)),
                "{reach:?} {state:?}"
            );
            assert_eq!(store.0.borrow().commit_count(&key), 1, "no bump commits");
            assert_eq!(
                store.0.borrow().current(&key).cloned(),
                stored,
                "{reach:?} {state:?}: the stored bytes and version are unchanged"
            );
            let binding = crate::failover::records::TenureBinding {
                instance: crate::failover::attachments::InstanceId::new("i-0123456789abcdef0")
                    .unwrap(),
                execution: crate::failover::records::Execution::new([9; 8]),
            };
            let store = planted(&ShardRecord {
                attempts: 1,
                ..labelled
            });
            let mut owner = client(&store);
            let read = owner.read::<ShardRecord>(key).unwrap();
            let bumped = *owner.bump(&read).unwrap().committed().value();
            assert_eq!(
                (bumped.attempts, bumped.label),
                (2, labelled.label),
                "{reach:?} {state:?}"
            );
            let read = owner.read::<ShardRecord>(key).unwrap();
            let bound = *owner
                .bump_bound(&read, binding)
                .unwrap()
                .committed()
                .value();
            assert_eq!(
                (bound.attempts, bound.label, bound.binding),
                (3, labelled.label, Some(binding)),
                "{reach:?} {state:?}"
            );
        }
    }
}

#[test]
fn an_unlabelled_single_reach_record_at_attempt_zero_reads_and_its_bump_commits() {
    use crate::failover::records::Reach;
    let key = Key::Shard(shard());
    for reach in [Reach::Instance, Reach::Attached] {
        let unlabelled = ShardRecord {
            attempts: 0,
            label: None,
            ..single_reach(reach)
        };
        let store = planted(&unlabelled);
        let mut owner = client(&store);
        let read = owner.read::<ShardRecord>(key).unwrap();
        assert_eq!(*read.value(), unlabelled, "{reach:?}");
        let bumped = *owner.bump(&read).unwrap().committed().value();
        assert_eq!((bumped.attempts, bumped.label), (1, None), "{reach:?}");
        assert_eq!(store.0.borrow().commit_count(&key), 2, "{reach:?}");
    }
}

#[test]
fn a_zero_label_id_refuses_flag_at_both_creates_before_any_request() {
    use crate::failover::records::{Label, LabelState, Reach};
    use crate::storage::FormatId;
    type Create =
        fn(&mut Client<Shared, MemLog>, ShardRecord) -> Result<Read<ShardRecord>, StoreError>;
    let creates: [Create; 2] = [Client::create_shard, |client, record| {
        client.create(Key::Shard(record.shard), record)
    }];
    for reach in [Reach::Instance, Reach::Attached] {
        for state in [LabelState::Pending, LabelState::Committed] {
            let label = Label {
                state,
                id: FormatId([0; 16]),
            };
            let value = ShardRecord {
                label: Some(label),
                ..single_reach(reach)
            };
            for (at, create) in creates.into_iter().enumerate() {
                let store = Shared::new();
                store.schedule(Arm::Unavailable);
                assert_eq!(
                    create(&mut client(&store), value).map(drop),
                    Err(StoreError::Codec(CodecError::Flag)),
                    "{reach:?} {state:?} {at}"
                );
                unused_arm(&store);
                let held = store.0.borrow();
                let commits: usize = held.keys().map(|key| held.commit_count(key)).sum();
                assert_eq!(commits, 0, "{reach:?} {state:?} {at}");
            }
        }
    }
}

/// Over a single-reach record the designation refuses `Codec(Field)`, the takeover `Stale` and the flip `NoSpare`,
/// each before any request.
#[test]
fn no_client_writer_names_a_second_host_for_a_single_reach_shard() {
    use crate::failover::flip::FlipRefusal;
    use crate::failover::records::Reach;
    use crate::failover::retire::Target;
    let key = Key::Shard(shard());
    for reach in [Reach::Instance, Reach::Attached] {
        let store = single_reach_store(reach);
        let mut owner = client(&store);
        let read = owner.read::<ShardRecord>(key).unwrap();
        let read = owner.bump(&read).unwrap().committed().clone();
        let target = Target::of(read.value());
        let commits = store.0.borrow().commit_count(&key);
        let standby = Host::new(SPARE).unwrap();
        store.schedule(Arm::Unavailable);
        assert_eq!(
            owner.designate(&read, target, standby).map(drop),
            Err(StoreError::Codec(CodecError::Field)),
            "{reach:?}: a designation encodes a format-4 record that refuses"
        );
        assert!(matches!(
            owner.take_over(&read, target, standby),
            Err(StoreError::Stale(_))
        ));
        assert_eq!(
            owner.flip(&read).map(drop),
            Err(StoreError::Flip(FlipRefusal::NoSpare))
        );
        unused_arm(&store);
        assert_eq!(store.0.borrow().commit_count(&key), commits);
    }
}

/// The unused `Arm::Unavailable` shows that both create paths return `CodecError::Version` before the first store
/// request for a `Reach::Instance` or `Reach::Attached` record at generation 2 or above.
#[test]
fn a_create_commits_only_a_format_at_or_below_the_create_ceiling() {
    use crate::failover::records::{Reach, SHARD_CREATE_MAX};
    use crate::failover::rollout::{Family, FormatSet};
    type Create =
        fn(&mut Client<Shared, MemLog>, ShardRecord) -> Result<Read<ShardRecord>, StoreError>;
    let key = Key::Shard(shard());
    let (lowest, highest) = FormatSet::current().versions(Family::ShardRecord).writes;
    assert_eq!(SHARD_CREATE_MAX, 4, "a create introduces formats 2 to 4");
    let designated = ShardRecord {
        standby: Some(Host::new(SPARE).unwrap()),
        ..single_reach(Reach::Shared)
    };
    let at = |generation: u64, reach| ShardRecord {
        generation: ShardGeneration::new(generation).unwrap(),
        ..single_reach(reach)
    };
    let last = u64::from(u32::MAX);
    let records = [
        (2, single_reach(Reach::Shared), true),
        (3, designated, true),
        (2, at(last, Reach::Shared), true),
        (4, at(1, Reach::Instance), true),
        (4, at(1, Reach::Attached), true),
        (4, at(2, Reach::Instance), false),
        (4, at(2, Reach::Attached), false),
        (4, single_reach(Reach::Instance), false),
        (4, at(last, Reach::Attached), false),
    ];
    let creates: [Create; 2] = [Client::create_shard, |client, record| {
        client.create(Key::Shard(record.shard), record)
    }];
    for (version, record, creatable) in records {
        let (reach, generation) = (record.reach, record.generation.get());
        let encoded = record.encode();
        assert_eq!(u16::from_be_bytes([encoded[4], encoded[5]]), version);
        assert!(
            (lowest..=highest).contains(&u32::from(version)),
            "the declared range holds format {version}"
        );
        for (at, create) in creates.into_iter().enumerate() {
            let store = Shared::new();
            if !creatable {
                store.schedule(Arm::Unavailable);
            }
            let created = create(&mut client(&store), record);
            let commits = {
                let held = store.0.borrow();
                held.keys().map(|key| held.commit_count(key)).sum::<usize>()
            };
            if creatable {
                assert_eq!(
                    created.map(Read::into_value),
                    Ok(record),
                    "{version} {at}: {reach:?} at generation {generation}"
                );
                let stored = store.0.borrow().current(&key).cloned().unwrap();
                assert_eq!(stored.value, encoded, "{version} {at}");
            } else {
                assert_eq!(
                    created.map(drop),
                    Err(StoreError::Codec(CodecError::Version)),
                    "{version} {at}: {reach:?} at generation {generation}"
                );
                unused_arm(&store);
                assert_eq!(commits, 0, "{version} {at}");
            }
        }
    }
}

#[test]
fn a_create_commits_only_a_shard_whose_pages_hold_at_most_the_entries_a_start_loads() {
    use crate::failover::records::Reach;
    use crate::storage::page_coverage::page_len;
    type Create =
        fn(&mut Client<Shared, MemLog>, ShardRecord) -> Result<Read<ShardRecord>, StoreError>;
    let creates: [Create; 2] = [Client::create_shard, |client, record| {
        client.create(Key::Shard(record.shard), record)
    }];
    let paged = |pages: u16, entries: usize| ShardRecord {
        pages: NonZeroU16::new(pages).unwrap(),
        page_cap: NonZeroU32::new(u32::try_from(page_len(entries)).unwrap()).unwrap(),
        ..single_reach(Reach::Shared)
    };
    let ceiling = 7 * (1 << 19) - 1;
    let rows = [
        (paged(5, 734_003), None),
        (paged(6, 734_003), Some(4_404_018)),
        (paged(5, 734_004), Some(3_670_020)),
        (paged(2_048, 1_792), Some(3_670_016)),
    ];
    for (record, over) in rows {
        let (pages, cap) = (record.pages, record.page_cap);
        for (at, create) in creates.into_iter().enumerate() {
            let store = Shared::new();
            store.0.borrow_mut().limit = usize::try_from(cap.get()).unwrap();
            if over.is_some() {
                store.schedule(Arm::Unavailable);
            }
            let created = create(&mut client(&store), record);
            let Some(entries) = over else {
                let made = created.map(Read::into_value);
                assert_eq!(made, Ok(record), "{pages} {cap} {at}");
                continue;
            };
            let refusal = CodecError::Coverage { entries, ceiling };
            assert_eq!(
                created.map(drop),
                Err(StoreError::Codec(refusal)),
                "{pages} {cap} {at}"
            );
            unused_arm(&store);
            assert_eq!(store.0.borrow().keys().count(), 0, "{pages} {cap} {at}");
        }
    }
}

#[test]
fn a_create_commits_only_a_shard_whose_page_cap_its_store_commits_under_each_page_key() {
    use crate::failover::records::Reach;
    type Create =
        fn(&mut Client<Shared, MemLog>, ShardRecord) -> Result<Read<ShardRecord>, StoreError>;
    let creates: [Create; 2] = [Client::create_shard, |client, record| {
        client.create(Key::Shard(record.shard), record)
    }];
    let capped = |pages: u16, cap: u32| ShardRecord {
        pages: NonZeroU16::new(pages).unwrap(),
        page_cap: NonZeroU32::new(cap).unwrap(),
        ..single_reach(Reach::Shared)
    };
    let rows = [
        ("the class's limit", None, capped(2, 409_600), true),
        (
            "a byte above the class's limit",
            None,
            capped(2, 409_601),
            false,
        ),
        (
            "five pages of 734,003 entries, the ceiling's count",
            None,
            capped(5, 35_232_163),
            false,
        ),
        (
            "the limit of a class that commits less",
            Some(409_554),
            capped(2, 409_554),
            true,
        ),
        (
            "a byte above the limit of a class that commits less",
            Some(409_554),
            capped(2, 409_555),
            false,
        ),
        (
            "the limit of another class",
            Some(409_554),
            capped(2, 409_600),
            false,
        ),
    ];
    for (what, lowered, record, taken) in rows {
        let cap = record.page_cap.get();
        let built = || {
            let store = Shared::new();
            if let Some(limit) = lowered {
                store.0.borrow_mut().limit = limit;
            }
            store
        };
        let full = Write::Create(vec![0; usize::try_from(cap).unwrap()]);
        let held = built().write(&Key::Page(record.shard, 0), &full);
        assert_eq!(
            held == Outcome::Committed(Version::FIRST),
            taken,
            "{what}: the class's answer to a value of {cap} bytes is {held:?}"
        );
        for (at, create) in creates.into_iter().enumerate() {
            let store = built();
            if !taken {
                store.schedule(Arm::Unavailable);
            }
            let created = create(&mut client(&store), record);
            if taken {
                let made = created.map(Read::into_value);
                assert_eq!(made, Ok(record), "{what} {at}");
                continue;
            }
            let refusal = CodecError::PageCap {
                cap: u64::from(cap),
                limit: lowered.map_or(409_600, |limit| limit as u64),
            };
            assert_eq!(
                created.map(drop),
                Err(StoreError::Codec(refusal)),
                "{what} {at}"
            );
            unused_arm(&store);
            assert_eq!(store.0.borrow().keys().count(), 0, "{what} {at}");
        }
    }
}

type Beside = (
    Client<Grouped, Counted>,
    Vec<Key>,
    Vec<Read<CoveragePage>>,
    Read<ShardRecord>,
    GroupedCalls,
    Counted,
);

fn beside(store: &Shared, pages: u16) -> Beside {
    let keys = paged(store, pages);
    let grouped = Grouped::over(store, false);
    let calls = std::rc::Rc::clone(&grouped.calls);
    let log = Counted::default();
    let mut owner = Client::open(grouped, log.clone()).unwrap();
    let reads = owner.read_all::<CoveragePage>(&keys);
    let reads: Vec<_> = reads.into_iter().map(Result::unwrap).collect();
    let record = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    calls.borrow_mut().clear();
    (owner, keys, reads, record, calls, log)
}

fn fenced(
    reads: &[Read<CoveragePage>],
) -> impl Iterator<Item = (&Read<CoveragePage>, CoveragePage)> {
    reads.iter().map(|read| {
        let next = CoveragePage {
            fence: 5,
            ..read.value().clone()
        };
        (read, next)
    })
}

fn sizes(calls: &GroupedCalls) -> Vec<usize> {
    calls.borrow().iter().map(|(keys, _)| keys.len()).collect()
}

#[test]
fn page_writes_held_beside_a_record_write_leave_in_its_store_call_and_one_log_write_records_every_mark()
 {
    let store = Shared::new();
    let (mut owner, mut keys, reads, record, calls, log) = beside(&store, 3);
    let logged = log.writes.get();
    let (pages, led) = owner.replace_beside(fenced(&reads), |client| {
        let led = client.replace(&record, *record.value());
        assert_eq!(
            log.writes.get(),
            logged + 1,
            "the marks are durable ahead of the lead's result"
        );
        assert_eq!(&log.log.held(), client.watermark());
        led
    });

    keys.push(Key::Shard(shard()));
    assert_eq!(calls.borrow().len(), 1, "one store call");
    assert_eq!(
        calls.borrow()[0].0,
        keys,
        "the pages first, the record last"
    );
    assert!(pages.iter().all(Result::is_ok) && pages.len() == 3);
    assert_eq!(
        led.map(|read| read.version()),
        Ok(record.version().next().unwrap())
    );
    assert_eq!(log.writes.get(), logged + 1, "one log write for four marks");
    assert_eq!(&log.log.held(), owner.watermark());
}

#[test]
fn page_writes_held_beside_a_lead_that_sends_no_write_leave_in_one_store_call_behind_it() {
    let store = Shared::new();
    let (mut owner, _, reads, _, calls, log) = beside(&store, 3);
    let logged = log.writes.get();
    let (pages, sent) = owner.replace_beside(fenced(&reads), |_| sizes(&calls));
    assert_eq!(sent, [0_usize; 0], "no call while the lead ran");
    assert_eq!(sizes(&calls), [3]);
    assert!(pages.iter().all(Result::is_ok) && pages.len() == 3);
    assert_eq!(log.writes.get(), logged + 1);
}

#[test]
fn sixteen_page_writes_beside_a_record_write_send_fifteen_with_it_and_the_last_in_a_call_of_its_own()
 {
    let store = Shared::new();
    let (mut owner, keys, reads, record, calls, _) = beside(&store, 16);
    let (pages, led) = owner.replace_beside(fenced(&reads), |client| {
        client.replace(&record, *record.value())
    });
    assert_eq!(sizes(&calls), [AT_ONCE, 1]);
    assert_eq!(calls.borrow()[0].0[AT_ONCE - 1], Key::Shard(shard()));
    assert_eq!(calls.borrow()[1].0, [keys[15]]);
    assert!(pages.iter().all(Result::is_ok) && pages.len() == 16 && led.is_ok());
}

#[test]
fn a_withdrawn_client_sends_neither_the_held_page_writes_nor_the_record_write() {
    let store = Shared::new();
    let (mut owner, keys, reads, record, calls, log) = beside(&store, 3);
    log.log.fail.set(true);
    advance(&store, keys[2]);
    assert_eq!(
        owner.read::<CoveragePage>(keys[2]).map(drop),
        Err(StoreError::Log)
    );
    assert!(owner.withdrawn());
    let asked = store.0.borrow().asked();
    let (pages, led) = owner.replace_beside(fenced(&reads[..2]), |client| {
        client.replace(&record, *record.value()).map(drop)
    });
    let pages: Vec<_> = pages.into_iter().map(|page| page.map(drop)).collect();
    assert_eq!(pages, [Err(StoreError::Withdrawn); 2]);
    assert_eq!(led, Err(StoreError::Withdrawn));
    assert_eq!(
        (sizes(&calls), store.0.borrow().asked()),
        (Vec::new(), asked)
    );
}

/// The lead's own read withdraws the client while two page writes are held. A client that has withdrawn writes nothing
/// more, so the held writes end `Withdrawn` and no store call carries them.
#[test]
fn held_page_writes_leave_in_no_call_behind_a_lead_that_withdrew_the_client() {
    let store = Shared::new();
    let (mut owner, keys, reads, _, calls, log) = beside(&store, 3);
    let commits = |key: &Key| store.0.borrow().commit_count(key);
    let before = [commits(&keys[0]), commits(&keys[1])];
    let (pages, led) = owner.replace_beside(fenced(&reads[..2]), |client| {
        log.log.fail.set(true);
        advance(&store, keys[2]);
        client.read::<CoveragePage>(keys[2]).map(drop)
    });
    let pages: Vec<_> = pages.into_iter().map(|page| page.map(drop)).collect();
    assert_eq!(led, Err(StoreError::Log), "premise: the lead withdraws it");
    assert!(owner.withdrawn());
    assert_eq!(pages, [Err(StoreError::Withdrawn); 2]);
    assert_eq!(sizes(&calls), Vec::<usize>::new());
    assert_eq!([commits(&keys[0]), commits(&keys[1])], before);
}

#[test]
fn a_lead_that_unwinds_drops_the_held_page_writes_and_the_next_record_write_leaves_alone() {
    let store = Shared::new();
    let (mut owner, keys, reads, record, calls, _) = beside(&store, 3);
    let asked = |key: &Key| store.0.borrow().requests(key);
    let before: Vec<u64> = keys.iter().map(asked).collect();
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        owner.replace_beside(fenced(&reads), |_| panic!("the lead unwinds"))
    }));
    assert!(unwound.is_err() && !owner.withdrawn());
    assert!(owner.replace(&record, *record.value()).is_ok());
    assert_eq!(
        sizes(&calls),
        Vec::<usize>::new(),
        "no call carried a page write"
    );
    assert_eq!(keys.iter().map(asked).collect::<Vec<u64>>(), before);
}

#[test]
fn a_failed_log_write_beside_a_record_write_withdraws_the_client_and_answers_log_for_every_raised_mark()
 {
    let store = Shared::new();
    let (mut owner, keys, reads, record, _, log) = beside(&store, 2);
    log.log.fail.set(true);
    let (pages, led) = owner.replace_beside(fenced(&reads), |client| {
        client.replace(&record, *record.value()).map(drop)
    });
    let pages: Vec<_> = pages.into_iter().map(|page| page.map(drop)).collect();
    assert_eq!(pages, [Err(StoreError::Log); 2]);
    assert_eq!(led, Err(StoreError::Log));
    assert!(owner.withdrawn());
    let commits = |key: &Key| store.0.borrow().commit_count(key);
    assert_eq!(
        (commits(&keys[0]), commits(&keys[1])),
        (2, 2),
        "the store holds both pages"
    );
}

#[test]
fn a_page_commit_that_regresses_beside_a_record_write_leaves_the_later_commits_of_the_call_unknown()
{
    let store = Shared::new();
    let (mut owner, keys, reads, record, calls, _) = beside(&store, 2);
    advance(&store, keys[0]);
    store.schedule(Arm::DoubleWin);
    let (pages, led) = owner.replace_beside(fenced(&reads), |client| {
        client.replace(&record, *record.value()).map(drop)
    });
    let pages: Vec<_> = pages.into_iter().map(|page| page.map(drop)).collect();
    let regression = Err(StoreError::Regression(Regression::Value(keys[0])));
    assert_eq!(pages, [regression, Err(StoreError::Unknown)]);
    assert_eq!(led, Err(StoreError::Unknown));
    assert_eq!(sizes(&calls), [3]);
    assert!(owner.withdrawn());
}

/// A shard of `pages` pages whose page `prefix` stands empty in format 1 at its first version, as a build of that
/// format created it, and a client that read every page and the shard record.
fn beside_a_prefix_page(store: &Shared, pages: u16, prefix: u16) -> Beside {
    let found = stored_page(1, 0, false, &[]);
    let key = Key::Page(shard(), prefix);
    let planted = store.clone().write(&key, &Write::Create(found));
    assert!(matches!(planted, Outcome::Committed(_)), "{planted:?}");
    let held = beside(store, pages);
    let formats = held.2.iter().map(|read| read.value().format);
    let prefixed: Vec<_> = formats
        .enumerate()
        .filter(|(_, format)| *format == PageFormat::Prefix)
        .map(|(page, _)| page)
        .collect();
    assert_eq!(prefixed, [usize::from(prefix)], "one page read in format 1");
    held
}

/// Each read page under fence 5 in format 2, whatever format it was read in.
fn hashed(
    reads: &[Read<CoveragePage>],
) -> impl Iterator<Item = (&Read<CoveragePage>, CoveragePage)> {
    fenced(reads).map(|(read, next)| {
        let next = CoveragePage {
            format: PageFormat::Hashed,
            ..next
        };
        (read, next)
    })
}

/// The results of `hashed` page writes beside a record write, one for each page offered: page `refused` is refused
/// by the page's successor rule with no request and stands at its first version, and every other page and the
/// record commit.
fn refused_alone(store: &Shared, held: Beside, refused: usize) {
    let (mut owner, keys, reads, record, calls, _) = held;
    let sent = store.0.borrow().requests(&keys[refused]);
    let (pages, led) = owner.replace_beside(hashed(&reads), |client| {
        client.replace(&record, *record.value()).map(drop)
    });
    let blocked = StoreError::Successor(SuccessorRule::Blocked);
    assert_eq!(pages.len(), reads.len(), "one result for each page offered");
    for (page, written) in pages.into_iter().enumerate() {
        let written = written.map(|read| read.value().fence);
        let expected = if page == refused { Err(blocked) } else { Ok(5) };
        assert_eq!(written, expected, "page {page}");
    }
    assert_eq!(led, Ok(()), "the record's write commits");
    let named = (calls.borrow().iter()).any(|(keys_sent, _)| keys_sent.contains(&keys[refused]));
    assert!(!named, "no store call names the refused page");
    let store = store.0.borrow();
    assert_eq!(store.requests(&keys[refused]), sent, "no request names it");
    assert_eq!(store.commit_count(&keys[refused]), 1, "its version stands");
}

/// PAGE-WRITES: `replace_beside` holds the writes it stages ahead of the lead to the page's whole successor rule.
/// Page 1 of three stands in format 1 and is offered in format 2 among the writes that leave with the lead: the
/// rule refuses it before any request, and the two pages beside it and the record commit. Fails where the staged
/// writes are held to the fence's rule, which leaves the format out.
#[test]
fn a_format_2_page_over_a_format_1_basis_staged_ahead_of_the_lead_is_refused_with_no_request() {
    let store = Shared::new();
    let held = beside_a_prefix_page(&store, 3, 1);
    refused_alone(&store, held, 1);
}

/// PAGE-WRITES: `replace_beside` holds the writes that follow the lead to the page's whole successor rule. Fifteen
/// writes leave with the lead, so the last of seventeen pages goes with the rest. It stands in format 1 and is
/// offered in format 2: the rule refuses it before any request, and the sixteen pages ahead of it and the record
/// commit. Fails where the writes behind the lead are held to the fence's rule, which leaves the format out.
#[test]
fn a_format_2_page_over_a_format_1_basis_behind_the_lead_s_run_is_refused_with_no_request() {
    let store = Shared::new();
    let pages = AT_ONCE as u16 + 1;
    let held = beside_a_prefix_page(&store, pages, pages - 1);
    refused_alone(&store, held, usize::from(pages - 1));
}
