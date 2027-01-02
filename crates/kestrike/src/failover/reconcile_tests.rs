use core::num::{NonZeroU16, NonZeroU32};

use crate::failover::attachments::Mismatch;
use crate::failover::evidence::Pair;
use crate::failover::identity::{Epoch, Exhid, Incarnation, Key as ReservationKey};
use crate::failover::loss::{
    CreateError, Decision, Health, Phase, Provider, Receipt, Request, SettleError, decide,
};
use crate::failover::reconcile::{
    AttachRecorded, Detachable, Flip, Listing, OperatorRelease, Readiness, ReconcileError,
    Reconciler, Retired, Settle, StandbyGate,
};
use crate::failover::records::Host;
use crate::failover::records::{
    Ancestry, AttachmentEvent, CoveragePage, CreationSource, ERA, EventKind, Layout, LayoutRefusal,
    Lineage, Modification, NamedCheckpoint, Reach, Record, RecordedPair, ShardRecord, Suffix,
    VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::retire::{Retirement, Role, Target, Trigger};
use crate::failover::sim::{host, layout};
use crate::failover::standbys::tests::roomy;
use crate::failover::standbys::{
    Attach, Census, Entry, Population, Refusal as PopulationRefusal, Slot, Zone,
};
use crate::net::ownership::{Shard, ShardGeneration};
use crate::storage::store::dynamo;
use crate::storage::store::sim::{Arm, AsProvisioner, AsReconciler, MemLog, Point, Shared, hooked};
use crate::storage::store::{Client, Key, Outcome, Read, Refusal, StoreError};
use crate::storage::store_tests::{
    OWNER, SPARE, UNKNOWN, client, committed, record, shard as sid, stored,
};

#[path = "acts_tests.rs"]
mod acts;
#[path = "creation_replay_tests.rs"]
pub(in crate::failover) mod creation_replay;
#[path = "endbind_replay_tests.rs"]
mod endbind_replay;
#[path = "loss_replay_tests.rs"]
mod loss_replay;
#[path = "reconcile_reach_tests.rs"]
mod reach;
#[path = "operator_release_tests.rs"]
mod release;
#[path = "replay_driver_tests.rs"]
pub(in crate::failover) mod replay_driver;
#[path = "reconcile_settle_tests.rs"]
mod settle;
#[path = "standbys_replay_tests.rs"]
mod standbys_replay;
#[path = "reconcile_stated_tests.rs"]
mod stated;

fn vol(name: &str) -> VolumeId {
    VolumeId::new(name).unwrap()
}

/// The long-running reconciler, over the store as its principal reaches it.
fn reconciler(store: &Shared) -> Reconciler<AsReconciler<Shared>, MemLog> {
    Reconciler::new(Client::open(AsReconciler(store.clone()), MemLog::default()).unwrap())
}

/// The shard provisioner, over the store as its principal reaches it.
fn provisioner(store: &Shared) -> Reconciler<AsProvisioner<Shared>, MemLog> {
    Reconciler::new(Client::open(AsProvisioner(store.clone()), MemLog::default()).unwrap())
}

/// A provider whose `read_volume` lists `volume` at `UNITS` units under the layout tag [`layout`].
fn listing(volume: VolumeId) -> Provisioner {
    let listed = crate::failover::loss::ListedLayout {
        units: crate::failover::zone_loop::tests::world::UNITS,
        layout: Some(layout()),
    };
    Provisioner {
        listed: vec![(volume, listed)],
        ..Provisioner::default()
    }
}

/// [`record`] with no spare: the record a shard is created with.
fn empty() -> ShardRecord {
    ShardRecord {
        spare: None,
        ..record()
    }
}

/// The volume record `store` holds now, read without consuming a scheduled arm.
fn stored_volume(store: &Shared, id: VolumeId) -> VolumeRecord {
    let item = store.0.borrow().current(&Key::Volume(id)).cloned().unwrap();
    VolumeRecord::decode(&item.value).unwrap()
}

fn commits(store: &Shared, key: Key) -> usize {
    store.0.borrow().commit_count(&key)
}

/// Replaces the volume record of `id` with `edit` of it, as another writer.
fn edit_volume(store: &Shared, id: VolumeId, edit: impl FnOnce(&VolumeRecord) -> VolumeRecord) {
    let held = store.0.borrow().current(&Key::Volume(id)).cloned().unwrap();
    let next = edit(&VolumeRecord::decode(&held.value).unwrap());
    let write = crate::storage::store::Write::Exact {
        expect: held.version,
        value: next.encode(),
    };
    let written = crate::storage::store::Store::write(&mut store.clone(), &Key::Volume(id), &write);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
}

/// `held` with host `h`'s live entry ended in place, as the reconciler's end write leaves it.
fn ended(held: &VolumeRecord, h: u64) -> VolumeRecord {
    let mut next = held.clone();
    let at = next.live(host(h)).unwrap();
    next.events
        .iter_mut()
        .find(|event| event.seq == at)
        .unwrap()
        .kind = EventKind::Ended;
    next
}

/// `held` with host `h`'s latest entry marked gone, as the reconciler's gone write leaves an ended entry.
fn gone(held: &VolumeRecord, h: u64) -> VolumeRecord {
    let mut next = held.clone();
    next.events
        .iter_mut()
        .rfind(|event| event.host == host(h))
        .unwrap()
        .kind = EventKind::Gone;
    next
}

/// The format version of the volume record `store` holds now, read from its stored bytes without consuming a
/// scheduled arm.
fn stored_format(store: &Shared, id: VolumeId) -> u16 {
    let item = store.0.borrow().current(&Key::Volume(id)).cloned().unwrap();
    u16::from_be_bytes([item.value[4], item.value[5]])
}

/// A client over `store` that counts every request it submits, failed ones included.
fn counting(
    store: &Shared,
) -> (
    Client<crate::storage::store::sim::Counting<Shared>, MemLog>,
    crate::storage::store::sim::Requests,
) {
    let requests = crate::storage::store::sim::Requests::default();
    let client = Client::open(
        crate::storage::store::sim::Counting {
            store: store.clone(),
            requests: requests.clone(),
        },
        MemLog::default(),
    )
    .unwrap();
    (client, requests)
}

/// Bumps `E` as the owner.
fn bump(store: &Shared) {
    let mut owner = client(store);
    let read = owner.read::<ShardRecord>(Key::Shard(sid())).unwrap();
    owner.bump(&read).unwrap();
}

/// Provisions `id` with the shard [`sid`] named on its record, as a create under that shard's replacement receipt
/// leaves it, and records its attach to `holder`: a replacement of the shard that no shard record names yet.
fn attach(
    reconciler: &mut Reconciler<AsReconciler<Shared>, MemLog>,
    id: VolumeId,
    holder: u64,
) -> AttachRecorded {
    attach_for(reconciler, sid(), id, holder)
}

/// [`attach`] for a replacement of `shard`: the record of `id` names `shard`.
fn attach_for(
    reconciler: &mut Reconciler<AsReconciler<Shared>, MemLog>,
    shard: Shard,
    id: VolumeId,
    holder: u64,
) -> AttachRecorded {
    reconciler
        .provision(shard, id, layout(), crate::failover::records::Reach::Shared)
        .unwrap();
    reconciler.record_attach(id, host(holder), ERA).unwrap()
}

fn attach_unnamed(store: &Shared, id: VolumeId, holder: u64) -> AttachRecorded {
    provision_unnamed(store, id);
    reconciler(store)
        .record_attach(id, host(holder), ERA)
        .unwrap()
}

fn provision_unnamed(store: &Shared, id: VolumeId) -> Read<VolumeRecord> {
    client(store)
        .create(Key::Volume(id), unnamed(id, layout()))
        .unwrap()
}

pub(in crate::failover) fn unnamed(id: VolumeId, layout: Layout) -> VolumeRecord {
    VolumeRecord {
        shard: None,
        ..creation_replay::provisioning(id, layout)
    }
}

/// Names `id`, attached to host `holder`, the spare of `shard` by an exact-version write of the shard record, as
/// another writer of the store that reads no volume record: a spare whose own record names any shard or none.
fn name_spare(store: &Shared, shard: Shard, id: VolumeId, holder: u64) {
    let mut writer = client(store);
    let read = writer.read::<ShardRecord>(Key::Shard(shard)).unwrap();
    let next = ShardRecord {
        spare: Some((id, host(holder))),
        ..*read.value()
    };
    writer.replace(&read, next).unwrap();
}

/// `world` returns a store where `OWNER` holds the first volume of the shard from [`empty`].
fn world() -> Shared {
    let store = Shared::new();
    create_first(&store, empty()).unwrap();
    reconciler(&store)
        .record_attach(record().active, host(OWNER), ERA)
        .unwrap();
    store
}

fn create_first(store: &Shared, record: ShardRecord) -> Result<Read<ShardRecord>, ReconcileError> {
    provisioner(store).create_first(record, layout(), ERA, None)
}

fn unnamed_world() -> Shared {
    let store = Shared::new();
    provisioner(&store).create_shard_witnessed(empty()).unwrap();
    attach_unnamed(&store, record().active, OWNER);
    store
}

/// [`world`] with `vol-0b`, attached to the standby, named the spare.
fn spared() -> (Shared, AttachRecorded) {
    let store = world();
    let mut reconciler = reconciler(&store);
    let spare = attach(&mut reconciler, vol("vol-0b"), SPARE);
    reconciler
        .add_spare(sid(), Target::of(&empty()), &spare)
        .unwrap();
    (store, spare)
}

fn drop_request(shard: Shard, id: VolumeId, target: Target) -> Retirement {
    Retirement::new(
        shard,
        id,
        Role::Spare,
        target,
        Trigger::Attachment(Mismatch::Duplicate),
    )
    .unwrap()
}

/// The requests each step makes, in order; a count names how many pass before the faulted one.
/// `create_shard` on an empty store: shard read, one create per page, then the shard create.
const FIRST_PAGE_CREATE: usize = 1;
fn shard_create() -> usize {
    1 + usize::from(empty().pages.get())
}
/// `record_attach`: volume read, then its write.
const ATTACH_WRITE: usize = 1;
/// `add_spare`: shard read, volume read, receipt read, then the naming write.
const NAMING_WRITE: usize = 3;
/// `flip`: shard read, spare read, active read, spare rewrite, active mark, receipt read, then the flip.
const SPARE_REWRITE: usize = 3;
const ACTIVE_MARK: usize = 4;
const FLIP_WRITE: usize = 6;
/// `retire` of a volume at or past active reads the volume and shard, writes the retired state, then conditions
/// the settling write on the shard version read.
const RETIRE_WRITE: usize = 2;
const RETIRE_SETTLE: usize = 3;
/// `retire` of a volume short of active: volume read, shard read, the read of the shard's receipt, then the
/// retired-state write.
const UNACTIVATED_RETIRE_WRITE: usize = 3;

const REMOVAL: usize = 5;
const SPARE_RETIRE_WRITE: usize = 6;
const SPARE_SETTLE: usize = 7;
/// `retire` of a volume already retired: volume read, shard read, then the settling write.
const RETIRED_SETTLE: usize = 2;
/// When the volume is already retired, `retire_spare` reads the volume and shard, then reads and writes the active volume
/// before performing the settling shard write.
const SPARE_RETIRED_SETTLE: usize = 4;
const STANDBY_WRITE: usize = 3;

/// Schedules `requests` passing requests and then `arm`, asserts that the step returns no witness, and returns
/// the retry's result.
fn unknown_then_retry<T: std::fmt::Debug>(
    store: &Shared,
    requests: usize,
    arm: Arm,
    mut step: impl FnMut() -> Result<T, ReconcileError>,
) -> Result<T, ReconcileError> {
    park(store, requests, arm);
    let first = step();
    assert!(
        matches!(first, Err(ReconcileError::Store(StoreError::Unknown))),
        "{arm:?}: {first:?}"
    );
    step()
}

/// Schedules `requests` passing requests and then `arm`.
fn park(store: &Shared, requests: usize, arm: Arm) {
    for _ in 0..requests {
        store.schedule(Arm::Pass);
    }
    store.schedule(arm);
}

/// A flip retried after an unknown outcome repeats the flip of its tenure when the first did not commit, and finds
/// the shard past that generation when it did, even after another reconciler named a new spare at the next
/// generation; a retry after the owner's `E` bump refuses as stale. The shard flips once from that tenure, the
/// flip clears the checkpoint a host named, and the displaced volume's record shows it active.
#[test]
fn flip_retry_idempotent_on_generation() {
    let g = record().generation.get();
    for arm in UNKNOWN {
        let commit = committed(arm);
        let (store, _) = spared();
        let mut owner = client(&store);
        let read = owner.read::<ShardRecord>(Key::Shard(sid())).unwrap();
        let published = ShardRecord {
            checkpoint: Some(NamedCheckpoint {
                slot: 1,
                session: (3 << 32) | 2,
                capture: 1,
                units: 4,
            }),
            ..*read.value()
        };
        owner.replace(&read, published).unwrap();
        let target = Target::of(&published);
        let mut reconciler = reconciler(&store);
        park(&store, FLIP_WRITE, arm);
        assert_eq!(
            reconciler.flip(&StandbyGate::qualified(), sid(), target),
            Err(ReconcileError::Store(StoreError::Unknown))
        );
        if commit {
            let mut other = self::reconciler(&store);
            let next = attach(&mut other, vol("vol-0d"), 14);
            other
                .add_spare(sid(), Target::of(&stored(&store).1), &next)
                .unwrap();
        }
        let retried = reconciler
            .flip(&StandbyGate::qualified(), sid(), target)
            .unwrap();
        match (commit, retried) {
            (true, Flip::Past) => {
                assert_eq!(stored(&store).1.spare, Some((vol("vol-0d"), host(14))));
            }
            (false, Flip::Flipped(flipped)) => assert_eq!(flipped.generation().get(), g + 1),
            (commit, other) => panic!("commit {commit}: {other:?}"),
        }
        assert_eq!(
            reconciler.flip(&StandbyGate::qualified(), sid(), target),
            Ok(Flip::Past),
            "{arm:?}"
        );
        assert_eq!(store.0.borrow().flips, vec![g], "{arm:?}: one flip of g");
        let after = stored(&store).1;
        assert_eq!(
            (
                after.generation.get(),
                after.active,
                after.owner,
                after.attempts,
                after.checkpoint
            ),
            (g + 1, vol("vol-0b"), host(SPARE), 0, None)
        );
        assert_eq!(
            stored_volume(&store, record().active).state,
            VolumeState::Active
        );
    }

    let (store, _) = spared();
    let target = Target::of(&stored(&store).1);
    let mut reconciler = reconciler(&store);
    park(&store, FLIP_WRITE, Arm::Timeout { commit: false });
    assert_eq!(
        reconciler.flip(&StandbyGate::qualified(), sid(), target),
        Err(ReconcileError::Store(StoreError::Unknown))
    );
    bump(&store);
    assert_eq!(
        reconciler.flip(&StandbyGate::qualified(), sid(), target),
        Err(ReconcileError::Stale),
        "a restarted tenure is not flipped"
    );
    let later = Target {
        generation: ShardGeneration::new(g + 1).unwrap(),
        ..target
    };
    assert_eq!(
        reconciler.flip(&StandbyGate::qualified(), sid(), later),
        Err(ReconcileError::Stale)
    );
    assert!(store.0.borrow().flips.is_empty());
}

/// Every reconciler write whose outcome is unknown, committed or not, returns no witness; its retry reads the
/// record and either finds the committed value or makes the write, so each record holds one commit of the step,
/// except the settling shard write and the flip's spare rewrite, which every attempt makes again.
#[test]
fn unknown_outcome_adopts_nothing() {
    let active = record().active;
    for arm in UNKNOWN {
        let commit = committed(arm);
        let store = Shared::new();
        unknown_then_retry(&store, shard_create(), arm, || {
            provisioner(&store).create_shard_witnessed(empty())
        })
        .unwrap();
        assert_eq!(commits(&store, Key::Shard(sid())), 1, "{arm:?}");
        let paged = Shared::new();
        let mut paging = provisioner(&paged);
        unknown_then_retry(&paged, FIRST_PAGE_CREATE, arm, || {
            paging.create_shard_witnessed(empty())
        })
        .unwrap();
        for page in 0..empty().pages.get() {
            assert_eq!(
                commits(&paged, Key::Page(sid(), page)),
                1,
                "{arm:?}: page {page}"
            );
        }
        assert_eq!(commits(&paged, Key::Shard(sid())), 1, "{arm:?}");

        let mut reconciler = reconciler(&store);
        unknown_then_retry(&store, 0, arm, || {
            reconciler.provision(
                sid(),
                active,
                layout(),
                crate::failover::records::Reach::Shared,
            )
        })
        .unwrap();
        unknown_then_retry(&store, ATTACH_WRITE, arm, || {
            reconciler.record_attach(active, host(OWNER), ERA)
        })
        .unwrap();
        assert_eq!(commits(&store, Key::Volume(active)), 2, "{arm:?}");
        let spare = attach(&mut reconciler, vol("vol-0b"), SPARE);
        let target = Target::of(&empty());
        unknown_then_retry(&store, NAMING_WRITE, arm, || {
            reconciler.add_spare(sid(), target, &spare)
        })
        .unwrap();
        assert_eq!(commits(&store, Key::Shard(sid())), 2, "{arm:?}");

        unknown_then_retry(&store, FLIP_WRITE, arm, || {
            reconciler.flip(&StandbyGate::qualified(), sid(), target)
        })
        .unwrap();
        assert_eq!(
            commits(&store, Key::Volume(active)),
            3,
            "{arm:?}: create, attach, active"
        );
        assert_eq!(commits(&store, Key::Shard(sid())), 3, "{arm:?}: one flip");

        unknown_then_retry(&store, RETIRE_WRITE, arm, || {
            reconciler.retire(sid(), active)
        })
        .unwrap();
        assert_eq!(
            commits(&store, Key::Volume(active)),
            4,
            "{arm:?}: create, attach, active, retire"
        );
        assert_eq!(stored_volume(&store, active).state, VolumeState::Retired);
        let shard = commits(&store, Key::Shard(sid()));
        unknown_then_retry(&store, RETIRED_SETTLE, arm, || {
            reconciler.retire(sid(), active)
        })
        .unwrap();
        assert_eq!(
            commits(&store, Key::Shard(sid())),
            shard + 1 + usize::from(commit),
            "{arm:?}: one settling write per attempt that commits it"
        );

        let next = Target::of(&stored(&store).1);
        for (id, requests) in [
            ("vol-0d", REMOVAL),
            ("vol-0e", SPARE_RETIRE_WRITE),
            ("vol-0f", SPARE_SETTLE),
        ] {
            let spare = attach(&mut reconciler, vol(id), 14);
            reconciler.add_spare(sid(), next, &spare).unwrap();
            let request = drop_request(sid(), vol(id), next);
            let shard_commits = commits(&store, Key::Shard(sid()));
            unknown_then_retry(&store, requests, arm, || {
                reconciler.retire_spare(sid(), &request)
            })
            .unwrap();
            assert_eq!(stored_volume(&store, vol(id)).state, VolumeState::Retired);
            assert_eq!(commits(&store, Key::Volume(vol(id))), 3, "{arm:?}: {id}");
            assert_eq!(stored(&store).1.spare, None, "{arm:?}: {id}");
            let repeated = requests == SPARE_SETTLE && commit;
            assert_eq!(
                commits(&store, Key::Shard(sid())),
                shard_commits + 2 + usize::from(repeated),
                "{arm:?}: {id}: one removal, and one settling write per attempt that commits it"
            );
        }
    }

    for requests in [SPARE_REWRITE, ACTIVE_MARK] {
        for arm in UNKNOWN {
            let (store, _) = spared();
            unknown_then_retry(&store, requests, arm, || {
                reconciler(&store).flip(&StandbyGate::qualified(), sid(), Target::of(&empty()))
            })
            .unwrap();
            assert_eq!(store.0.borrow().flips, vec![record().generation.get()]);
            let spare = commits(&store, Key::Volume(vol("vol-0b")));
            let mark = commits(&store, Key::Volume(active));
            let committed = committed(arm);
            let rewrites = match requests {
                SPARE_REWRITE => 1 + usize::from(committed),
                _ => 2,
            };
            assert_eq!((spare, mark), (2 + rewrites, 2), "{arm:?} at {requests}");
        }
    }
}

/// Shard creation refuses a record with a spare, a standby, a checkpoint, an attempt, a cut or an ancestry before any
/// request; a
/// replay finds its own record after the owner bumped `E` and makes no page write; a shard record that differs in
/// any field a creation sets, or a page another writer changed, refuses, and no shard record is created over such
/// a page.
#[test]
fn create_shard_adopts_only_its_own_records() {
    let store = Shared::new();
    let mut provisioner = provisioner(&store);
    for unclean in [
        record(),
        ShardRecord {
            standby: record().spare.map(|(_, host)| host),
            ..empty()
        },
        ShardRecord {
            checkpoint: Some(NamedCheckpoint::default()),
            ..empty()
        },
        ShardRecord {
            attempts: 1,
            ..empty()
        },
        ShardRecord { cut: 1, ..empty() },
        ShardRecord {
            ancestry: Ancestry::new(&[Suffix {
                session: crate::net::ownership::session_of(empty().generation.get() as u32, 2),
                start: 0,
                certified: 1,
                end: 1,
            }])
            .unwrap(),
            ..empty()
        },
    ] {
        store.schedule(Arm::Unavailable);
        assert_eq!(
            provisioner.create_shard_witnessed(unclean).map(drop),
            Err(ReconcileError::Unclean)
        );
        assert_eq!(
            client(&store)
                .read::<ShardRecord>(Key::Shard(sid()))
                .map(drop),
            Err(StoreError::Unavailable),
            "the scheduled arm is left for the next request"
        );
    }
    assert_eq!(commits(&store, Key::Page(sid(), 0)), 0);

    provisioner.create_shard_witnessed(empty()).unwrap();
    bump(&store);
    store.schedule(Arm::Pass);
    store.schedule(Arm::Unavailable);
    let replay = provisioner.create_shard_witnessed(empty()).unwrap();
    assert_eq!(replay.value().attempts, 1);
    assert_eq!(
        client(&store)
            .read::<ShardRecord>(Key::Shard(sid()))
            .map(drop),
        Err(StoreError::Unavailable),
        "the replay made one read and no page write"
    );
    assert_eq!(commits(&store, Key::Page(sid(), 0)), 1);
    for other in [
        ShardRecord {
            active: vol("vol-0e"),
            ..empty()
        },
        ShardRecord {
            generation: ShardGeneration::new(4).unwrap(),
            ..empty()
        },
        ShardRecord {
            owner: host(15),
            ..empty()
        },
        ShardRecord {
            pages: NonZeroU16::new(3).unwrap(),
            ..empty()
        },
        ShardRecord {
            page_cap: NonZeroU32::new(40_960).unwrap(),
            ..empty()
        },
        ShardRecord {
            namespace: crate::failover::records::Namespace::new([0x22; 16]).unwrap(),
            ..empty()
        },
    ] {
        assert_eq!(
            provisioner.create_shard_witnessed(other).map(drop),
            Err(ReconcileError::Conflict),
            "{other:?}"
        );
    }
    assert_eq!(stored(&store).1.active, record().active);
    assert_eq!(commits(&store, Key::Shard(sid())), 2);

    for page in [
        CoveragePage {
            fence: 1,
            ..CoveragePage::default()
        },
        CoveragePage {
            entries: vec![1],
            ..CoveragePage::default()
        },
    ] {
        let store = Shared::new();
        client(&store).create(Key::Page(sid(), 1), page).unwrap();
        assert_eq!(
            self::provisioner(&store)
                .create_shard_witnessed(empty())
                .map(drop),
            Err(ReconcileError::Conflict)
        );
        assert_eq!(commits(&store, Key::Shard(sid())), 0);
    }
    let store = Shared::new();
    let mut host = client(&store);
    let read = host
        .create(Key::Page(sid(), 1), CoveragePage::default())
        .unwrap();
    host.replace(&read, CoveragePage::default()).unwrap();
    assert_eq!(
        self::provisioner(&store)
            .create_shard_witnessed(empty())
            .map(drop),
        Err(ReconcileError::Conflict),
        "an empty page past its first version was written"
    );
    assert_eq!(commits(&store, Key::Shard(sid())), 0);
}

/// A shard record another provisioner creates between this call's read and its create refuses the create on
/// its condition; the call returns that record when it records the same creation and refuses otherwise.
#[test]
fn create_shard_race_compares_the_winner() {
    for (winner, expected) in [
        (empty(), Ok(())),
        (
            ShardRecord {
                active: vol("vol-0e"),
                ..empty()
            },
            Err(ReconcileError::Conflict),
        ),
    ] {
        let store = Shared::new();
        let inner = store.clone();
        let hook = hooked(&store, Key::Shard(sid()), Point::BeforeWrite, move || {
            client(&inner).create(Key::Shard(sid()), winner).unwrap();
        });
        let mut provisioner = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
        assert_eq!(
            provisioner.create_shard_witnessed(empty()).map(drop),
            expected
        );
        assert_eq!(commits(&store, Key::Shard(sid())), 1);
        assert_eq!(stored(&store).1, winner);
    }
}

/// Provisioning creates a provisioned record with no lineage, modification or event; a replay finds it, and a
/// record of another layout refuses and stays.
#[test]
fn provision_creates_one_provisioning_record() {
    let store = world();
    let mut reconciler = reconciler(&store);
    let id = vol("vol-0c");
    let expected = creation_replay::provisioning(id, layout());
    assert_eq!(
        reconciler
            .provision(sid(), id, layout(), crate::failover::records::Reach::Shared)
            .unwrap()
            .value(),
        &expected
    );
    assert_eq!(stored_volume(&store, id), expected);
    assert_eq!(
        reconciler
            .provision(sid(), id, layout(), crate::failover::records::Reach::Shared)
            .unwrap()
            .value(),
        &expected
    );
    let other = Layout {
        units: 128,
        ..layout()
    };
    assert_eq!(
        reconciler
            .provision(sid(), id, other, crate::failover::records::Reach::Shared)
            .map(drop),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(stored_volume(&store, id), expected);
    assert_eq!(commits(&store, Key::Volume(id)), 1);
    let below = vol("vol-0d");
    let small = Layout {
        units: 9,
        ..layout()
    };
    assert_eq!(
        reconciler
            .provision(sid(), below, small, crate::failover::records::Reach::Shared)
            .map(drop),
        Err(ReconcileError::Layout(LayoutRefusal::BelowFloor {
            units: 9,
            floor: 18
        }))
    );
    assert_eq!(commits(&store, Key::Volume(below)), 0);
}

/// An attach is recorded only on a provisioned record with no lineage or modification and no event; a replay
/// must match the host and the era, and every refusal leaves the record as it was.
#[test]
fn record_attach_refuses_another_record() {
    let store = world();
    let mut reconciler = reconciler(&store);
    let id = vol("vol-0c");
    reconciler
        .provision(sid(), id, layout(), crate::failover::records::Reach::Shared)
        .unwrap();
    reconciler.record_attach(id, host(15), ERA).unwrap();
    let held = stored_volume(&store, id);
    for (holder, era) in [(SPARE, ERA), (15, ERA + 1)] {
        assert_eq!(
            reconciler.record_attach(id, host(holder), era).map(drop),
            Err(ReconcileError::Conflict),
            "host {holder}, era {era}"
        );
    }
    assert_eq!(stored_volume(&store, id), held);
    assert_eq!(commits(&store, Key::Volume(id)), 2);

    let mut other = client(&store);
    for (name, edit) in [
        (
            "vol-0d",
            VolumeRecord {
                source: CreationSource::Foreign,
                ..held.clone()
            },
        ),
        (
            "vol-0e",
            VolumeRecord {
                lineage: Lineage::Snapshot,
                ..held.clone()
            },
        ),
        (
            "vol-0f",
            VolumeRecord {
                modification: Some(Modification::InProgress),
                ..held.clone()
            },
        ),
        (
            "vol-0a1",
            VolumeRecord {
                layout: Layout {
                    units: 9,
                    ..layout()
                },
                ..held.clone()
            },
        ),
    ] {
        let record = VolumeRecord {
            volume: vol(name),
            state: VolumeState::Provisioning,
            next: 0,
            events: Vec::new(),
            ..edit
        };
        assert!(record.uncompacted(), "{name}");
        other
            .create(Key::Volume(vol(name)), record.clone())
            .unwrap();
        assert_eq!(
            reconciler.record_attach(vol(name), host(15), ERA).map(drop),
            Err(ReconcileError::Conflict),
            "{name}"
        );
        assert_eq!(stored_volume(&store, vol(name)), record);
    }
    let clean = VolumeRecord {
        volume: vol("vol-0a2"),
        state: VolumeState::Provisioning,
        next: 0,
        events: Vec::new(),
        ..held.clone()
    };
    let compacted = VolumeRecord {
        volume: vol("vol-0a3"),
        next: 1,
        ..clean.clone()
    };
    other
        .create(Key::Volume(compacted.volume), compacted.clone())
        .unwrap();
    assert_eq!(
        reconciler
            .record_attach(vol("vol-0a3"), host(15), ERA)
            .map(drop),
        Err(ReconcileError::Conflict),
        "a compacted history"
    );
    assert_eq!(stored_volume(&store, vol("vol-0a3")), compacted);
    assert_eq!(commits(&store, Key::Volume(vol("vol-0a3"))), 1);
    other.create(Key::Volume(clean.volume), clean).unwrap();
    assert!(
        reconciler
            .record_attach(vol("vol-0a2"), host(15), ERA)
            .is_ok(),
        "the same record without an edit takes its attach"
    );
    let recorded = stored_volume(&store, vol("vol-0a2"));
    assert!(
        reconciler
            .record_attach(vol("vol-0a2"), host(15), ERA)
            .is_ok(),
        "a replay over the recorded attach"
    );
    let mut bound = VolumeRecord {
        volume: vol("vol-0a4"),
        ..recorded.clone()
    };
    bound.events[0].instance = crate::failover::attachments::InstanceId::new("i-0000000f");
    assert!(bound.events[0].instance.is_some());
    other
        .create(Key::Volume(bound.volume), bound.clone())
        .unwrap();
    assert_eq!(
        reconciler
            .record_attach(vol("vol-0a4"), host(15), ERA)
            .map(drop),
        Err(ReconcileError::Conflict),
        "a replay over an attach that binds an instance"
    );
    assert_eq!(stored_volume(&store, vol("vol-0a4")), bound);
    assert_eq!(stored_volume(&store, vol("vol-0a2")), recorded);
    assert_eq!(commits(&store, Key::Volume(vol("vol-0a2"))), 2);
    let read = other.read::<VolumeRecord>(Key::Volume(id)).unwrap();
    let modified = VolumeRecord {
        modification: Some(Modification::Completed),
        ..held
    };
    other.replace(&read, modified).unwrap();
    assert_eq!(
        reconciler.record_attach(id, host(15), ERA).map(drop),
        Err(ReconcileError::Conflict),
        "a replay over a modified record"
    );
}

/// add_spare refuses the active volume, a modified volume and a volume with an attachment event besides its one
/// attach, and writes nothing.
#[test]
fn add_spare_refuses_a_used_volume() {
    let store = world();
    let mut reconciler = reconciler(&store);
    let target = Target::of(&empty());
    let active = reconciler
        .record_attach(record().active, host(OWNER), ERA)
        .unwrap();
    let modified = attach(&mut reconciler, vol("vol-0c"), SPARE);
    edit_volume(&store, vol("vol-0c"), |held| VolumeRecord {
        modification: Some(Modification::InProgress),
        ..held.clone()
    });
    let detached = attach(&mut reconciler, vol("vol-0d"), SPARE);
    edit_volume(&store, vol("vol-0d"), |held| {
        let mut next = held.clone();
        next.push(EventKind::Detach, host(SPARE), ERA);
        next
    });
    let before = commits(&store, Key::Shard(sid()));
    for (case, attached) in [
        ("active", &active),
        ("modified", &modified),
        ("detached", &detached),
    ] {
        assert_eq!(
            reconciler.add_spare(sid(), target, attached).map(drop),
            Err(ReconcileError::Conflict),
            "{case}"
        );
    }
    assert_eq!(commits(&store, Key::Shard(sid())), before);
    assert_eq!(stored(&store).1.spare, None);
}

/// `held` with its history compacted from the front and its one attach event kept one number later.
fn compact_history(held: &VolumeRecord) -> VolumeRecord {
    let mut next = held.clone();
    next.events[0].seq += 1;
    next.next += 1;
    next
}

/// `held` with a recorded pair of the spare host pinned to its first attach event.
fn register_pair(held: &VolumeRecord) -> VolumeRecord {
    VolumeRecord {
        pairs: vec![RecordedPair {
            host: host(SPARE),
            pair: Pair {
                exhid: Exhid::new([0xE1; 16]).unwrap(),
                key: ReservationKey::new(Epoch::new(2).unwrap(), Incarnation::new(1).unwrap()),
            },
            attach: held.events[0].seq,
            limits: None,
        }],
        ..held.clone()
    }
}

/// `held` with its fence raised to the session `(1, 2)`.
fn raise_fence(held: &VolumeRecord) -> VolumeRecord {
    VolumeRecord {
        fence: crate::net::ownership::session_of(1, 2),
        ..held.clone()
    }
}

/// A volume whose history was compacted, or that holds a recorded pair or a raised fence, is no longer in the state
/// provisioning wrote: an attach replay over any of them refuses, add_spare naming one with a compacted history, a
/// pair or a fence refuses, and neither writes.
#[test]
fn a_compacted_or_registered_volume_is_not_unused() {
    let store = world();
    let mut reconciler = reconciler(&store);
    let target = Target::of(&empty());
    let compacted = vol("vol-0c");
    let attach_event = AttachmentEvent {
        seq: 1,
        kind: EventKind::Attach,
        host: host(SPARE),
        era: ERA,
        instance: None,
    };
    client(&store)
        .create(
            Key::Volume(compacted),
            VolumeRecord {
                volume: compacted,
                state: VolumeState::Fresh,
                source: CreationSource::Provisioned,
                lineage: Lineage::None,
                modification: None,
                layout: layout(),
                next: 2,
                forced: false,
                fence: 0,
                pairs: Vec::new(),
                events: vec![attach_event],
                shard: None,
            },
        )
        .unwrap();
    let registered = attach(&mut reconciler, vol("vol-0d"), SPARE);
    edit_volume(&store, vol("vol-0d"), register_pair);
    let fenced = attach(&mut reconciler, vol("vol-0e"), SPARE);
    edit_volume(&store, vol("vol-0e"), raise_fence);
    let trimmed = attach(&mut reconciler, vol("vol-0f"), SPARE);
    edit_volume(&store, vol("vol-0f"), compact_history);
    let volumes = [compacted, vol("vol-0d"), vol("vol-0e"), vol("vol-0f")];
    let before: Vec<_> = volumes
        .iter()
        .map(|id| commits(&store, Key::Volume(*id)))
        .collect();
    let shard_before = commits(&store, Key::Shard(sid()));
    for id in volumes {
        assert_eq!(
            reconciler.record_attach(id, host(SPARE), ERA).map(drop),
            Err(ReconcileError::Conflict),
            "an attach replay over {id:?}"
        );
    }
    for (case, attached) in [
        ("registered", &registered),
        ("fenced", &fenced),
        ("compacted", &trimmed),
    ] {
        assert_eq!(
            reconciler.add_spare(sid(), target, attached).map(drop),
            Err(ReconcileError::Conflict),
            "{case}"
        );
    }
    let after: Vec<_> = volumes
        .iter()
        .map(|id| commits(&store, Key::Volume(*id)))
        .collect();
    assert_eq!(after, before);
    assert_eq!(commits(&store, Key::Shard(sid())), shard_before);
    assert_eq!(stored(&store).1.spare, None);
}

/// A replay of a named spare writes nothing; a slot that holds another spare, or this volume under another
/// host, refuses.
#[test]
fn add_spare_replays_and_refuses_an_occupied_slot() {
    let (store, spare) = spared();
    let mut reconciler = reconciler(&store);
    let target = Target::of(&empty());
    let named = commits(&store, Key::Shard(sid()));
    assert_eq!(
        reconciler
            .add_spare(sid(), target, &spare)
            .unwrap()
            .value()
            .spare,
        Some((vol("vol-0b"), host(SPARE))),
    );
    let third = attach(&mut reconciler, vol("vol-0d"), SPARE);
    assert_eq!(
        reconciler.add_spare(sid(), target, &third).map(drop),
        Err(ReconcileError::Conflict),
        "another spare is named"
    );
    let mut other = client(&store);
    let read = other.read::<ShardRecord>(Key::Shard(sid())).unwrap();
    let rehosted = ShardRecord {
        spare: Some((vol("vol-0b"), host(14))),
        ..*read.value()
    };
    other.replace(&read, rehosted).unwrap();
    assert_eq!(
        reconciler.add_spare(sid(), target, &spare).map(drop),
        Err(ReconcileError::Conflict),
        "this volume under another host"
    );
    assert_eq!(commits(&store, Key::Shard(sid())), named + 1);
}

/// add_spare refuses a tenure the shard record no longer holds, after an owner change, an `E` bump or a flip, and
/// refuses the displaced active volume under the new tenure.
#[test]
fn add_spare_refuses_a_stale_tenure() {
    let store = world();
    let mut reconciler = reconciler(&store);
    let target = Target::of(&empty());
    let mine = attach(&mut reconciler, vol("vol-0b"), SPARE);
    let active = reconciler
        .record_attach(record().active, host(OWNER), ERA)
        .unwrap();
    let before = commits(&store, Key::Shard(sid()));
    for stale in [
        Target {
            owner: host(15),
            ..target
        },
        Target {
            attempts: 1,
            ..target
        },
    ] {
        assert_eq!(
            reconciler.add_spare(sid(), stale, &mine).map(drop),
            Err(ReconcileError::Stale),
            "{stale:?}"
        );
    }
    bump(&store);
    assert_eq!(
        reconciler.add_spare(sid(), target, &mine).map(drop),
        Err(ReconcileError::Stale),
        "the pre-bump tenure"
    );
    assert_eq!(commits(&store, Key::Shard(sid())), before + 1);

    let bumped = Target::of(&stored(&store).1);
    reconciler.add_spare(sid(), bumped, &mine).unwrap();
    reconciler
        .flip(&StandbyGate::qualified(), sid(), bumped)
        .unwrap();
    let flipped = commits(&store, Key::Shard(sid()));
    let next = Target::of(&stored(&store).1);
    let late = attach(&mut reconciler, vol("vol-0d"), SPARE);
    assert_eq!(
        reconciler.add_spare(sid(), bumped, &late).map(drop),
        Err(ReconcileError::Stale),
        "a retry from before the flip names no spare of the next generation"
    );
    assert_eq!(
        reconciler.add_spare(sid(), next, &active).map(drop),
        Err(ReconcileError::Conflict),
        "the displaced active volume"
    );
    assert_eq!(
        reconciler
            .record_attach(record().active, host(OWNER), ERA)
            .map(drop),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(commits(&store, Key::Shard(sid())), flipped);
    assert_eq!(stored(&store).1.spare, None);
}

/// The flip marks a displaced active volume whose record never left provisioning, so a later attach and naming of
/// it refuse.
#[test]
fn flip_marks_a_provisioning_active_volume() {
    let store = Shared::new();
    provisioner(&store).create_shard_witnessed(empty()).unwrap();
    let mut reconciler = reconciler(&store);
    reconciler
        .provision(
            sid(),
            record().active,
            layout(),
            crate::failover::records::Reach::Shared,
        )
        .unwrap();
    let spare = attach(&mut reconciler, vol("vol-0b"), SPARE);
    let target = Target::of(&empty());
    reconciler.add_spare(sid(), target, &spare).unwrap();
    reconciler
        .flip(&StandbyGate::qualified(), sid(), target)
        .unwrap();
    assert_eq!(
        stored_volume(&store, record().active).state,
        VolumeState::Active
    );
    assert_eq!(
        reconciler
            .record_attach(record().active, host(OWNER), ERA)
            .map(drop),
        Err(ReconcileError::Conflict)
    );
}

/// The stored volume record of `id`, its format and its commit count.
fn volume_at(store: &Shared, id: VolumeId) -> (VolumeRecord, u16, usize) {
    let count = commits(store, Key::Volume(id));
    (stored_volume(store, id), stored_format(store, id), count)
}

/// A flip of a shard's tenure over a client that counts its requests; true for a flip that committed.
type FlipStep = fn(
    Client<crate::storage::store::sim::Counting<Shared>, MemLog>,
    crate::net::ownership::Shard,
    Target,
) -> bool;

/// Runs `flip` for two shards in turn, each over a spare whose record names the shard and an active volume whose
/// record names none. The flip leaves the spare's record at the value it read, by one write that raises its
/// version (ACTIVATION-FENCE), and names its shard on the active volume it displaces, which it marks active by
/// one write: the flip makes four reads and three writes, and both stored records are format 4 after it.
fn assert_a_flip_names_its_shard(flip: FlipStep) {
    let store = unnamed_world();
    let other = extra_shard(&store, 1);
    let flips = [
        (sid(), record().active, vol("vol-0b")),
        (other, vol("vol-0d1"), vol("vol-0f")),
    ];
    for (shard, active, spare) in flips {
        attach_for(&mut reconciler(&store), shard, spare, SPARE);
        let read = client(&store).read::<ShardRecord>(Key::Shard(shard));
        let target = Target::of(read.unwrap().value());
        name_spare(&store, shard, spare, SPARE);
        let (spare_before, spare_format, spare_commits) = volume_at(&store, spare);
        let (active_before, active_format, active_commits) = volume_at(&store, active);
        assert_eq!(
            [
                (spare_before.shard, spare_format),
                (active_before.shard, active_format)
            ],
            [(Some(shard), 4), (None, 2)],
            "{shard:?}: the spare's record names the shard and the active volume's names none before the flip"
        );
        let (counted, requests) = counting(&store);
        assert!(flip(counted, shard, target), "{shard:?}");
        assert_eq!(requests.seen(), (4, 3), "{shard:?}");
        assert_eq!(
            volume_at(&store, spare),
            (spare_before, 4, spare_commits + 1),
            "the spare {shard:?} activates"
        );
        let displaced = VolumeRecord {
            shard: Some(shard),
            state: VolumeState::Active,
            ..active_before
        };
        assert_eq!(
            volume_at(&store, active),
            (displaced, 4, active_commits + 1),
            "the volume {shard:?} displaces"
        );
    }
}

/// A flip names its shard on the active volume it displaces and leaves the record of the spare it activates, which
/// names that shard already, at the value it read. Both are volumes its own shard read names, and two shards'
/// flips name each its own shard.
#[test]
fn a_flip_names_its_shard_on_the_volume_it_displaces_and_keeps_the_spare_s_record() {
    assert_a_flip_names_its_shard(|counted, shard, target| {
        let flipped = Reconciler::new(counted).flip(&StandbyGate::qualified(), shard, target);
        matches!(flipped, Ok(Flip::Flipped(_)))
    });
}

/// Negative control for the flip's naming: a planted flip that makes the step's four reads and three writes, the
/// spare's record rewritten unchanged and the displaced volume's marked active, and names no shard.
#[test]
#[should_panic(expected = "the volume Shard(7) displaces")]
fn negative_control_a_flip_that_names_no_shard_fails_the_naming_check() {
    assert_a_flip_names_its_shard(|mut writer, shard, _| {
        let read = writer.read::<ShardRecord>(Key::Shard(shard)).unwrap();
        let after = crate::failover::flip::flipped(read.value()).unwrap();
        let spare = writer.read::<VolumeRecord>(Key::Volume(after.active));
        let spare = spare.unwrap();
        writer.replace(&spare, spare.value().clone()).unwrap();
        let active = writer.read::<VolumeRecord>(Key::Volume(read.value().active));
        let active = active.unwrap();
        let marked = VolumeRecord {
            state: VolumeState::Active,
            ..active.value().clone()
        };
        writer.replace(&active, marked).unwrap();
        let receipt = writer.read::<Receipt>(Key::Replacement(shard));
        assert_eq!(receipt.map(drop), Err(StoreError::Absent));
        writer.flip(&read).is_ok()
    });
}

/// The flip's write of the displaced volume's record marks it active and names the flip's shard, whichever of the
/// two the record lacks, and a record that already holds both takes no write: the record a flip left whose flip
/// write did not commit.
#[test]
fn a_flip_writes_the_displaced_record_for_an_earlier_state_or_a_missing_shard_and_not_otherwise() {
    let active = record().active;
    type Edit = fn(&VolumeRecord) -> VolumeRecord;
    let marked: Edit = |held| VolumeRecord {
        state: VolumeState::Active,
        shard: None,
        ..held.clone()
    };
    let named: Edit = |held| VolumeRecord {
        shard: Some(sid()),
        ..held.clone()
    };
    let both: Edit = |held| VolumeRecord {
        state: VolumeState::Active,
        shard: Some(sid()),
        ..held.clone()
    };
    let cases = [
        ("active, naming no shard", marked, 1),
        ("fresh, naming the shard", named, 1),
        ("active, naming the shard", both, 0),
    ];
    for (what, edit, writes) in cases {
        let (store, _) = spared();
        edit_volume(&store, active, edit);
        let before = commits(&store, Key::Volume(active));
        let flipped =
            reconciler(&store).flip(&StandbyGate::qualified(), sid(), Target::of(&empty()));
        assert!(matches!(flipped, Ok(Flip::Flipped(_))), "{what}");
        let held = stored_volume(&store, active);
        assert_eq!(
            (held.shard, held.state),
            (Some(sid()), VolumeState::Active),
            "{what}"
        );
        assert_eq!(
            commits(&store, Key::Volume(active)),
            before + writes,
            "{what}"
        );
    }
}

/// The flip judges the displaced record's write by two fields, its state and its shard. For a displaced record in
/// each state, naming the flip's shard or none, that judgment equals the comparison of the whole record with its
/// next value, the record marked active from any earlier state and naming the shard: the flip commits one write of
/// exactly that value where the two differ and no write where they are equal.
#[test]
fn a_flip_writes_the_displaced_record_exactly_where_its_next_value_differs_in_every_state() {
    let active = record().active;
    let states = [
        VolumeState::Provisioning,
        VolumeState::Fresh,
        VolumeState::Active,
        VolumeState::Retired,
        VolumeState::Deleted,
    ];
    let mut differing = 0;
    for state in states {
        for shard in [None, Some(sid())] {
            let store = Shared::new();
            provisioner(&store).create_shard_witnessed(empty()).unwrap();
            let mut steps = reconciler(&store);
            provision_unnamed(&store, active);
            let spare = attach(&mut steps, vol("vol-0b"), SPARE);
            steps
                .add_spare(sid(), Target::of(&empty()), &spare)
                .unwrap();
            if (state, shard) != (VolumeState::Provisioning, None) {
                edit_volume(&store, active, |held| VolumeRecord {
                    state,
                    shard,
                    ..held.clone()
                });
            }
            let before = stored_volume(&store, active);
            assert_eq!((before.state, before.shard), (state, shard));
            let written = commits(&store, Key::Volume(active));
            let next = VolumeRecord {
                state: state.max(VolumeState::Active),
                shard: Some(sid()),
                ..before.clone()
            };
            let differs = next != before;
            differing += usize::from(differs);
            let flipped = steps.flip(&StandbyGate::qualified(), sid(), Target::of(&empty()));
            assert!(
                matches!(flipped, Ok(Flip::Flipped(_))),
                "{state:?}, {shard:?}: {flipped:?}"
            );
            assert_eq!(
                stored_volume(&store, active),
                next,
                "{state:?}, {shard:?}: the stored record"
            );
            assert_eq!(
                commits(&store, Key::Volume(active)),
                written + usize::from(differs),
                "{state:?}, {shard:?}: one write where the next value differs"
            );
        }
    }
    assert_eq!(differing, 7, "the cases with a write and the three without");
}

/// A flip of a shard's tenure over a client that counts its requests; `Ok(true)` for a flip that committed.
type FlipAttempt = fn(
    Client<crate::storage::store::sim::Counting<Shared>, MemLog>,
    Shard,
    Target,
) -> Result<bool, ReconcileError>;

/// [`Reconciler::flip`].
const FLIP: FlipAttempt = |client, shard, target| {
    let flipped = Reconciler::new(client).flip(&StandbyGate::qualified(), shard, target);
    flipped.map(|flip| matches!(flip, Flip::Flipped(_)))
};

/// A planted flip that makes the step's reads in its order and judges the spare unused, and then names its shard on
/// both volume records whatever shard they name, so that only the store client's successor rule stops it, at the
/// write of the record that names another shard. It runs over a store that holds no receipt of the shard.
const FLIP_THAT_READS_NO_NAME: FlipAttempt = |mut writer, shard, target| {
    let read = writer.read::<ShardRecord>(Key::Shard(shard))?;
    if Target::of(read.value()) != target {
        return Err(ReconcileError::Stale);
    }
    let after = crate::failover::flip::flipped(read.value()).map_err(StoreError::Flip)?;
    let spare = writer.read::<VolumeRecord>(Key::Volume(after.active))?;
    if !crate::failover::reconcile::unused(spare.value(), after.owner) {
        return Err(ReconcileError::Conflict);
    }
    let active = writer.read::<VolumeRecord>(Key::Volume(read.value().active))?;
    let activated = VolumeRecord {
        shard: Some(shard),
        ..spare.value().clone()
    };
    writer.replace(&spare, activated)?;
    let displaced = VolumeRecord {
        state: active.value().state.max(VolumeState::Active),
        shard: Some(shard),
        ..active.value().clone()
    };
    writer.replace(&active, displaced)?;
    let receipt = writer.read::<Receipt>(Key::Replacement(shard));
    assert_eq!(receipt.map(drop), Err(StoreError::Absent));
    writer.flip(&read)?;
    Ok(true)
};

/// Requires that `flip` refuses [`ReconcileError::ForeignVolume`] before any write where the record of `foreign`,
/// the spare `vol-0b` or the active volume the flip would displace, names `named`: another shard than the flip's,
/// or, for the spare, no shard. The other record is one the flip admits: where the displaced volume is foreign the
/// spare's record names the flip's shard, and where the spare is foreign the displaced volume's names none. The
/// flip refuses after `reads` reads, the shard read, the spare's read and, for the displaced volume, its read. The
/// shard record is not flipped, and it and both volume records keep their values and their commit counts.
/// [`a_flip_names_its_shard_on_the_volume_it_displaces_and_keeps_the_spare_s_record`] holds the flip of a spare
/// whose record names the flip's shard and a displaced volume whose record names none, which commits in four reads
/// and three writes.
fn a_flip_refuses_a_volume_by_the_shard_its_record_names(
    flip: FlipAttempt,
    what: &str,
    (foreign, named): (VolumeId, Option<Shard>),
    reads: usize,
) {
    let (active, spare) = (record().active, vol("vol-0b"));
    let store = world();
    if foreign == spare {
        attach_unnamed(&store, spare, SPARE);
    } else {
        attach(&mut reconciler(&store), spare, SPARE);
    }
    name_spare(&store, sid(), spare, SPARE);
    if named.is_some() {
        edit_volume(&store, foreign, |held| VolumeRecord {
            shard: named,
            ..held.clone()
        });
    }
    assert_eq!(
        stored_volume(&store, foreign).shard,
        named,
        "{what}: the shard the record names before the flip"
    );
    let keys = [Key::Shard(sid()), Key::Volume(spare), Key::Volume(active)];
    let before = keys.map(|key| commits(&store, key));
    let held = [spare, active].map(|id| stored_volume(&store, id));
    let shard = stored(&store).1;
    let (counted, requests) = counting(&store);
    let flipped = flip(counted, sid(), Target::of(&empty()));
    assert_eq!(
        flipped,
        Err(ReconcileError::ForeignVolume),
        "{what}: the flip's result"
    );
    assert_eq!(
        requests.seen(),
        (reads, 0),
        "{what}: {reads} reads and no write"
    );
    assert_eq!(
        keys.map(|key| commits(&store, key)),
        before,
        "{what}: the commits of the shard record and of both volume records"
    );
    assert_eq!(
        [spare, active].map(|id| stored_volume(&store, id)),
        held,
        "{what}: both volume records"
    );
    assert_eq!(stored(&store).1, shard, "{what}: the shard record");
}

/// The shard after [`sid`], which the refusal cases plant on a volume record as the name of another shard.
fn another_shard() -> Option<Shard> {
    Shard::new(sid().get() + 1)
}

/// A flip activates no spare whose record names another shard (NAME-UNDER-NAMED-SHARD): it refuses after the
/// spare's read, before any write.
#[test]
fn a_flip_refuses_a_spare_whose_record_names_another_shard_before_any_write() {
    a_flip_refuses_a_volume_by_the_shard_its_record_names(
        FLIP,
        "the spare",
        (vol("vol-0b"), another_shard()),
        2,
    );
}

/// A flip activates no spare whose record names no shard and names its shard on none (NAME-UNDER-NAMED-SHARD): it
/// refuses after the spare's read, before any write, so the spare's record names no shard after the refusal.
#[test]
fn a_flip_refuses_a_spare_whose_record_names_no_shard_before_any_write() {
    a_flip_refuses_a_volume_by_the_shard_its_record_names(
        FLIP,
        "the unnamed spare",
        (vol("vol-0b"), None),
        2,
    );
}

/// A flip displaces no active volume whose record names another shard: it reads that record before it writes the
/// spare's, and refuses before any write.
#[test]
fn a_flip_refuses_a_displaced_volume_whose_record_names_another_shard_before_any_write() {
    let displaced = record().active;
    a_flip_refuses_a_volume_by_the_shard_its_record_names(
        FLIP,
        "the displaced volume",
        (displaced, another_shard()),
        3,
    );
}

/// Negative control for the flip's check of the spare's record: the planted flip stops at the store client's
/// refusal of the spare's write.
#[test]
#[should_panic(expected = "the spare: the flip's result")]
fn negative_control_a_flip_that_reads_no_name_stops_at_the_spare_s_write() {
    a_flip_refuses_a_volume_by_the_shard_its_record_names(
        FLIP_THAT_READS_NO_NAME,
        "the spare",
        (vol("vol-0b"), another_shard()),
        2,
    );
}

/// Negative control for the flip's refusal of a spare whose record names no shard: the planted flip names its
/// shard on that record and commits.
#[test]
#[should_panic(expected = "the unnamed spare: the flip's result")]
fn negative_control_a_flip_that_reads_no_name_activates_a_spare_whose_record_names_no_shard() {
    a_flip_refuses_a_volume_by_the_shard_its_record_names(
        FLIP_THAT_READS_NO_NAME,
        "the unnamed spare",
        (vol("vol-0b"), None),
        2,
    );
}

/// Negative control for the flip's check of the displaced volume's record: the planted flip writes the spare's
/// record and stops at the store client's refusal of the displaced volume's write.
#[test]
#[should_panic(expected = "the displaced volume: the flip's result")]
fn negative_control_a_flip_that_reads_no_name_stops_at_the_displaced_volume_s_write() {
    let displaced = record().active;
    a_flip_refuses_a_volume_by_the_shard_its_record_names(
        FLIP_THAT_READS_NO_NAME,
        "the displaced volume",
        (displaced, another_shard()),
        3,
    );
}

/// Requires that a flip of `shard` refuses [`ReconcileError::ForeignVolume`] after its shard read and the read of
/// its spare `spare`, before any write: the shard record keeps its value, and it and the records of the spare and
/// of the shard's active volume keep their commit counts.
fn a_flip_refuses_its_named_spare(what: &str, store: &Shared, shard: Shard, spare: VolumeId) {
    let record = stored_shard(store, shard);
    assert_eq!(record.spare.map(|(named, _)| named), Some(spare), "{what}");
    let keys = [
        Key::Shard(shard),
        Key::Volume(spare),
        Key::Volume(record.active),
    ];
    let before = keys.map(|key| commits(store, key));
    let held = stored_volume(store, spare);
    let (counted, requests) = counting(store);
    let refused = FLIP(counted, shard, Target::of(&record));
    assert_eq!(
        refused,
        Err(ReconcileError::ForeignVolume),
        "{what}: the flip's result"
    );
    assert_eq!(requests.seen(), (2, 0), "{what}: two reads and no write");
    assert_eq!(
        keys.map(|key| commits(store, key)),
        before,
        "{what}: the commits of the shard record and of both volume records"
    );
    assert_eq!(
        stored_volume(store, spare),
        held,
        "{what}: the spare's record"
    );
    assert_eq!(
        stored_shard(store, shard),
        record,
        "{what}: the shard record"
    );
}

/// Where two shard records name one spare, the flip of the shard that the spare's record names activates it, and
/// the other shard's flip refuses after two reads and no write, before that flip and after it: shard 8's record
/// keeps its tenure, its active volume and its spare slot, and the records of the spare and of shard 8's active
/// volume keep their commit counts.
#[test]
fn of_two_shards_that_name_one_spare_the_shard_its_record_names_flips_and_the_other_refuses() {
    let store = world();
    let other = extra_shard(&store, 1);
    let spare = vol("vol-0b");
    attach(&mut reconciler(&store), spare, SPARE);
    name_spare(&store, sid(), spare, SPARE);
    name_spare(&store, other, spare, SPARE);
    assert_eq!(stored_volume(&store, spare).shard, Some(sid()));
    a_flip_refuses_its_named_spare("shard 8 before shard 7's flip", &store, other, spare);
    let first = FLIP(counting(&store).0, sid(), Target::of(&empty()));
    assert_eq!(first, Ok(true), "shard 7's flip");
    assert_eq!(
        (stored(&store).1.active, stored_volume(&store, spare).shard),
        (spare, Some(sid())),
        "shard 7 names the spare active and the spare's record names shard 7"
    );
    a_flip_refuses_its_named_spare("shard 8 after shard 7's flip", &store, other, spare);
}

/// Where two shard records name one spare whose record names no shard, neither flip activates it: each refuses
/// after two reads and no write, and the spare's record names no shard after both.
#[test]
fn of_two_shards_that_name_one_spare_whose_record_names_no_shard_neither_flips() {
    let store = world();
    let other = extra_shard(&store, 1);
    let spare = vol("vol-0b");
    attach_unnamed(&store, spare, SPARE);
    name_spare(&store, sid(), spare, SPARE);
    name_spare(&store, other, spare, SPARE);
    for (what, shard) in [("shard 7", sid()), ("shard 8", other)] {
        a_flip_refuses_its_named_spare(what, &store, shard, spare);
    }
    assert_eq!(stored_volume(&store, spare).shard, None);
    assert_eq!(stored(&store).1.active, record().active);
}

#[test]
fn retire_spare_refuses_a_named_spare_that_another_shard_s_flip_activated() {
    let store = world();
    let other = extra_shard(&store, 1);
    let spare = vol("vol-0b");
    attach(&mut reconciler(&store), spare, SPARE);
    name_spare(&store, sid(), spare, SPARE);
    name_spare(&store, other, spare, SPARE);
    assert_eq!(stored_volume(&store, spare).shard, Some(sid()));
    let flipped = FLIP(counting(&store).0, sid(), Target::of(&empty()));
    assert_eq!(flipped, Ok(true), "shard 7's flip");
    let served = stored_volume(&store, spare);
    assert_eq!(
        (stored(&store).1.active, served.shard),
        (spare, Some(sid())),
        "shard 7 names the spare active and the spare's record names shard 7"
    );
    let second = stored_shard(&store, other);
    assert_eq!(second.spare, Some((spare, host(SPARE))));
    let keys = [Key::Shard(other), Key::Volume(spare)];
    let before = keys.map(|key| commits(&store, key));
    let (counted, requests) = counting(&store);
    let refused = RETIRE_SPARE(counted, other, spare, Target::of(&second));
    assert_eq!(refused, Err(ReconcileError::ForeignVolume));
    assert_eq!(requests.seen(), (2, 0));
    assert_eq!(keys.map(|key| commits(&store, key)), before);
    assert_eq!(stored_volume(&store, spare), served);
    assert_eq!(stored_shard(&store, other), second);
}

/// A flip refuses a spare whose volume record is retired, modified, holds another event, has a compacted history,
/// holds a recorded pair or a raised fence, before any write.
#[test]
fn flip_refuses_a_used_spare() {
    let edits: [fn(&VolumeRecord) -> VolumeRecord; 6] = [
        |held: &VolumeRecord| VolumeRecord {
            state: VolumeState::Retired,
            ..held.clone()
        },
        |held: &VolumeRecord| VolumeRecord {
            modification: Some(Modification::InProgress),
            ..held.clone()
        },
        |held: &VolumeRecord| {
            let mut next = held.clone();
            next.push(EventKind::Force, host(SPARE), ERA);
            next
        },
        compact_history,
        register_pair,
        raise_fence,
    ];
    for edit in edits {
        let (store, _) = spared();
        edit_volume(&store, vol("vol-0b"), edit);
        let shard = commits(&store, Key::Shard(sid()));
        let spare = commits(&store, Key::Volume(vol("vol-0b")));
        let active = commits(&store, Key::Volume(record().active));
        assert_eq!(
            reconciler(&store).flip(&StandbyGate::qualified(), sid(), Target::of(&empty())),
            Err(ReconcileError::Conflict)
        );
        assert_eq!(commits(&store, Key::Shard(sid())), shard);
        assert_eq!(commits(&store, Key::Volume(vol("vol-0b"))), spare);
        assert_eq!(commits(&store, Key::Volume(record().active)), active);
        assert!(store.0.borrow().flips.is_empty());
    }
}

#[test]
fn a_below_floor_spare_is_refused_at_attach_replay_and_flip() {
    let store = world();
    let id = vol("vol-0e");
    let below = VolumeRecord {
        volume: id,
        state: VolumeState::Fresh,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout: Layout {
            units: 9,
            ..layout()
        },
        next: 1,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: vec![AttachmentEvent {
            seq: 0,
            kind: EventKind::Attach,
            host: host(SPARE),
            era: ERA,
            instance: None,
        }],
        shard: None,
    };
    let mut other = client(&store);
    other.create(Key::Volume(id), below.clone()).unwrap();
    let seeded = commits(&store, Key::Volume(id));
    let mut reconciler = reconciler(&store);
    assert_eq!(
        reconciler.record_attach(id, host(SPARE), ERA).map(drop),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(commits(&store, Key::Volume(id)), seeded);
    let witness = attach(&mut self::reconciler(&world()), id, SPARE);
    let before = commits(&store, Key::Shard(sid()));
    assert_eq!(
        reconciler
            .add_spare(sid(), Target::of(&empty()), &witness)
            .map(drop),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(commits(&store, Key::Shard(sid())), before);
    assert_eq!(stored(&store).1.spare, None);
    let read = other.read::<ShardRecord>(Key::Shard(sid())).unwrap();
    let named = ShardRecord {
        spare: Some((id, host(SPARE))),
        ..*read.value()
    };
    other.replace(&read, named).unwrap();
    let shard = commits(&store, Key::Shard(sid()));
    let active = commits(&store, Key::Volume(record().active));
    assert_eq!(
        reconciler.flip(&StandbyGate::qualified(), sid(), Target::of(&empty())),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(commits(&store, Key::Shard(sid())), shard);
    assert_eq!(commits(&store, Key::Volume(record().active)), active);
    assert_eq!(commits(&store, Key::Volume(id)), seeded);
    assert_eq!(stored_volume(&store, id), below);
    assert!(store.0.borrow().flips.is_empty());
}

/// Retirement refuses a volume the shard record names active, or spare before its removal, and writes nothing;
/// a spare's removal admits only its own tenure and the spare role.
#[test]
fn retire_refuses_a_named_volume() {
    let (store, _) = spared();
    let mut reconciler = reconciler(&store);
    let shard = commits(&store, Key::Shard(sid()));
    for id in [record().active, vol("vol-0b")] {
        let held = stored_volume(&store, id);
        assert_eq!(
            reconciler.retire(sid(), id).map(drop),
            Err(ReconcileError::Named)
        );
        assert_eq!(stored_volume(&store, id), held);
    }
    let target = Target::of(&empty());
    assert_eq!(
        reconciler
            .retire_spare(sid(), &drop_request(sid(), record().active, target))
            .map(drop),
        Err(ReconcileError::Named)
    );
    let active = Retirement::new(
        sid(),
        vol("vol-0b"),
        Role::Active,
        target,
        Trigger::Attachment(Mismatch::Duplicate),
    )
    .unwrap();
    assert_eq!(
        reconciler.retire_spare(sid(), &active).map(drop),
        Err(ReconcileError::Conflict)
    );
    for stale in [
        Target {
            attempts: 1,
            ..target
        },
        Target {
            owner: host(15),
            ..target
        },
    ] {
        assert_eq!(
            reconciler
                .retire_spare(sid(), &drop_request(sid(), vol("vol-0b"), stale))
                .map(drop),
            Err(ReconcileError::Stale)
        );
    }
    assert_eq!(commits(&store, Key::Shard(sid())), shard);
    assert_eq!(
        stored_volume(&store, vol("vol-0b")).state,
        VolumeState::Fresh
    );
}

/// `retire_spare` returns `ReconcileError::Stale` before any write when the request's `(g, owner, E)` differs from
/// the shard record's. The receipt that records the spare keeps its version, so a concurrent step's receipt write
/// still matches the receipt version it read.
#[test]
fn a_stale_spare_removal_leaves_the_receipt_that_records_the_spare() {
    let store = world();
    receipt_after(&store, 0);
    let made = create(&store, &mut Provisioner::default())
        .unwrap()
        .value()
        .volume;
    let attached = reconciler(&store)
        .record_attach(made, host(SPARE), ERA)
        .unwrap();
    let target = Target::of(&empty());
    reconciler(&store)
        .add_spare(sid(), target, &attached)
        .unwrap();
    assert_eq!(stored_receipt(&store).phase, Phase::Created(made));
    let keys = [
        Key::Replacement(sid()),
        Key::Shard(sid()),
        Key::Volume(made),
    ];
    let held = keys.map(|key| commits(&store, key));
    for stale in [
        Target {
            attempts: 1,
            ..target
        },
        Target {
            owner: host(15),
            ..target
        },
    ] {
        assert_eq!(
            reconciler(&store)
                .retire_spare(sid(), &drop_request(sid(), made, stale))
                .map(drop),
            Err(ReconcileError::Stale)
        );
    }
    assert_eq!(
        keys.map(|key| commits(&store, key)),
        held,
        "a stale removal commits no receipt, shard or volume write"
    );
}

/// A deleted volume takes no retired-state write; both retirement steps make the settling shard write and
/// return the witness. Retiring the displaced active volume keeps the next generation's spare, and both writes
/// keep a checkpoint the host named.
#[test]
fn retirement_keeps_what_it_does_not_retire() {
    let (store, _) = spared();
    let mut reconciler = reconciler(&store);
    reconciler
        .flip(&StandbyGate::qualified(), sid(), Target::of(&empty()))
        .unwrap();
    let next = Target::of(&stored(&store).1);
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(Key::Shard(sid())).unwrap();
    let named = NamedCheckpoint {
        slot: 1,
        session: (4 << 32) | 2,
        capture: 1,
        units: 4,
    };
    let published = ShardRecord {
        checkpoint: Some(named),
        ..*read.value()
    };
    owner.replace(&read, published).unwrap();
    let replacement = attach(&mut reconciler, vol("vol-0d"), 14);
    reconciler.add_spare(sid(), next, &replacement).unwrap();
    assert_eq!(
        stored(&store).1.checkpoint,
        Some(named),
        "add_spare keeps ck"
    );
    reconciler.retire(sid(), record().active).unwrap();
    let after = stored(&store).1;
    assert_eq!(after.spare, Some((vol("vol-0d"), host(14))));
    assert_eq!(after.checkpoint, Some(named));

    for (id, spare) in [("vol-0e", false), ("vol-0f", true)] {
        attach(&mut reconciler, vol(id), 15);
        edit_volume(&store, vol(id), |held| VolumeRecord {
            state: VolumeState::Deleted,
            ..held.clone()
        });
        let volume = commits(&store, Key::Volume(vol(id)));
        let shard = commits(&store, Key::Shard(sid()));
        if spare {
            reconciler
                .retire_spare(sid(), &drop_request(sid(), vol(id), next))
                .unwrap();
        } else {
            reconciler.retire(sid(), vol(id)).unwrap();
        }
        assert_eq!(commits(&store, Key::Volume(vol(id))), volume, "{id}");
        assert_eq!(commits(&store, Key::Shard(sid())), shard + 1, "{id}");
        assert_eq!(stored(&store).1.checkpoint, Some(named), "{id}");
    }
    let request = drop_request(sid(), vol("vol-0d"), next);
    reconciler.retire_spare(sid(), &request).unwrap();
    assert_eq!(stored(&store).1.spare, None);
    assert_eq!(stored(&store).1.checkpoint, Some(named));
}

/// A spare-naming write parked across a retirement never commits after the retirement's witness: the witness's
/// shard write raised the version the parked write conditions on.
#[test]
fn held_spare_write_never_outlives_retired_witness() {
    let store = world();
    let mut reconciler = reconciler(&store);
    let spare = attach(&mut reconciler, vol("vol-0b"), SPARE);
    park(&store, NAMING_WRITE, Arm::Hold);
    assert_eq!(
        reconciler
            .add_spare(sid(), Target::of(&empty()), &spare)
            .map(drop),
        Err(ReconcileError::Store(StoreError::Unknown))
    );
    self::reconciler(&store)
        .retire(sid(), vol("vol-0b"))
        .unwrap();
    assert_eq!(
        store.release(),
        vec![Outcome::NotCommitted(Refusal::Condition)]
    );
    assert_eq!(stored(&store).1.spare, None);
    assert_eq!(
        reconciler
            .add_spare(sid(), Target::of(&empty()), &spare)
            .map(drop),
        Err(ReconcileError::Conflict)
    );
}

/// add_spare reads the shard record before the volume record: a retirement that completes between the two reads
/// raises the shard version, so the naming write refuses on its condition and the shard names no spare.
#[test]
fn add_spare_reads_the_shard_before_the_volume() {
    let store = world();
    let spare = attach(&mut reconciler(&store), vol("vol-0b"), SPARE);
    let inner = store.clone();
    let hook = hooked(
        &store,
        Key::Volume(vol("vol-0b")),
        Point::AfterRead,
        move || {
            reconciler(&inner).retire(sid(), vol("vol-0b")).unwrap();
        },
    );
    let mut racing = Reconciler::new(Client::open(AsReconciler(hook), MemLog::default()).unwrap());
    assert_eq!(
        racing
            .add_spare(sid(), Target::of(&empty()), &spare)
            .map(drop),
        Err(ReconcileError::Store(StoreError::Refused(
            Refusal::Condition
        )))
    );
    assert_eq!(stored(&store).1.spare, None);
    assert_eq!(
        stored_volume(&store, vol("vol-0b")).state,
        VolumeState::Retired
    );
}

/// A retired-state write parked while the volume is named spare commits on a named volume; the flip then refuses
/// the spare, add_spare refuses it, and the retirement's retry clears the spare before it returns the witness.
/// Parked across a flip that activated the volume, the write refuses on its condition, since the flip raised the
/// volume's version, and the volume stays fresh and active.
#[test]
fn held_retired_write_is_settled_by_its_retry() {
    for flip in [false, true] {
        let store = world();
        let mut reconciler = reconciler(&store);
        let spare = attach(&mut reconciler, vol("vol-0b"), SPARE);
        park(&store, UNACTIVATED_RETIRE_WRITE, Arm::Hold);
        assert_eq!(
            reconciler.retire(sid(), vol("vol-0b")).map(drop),
            Err(ReconcileError::Store(StoreError::Unknown))
        );
        let mut other = self::reconciler(&store);
        let target = Target::of(&empty());
        other.add_spare(sid(), target, &spare).unwrap();
        if flip {
            other
                .flip(&StandbyGate::qualified(), sid(), target)
                .unwrap();
            assert_eq!(
                store.release(),
                vec![Outcome::NotCommitted(Refusal::Condition)]
            );
            assert_eq!(
                stored_volume(&store, vol("vol-0b")).state,
                VolumeState::Fresh
            );
            assert_eq!(
                reconciler.retire(sid(), vol("vol-0b")).map(drop),
                Err(ReconcileError::Named)
            );
            assert_eq!(stored(&store).1.active, vol("vol-0b"));
            assert_eq!(
                stored_volume(&store, vol("vol-0b")).state,
                VolumeState::Fresh
            );
            continue;
        }
        assert!(matches!(store.release()[..], [Outcome::Committed(_)]));
        assert_eq!(
            stored_volume(&store, vol("vol-0b")).state,
            VolumeState::Retired
        );
        let shard = commits(&store, Key::Shard(sid()));
        assert_eq!(
            other.flip(&StandbyGate::qualified(), sid(), target),
            Err(ReconcileError::Conflict),
            "a retired spare is never activated"
        );
        assert_eq!(
            other.add_spare(sid(), target, &spare).map(drop),
            Err(ReconcileError::Conflict),
            "a retired named spare is not confirmed"
        );
        assert_eq!(commits(&store, Key::Shard(sid())), shard);
        reconciler.retire(sid(), vol("vol-0b")).unwrap();
        assert_eq!(stored(&store).1.spare, None);
    }
}

/// A spare's removal ends a pending naming of it: a stale retry that names the spare again between the removal
/// and the retired state is cleared by the removal's retry, even after the owner's `E` bump, and no later step
/// names the volume.
#[test]
fn retire_spare_ends_a_pending_add_spare() {
    for bumped in [false, true] {
        let (store, spare) = spared();
        let mut reconciler = reconciler(&store);
        let target = Target::of(&empty());
        let request = drop_request(sid(), vol("vol-0b"), target);
        park(&store, SPARE_RETIRE_WRITE, Arm::Hold);
        assert_eq!(
            reconciler.retire_spare(sid(), &request).map(drop),
            Err(ReconcileError::Store(StoreError::Unknown))
        );
        assert_eq!(stored(&store).1.spare, None);
        self::reconciler(&store)
            .add_spare(sid(), target, &spare)
            .unwrap();
        if bumped {
            bump(&store);
        }
        assert!(matches!(store.release()[..], [Outcome::Committed(_)]));
        reconciler.retire_spare(sid(), &request).unwrap();
        assert_eq!(stored(&store).1.spare, None, "bumped {bumped}");
        assert_eq!(
            reconciler
                .add_spare(sid(), Target::of(&stored(&store).1), &spare)
                .map(drop),
            Err(ReconcileError::Conflict)
        );
        assert_eq!(
            stored_volume(&store, vol("vol-0b")).state,
            VolumeState::Retired
        );
    }
}

/// A write parked while another writer moves the record is refused on its condition when released, which
/// shows only that the record moved; the step's retry on a fresh read converges. A retry whose first read is
/// stale refuses on its condition with nothing written, and the next retry finds the committed write.
#[test]
fn refused_retry_converges_on_a_fresh_read() {
    let store = world();
    let mut reconciler = reconciler(&store);
    let spare = attach(&mut reconciler, vol("vol-0b"), SPARE);
    let target = Target::of(&empty());
    park(&store, NAMING_WRITE, Arm::Hold);
    assert_eq!(
        reconciler.add_spare(sid(), target, &spare).map(drop),
        Err(ReconcileError::Store(StoreError::Unknown))
    );
    bump(&store);
    assert_eq!(
        store.release(),
        vec![Outcome::NotCommitted(Refusal::Condition)]
    );
    assert_eq!(
        reconciler.add_spare(sid(), target, &spare).map(drop),
        Err(ReconcileError::Stale)
    );
    let bumped = Target::of(&stored(&store).1);
    park(&store, NAMING_WRITE, Arm::Timeout { commit: true });
    assert_eq!(
        reconciler.add_spare(sid(), bumped, &spare).map(drop),
        Err(ReconcileError::Store(StoreError::Unknown))
    );
    let named = commits(&store, Key::Shard(sid()));
    store.schedule(Arm::StaleRead);
    assert_eq!(
        reconciler.add_spare(sid(), bumped, &spare).map(drop),
        Err(ReconcileError::Store(StoreError::Refused(
            Refusal::Condition
        ))),
        "the stale read shows no spare, and the naming write meets the committed one"
    );
    assert_eq!(commits(&store, Key::Shard(sid())), named);
    reconciler.add_spare(sid(), bumped, &spare).unwrap();
    assert_eq!(commits(&store, Key::Shard(sid())), named);
    reconciler
        .flip(&StandbyGate::qualified(), sid(), bumped)
        .unwrap();

    park(&store, RETIRE_SETTLE, Arm::Hold);
    assert_eq!(
        reconciler.retire(sid(), record().active).map(drop),
        Err(ReconcileError::Store(StoreError::Unknown))
    );
    bump(&store);
    assert_eq!(
        store.release(),
        vec![Outcome::NotCommitted(Refusal::Condition)]
    );
    let shard = commits(&store, Key::Shard(sid()));
    reconciler.retire(sid(), record().active).unwrap();
    assert_eq!(
        commits(&store, Key::Shard(sid())),
        shard + 1,
        "the settling write"
    );
    assert_eq!(
        stored_volume(&store, record().active).state,
        VolumeState::Retired
    );
}

/// A flip refuses a spare the shard record names under another host than the one its volume record attached.
#[test]
fn flip_refuses_a_spare_under_another_host() {
    let (store, _) = spared();
    let mut other = client(&store);
    let read = other.read::<ShardRecord>(Key::Shard(sid())).unwrap();
    let rehosted = ShardRecord {
        spare: Some((vol("vol-0b"), host(14))),
        ..*read.value()
    };
    other.replace(&read, rehosted).unwrap();
    let shard = commits(&store, Key::Shard(sid()));
    let spare = commits(&store, Key::Volume(vol("vol-0b")));
    let active = commits(&store, Key::Volume(record().active));
    assert_eq!(
        reconciler(&store).flip(&StandbyGate::qualified(), sid(), Target::of(&empty())),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(commits(&store, Key::Shard(sid())), shard);
    assert_eq!(commits(&store, Key::Volume(vol("vol-0b"))), spare);
    assert_eq!(commits(&store, Key::Volume(record().active)), active);
    assert!(store.0.borrow().flips.is_empty());
}

/// A naming write that lands after a retirement step's shard read and before its settling write makes the settling
/// write refuse on its condition, and the step returns that refusal while the shard record names the volume spare.
/// The retry succeeds and clears the spare while the volume remains retired.
#[test]
fn naming_after_the_shard_read_refuses_the_settling_write() {
    for spare_step in [false, true] {
        let id = vol("vol-0b");
        let (store, attached) = if spare_step {
            spared()
        } else {
            let store = world();
            let attached = attach(&mut reconciler(&store), id, SPARE);
            (store, attached)
        };
        let target = Target::of(&empty());
        let inner = store.clone();
        let hook = hooked(&store, Key::Volume(id), Point::BeforeWrite, move || {
            reconciler(&inner)
                .add_spare(sid(), target, &attached)
                .unwrap();
        });
        let mut racing =
            Reconciler::new(Client::open(AsReconciler(hook), MemLog::default()).unwrap());
        let request = drop_request(sid(), id, target);
        let mut step = || {
            if spare_step {
                racing.retire_spare(sid(), &request)
            } else {
                racing.retire(sid(), id)
            }
        };
        assert_eq!(
            step().map(drop),
            Err(ReconcileError::Store(StoreError::Refused(
                Refusal::Condition
            ))),
            "retire_spare {spare_step}"
        );
        assert_eq!(stored(&store).1.spare, Some((id, host(SPARE))));
        assert_eq!(stored_volume(&store, id).state, VolumeState::Retired);
        step().unwrap();
        assert_eq!(stored(&store).1.spare, None, "retire_spare {spare_step}");
        assert_eq!(stored_volume(&store, id).state, VolumeState::Retired);
    }
}

/// Both retirement steps read the volume record before the shard record: a naming and a flip that complete
/// between the two reads raise the volume's version, so the retired-state write refuses on its condition and the
/// activated volume stays fresh.
#[test]
fn retirement_reads_the_volume_before_the_shard() {
    for spare_step in [false, true] {
        let store = world();
        let attached = attach(&mut reconciler(&store), vol("vol-0b"), SPARE);
        let inner = store.clone();
        let hook = hooked(&store, Key::Shard(sid()), Point::AfterRead, move || {
            let mut other = reconciler(&inner);
            other
                .add_spare(sid(), Target::of(&empty()), &attached)
                .unwrap();
            other
                .flip(&StandbyGate::qualified(), sid(), Target::of(&empty()))
                .unwrap();
        });
        let mut racing =
            Reconciler::new(Client::open(AsReconciler(hook), MemLog::default()).unwrap());
        let result = if spare_step {
            racing
                .retire_spare(
                    sid(),
                    &drop_request(sid(), vol("vol-0b"), Target::of(&empty())),
                )
                .map(drop)
        } else {
            racing.retire(sid(), vol("vol-0b")).map(drop)
        };
        assert_eq!(
            result,
            Err(ReconcileError::Store(StoreError::Refused(
                Refusal::Condition
            ))),
            "retire_spare {spare_step}"
        );
        assert_eq!(stored(&store).1.active, vol("vol-0b"));
        assert_eq!(
            stored_volume(&store, vol("vol-0b")).state,
            VolumeState::Fresh
        );
    }
}

/// A retirement step whose volume read fails returns that failure with one request sent: the step sends its shard
/// read only after the volume read returned a record, so a failed read is followed by no second request.
fn a_retirement_whose_volume_read_fails_sends_no_shard_read(step: RetireStep) {
    let store = world();
    store.schedule(Arm::Unavailable);
    let (result, requests) = retirement(step, &store, sid(), record().active);
    assert_eq!(
        result,
        Err(ReconcileError::Store(StoreError::Unavailable)),
        "the step's result"
    );
    assert_eq!(
        requests,
        (1, 0),
        "the failed volume read and no other request"
    );
}

/// [`Reconciler::retire`] sends no shard read after a failed volume read.
#[test]
fn retire_sends_no_shard_read_after_a_failed_volume_read() {
    a_retirement_whose_volume_read_fails_sends_no_shard_read(RETIRE);
}

/// [`Reconciler::retire_spare`] sends no shard read after a failed volume read.
#[test]
fn retire_spare_sends_no_shard_read_after_a_failed_volume_read() {
    a_retirement_whose_volume_read_fails_sends_no_shard_read(RETIRE_SPARE);
}

/// A retry whose first read is stale, after a committed unknown write, refuses on its condition with nothing
/// written to the record the stale read showed, and the next retry finds the committed write.
#[test]
fn stale_first_read_refuses_and_a_fresh_retry_converges() {
    let store = world();
    let mut reconciler = reconciler(&store);
    let id = vol("vol-0b");
    reconciler
        .provision(sid(), id, layout(), crate::failover::records::Reach::Shared)
        .unwrap();
    park(&store, ATTACH_WRITE, Arm::Timeout { commit: true });
    assert_eq!(
        reconciler.record_attach(id, host(SPARE), ERA).map(drop),
        Err(ReconcileError::Store(StoreError::Unknown))
    );
    store.schedule(Arm::StaleRead);
    assert_eq!(
        reconciler.record_attach(id, host(SPARE), ERA).map(drop),
        Err(ReconcileError::Store(StoreError::Refused(
            Refusal::Condition
        )))
    );
    assert_eq!(commits(&store, Key::Volume(id)), 2);
    let spare = reconciler.record_attach(id, host(SPARE), ERA).unwrap();
    assert_eq!(commits(&store, Key::Volume(id)), 2);

    let target = Target::of(&empty());
    reconciler.add_spare(sid(), target, &spare).unwrap();
    park(&store, FLIP_WRITE, Arm::Timeout { commit: true });
    assert_eq!(
        reconciler.flip(&StandbyGate::qualified(), sid(), target),
        Err(ReconcileError::Store(StoreError::Unknown))
    );
    let shard = commits(&store, Key::Shard(sid()));
    store.schedule(Arm::StaleRead);
    assert_eq!(
        reconciler.flip(&StandbyGate::qualified(), sid(), target),
        Err(ReconcileError::Store(StoreError::Refused(
            Refusal::Condition
        )))
    );
    assert_eq!(commits(&store, Key::Shard(sid())), shard);
    assert_eq!(
        reconciler.flip(&StandbyGate::qualified(), sid(), target),
        Ok(Flip::Past)
    );
    assert_eq!(store.0.borrow().flips, vec![record().generation.get()]);

    park(&store, RETIRE_WRITE, Arm::Timeout { commit: true });
    assert_eq!(
        reconciler.retire(sid(), record().active).map(drop),
        Err(ReconcileError::Store(StoreError::Unknown))
    );
    let volume = commits(&store, Key::Volume(record().active));
    store.schedule(Arm::StaleRead);
    assert_eq!(
        reconciler.retire(sid(), record().active).map(drop),
        Err(ReconcileError::Store(StoreError::Refused(
            Refusal::Condition
        )))
    );
    assert_eq!(commits(&store, Key::Volume(record().active)), volume);
    reconciler.retire(sid(), record().active).unwrap();
    assert_eq!(commits(&store, Key::Volume(record().active)), volume);
    assert_eq!(
        stored_volume(&store, record().active).state,
        VolumeState::Retired
    );
}

/// The long-running reconciler's principal writes shard and volume records and no coverage page: no create of
/// a page, empty or not, and no replacement of one, entries, fence, saturation or version alone. The
/// provisioning principal creates the shard and its pages, retries a creation, and is denied every volume record.
/// The unrestricted store stands in for a host's principal, which fences a page. The keys carry the prefixes the
/// table policy's conditions name.
#[test]
fn principal_restrictions() {
    assert_eq!(dynamo::text(&Key::Shard(sid())), "shard#7");
    assert_eq!(dynamo::text(&Key::Volume(vol("vol-0c"))), "volume#vol-0c");
    assert_eq!(dynamo::text(&Key::Page(sid(), 0)), "page#7#0");
    assert_eq!(dynamo::text(&Key::Standbys(Zone(3))), "standbys#3");
    assert_eq!(dynamo::text(&Key::Replacement(sid())), "replacement#7");

    let store = Shared::new();
    let mut provisioner = provisioner(&store);
    provisioner.create_shard_witnessed(empty()).unwrap();
    provisioner.create_shard_witnessed(empty()).unwrap();
    let mut shards = Client::open(AsProvisioner(store.clone()), MemLog::default()).unwrap();
    for key in [Key::Standbys(ZONE), Key::Replacement(sid())] {
        assert_eq!(
            shards.read::<Census>(key).map(drop),
            Err(StoreError::Unavailable),
            "{key:?}"
        );
    }
    assert_eq!(
        shards
            .create(Key::Standbys(ZONE), Census::empty(ZONE))
            .map(drop),
        Err(StoreError::Refused(Refusal::Denied))
    );
    assert_eq!(
        shards
            .create(
                Key::Replacement(sid()),
                crate::failover::loss::tests::receipt()
            )
            .map(drop),
        Err(StoreError::Refused(Refusal::Denied))
    );
    assert_eq!(
        (
            commits(&store, Key::Standbys(ZONE)),
            commits(&store, Key::Replacement(sid()))
        ),
        (0, 0)
    );
    let mut writer = Client::open(AsReconciler(store.clone()), MemLog::default()).unwrap();
    let other_shard = crate::net::ownership::Shard::new(sid().get() + 1).unwrap();
    assert_eq!(
        writer
            .create(Key::Standbys(Zone(9)), Census::empty(ZONE))
            .map(drop),
        Err(StoreError::Codec(
            crate::failover::records::CodecError::Field
        )),
        "a census under another zone's key"
    );
    assert_eq!(
        writer
            .create(
                Key::Replacement(other_shard),
                crate::failover::loss::tests::receipt()
            )
            .map(drop),
        Err(StoreError::Codec(
            crate::failover::records::CodecError::Field
        )),
        "a receipt under another shard's key"
    );
    assert_eq!(
        (
            commits(&store, Key::Standbys(Zone(9))),
            commits(&store, Key::Replacement(other_shard))
        ),
        (0, 0)
    );
    let first = vol("vol-0d");
    assert_eq!(
        provisioner
            .provision_first(
                sid(),
                first,
                layout(),
                (host(OWNER), ERA),
                Reach::Shared,
                None
            )
            .map(drop),
        Ok(()),
        "the provisioning principal's conditional create of a volume record"
    );
    let rewrite = crate::storage::store::Write::Exact {
        expect: crate::storage::store::Version::FIRST,
        value: stored_volume(&store, first).encode(),
    };
    assert_eq!(
        crate::storage::store::Store::write(
            &mut AsProvisioner(store.clone()),
            &Key::Volume(first),
            &rewrite
        ),
        Outcome::NotCommitted(Refusal::Denied)
    );
    assert_eq!(
        provisioner
            .read::<VolumeRecord>(Key::Volume(first))
            .map(drop),
        Err(StoreError::Unavailable)
    );
    assert_eq!(commits(&store, Key::Volume(first)), 1);

    let fresh = Shared::new();
    assert_eq!(
        reconciler(&fresh).create_shard_witnessed(empty()).map(drop),
        Err(ReconcileError::Store(StoreError::Refused(Refusal::Denied))),
        "the long-running principal creates no shard's pages"
    );
    assert_eq!(commits(&fresh, Key::Page(sid(), 0)), 0);

    let mut reconciler = reconciler(&store);
    attach(&mut reconciler, record().active, OWNER);
    let spare = attach(&mut reconciler, vol("vol-0c"), 13);
    let target = Target::of(&empty());
    reconciler.add_spare(sid(), target, &spare).unwrap();
    assert!(matches!(
        reconciler.flip(&StandbyGate::qualified(), sid(), target),
        Ok(Flip::Flipped(_))
    ));
    reconciler.retire(sid(), record().active).unwrap();
    let mut principal = Client::open(AsReconciler(store.clone()), MemLog::default()).unwrap();
    let absent = Key::Page(sid(), record().pages.get());
    for page in [
        CoveragePage::default(),
        CoveragePage {
            entries: vec![1],
            ..CoveragePage::default()
        },
        CoveragePage {
            fence: 1,
            ..CoveragePage::default()
        },
        CoveragePage {
            saturated: true,
            ..CoveragePage::default()
        },
    ] {
        assert_eq!(
            principal.create(absent, page).map(drop),
            Err(StoreError::Refused(Refusal::Denied))
        );
    }
    assert_eq!(commits(&store, absent), 0);
    let key = Key::Page(sid(), 0);
    let read = principal.read::<CoveragePage>(key).unwrap();
    for next in [
        CoveragePage {
            entries: vec![1, 2, 3],
            ..CoveragePage::default()
        },
        CoveragePage {
            fence: (3 << 32) | 2,
            ..CoveragePage::default()
        },
        CoveragePage {
            saturated: true,
            ..CoveragePage::default()
        },
        CoveragePage::default(),
    ] {
        assert_eq!(
            principal.replace(&read, next),
            Err(StoreError::Refused(Refusal::Denied))
        );
    }
    assert_eq!(commits(&store, key), 1, "the page holds only its create");
    let mut host = client(&store);
    let read = host.read::<CoveragePage>(key).unwrap();
    let fenced = CoveragePage {
        fence: (3 << 32) | 2,
        ..CoveragePage::default()
    };
    assert_eq!(
        host.replace(&read, fenced.clone()).unwrap().value(),
        &fenced
    );
}

fn wide() -> crate::failover::bounds::Bounds {
    crate::storage::gate_fixture::bounds_of(crate::storage::gate_fixture::limits())
}

/// The standby's local record on the active volume, bound to `instance`, carrying `pair`.
fn standby_record(instance: &str, pair: Pair) -> crate::failover::record::LocalRecord {
    let binding = crate::failover::record::Binding {
        instance: instance.to_owned(),
        volume: record().active.as_str().to_owned(),
        attachment: "vol-0a-attach".to_owned(),
    };
    crate::failover::record::LocalRecord::fresh(binding, pair.key, || Some(pair.exhid.bytes()))
        .unwrap()
}

/// `N_reg = n_reg` with the fixture's other bounds.
fn capped(n_reg: u32) -> crate::failover::bounds::Bounds {
    crate::failover::bounds::Bounds::new(n_reg, 1, u64::MAX, 100, 100, 0).unwrap()
}

fn enrolled_world() -> Shared {
    let store = world();
    edit_volume(&store, record().active, |held| {
        held.enroll(
            host(OWNER),
            crate::failover::evidence_tests::pair(1, 1, 1),
            &wide(),
        )
        .unwrap()
        .unwrap()
    });
    store
}

fn activated() -> Shared {
    let store = enrolled_world();
    fence_page(&store, 0, (record().generation.get() << 32) | 2);
    store
}

/// After the fenced End, the volume reserves its last event slot for the mark.
#[test]
fn a_standby_attach_behind_the_owner_s_fenced_end_keeps_the_mark_s_row() {
    use crate::failover::attachments::InstanceId;
    use crate::failover::records::MAX_EVENTS;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = activated();
    bump(&store);
    edit_volume(&store, active, |held| {
        let mut next = ended(held, OWNER);
        let at = next.latest(host(OWNER)).unwrap().0;
        let entry = next.events.iter_mut().find(|event| event.seq == at);
        entry.unwrap().instance = Some(InstanceId::new("i-0000000000000000b").unwrap());
        while next.events.len() < MAX_EVENTS - 1 {
            next.push(EventKind::Detach, host(77), ERA).unwrap();
        }
        next
    });
    let before = commits(&store, Key::Volume(active));
    let recorded = reconciler(&store).record_standby(
        &gate,
        sid(),
        active,
        host(SPARE),
        ERA,
        &wide(),
        &crate::failover::sim::binding(host(SPARE)),
    );
    assert_eq!(recorded.map(drop), Err(ReconcileError::Conflict));
    assert_eq!(commits(&store, Key::Volume(active)), before);
    let held = stored_volume(&store, active);
    assert_eq!(
        held.events.len(),
        MAX_EVENTS - 1,
        "the mark's row stays free"
    );
    let candidate = (host(SPARE), None);
    let closed = Attach::reserving(&held, &record(), candidate, &wide());
    assert_eq!(closed, Attach::Closed);
    assert_eq!(Attach::of(&held, host(SPARE), &wide()), Attach::Open);
    let mut marked = held.clone();
    marked.push(EventKind::Detach, host(OWNER), ERA).unwrap();
    assert!(marked.deposed(host(OWNER)).is_some());
    let reserved = crate::failover::standbys::mark_reserved(&marked, &record(), candidate);
    assert!(!reserved, "the reserve ends at the mark");
}

/// The volume keeps one event row for the owner's pending mark, so a host that needs the last row for its attach
/// takes no census slot. With one more free row the same reservation takes the slot.
#[test]
fn a_reservation_behind_the_owner_s_fenced_end_takes_no_slot_for_an_attach_the_mark_s_row_refuses()
{
    use crate::failover::attachments::InstanceId;
    use crate::failover::records::MAX_EVENTS;
    for (free, slot) in [(1, false), (2, true)] {
        let active = record().active;
        let store = activated();
        bump(&store);
        edit_volume(&store, active, |held| {
            let mut next = ended(held, OWNER);
            let at = next.latest(host(OWNER)).unwrap().0;
            let entry = next.events.iter_mut().find(|event| event.seq == at);
            entry.unwrap().instance = Some(InstanceId::new("i-0000000000000000b").unwrap());
            while next.events.len() < MAX_EVENTS - free {
                next.push(EventKind::Detach, host(77), ERA).unwrap();
            }
            next
        });
        let reserved = reconciler(&store).reserve(
            &StandbyGate::qualified(),
            &Population { cap: 1 },
            &wide(),
            ZONE,
            sid(),
            crate::storage::store_tests::target_now(&store, sid()),
            &roomy(host(SPARE)),
            |_| None,
            |_, _, _| false,
        );
        let listed = store.0.borrow().current(&Key::Standbys(ZONE)).is_some();
        assert_eq!(listed, slot, "{free} free rows: {reserved:?}");
        match slot {
            true => assert!(reserved.is_ok(), "{reserved:?}"),
            false => assert_eq!(
                reserved,
                Err(ReconcileError::Population(PopulationRefusal::Closed))
            ),
        }
    }
}

#[test]
fn a_gone_entry_that_the_owed_mark_can_shed_admits_an_attach_to_the_last_free_row() {
    use crate::failover::attachments::InstanceId;
    use crate::failover::records::MAX_EVENTS;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let own = crate::failover::sim::instance_of_host(host(SPARE));
    let other = InstanceId::new("i-0000000000000004e").unwrap();
    let shown = [other.as_str().to_owned()];
    for (gone, listing, admitted) in [
        (Some(other), None, false),
        (Some(other), Some(&shown[..]), false),
        (Some(other), Some(&[][..]), true),
        (Some(own), Some(&[][..]), true),
        (None, Some(&[][..]), false),
    ] {
        let store = activated();
        bump(&store);
        edit_volume(&store, active, |held| {
            let mut next = ended(held, OWNER);
            let at = next.latest(host(OWNER)).unwrap().0;
            let entry = next.events.iter_mut().find(|event| event.seq == at);
            entry.unwrap().instance = Some(InstanceId::new("i-0000000000000000b").unwrap());
            next.push(EventKind::Attach, host(78), ERA).unwrap();
            next.events.last_mut().unwrap().instance = Some(gone.unwrap_or(other));
            next
        });
        for kind in [EventKind::Ended, EventKind::Gone] {
            edit_volume(&store, active, |held| {
                let mut next = held.clone();
                let entry = next.events.iter_mut().rfind(|event| event.host == host(78));
                entry.unwrap().kind = kind;
                next
            });
        }
        edit_volume(&store, active, |held| {
            let mut next = held.clone();
            (next.events).retain(|event| event.host != host(78) || gone.is_some());
            while next.events.len() < MAX_EVENTS - 1 {
                next.push(EventKind::Detach, host(77), ERA).unwrap();
            }
            next
        });
        let held = stored_volume(&store, active);
        let planned = Attach::reserving(&held, &record(), (host(SPARE), Some(own)), &wide());
        let open = planned == Attach::Open;
        assert_eq!(
            open,
            gone.is_some(),
            "{gone:?}: the plan reads the record alone"
        );
        let binding = crate::failover::reconcile::Binding {
            listing,
            ..crate::failover::sim::binding(host(SPARE))
        };
        let recorded = reconciler(&store).record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            ERA,
            &wide(),
            &binding,
        );
        let refused = (!admitted).then_some(ReconcileError::Conflict);
        assert_eq!(recorded.err(), refused, "{gone:?}, {listing:?}");
        let after = stored_volume(&store, active);
        assert_eq!(after != held, admitted, "{listing:?}");
        assert_eq!(after.live(host(SPARE)).is_some(), admitted, "{listing:?}");
    }
}

#[test]
fn a_first_record_behind_the_owner_s_fenced_end_removes_the_gone_entry_that_leaves_the_mark_its_row()
 {
    use crate::failover::attachments::InstanceId;
    use crate::failover::records::MAX_EVENTS;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let own = crate::failover::sim::instance_of_host(host(SPARE));
    let listed = InstanceId::new("i-0000000000000004f").unwrap();
    let shown = [listed.as_str().to_owned()];
    let store = activated();
    bump(&store);
    edit_volume(&store, active, |held| {
        let mut next = ended(held, OWNER);
        let at = next.latest(host(OWNER)).unwrap().0;
        let entry = next.events.iter_mut().find(|event| event.seq == at);
        entry.unwrap().instance = Some(InstanceId::new("i-0000000000000000b").unwrap());
        next
    });
    for (number, bound) in [(78, own), (79, listed)] {
        edit_volume(&store, active, |held| {
            let mut next = held.clone();
            next.push(EventKind::Attach, host(number), ERA).unwrap();
            next.events.last_mut().unwrap().instance = Some(bound);
            next
        });
        for kind in [EventKind::Ended, EventKind::Gone] {
            edit_volume(&store, active, |held| {
                let mut next = held.clone();
                let entry = next
                    .events
                    .iter_mut()
                    .rfind(|event| event.host == host(number));
                entry.unwrap().kind = kind;
                next
            });
        }
    }
    edit_volume(&store, active, |held| {
        let mut next = held.clone();
        while next.events.len() < MAX_EVENTS - 1 {
            next.push(EventKind::Detach, host(77), ERA).unwrap();
        }
        next
    });
    let held = stored_volume(&store, active);
    let planned = Attach::reserving(&held, &record(), (host(SPARE), Some(own)), &wide());
    assert_eq!(planned, Attach::Open, "the record alone admits the attach");
    let binding = crate::failover::reconcile::Binding {
        listing: Some(&shown[..]),
        ..crate::failover::sim::binding(host(SPARE))
    };
    let recorded = reconciler(&store).record_standby(
        &gate,
        sid(),
        active,
        host(SPARE),
        ERA,
        &wide(),
        &binding,
    );
    assert_eq!(recorded.map(|written| written.removed()), Ok(1));
    let after = stored_volume(&store, active);
    let gone = |event: &&AttachmentEvent| event.kind == EventKind::Gone;
    let kept: Vec<Host> = after
        .events
        .iter()
        .filter(gone)
        .map(|event| event.host)
        .collect();
    assert_eq!(kept, [host(79)], "the listed gone entry stays");
    assert_eq!(
        after.events.len(),
        MAX_EVENTS - 1,
        "the mark's row stays free"
    );
    let live = after.live(host(SPARE)).and_then(|seq| after.event(seq));
    assert_eq!(live.and_then(|entry| entry.instance), Some(own));
}

#[test]
fn a_page_zero_fence_whose_low_word_is_no_activated_epoch_records_no_standby() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let generation = record().generation.get();
    for low in [2, 4, 1, 0xFFFF_FFFE] {
        let store = activated();
        plant_fence(&store, (generation << 32) | low);
        bump(&store);
        assert_eq!(stored(&store).1.attempts, 1);
        let before = commits(&store, Key::Volume(active));
        let recorded = reconciler(&store).record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            ERA,
            &wide(),
            &crate::failover::sim::binding(host(SPARE)),
        );
        match low {
            2 => assert!(recorded.is_ok(), "{recorded:?}"),
            _ => {
                assert_eq!(
                    recorded.map(drop),
                    Err(ReconcileError::Conflict),
                    "{low:#x}"
                );
                assert_eq!(commits(&store, Key::Volume(active)), before);
            }
        }
    }
}

/// SPARE-CLOSES-ATTACH: a named spare closes the active volume to a standby's attach entry only while the receipt
/// that records it as created names the generation after the shard record's. A receipt at the shard's own
/// generation, as an earlier replacement leaves it once another volume's flip took that generation, closes
/// nothing: `record_standby` writes the standby's entry as with no receipt.
#[test]
fn a_named_spare_closes_a_standby_entry_only_under_a_receipt_of_the_next_generation() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let made = vol("vol-0f");
    for next in [true, false] {
        let store = activated();
        bump(&store);
        name_spare(&store, sid(), made, 13);
        let tenure = *client(&store)
            .read::<ShardRecord>(Key::Shard(sid()))
            .unwrap()
            .value();
        let Decision::Provision(request) = decide(&tenure, (active, Health::Lost), 0) else {
            panic!("the loss of the active volume provisions");
        };
        let request = match next {
            true => request,
            false => Request {
                generation: tenure.generation,
                ..request
            },
        };
        let receipt = Receipt {
            request,
            layout: layout(),
            attempt: 1,
            phase: Phase::Created(made),
            held: false,
            released: true,
            fence: None,
            cause: crate::failover::loss::Cause::Loss,
            judged: None,
        };
        let stored = client(&store).create(Key::Replacement(sid()), receipt);
        assert!(stored.is_ok(), "{next}: {stored:?}");
        assert_eq!(
            reconciler(&store).spare_pending(&tenure),
            Ok(next),
            "{next}"
        );
        let before = commits(&store, Key::Volume(active));
        let recorded = reconciler(&store).record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            ERA,
            &wide(),
            &crate::failover::sim::binding(host(SPARE)),
        );
        match next {
            true => assert_eq!(recorded.map(drop), Err(ReconcileError::Conflict)),
            false => assert!(recorded.is_ok(), "{recorded:?}"),
        }
        let written = usize::from(!next);
        assert_eq!(
            commits(&store, Key::Volume(active)),
            before + written,
            "{next}"
        );
    }
}

/// OWNER-FENCED-BEFORE-STANDBY at the generation ceiling: a page 0 fence of generation `2^32 - 1`, the generation
/// [`crate::storage::Session::activate`] refuses, matches a shard record of that generation and
/// carries an activated low word. The fence blocks standby admission.
#[test]
fn a_page_zero_fence_of_the_exhausted_generation_records_no_standby() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let last = ShardGeneration::new(u64::from(u32::MAX)).unwrap();
    let store = Shared::new();
    let exhausted = ShardRecord {
        generation: last,
        ..empty()
    };
    provisioner(&store)
        .create_shard_witnessed(exhausted)
        .unwrap();
    attach(&mut reconciler(&store), active, OWNER);
    edit_volume(&store, active, |held| {
        held.enroll(
            host(OWNER),
            crate::failover::evidence_tests::pair(1, 1, 1),
            &wide(),
        )
        .unwrap()
        .unwrap()
    });
    fence_page(&store, 0, (last.get() << 32) | 2);
    bump(&store);
    assert_eq!(
        reconciler(&store).standby_ready(sid(), active, host(SPARE)),
        Ok(Readiness::Unjudged),
        "an exhausted generation's fence shows no serving owner and no unfenced generation"
    );
    let before = commits(&store, Key::Volume(active));
    let recorded = reconciler(&store).record_standby(
        &gate,
        sid(),
        active,
        host(SPARE),
        ERA,
        &wide(),
        &crate::failover::sim::binding(host(SPARE)),
    );
    assert_eq!(recorded.map(drop), Err(ReconcileError::Conflict));
    assert_eq!(commits(&store, Key::Volume(active)), before);
}

#[test]
fn standby_ready_reads_page_0_only_behind_admitting_records_and_names_the_target_of_an_unfenced_generation()
 {
    use crate::storage::store::sim::{Recorder, Request};
    let (active, standby) = (record().active, host(SPARE));
    let answer = |store: &Shared| {
        let recorder = Recorder::new(store);
        let client = Client::open(recorder.clone(), MemLog::default()).unwrap();
        let ready = Reconciler::new(client).standby_ready(sid(), active, standby);
        (ready, recorder.take())
    };
    let records = vec![
        Request::Read(Key::Volume(active)),
        Request::Read(Key::Shard(sid())),
    ];
    let mut paged = records.clone();
    paged.push(Request::Read(Key::Page(sid(), 0)));
    let store = world();
    let refused = (Ok(Readiness::Refused), records);
    assert_eq!(answer(&store), refused, "a record at E = 0");
    edit_volume(&store, active, |held| {
        let pair = crate::failover::evidence_tests::pair(1, 1, 1);
        held.enroll(host(OWNER), pair, &wide()).unwrap().unwrap()
    });
    assert_eq!(answer(&store), refused, "E = 0 beside the owner's pair");
    bump(&store);
    let generation = record().generation;
    let read = Target {
        generation,
        owner: host(OWNER),
        attempts: 1,
    };
    let unfenced = (Ok(Readiness::Unfenced(read)), paged.clone());
    assert_eq!(answer(&store), unfenced, "an empty page 0");
    fence_page(&store, 0, ((generation.get() - 1) << 32) | 2);
    assert_eq!(answer(&store), unfenced, "a fence of the generation below");
    park(&store, 2, Arm::Unavailable);
    assert_eq!(
        answer(&store),
        (Err(StoreError::Unavailable), paged.clone()),
        "a failed read of page 0"
    );
    let unjudged = (Ok(Readiness::Unjudged), paged.clone());
    plant_fence(&store, ((generation.get() - 1) << 32) | 3);
    assert_eq!(
        answer(&store),
        unjudged,
        "a stamp of the generation below that no session writes"
    );
    plant_fence(&store, (generation.get() << 32) | 3);
    assert_eq!(
        answer(&store),
        unjudged,
        "a stamp of the record's generation that no session writes"
    );
    plant_fence(&store, (generation.get() << 32) | 4);
    assert_eq!(
        answer(&store),
        unjudged,
        "a fence of the record's generation at an attempt above the record's"
    );
    bump(&store);
    let ready = (Ok(Readiness::Ready), paged);
    assert_eq!(
        answer(&store),
        ready,
        "the same fence behind the record's second bump"
    );
    plant_fence(&store, (generation.get() << 32) | 2);
    assert_eq!(
        answer(&store),
        ready,
        "a fence of the generation's first attempt"
    );
    plant_fence(&store, ((generation.get() + 1) << 32) | 2);
    assert_eq!(answer(&store), unjudged, "a fence of a later generation");
    plant_fence(&store, (u64::from(u32::MAX) << 32) | 2);
    assert_eq!(
        answer(&store),
        unjudged,
        "a stamp of the exhausted generation"
    );
}

fn page_fence(store: &Shared) -> u64 {
    let page = client(store).read::<CoveragePage>(Key::Page(sid(), 0));
    page.unwrap().value().fence
}

fn plant_fence(store: &Shared, fence: u64) {
    use crate::storage::store::{Store, Tracked, Write};
    let key = Key::Page(sid(), 0);
    let read = client(store).read::<CoveragePage>(key).unwrap();
    let page = CoveragePage {
        fence,
        ..read.value().clone()
    };
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let write = Write::Exact {
        expect: item.version,
        value: page.encoded(&key).unwrap(),
    };
    let written = store.clone().write(&key, &write);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
}

fn fenced_world() -> Shared {
    let store = world();
    fence_page(&store, 0, (record().generation.get() << 32) | 2);
    store
}

fn fence_page(store: &Shared, page: u16, fence: u64) {
    let mut owner = client(store);
    let read = owner.read::<CoveragePage>(Key::Page(sid(), page)).unwrap();
    let next = CoveragePage {
        fence,
        ..read.value().clone()
    };
    owner.replace(&read, next).unwrap();
}

/// OWNER-FENCED-BEFORE-STANDBY: standby admission requires a coverage-page fence matching the shard's generation,
/// including after an uncommitted flip, owner enrollment, and the owner's `E` bump.
#[test]
fn a_flip_that_did_not_commit_admits_no_standby_before_the_owners_fence() {
    use crate::failover::poll::Holder;
    use crate::failover::reconcile::{StandbyRefusal, enroll_standby};
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (store, _) = spared();
    let target = Target::of(&stored(&store).1);
    park(&store, FLIP_WRITE, Arm::Timeout { commit: false });
    assert_eq!(
        reconciler(&store).flip(&gate, sid(), target),
        Err(ReconcileError::Store(StoreError::Unknown))
    );
    assert_eq!(
        stored_volume(&store, active).state,
        VolumeState::Active,
        "the flip marked the displaced volume active before its shard write"
    );
    edit_volume(&store, active, |held| {
        held.enroll(
            host(OWNER),
            crate::failover::evidence_tests::pair(1, 1, 1),
            &wide(),
        )
        .unwrap()
        .unwrap()
    });
    bump(&store);
    assert_eq!(
        reconciler(&store).flip(&gate, sid(), target),
        Err(ReconcileError::Stale),
        "the owner's bump keeps the volume active"
    );
    let standby = Holder {
        volume: active,
        host: host(SPARE + 1),
        instance: crate::failover::sim::instance_of_host(host(SPARE + 1)),
    };
    let refuses = |store: &Shared, why: &str| {
        let before = commits(store, Key::Volume(active));
        assert_eq!(
            reconciler(store).record_standby(
                &gate,
                sid(),
                active,
                standby.host,
                2,
                &wide(),
                &crate::failover::sim::binding(standby.host)
            ),
            Err(ReconcileError::Conflict),
            "{why}"
        );
        assert_eq!(
            enroll_standby(&gate, sid(), &standby, &wide(), &mut client(store), |_| {
                panic!("the standby persists nothing before the owner's fence")
            }),
            Err(StandbyRefusal::Tenure),
            "{why}"
        );
        assert_eq!(commits(store, Key::Volume(active)), before, "{why}");
    };
    refuses(&store, "no page fenced");
    fence_page(&store, 0, (2 << 32) | 2);
    refuses(&store, "page 0 fenced in an earlier generation");
    assert_eq!(stored(&store).1.attempts, 1);
    plant_fence(&store, (3 << 32) | 4);
    refuses(&store, "page 0 fenced at an attempt above the record's");
    plant_fence(&store, (3 << 32) | 2);
    assert_eq!(
        enroll_standby(&gate, sid(), &standby, &wide(), &mut client(&store), |_| {
            panic!("the standby holds no attach")
        }),
        Err(StandbyRefusal::Enrollment(
            crate::failover::records::Enrollment::Unattached
        )),
        "the fence of the record's attempt passes the standby on to its attach"
    );
    let before = commits(&store, Key::Volume(active));
    reconciler(&store)
        .record_standby(
            &gate,
            sid(),
            active,
            standby.host,
            2,
            &wide(),
            &crate::failover::sim::binding(standby.host),
        )
        .unwrap();
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
}

/// Under the gate, a standby's attach on the shard's active volume appends one attach event at `E > 0`; a replay
/// writes nothing and another era conflicts; `E = 0`, the owner's host and a volume other than the active one
/// conflict before any write.
#[test]
fn a_standby_attach_records_once_under_the_gate() {
    let gate = StandbyGate::qualified();
    let store = activated();
    let active = record().active;
    let mut reconciler = reconciler(&store);
    attach(&mut reconciler, vol("vol-0b"), SPARE + 1);
    for (name, volume, holder) in [
        ("E = 0", active, SPARE),
        ("owner host", active, OWNER),
        ("another volume", vol("vol-0b"), SPARE),
    ] {
        if name == "owner host" {
            bump(&store);
        }
        let before = commits(&store, Key::Volume(volume));
        assert_eq!(
            reconciler.record_standby(
                &gate,
                sid(),
                volume,
                host(holder),
                2,
                &wide(),
                &crate::failover::sim::binding(host(holder))
            ),
            Err(ReconcileError::Conflict),
            "{name}"
        );
        assert_eq!(commits(&store, Key::Volume(volume)), before, "{name}");
    }
    let before = commits(&store, Key::Volume(active));
    let recorded = reconciler
        .record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            2,
            &wide(),
            &crate::failover::sim::binding(host(SPARE)),
        )
        .unwrap();
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    let held = stored_volume(&store, active);
    assert_eq!(
        held.live_hosts().collect::<Vec<_>>(),
        vec![host(OWNER), host(SPARE)]
    );
    assert_eq!(
        reconciler.record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            2,
            &wide(),
            &crate::failover::sim::binding(host(SPARE))
        ),
        Ok(recorded)
    );
    assert_eq!(
        reconciler.record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            3,
            &wide(),
            &crate::failover::sim::binding(host(SPARE))
        ),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    edit_volume(&store, active, |held| {
        let mut next = held.clone();
        next.push(EventKind::Attach, host(SPARE + 2), 2);
        next.events.last_mut().unwrap().instance =
            Some(crate::failover::attachments::InstanceId::new("i-0ccccccccccccccc0").unwrap());
        next
    });
    let bound = commits(&store, Key::Volume(active));
    assert_eq!(
        reconciler.record_standby(
            &gate,
            sid(),
            active,
            host(SPARE + 2),
            2,
            &wide(),
            &crate::failover::sim::binding(host(SPARE + 2))
        ),
        Err(ReconcileError::Conflict),
        "a replay under another instance"
    );
    assert_eq!(commits(&store, Key::Volume(active)), bound);
    edit_volume(&store, active, |held| ended(held, SPARE));
    let ended = stored_volume(&store, active);
    assert_eq!(ended.live(host(SPARE)), None);
    assert_eq!(
        reconciler
            .record_standby(
                &gate,
                sid(),
                active,
                host(SPARE),
                2,
                &wide(),
                &crate::failover::sim::binding(host(SPARE))
            )
            .map(drop),
        Err(ReconcileError::Conflict),
        "an ended entry that is not gone takes no new attach (ATTACH-AFTER-GONE)"
    );
    assert_eq!(commits(&store, Key::Volume(active)), bound + 1);
    edit_volume(&store, active, |held| {
        let mut next = held.clone();
        next.pairs.retain(|recorded| recorded.host != host(SPARE));
        next.fence = next.fence.max((record().generation.get() << 32) | 4);
        next
    });
    edit_volume(&store, active, |held| gone(held, SPARE));
    let gone = stored_volume(&store, active);
    assert_eq!(
        reconciler
            .record_standby(
                &gate,
                sid(),
                active,
                host(SPARE),
                2,
                &wide(),
                &crate::failover::sim::binding(host(SPARE))
            )
            .map(drop),
        Ok(()),
        "a gone entry's host takes a new attach"
    );
    let again = stored_volume(&store, active);
    assert_eq!(commits(&store, Key::Volume(active)), bound + 4);
    assert_eq!(again.live(host(SPARE)), Some(gone.next));
    assert_eq!(again.events[..gone.events.len()], gone.events[..]);
}

/// With the owner and two standbys attached, a third standby conflicts with no write; once one standby's entry ends
/// in place, a different host records.
#[test]
fn a_fourth_attachment_refuses_before_any_write() {
    let gate = StandbyGate::qualified();
    let store = activated();
    bump(&store);
    let active = record().active;
    let mut reconciler = reconciler(&store);
    for standby in [SPARE, SPARE + 1] {
        reconciler
            .record_standby(
                &gate,
                sid(),
                active,
                host(standby),
                2,
                &wide(),
                &crate::failover::sim::binding(host(standby)),
            )
            .unwrap();
    }
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        reconciler.record_standby(
            &gate,
            sid(),
            active,
            host(SPARE + 2),
            2,
            &wide(),
            &crate::failover::sim::binding(host(SPARE + 2))
        ),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
    edit_volume(&store, active, |held| ended(held, SPARE));
    reconciler
        .record_standby(
            &gate,
            sid(),
            active,
            host(SPARE + 2),
            2,
            &wide(),
            &crate::failover::sim::binding(host(SPARE + 2)),
        )
        .unwrap();
    assert_eq!(
        stored_volume(&store, active)
            .live_hosts()
            .collect::<Vec<_>>(),
        vec![host(OWNER), host(SPARE + 1), host(SPARE + 2)]
    );
}

/// The live attach, event and pair counts stay below their caps, so the exhausted sequence alone causes the second
/// standby's conflict.
/// The last attach the volume admits takes the last number that has a key, `u32::MAX - 2`, and enrolls under
/// incarnation `u32::MAX - 1`. The next attach conflicts with no write, and a live attach at a number that has no key
/// refuses `Enrollment(Key)` before `persist` and before any volume record write.
#[test]
fn a_standby_attach_conflicts_before_any_write_once_no_sequence_number_is_left() {
    use crate::failover::poll::Holder;
    use crate::failover::reconcile::{StandbyRefusal, enroll_standby};
    let gate = StandbyGate::qualified();
    let seeded = |next: u32| {
        let mut held = stored_volume(&activated(), record().active);
        held.next = next;
        held.events[0].seq = next - 1;
        held.pairs[0].attach = next - 1;
        let store = Shared::new();
        provisioner(&store).create_shard_witnessed(empty()).unwrap();
        client(&store)
            .create(Key::Volume(held.volume), held)
            .unwrap();
        fence_page(&store, 0, (record().generation.get() << 32) | 2);
        bump(&store);
        store
    };
    let active = record().active;
    let standby = Holder {
        volume: active,
        host: host(SPARE),
        instance: crate::failover::sim::instance_of_host(host(SPARE)),
    };
    let last = u32::MAX - 2;
    let store = seeded(last);
    let mut attacher = reconciler(&store);
    attacher
        .record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            2,
            &wide(),
            &crate::failover::sim::binding(host(SPARE)),
        )
        .unwrap();
    let exhausted = stored_volume(&store, active);
    assert_eq!(
        (exhausted.live(host(SPARE)), exhausted.next),
        (Some(last), u32::MAX - 1)
    );
    assert!(exhausted.attach_key(host(SPARE)).is_some());
    assert_eq!(crate::failover::records::attachment_key(u32::MAX - 1), None);
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        attacher.record_standby(
            &gate,
            sid(),
            active,
            host(SPARE + 1),
            2,
            &wide(),
            &crate::failover::sim::binding(host(SPARE + 1))
        ),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
    assert_eq!(stored_volume(&store, active), exhausted);
    let own = Pair {
        exhid: crate::failover::evidence_tests::exhid(2),
        key: ReservationKey::decode((1 << 32) | u64::from(u32::MAX - 1)).unwrap(),
    };
    assert_eq!(
        enroll_standby(
            &gate,
            sid(),
            &standby,
            &wide(),
            &mut client(&store),
            |key| {
                assert_eq!(key, own.key);
                Ok(standby_record(standby.instance.as_str(), own))
            }
        ),
        Ok(own),
        "the last attach the volume admits enrolls"
    );
    let store = seeded(u32::MAX - 1);
    let mut keyless = stored_volume(&store, active);
    keyless.push(EventKind::Attach, host(SPARE), 2).unwrap();
    keyless.events.last_mut().unwrap().instance =
        Some(crate::failover::sim::instance_of_host(host(SPARE)));
    keyless.events[0].instance = Some(crate::failover::sim::instance_of_host(host(OWNER)));
    assert_eq!(keyless.live(host(SPARE)), Some(u32::MAX - 1));
    edit_volume(&store, active, |_| keyless.clone());
    let before = commits(&store, Key::Volume(active));
    let (mut counted, requests) = counting(&store);
    assert_eq!(
        enroll_standby(&gate, sid(), &standby, &wide(), &mut counted, |_| {
            panic!("an attach whose number has no key reaches no persist")
        }),
        Err(StandbyRefusal::Enrollment(
            crate::failover::records::Enrollment::Key
        ))
    );
    assert_eq!(requests.seen().1, 0, "no store write request");
    assert_eq!(
        Attach::of(&keyless, host(SPARE), &wide()),
        Attach::Closed,
        "a live attach that can never enroll"
    );
    assert_eq!(
        reconciler(&store).record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            2,
            &wide(),
            &crate::failover::sim::binding(host(SPARE))
        ),
        Err(ReconcileError::Conflict),
        "no attach witness for an attach that can never enroll"
    );
    assert_eq!(
        reconciler(&store).reserve(
            &gate,
            &Population { cap: 1 },
            &wide(),
            ZONE,
            sid(),
            crate::storage::store_tests::target_now(&store, sid()),
            &roomy(host(SPARE)),
            |_| None,
            |_, _, _| false
        ),
        Err(ReconcileError::Population(PopulationRefusal::Closed))
    );
    assert!(store.0.borrow().current(&Key::Standbys(ZONE)).is_none());
    assert_eq!(commits(&store, Key::Volume(active)), before);
    assert_eq!(stored_volume(&store, active), keyless);
    let legacy = crate::failover::evidence_tests::pair(2, 3, 7);
    edit_volume(&store, active, |held| {
        let mut next = held.clone();
        next.pairs.push(crate::failover::records::RecordedPair {
            host: host(SPARE),
            pair: legacy,
            attach: u32::MAX - 1,
            limits: None,
        });
        next
    });
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        enroll_standby(
            &gate,
            sid(),
            &standby,
            &wide(),
            &mut client(&store),
            |key| {
                assert_eq!(key, legacy.key, "the recorded pair's key");
                Ok(standby_record(standby.instance.as_str(), legacy))
            }
        ),
        Ok(legacy),
        "a pair recorded at a number with no key replays"
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
    assert!(
        reconciler(&store)
            .record_standby(
                &gate,
                sid(),
                active,
                host(SPARE),
                2,
                &wide(),
                &crate::failover::sim::binding(host(SPARE))
            )
            .is_ok(),
        "an enrolled attach replays its witness"
    );
}

/// A derived key that a recorded pair already holds opens no attach: with the owner's retained pair under entry 1's
/// key, a standby's attach refuses `Closed` at its reservation and `Conflict` at its record with no write, and an
/// attach already recorded at entry 1 refuses `Shared` before `persist`, with no store write request, and returns
/// no witness. The record the retry reads binds every live entry and passes `bindings_hold`, and `Closed::of` names
/// `KeyTaken` for the standby, so the retry refuses at the taken key and not at a binding.
#[test]
fn a_derived_key_a_recorded_pair_holds_opens_no_attach() {
    use crate::failover::poll::Holder;
    use crate::failover::reconcile::{StandbyRefusal, bindings_hold, enroll_standby};
    use crate::failover::standbys::Closed;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let mut held = stored_volume(&activated(), active);
    assert_eq!(held.next, 1);
    held.pairs[0].pair.key = ReservationKey::decode((1 << 32) | 2).unwrap();
    let store = Shared::new();
    provisioner(&store).create_shard_witnessed(empty()).unwrap();
    client(&store)
        .create(Key::Volume(active), held.clone())
        .unwrap();
    fence_page(&store, 0, (record().generation.get() << 32) | 2);
    bump(&store);
    assert_eq!(Attach::of(&held, host(SPARE), &wide()), Attach::Closed);
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        reconciler(&store).reserve(
            &gate,
            &Population { cap: 1 },
            &wide(),
            ZONE,
            sid(),
            crate::storage::store_tests::target_now(&store, sid()),
            &roomy(host(SPARE)),
            |_| None,
            |_, _, _| false
        ),
        Err(ReconcileError::Population(PopulationRefusal::Closed))
    );
    assert!(store.0.borrow().current(&Key::Standbys(ZONE)).is_none());
    assert_eq!(
        reconciler(&store).record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            2,
            &wide(),
            &crate::failover::sim::binding(host(SPARE))
        ),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
    edit_volume(&store, active, |held| {
        let mut next = held.clone();
        next.push(EventKind::Attach, host(SPARE), 2).unwrap();
        next.events.last_mut().unwrap().instance =
            Some(crate::failover::sim::instance_of_host(host(SPARE)));
        next.events[0].instance = Some(crate::failover::sim::instance_of_host(host(OWNER)));
        next
    });
    let standby = Holder {
        volume: active,
        host: host(SPARE),
        instance: crate::failover::sim::instance_of_host(host(SPARE)),
    };
    let before = commits(&store, Key::Volume(active));
    let (mut counted, requests) = counting(&store);
    assert_eq!(
        enroll_standby(&gate, sid(), &standby, &wide(), &mut counted, |_| {
            panic!("a derived key a recorded pair holds reaches no persist")
        }),
        Err(StandbyRefusal::Enrollment(
            crate::failover::records::Enrollment::Shared
        ))
    );
    assert_eq!(requests.seen().1, 0);
    let stored = stored_volume(&store, active);
    assert!(bindings_hold(&stored));
    assert_eq!(
        Closed::of(&stored, host(SPARE), &wide()),
        Some(Closed::KeyTaken)
    );
    assert_eq!(
        reconciler(&store).record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            2,
            &wide(),
            &crate::failover::sim::binding(host(SPARE))
        ),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
}

#[test]
fn a_standby_attach_refuses_a_volume_the_fresh_path_did_not_leave() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    type Edit = fn(&VolumeRecord) -> VolumeRecord;
    type Seed = fn() -> Shared;
    let rows: [(&str, Seed, Edit); 5] = [
        ("owner unenrolled", fenced_world, |held| VolumeRecord {
            state: VolumeState::Active,
            ..held.clone()
        }),
        (
            "owner not yet activated",
            enrolled_world,
            VolumeRecord::clone,
        ),
        ("modified", activated, |held| VolumeRecord {
            modification: Some(Modification::InProgress),
            ..held.clone()
        }),
        ("retired", activated, |held| VolumeRecord {
            state: VolumeState::Retired,
            ..held.clone()
        }),
        ("events at their cap", activated, |held| {
            let mut next = held.clone();
            while next.events.len() < crate::failover::records::MAX_EVENTS {
                next.push(EventKind::Detach, host(OWNER + 50), ERA);
            }
            next
        }),
    ];
    for (name, seed, edit) in rows {
        let store = seed();
        bump(&store);
        edit_volume(&store, active, edit);
        let before = commits(&store, Key::Volume(active));
        assert_eq!(
            reconciler(&store).record_standby(
                &gate,
                sid(),
                active,
                host(SPARE),
                2,
                &wide(),
                &crate::failover::sim::binding(host(SPARE))
            ),
            Err(ReconcileError::Conflict),
            "{name}"
        );
        assert_eq!(commits(&store, Key::Volume(active)), before, "{name}");
    }
    // HOLD-UNDER-NAMED-SHARD: the attach refuses an active volume whose record names another shard.
    a_standby_attach_refuses_an_active_volume_whose_record_names_another_shard(&gate);
}

/// The standby gate's enrollment refuses `E = 0`, the owner's host, an unactivated owner and a missing attach before
/// `persist`; a failed `persist`, a misbound record, a full pair set and a record under another key than the attach's
/// own refuse with no write; `persist` takes the key of the standby's attach entry, the local record persists before
/// the enrollment write, `enroll_standby` returns the enrolled pair, and a rerun writes nothing.
#[test]
fn the_standby_persists_before_enrollment_and_returns_the_enrolled_pair() {
    use crate::failover::admission::AdmissionError;
    use crate::failover::evidence_tests::pair;
    use crate::failover::poll::Holder;
    use crate::failover::reconcile::{StandbyRefusal, enroll_standby};
    let gate = StandbyGate::qualified();
    let active = record().active;
    let standby = Holder {
        volume: active,
        host: host(SPARE),
        instance: crate::failover::sim::instance_of_host(host(SPARE)),
    };
    let own = pair(2, 1, 2);
    let local = |instance: &str| standby_record(instance, own);
    let store = enrolled_world();
    let persisted = std::cell::Cell::new(0);
    let persist = |key| {
        assert_eq!(
            key, own.key,
            "persist takes the key of the standby's own attach entry"
        );
        persisted.set(persisted.get() + 1);
        Ok(local(standby.instance.as_str()))
    };
    let mut host_client = client(&store);
    assert_eq!(
        enroll_standby(&gate, sid(), &standby, &wide(), &mut host_client, persist),
        Err(StandbyRefusal::Tenure),
        "E = 0"
    );
    bump(&store);
    let owner = Holder {
        host: host(OWNER),
        ..standby
    };
    assert_eq!(
        enroll_standby(&gate, sid(), &owner, &wide(), &mut host_client, persist),
        Err(StandbyRefusal::Tenure),
        "the owner's host"
    );
    assert_eq!(
        enroll_standby(&gate, sid(), &standby, &wide(), &mut host_client, persist),
        Err(StandbyRefusal::Tenure),
        "the owner has not activated the volume"
    );
    fence_page(&store, 0, (record().generation.get() << 32) | 2);
    assert_eq!(
        enroll_standby(&gate, sid(), &standby, &wide(), &mut host_client, persist),
        Err(StandbyRefusal::Enrollment(
            crate::failover::records::Enrollment::Unattached
        )),
        "no attach event"
    );
    assert_eq!(persisted.get(), 0);
    reconciler(&store)
        .record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            2,
            &wide(),
            &crate::failover::sim::binding(host(SPARE)),
        )
        .unwrap();
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        enroll_standby(&gate, sid(), &standby, &wide(), &mut host_client, |_| {
            Err(AdmissionError::UNWRITTEN)
        }),
        Err(StandbyRefusal::Persist(AdmissionError::UNWRITTEN))
    );
    assert_eq!(
        enroll_standby(&gate, sid(), &standby, &wide(), &mut host_client, |_| {
            Ok(local("i-0ccccccccccccccc0"))
        }),
        Err(StandbyRefusal::Binding)
    );
    let narrow = crate::failover::bounds::Bounds::new(1, 1, u64::MAX, 100, 100, 0).unwrap();
    assert_eq!(
        enroll_standby(&gate, sid(), &standby, &narrow, &mut host_client, |_| {
            Ok(local(standby.instance.as_str()))
        }),
        Err(StandbyRefusal::Enrollment(
            crate::failover::records::Enrollment::Full
        )),
        "N_reg = 1 leaves no room beside the owner's pair"
    );
    for (what, key) in [
        ("the owner's attach key", pair(1, 1, 1).key),
        ("a key no attach of the volume derives", pair(2, 3, 2).key),
    ] {
        let (mut counted, requests) = counting(&store);
        assert_eq!(
            enroll_standby(&gate, sid(), &standby, &wide(), &mut counted, |_| {
                Ok(standby_record(
                    standby.instance.as_str(),
                    Pair { key, ..own },
                ))
            }),
            Err(StandbyRefusal::Enrollment(
                crate::failover::records::Enrollment::Key
            )),
            "{what}"
        );
        assert_eq!(requests.seen().1, 0, "{what}: no store write request");
    }
    assert_eq!(commits(&store, Key::Volume(active)), before);
    let enrolled = enroll_standby(&gate, sid(), &standby, &wide(), &mut host_client, |key| {
        assert_eq!(
            commits(&store, Key::Volume(active)),
            before,
            "the local record persists before the enrollment write"
        );
        assert_eq!(
            (key, Some(key)),
            (
                own.key,
                stored_volume(&store, active).attach_key(host(SPARE))
            ),
            "persist takes the key of the standby's own attach entry"
        );
        Ok(local(standby.instance.as_str()))
    });
    assert_eq!(enrolled, Ok(own));
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    assert_eq!(
        stored_volume(&store, active).enrolled(host(SPARE)),
        Some(own)
    );
    assert_eq!(
        enroll_standby(&gate, sid(), &standby, &wide(), &mut host_client, persist),
        Ok(own),
        "a rerun finds the enrolled pair"
    );
    assert_eq!(persisted.get(), 1, "the rerun persists once");
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    let legacy = pair(2, 3, 2);
    let store = standby_world(&[SPARE], &[]);
    edit_volume(&store, active, |held| {
        let mut next = held.clone();
        next.pairs.push(crate::failover::records::RecordedPair {
            host: host(SPARE),
            pair: legacy,
            attach: held.live(host(SPARE)).unwrap(),
            limits: None,
        });
        next
    });
    assert_ne!(
        stored_volume(&store, active).attach_key(host(SPARE)),
        Some(legacy.key)
    );
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        enroll_standby(
            &gate,
            sid(),
            &standby,
            &wide(),
            &mut client(&store),
            |key| {
                assert_eq!(key, legacy.key, "a recorded pair's own key");
                Ok(standby_record(standby.instance.as_str(), legacy))
            }
        ),
        Ok(legacy),
        "a pair recorded under a key no entry derives replays"
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
}

/// INSTANCE-BOUND at enrollment: a holder whose instance differs from the one its live attach entry binds refuses
/// `Binding` before `persist` runs, with no store write request. The holder on the entry's instance enrolls, and so
/// does a holder on any instance over an entry that binds none, so the refusal comes from the entry's binding.
#[test]
fn an_enrollment_under_another_instance_than_its_entrys_refuses_before_persist() {
    use crate::failover::attachments::InstanceId;
    use crate::failover::poll::Holder;
    use crate::failover::reconcile::{StandbyRefusal, enroll_standby};
    use crate::failover::sim::instance_of_host;
    const ELSEWHERE: &str = "i-0ccccccccccccccc0";
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = standby_world(&[SPARE], &[]);
    let seq = stored_volume(&store, active).live(host(SPARE)).unwrap();
    assert_eq!(
        stored_volume(&store, active)
            .event(seq)
            .and_then(|entry| entry.instance),
        Some(instance_of_host(host(SPARE)))
    );
    let elsewhere = Holder {
        volume: active,
        host: host(SPARE),
        instance: InstanceId::new(ELSEWHERE).unwrap(),
    };
    let before = commits(&store, Key::Volume(active));
    let (mut counted, requests) = counting(&store);
    assert_eq!(
        enroll_standby(&gate, sid(), &elsewhere, &wide(), &mut counted, |_| {
            panic!("a holder on another instance than its entry's persists nothing")
        }),
        Err(StandbyRefusal::Binding)
    );
    assert_eq!(requests.seen().1, 0, "no store write request");
    assert_eq!(commits(&store, Key::Volume(active)), before);
    assert_eq!(stored_volume(&store, active).enrolled(host(SPARE)), None);

    let enroll = |store: &Shared, holder: &Holder| {
        enroll_standby(&gate, sid(), holder, &wide(), &mut client(store), |key| {
            Ok(standby_record(
                holder.instance.as_str(),
                Pair {
                    exhid: crate::failover::evidence_tests::exhid(SPARE as u8),
                    key,
                },
            ))
        })
    };
    let mut held = stored_volume(&store, active);
    held.events
        .iter_mut()
        .find(|event| event.seq == seq)
        .unwrap()
        .instance = None;
    let unbound = seeded_with(held);
    assert_eq!(
        enroll(&unbound, &elsewhere),
        Ok(attach_pair(&stored_volume(&unbound, active), SPARE)),
        "an entry that binds no instance enrolls the holder under its own"
    );
    let bound = Holder {
        instance: instance_of_host(host(SPARE)),
        ..elsewhere
    };
    assert_eq!(
        enroll(&store, &bound),
        Ok(attach_pair(&stored_volume(&store, active), SPARE))
    );
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
}

/// `records_admit_standby` is the part of the enrollment's precondition that the shard record and the volume record
/// decide. In each state where it is false, `enroll_standby` over the stored records refuses `Tenure` after its
/// volume read and its shard read, with no page read, no `persist` and no write. Where it is true, `enroll_standby`
/// reads page 0 next, and that page's fence decides.
#[test]
fn the_records_part_of_the_standby_precondition_is_false_only_where_the_enrollment_refuses_tenure()
{
    use crate::failover::attachments::InstanceId;
    use crate::failover::poll::Holder;
    use crate::failover::reconcile::{StandbyRefusal, enroll_standby, records_admit_standby};
    use crate::failover::records::Enrollment;
    use crate::storage::store::sim::{Recorder, Request};
    let gate = StandbyGate::qualified();
    let active = record().active;
    let enrollment = |store: &Shared, volume: VolumeId, enrolling: Host| {
        let (_, tenure) = stored(store);
        let admitted = records_admit_standby(&tenure, &stored_volume(store, volume), enrolling);
        let recorder = Recorder::new(store);
        let holder = Holder {
            volume,
            host: enrolling,
            instance: InstanceId::new("i-0bbbbbbbbbbbbbbb0").unwrap(),
        };
        let before = commits(store, Key::Volume(volume));
        let refused = enroll_standby(
            &gate,
            sid(),
            &holder,
            &wide(),
            &mut Client::open(recorder.clone(), MemLog::default()).unwrap(),
            |_| panic!("a refused precondition runs no persist"),
        )
        .unwrap_err();
        assert_eq!(commits(store, Key::Volume(volume)), before);
        let requests: Vec<(bool, Key)> = (recorder.take().into_iter())
            .filter_map(|request| match request {
                Request::Read(key) => Some((false, key)),
                Request::Write(key, _) => Some((true, key)),
                Request::Device(_) => None,
            })
            .collect();
        (admitted, refused, requests)
    };
    let reads = [(false, Key::Volume(active)), (false, Key::Shard(sid()))];
    type Edit = fn(&VolumeRecord) -> VolumeRecord;
    type Seed = fn() -> Shared;
    let refused: [(&str, Seed, bool, Edit, u64); 5] = [
        ("E = 0", activated, false, VolumeRecord::clone, SPARE),
        (
            "the owner's host",
            activated,
            true,
            VolumeRecord::clone,
            OWNER,
        ),
        (
            "owner unenrolled",
            fenced_world,
            true,
            VolumeRecord::clone,
            SPARE,
        ),
        (
            "modified",
            activated,
            true,
            |held| VolumeRecord {
                modification: Some(Modification::InProgress),
                ..held.clone()
            },
            SPARE,
        ),
        (
            "retired",
            activated,
            true,
            |held| VolumeRecord {
                state: VolumeState::Retired,
                ..held.clone()
            },
            SPARE,
        ),
    ];
    for (name, seed, bumped, edit, enrolling) in refused {
        let store = seed();
        if bumped {
            bump(&store);
        }
        edit_volume(&store, active, edit);
        assert_eq!(
            enrollment(&store, active, host(enrolling)),
            (false, StandbyRefusal::Tenure, reads.to_vec()),
            "{name}"
        );
    }

    let (spared, _) = spared();
    bump(&spared);
    let spare = vol("vol-0b");
    assert_eq!(
        enrollment(&spared, spare, host(SPARE)),
        (
            false,
            StandbyRefusal::Tenure,
            vec![(false, Key::Volume(spare)), (false, Key::Shard(sid()))]
        ),
        "a spare the shard record does not name active"
    );

    let page = [reads.as_slice(), &[(false, Key::Page(sid(), 0))]].concat();
    let admitted: [(&str, Seed, StandbyRefusal); 2] = [
        (
            "owner not yet activated",
            enrolled_world,
            StandbyRefusal::Tenure,
        ),
        (
            "serving",
            activated,
            StandbyRefusal::Enrollment(Enrollment::Unattached),
        ),
    ];
    for (name, seed, refusal) in admitted {
        let store = seed();
        bump(&store);
        assert_eq!(
            enrollment(&store, active, host(SPARE)),
            (true, refusal, page.clone()),
            "{name}"
        );
    }
    // HOLD-UNDER-NAMED-SHARD: the records' part is false for a volume whose record names another shard.
    a_standby_enrollment_refuses_an_active_volume_whose_record_names_another_shard(&gate);
}

/// KEY-PER-ATTACH's replay half: a pair the volume record pins for the standby's live attach under a key that attach
/// does not derive, as a record written before the key rule holds it, is the key `persist` receives, so the replay
/// returns that pair with no store write.
#[test]
fn a_standby_pair_pinned_under_a_retained_key_replays_under_that_key() {
    use crate::failover::evidence_tests::pair;
    use crate::failover::poll::Holder;
    use crate::failover::reconcile::enroll_standby;
    let gate = StandbyGate::qualified();
    let active = record().active;
    // The instance the standby's attach entry binds (BIND-AT-ATTACH), which `enroll_standby` checks the holder against.
    let standby = Holder {
        volume: active,
        host: host(SPARE),
        instance: crate::failover::sim::instance_of_host(host(SPARE)),
    };
    let store = enrolled_world();
    bump(&store);
    fence_page(&store, 0, (record().generation.get() << 32) | 2);
    reconciler(&store)
        .record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            2,
            &wide(),
            &crate::failover::sim::binding(host(SPARE)),
        )
        .unwrap();
    let retained = pair(2, 6, 5);
    edit_volume(&store, active, |held| {
        let mut next = held.clone();
        next.pairs.push(RecordedPair {
            host: host(SPARE),
            pair: retained,
            attach: held.live(host(SPARE)).unwrap(),
            limits: None,
        });
        next
    });
    assert_ne!(
        stored_volume(&store, active).attach_key(host(SPARE)),
        Some(retained.key)
    );
    let before = commits(&store, Key::Volume(active));
    let mut client = client(&store);
    let persisted = std::cell::Cell::new(0);
    assert_eq!(
        enroll_standby(&gate, sid(), &standby, &wide(), &mut client, |key| {
            persisted.set(persisted.get() + 1);
            assert_eq!(key, retained.key, "persist takes the pinned pair's key");
            Ok(standby_record(standby.instance.as_str(), retained))
        }),
        Ok(retained)
    );
    assert_eq!(persisted.get(), 1, "the replay runs persist once");
    assert_eq!(commits(&store, Key::Volume(active)), before);
    assert_eq!(
        enroll_standby(&gate, sid(), &standby, &wide(), &mut client, |_| {
            Err(crate::failover::admission::AdmissionError::Retained)
        }),
        Err(crate::failover::reconcile::StandbyRefusal::Persist(
            crate::failover::admission::AdmissionError::Retained
        )),
        "a refused persist refuses the replay"
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
}

#[test]
fn the_provisioning_writers_store_format_2_and_a_bound_standby_format_3() {
    use crate::failover::evidence_tests::pair;
    use crate::failover::poll::Holder;
    use crate::failover::reconcile::enroll_standby;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = Shared::new();
    provisioner(&store).create_shard_witnessed(empty()).unwrap();
    provision_unnamed(&store, active);
    assert_eq!(stored_format(&store, active), 2, "provisioned");
    reconciler(&store)
        .record_attach(active, host(OWNER), ERA)
        .unwrap();
    assert_eq!(stored_format(&store, active), 2, "attach recorded");
    edit_volume(&store, active, |held| {
        held.enroll(host(OWNER), pair(1, 1, 1), &wide())
            .unwrap()
            .unwrap()
    });
    assert_eq!(stored_format(&store, active), 2, "owner enrolled");
    fence_page(&store, 0, (record().generation.get() << 32) | 2);
    bump(&store);
    reconciler(&store)
        .record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            ERA,
            &wide(),
            &crate::failover::sim::binding(host(SPARE)),
        )
        .unwrap();
    assert_eq!(stored_format(&store, active), 3, "standby attach recorded");
    let standby = Holder {
        volume: active,
        host: host(SPARE),
        instance: crate::failover::sim::instance_of_host(host(SPARE)),
    };
    let own = pair(2, 1, 2);
    enroll_standby(&gate, sid(), &standby, &wide(), &mut client(&store), |_| {
        Ok(standby_record(standby.instance.as_str(), own))
    })
    .unwrap();
    assert_eq!(stored_format(&store, active), 3, "standby enrolled");
    assert_eq!(
        stored_volume(&store, active).enrolled(host(SPARE)),
        Some(own)
    );
}

#[test]
fn a_stored_format_2_volume_takes_a_format_3_successor() {
    let active = record().active;
    let seeded = || {
        let store = Shared::new();
        provisioner(&store).create_shard_witnessed(empty()).unwrap();
        provision_unnamed(&store, active);
        reconciler(&store)
            .record_attach(active, host(OWNER), ERA)
            .unwrap();
        edit_volume(&store, active, |held| {
            let mut next = held
                .enroll(
                    host(OWNER),
                    crate::failover::evidence_tests::pair(1, 1, 1),
                    &wide(),
                )
                .unwrap()
                .unwrap();
            next.push(EventKind::Attach, host(SPARE), ERA);
            next.push(EventKind::Detach, host(SPARE), ERA);
            next
        });
        assert_eq!(stored_format(&store, active), 2);
        store
    };
    let stored = stored_volume(&seeded(), active);
    let mut ended = stored.clone();
    ended.events[0].kind = EventKind::Ended;
    let mut bound = stored.clone();
    bound.push(EventKind::Attach, host(SPARE + 1), ERA);
    bound.events.last_mut().unwrap().instance =
        Some(crate::failover::attachments::InstanceId::new("i-0ccccccccccccccc0").unwrap());
    for (what, successor) in [("an ended attach", ended), ("an attach born bound", bound)] {
        let store = seeded();
        let mut writer = client(&store);
        let read = writer.read::<VolumeRecord>(Key::Volume(active)).unwrap();
        assert_eq!(read.value(), &stored, "{what}");
        writer.replace(&read, successor.clone()).unwrap();
        assert_eq!(stored_format(&store, active), 3, "{what}");
        let reread = client(&store)
            .read::<VolumeRecord>(Key::Volume(active))
            .unwrap();
        assert_eq!(reread.value(), &successor, "{what}");
        assert_eq!(reread.value().events[2].kind, EventKind::Detach, "{what}");
    }
}

/// A volume record that another writer names a shard for stays that shard's through this build's writers. A stored
/// format-2 record takes the successor that names shard 7 and is stored in format 4; the reconciler's attach record
/// and the owner's enrollment then rewrite it with the shard kept, in format 4; and a successor that names another
/// shard, or none, refuses with `Successor(Shard)` before any request and leaves the stored record as it was.
#[test]
fn a_stored_volume_that_names_a_shard_keeps_it_through_this_build_s_writers() {
    use crate::failover::records::SuccessorRule;
    let active = record().active;
    let store = Shared::new();
    provisioner(&store).create_shard_witnessed(empty()).unwrap();
    provision_unnamed(&store, active);
    assert_eq!(
        (
            stored_format(&store, active),
            stored_volume(&store, active).shard
        ),
        (2, None),
        "provisioned"
    );
    let mut other = client(&store);
    let read = other.read::<VolumeRecord>(Key::Volume(active)).unwrap();
    let naming = VolumeRecord {
        shard: Some(sid()),
        ..read.value().clone()
    };
    assert_eq!(other.replace(&read, naming).map(drop), Ok(()));
    let named = |what: &str| {
        let item = store.0.borrow().current(&Key::Volume(active)).cloned();
        let decoded = VolumeRecord::decode(&item.unwrap().value);
        assert_eq!(
            (
                stored_format(&store, active),
                decoded.map(|held| held.shard)
            ),
            (4, Ok(Some(sid()))),
            "{what}"
        );
    };
    named("named by another writer");
    let recorded = reconciler(&store).record_attach(active, host(OWNER), ERA);
    assert_eq!(recorded.map(drop), Ok(()));
    named("attach recorded");
    let own = crate::failover::evidence_tests::pair(1, 1, 1);
    edit_volume(&store, active, |held| {
        held.enroll(host(OWNER), own, &wide()).unwrap().unwrap()
    });
    named("owner enrolled");
    assert_eq!(
        stored_volume(&store, active).enrolled(host(OWNER)),
        Some(own)
    );
    let held = stored_volume(&store, active);
    let before = commits(&store, Key::Volume(active));
    let (mut writer, requests) = counting(&store);
    let read = writer.read::<VolumeRecord>(Key::Volume(active)).unwrap();
    assert_eq!(read.value(), &held);
    let other = crate::net::ownership::Shard::new(sid().get() + 1);
    for (what, shard) in [("another shard", other), ("no shard", None)] {
        let next = VolumeRecord {
            shard,
            ..held.clone()
        };
        assert_eq!(
            writer.replace(&read, next).map(drop),
            Err(StoreError::Successor(SuccessorRule::Shard)),
            "{what}"
        );
    }
    assert_eq!(requests.seen(), (1, 0), "the one read and no write");
    assert_eq!(commits(&store, Key::Volume(active)), before);
    assert_eq!(stored_volume(&store, active), held);
}

#[test]
fn a_stored_pair_that_states_its_limits_keeps_its_member_through_this_build_s_writers() {
    use core::num::NonZeroU64;

    use crate::failover::records::StatedLimits;
    use crate::storage::device::BlockWrite;
    let active = record().active;
    let (store, _) = spared();
    let limits = StatedLimits {
        slots: NonZeroU64::new(64).unwrap(),
        payload_units: NonZeroU64::new(4096).unwrap(),
        reserve_units: NonZeroU64::new(1).unwrap(),
        chunk_len: NonZeroU32::new(65536).unwrap(),
        encoding: BlockWrite::Sealed,
        largest_units: NonZeroU32::new(17).unwrap(),
        admitted: true,
    };
    let own = crate::failover::evidence_tests::pair(1, 1, 1);
    edit_volume(&store, active, |held| {
        let mut next = held.enroll(host(OWNER), own, &wide()).unwrap().unwrap();
        next.pairs[0].limits = Some(limits);
        next
    });
    let member = |what: &str| {
        let item = store.0.borrow().current(&Key::Volume(active)).cloned();
        let value = item.unwrap().value;
        let held = VolumeRecord::decode(&value).unwrap();
        assert_eq!(
            (stored_format(&store, active), held.pairs[0].limits),
            (5, Some(limits)),
            "{what}"
        );
        value[67 + 36..67 + 71].to_vec()
    };
    let stated = member("stated by another writer");
    let by_hand = [
        &[1][..],
        &64u64.to_be_bytes(),
        &4096u64.to_be_bytes(),
        &1u64.to_be_bytes(),
        &65536u32.to_be_bytes(),
        &[2],
        &17u32.to_be_bytes(),
        &[1],
    ]
    .concat();
    assert_eq!(stated, by_hand);
    let second = crate::failover::evidence_tests::pair(2, 1, 2);
    edit_volume(&store, active, |held| {
        let mut attached = held.clone();
        attached.push(EventKind::Attach, host(13), ERA).unwrap();
        attached.enroll(host(13), second, &wide()).unwrap().unwrap()
    });
    assert_eq!(member("a second host enrolled"), stated);
    assert_eq!(stored_volume(&store, active).pairs[1].limits, None);
    edit_volume(&store, active, |held| ended(held, 13));
    let mut owner = client(&store);
    let read = owner.read::<VolumeRecord>(Key::Volume(active)).unwrap();
    let session = (record().generation.get() << 32) | 2;
    let dropped = read.value().dropped(&[second], session).unwrap();
    assert_eq!(owner.replace(&read, dropped).map(drop), Ok(()));
    assert_eq!(member("the ended pair dropped"), stated);
    assert_eq!(stored_volume(&store, active).pairs.len(), 1);
    edit_volume(&store, active, |held| VolumeRecord {
        shard: None,
        ..held.clone()
    });
    assert_eq!(member("naming no shard"), stated);
    let mut reconciler = reconciler(&store);
    let before = commits(&store, Key::Volume(active));
    let flipped = reconciler.flip(&StandbyGate::qualified(), sid(), Target::of(&empty()));
    assert!(matches!(flipped, Ok(Flip::Flipped(_))), "{flipped:?}");
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    assert_eq!(member("displaced by a flip"), stated);
    assert_eq!(stored_volume(&store, active).shard, Some(sid()));
    assert_eq!(reconciler.retire(sid(), active).map(drop), Ok(()));
    assert_eq!(commits(&store, Key::Volume(active)), before + 2);
    assert_eq!(member("retired"), stated);
    assert_eq!(stored_volume(&store, active).state, VolumeState::Retired);
}

/// A retry of a recorded standby attach applies STANDBY-TENURE and `serving` before it returns the witness: after a
/// modification, after the owner's pair leaves, or on a volume no longer active, the retry conflicts with no write.
#[test]
fn a_standby_attach_retry_needs_a_serving_volume() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    type Edit = fn(&Shared, VolumeId);
    let rows: [(&str, Edit); 3] = [
        ("modified", |store, active| {
            edit_volume(store, active, |held| VolumeRecord {
                modification: Some(Modification::InProgress),
                ..held.clone()
            });
        }),
        ("owner's pair dropped by a fence", |store, active| {
            edit_volume(store, active, |held| VolumeRecord {
                pairs: Vec::new(),
                fence: (1 << 32) | 2,
                ..held.clone()
            });
        }),
        ("retired", |store, active| {
            edit_volume(store, active, |held| VolumeRecord {
                state: VolumeState::Retired,
                ..held.clone()
            });
        }),
    ];
    for (name, edit) in rows {
        let store = activated();
        bump(&store);
        let mut reconciler = reconciler(&store);
        reconciler
            .record_standby(
                &gate,
                sid(),
                active,
                host(SPARE),
                2,
                &wide(),
                &crate::failover::sim::binding(host(SPARE)),
            )
            .unwrap();
        edit(&store, active);
        let before = commits(&store, Key::Volume(active));
        assert_eq!(
            reconciler.record_standby(
                &gate,
                sid(),
                active,
                host(SPARE),
                2,
                &wide(),
                &crate::failover::sim::binding(host(SPARE))
            ),
            Err(ReconcileError::Conflict),
            "{name}"
        );
        assert_eq!(commits(&store, Key::Volume(active)), before, "{name}");
    }
    // HOLD-UNDER-NAMED-SHARD: a volume whose record came to name another shard serves no retry.
    a_replayed_standby_step_refuses_once_the_active_volume_s_record_names_another_shard(&gate);
}

/// A standby attach retry requires the attach write's binding invariants: every live entry binds an instance, and
/// instance bindings are unique across attach and ended entries. When the owner's live entry has `instance == None`
/// or binds the standby's instance, the retry returns `ReconcileError::Conflict`. On the stored record, the retry
/// succeeds. The volume record's commit count stays the same in every row.
#[test]
fn a_standby_attach_retry_refuses_a_record_the_attach_write_would_not_leave() {
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let written = stored_volume(&standby_world(&[SPARE], &[]), active);
    let owner_entry = written.live(host(OWNER)).unwrap();
    let owner_bound = |instance| {
        let mut held = written.clone();
        let entry = held
            .events
            .iter_mut()
            .find(|event| event.seq == owner_entry);
        entry.unwrap().instance = instance;
        held
    };
    let other_entry = |kind| {
        let mut held = written.clone();
        held.push(EventKind::Attach, host(SPARE + 5), ERA).unwrap();
        let entry = held.events.last_mut().unwrap();
        (entry.kind, entry.instance) = (kind, Some(instance_of_host(host(SPARE))));
        held
    };
    let rows = [
        ("the stored record", written.clone(), Ok(())),
        (
            "a gone entry binds the standby's instance",
            other_entry(EventKind::Gone),
            Ok(()),
        ),
        (
            "the owner's live entry binds no instance",
            owner_bound(None),
            Err(ReconcileError::Conflict),
        ),
        (
            "the owner's live entry binds the standby's instance",
            owner_bound(Some(instance_of_host(host(SPARE)))),
            Err(ReconcileError::Conflict),
        ),
        (
            "an ended entry binds the standby's instance",
            other_entry(EventKind::Ended),
            Err(ReconcileError::Conflict),
        ),
    ];
    for (name, held, expected) in rows {
        let store = seeded_with(held);
        let before = commits(&store, Key::Volume(active));
        let retried = reconciler(&store).record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            ERA,
            &wide(),
            &crate::failover::sim::binding(host(SPARE)),
        );
        assert_eq!(retried.map(drop), expected, "{name}");
        assert_eq!(commits(&store, Key::Volume(active)), before, "{name}");
    }
}

/// A standby attach on a volume whose recorded pairs fill the owner's `N_reg` conflicts before any write, and so
/// does its enrollment before the standby persists anything. Once the pair is enrolled, the enrollment and the attach
/// record replay with no write under a bound the stored pairs fill.
#[test]
fn a_full_pair_set_refuses_the_standby_attach_and_its_enrollment_before_any_write() {
    use crate::failover::poll::Holder;
    use crate::failover::reconcile::{StandbyRefusal, enroll_standby};
    use crate::failover::records::Enrollment;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let narrow = capped(1);
    let store = activated();
    bump(&store);
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        reconciler(&store).record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            2,
            &narrow,
            &crate::failover::sim::binding(host(SPARE))
        ),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
    let witness = reconciler(&store)
        .record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            2,
            &wide(),
            &crate::failover::sim::binding(host(SPARE)),
        )
        .unwrap();
    let standby = Holder {
        volume: active,
        host: host(SPARE),
        instance: crate::failover::sim::instance_of_host(host(SPARE)),
    };
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        enroll_standby(&gate, sid(), &standby, &narrow, &mut client(&store), |_| {
            panic!("a full pair set refuses before the standby persists its record")
        }),
        Err(StandbyRefusal::Enrollment(Enrollment::Full))
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
    let own = crate::failover::evidence_tests::pair(2, 1, 2);
    let persisted = std::cell::Cell::new(0);
    let local = |key| {
        assert_eq!(key, own.key, "the standby's own attach key");
        persisted.set(persisted.get() + 1);
        Ok(standby_record(standby.instance.as_str(), own))
    };
    assert_eq!(
        enroll_standby(&gate, sid(), &standby, &wide(), &mut client(&store), local),
        Ok(own)
    );
    let two = capped(2);
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        enroll_standby(&gate, sid(), &standby, &two, &mut client(&store), local),
        Ok(own),
        "an enrolled pair replays at the cap"
    );
    assert_eq!(
        persisted.get(),
        2,
        "the first enrollment and the replay persist once each"
    );
    assert_eq!(
        reconciler(&store).record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            2,
            &two,
            &crate::failover::sim::binding(host(SPARE))
        ),
        Ok(witness),
        "a recorded attach replays at the cap"
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
}

/// Under `N_reg = 2` the owner's pair and one standby attach that awaits enrollment fill the pair budget, so a
/// second standby attach conflicts before its write although no standby has enrolled and only two hosts are live.
/// Under `N_reg = 3` an enrolled standby counts once: a second standby attach records with one write, and a third
/// conflicts with none.
#[test]
fn standby_attaches_awaiting_enrollment_count_against_the_pair_cap() {
    use crate::failover::poll::Holder;
    use crate::failover::reconcile::enroll_standby;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let two = capped(2);
    let store = activated();
    bump(&store);
    let mut reconciler = reconciler(&store);
    reconciler
        .record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            2,
            &two,
            &crate::failover::sim::binding(host(SPARE)),
        )
        .unwrap();
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        reconciler.record_standby(
            &gate,
            sid(),
            active,
            host(SPARE + 1),
            2,
            &two,
            &crate::failover::sim::binding(host(SPARE + 1))
        ),
        Err(ReconcileError::Conflict),
        "the owner's pair and one awaiting attach fill N_reg = 2"
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
    let three = capped(3);
    let standby = Holder {
        volume: active,
        host: host(SPARE),
        instance: crate::failover::sim::instance_of_host(host(SPARE)),
    };
    let own = crate::failover::evidence_tests::pair(2, 1, 2);
    enroll_standby(&gate, sid(), &standby, &three, &mut client(&store), |_| {
        Ok(standby_record(standby.instance.as_str(), own))
    })
    .unwrap();
    let before = commits(&store, Key::Volume(active));
    reconciler
        .record_standby(
            &gate,
            sid(),
            active,
            host(SPARE + 1),
            2,
            &three,
            &crate::failover::sim::binding(host(SPARE + 1)),
        )
        .unwrap();
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    assert_eq!(
        reconciler.record_standby(
            &gate,
            sid(),
            active,
            host(SPARE + 2),
            2,
            &three,
            &crate::failover::sim::binding(host(SPARE + 2))
        ),
        Err(ReconcileError::Conflict),
        "two pairs and one awaiting attach fill N_reg = 3"
    );
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
}

/// The standby gate's store failures: a failed volume or shard read refuses with `Records` before `persist`, an
/// enrollment write without an acknowledgment refuses with `Write` whether or not it committed, and a rerun finds
/// the committed pair or writes it; a holder of a volume with no record refuses with `Records`; a volume of another origin,
/// with a lineage or below the layout floor refuses the attach and the enrollment with no write; and an attach write
/// that does not apply, or applies with no acknowledgment, returns no witness, after which a retry finds the
/// committed event or writes it.
/// A read failure after an attach or enrollment commit returns `ReconcileError::Store` or `StandbyRefusal::Records`,
/// respectively, while preserving the committed write.
#[test]
fn the_standby_gate_refuses_store_failures_and_unserved_volumes() {
    use crate::failover::evidence_tests::pair;
    use crate::failover::poll::Holder;
    use crate::failover::reconcile::{StandbyRefusal, enroll_standby};
    use crate::failover::records::{CreationSource, Lineage};
    let gate = StandbyGate::qualified();
    let active = record().active;
    let standby = Holder {
        volume: active,
        host: host(SPARE),
        instance: crate::failover::sim::instance_of_host(host(SPARE)),
    };
    let own = pair(2, 1, 2);
    let persisted = std::cell::Cell::new(0);
    let local = |key| {
        assert_eq!(
            key, own.key,
            "the standby's own attach key on every attempt"
        );
        persisted.set(persisted.get() + 1);
        Ok(standby_record(standby.instance.as_str(), own))
    };
    for commit in [false, true] {
        let store = activated();
        bump(&store);
        park(&store, STANDBY_WRITE, Arm::Timeout { commit });
        let mut reconciler = reconciler(&store);
        assert_eq!(
            reconciler.record_standby(
                &gate,
                sid(),
                active,
                host(SPARE),
                2,
                &wide(),
                &crate::failover::sim::binding(host(SPARE))
            ),
            Err(ReconcileError::Store(StoreError::Unknown)),
            "attach {commit}"
        );
        reconciler
            .record_standby(
                &gate,
                sid(),
                active,
                host(SPARE),
                2,
                &wide(),
                &crate::failover::sim::binding(host(SPARE)),
            )
            .unwrap();
        assert_eq!(
            stored_volume(&store, active)
                .live_hosts()
                .filter(|&live| live == host(SPARE))
                .count(),
            1,
            "attach {commit}"
        );
        for arms in [
            vec![Arm::Unavailable],
            vec![Arm::Pass, Arm::Unavailable],
            vec![Arm::Pass, Arm::Pass, Arm::Unavailable],
        ] {
            for arm in arms {
                store.schedule(arm);
            }
            assert_eq!(
                enroll_standby(&gate, sid(), &standby, &wide(), &mut client(&store), |_| {
                    panic!("a failed read refuses before persist")
                }),
                Err(StandbyRefusal::Records(StoreError::Unavailable))
            );
        }
        park(&store, STANDBY_WRITE, Arm::Timeout { commit });
        let unenrolled = commits(&store, Key::Volume(active));
        assert_eq!(
            enroll_standby(&gate, sid(), &standby, &wide(), &mut client(&store), local),
            Err(StandbyRefusal::Write(StoreError::Unknown)),
            "enroll {commit}"
        );
        assert_eq!(
            stored_volume(&store, active).enrolled(host(SPARE)),
            commit.then_some(own),
            "enroll {commit}"
        );
        assert_eq!(
            enroll_standby(&gate, sid(), &standby, &wide(), &mut client(&store), local),
            Ok(own),
            "enroll {commit}"
        );
        assert_eq!(
            stored_volume(&store, active).pairs.len(),
            2,
            "enroll {commit}: one enrolled pair beside the owner's"
        );
        assert_eq!(
            commits(&store, Key::Volume(active)),
            unenrolled + 1,
            "enroll {commit}: one enrollment commit across the lost reply and the retry"
        );
    }
    assert_eq!(persisted.get(), 4, "each enrollment attempt persists once");
    for reread in [STANDBY_WRITE + 1, STANDBY_WRITE + 2] {
        let written_back = reread == STANDBY_WRITE + 1;
        let (recorded, enrolled) = match written_back {
            true => (
                StoreError::Unknown,
                StandbyRefusal::Write(StoreError::Unknown),
            ),
            false => (
                StoreError::Unavailable,
                StandbyRefusal::Records(StoreError::Unavailable),
            ),
        };
        let store = activated();
        bump(&store);
        let before = commits(&store, Key::Volume(active));
        park(&store, reread, Arm::Unavailable);
        let mut reconciler = reconciler(&store);
        assert_eq!(
            reconciler.record_standby(
                &gate,
                sid(),
                active,
                host(SPARE),
                2,
                &wide(),
                &crate::failover::sim::binding(host(SPARE))
            ),
            Err(ReconcileError::Store(recorded)),
            "attach, request {reread}"
        );
        assert_eq!(
            commits(&store, Key::Volume(active)),
            before + 1,
            "attach, request {reread}: the attach write committed before the failed read"
        );
        reconciler
            .record_standby(
                &gate,
                sid(),
                active,
                host(SPARE),
                2,
                &wide(),
                &crate::failover::sim::binding(host(SPARE)),
            )
            .unwrap();
        park(&store, reread, Arm::Unavailable);
        assert_eq!(
            enroll_standby(&gate, sid(), &standby, &wide(), &mut client(&store), local),
            Err(enrolled),
            "enroll, request {reread}"
        );
        assert_eq!(
            stored_volume(&store, active).enrolled(host(SPARE)),
            Some(own),
            "enroll, request {reread}: the enrollment write committed before the failed read"
        );
        assert_eq!(
            enroll_standby(&gate, sid(), &standby, &wide(), &mut client(&store), local),
            Ok(own),
            "enroll, request {reread}"
        );
        assert_eq!(
            commits(&store, Key::Volume(active)),
            before + 2,
            "request {reread}: neither retry writes"
        );
    }
    let store = activated();
    bump(&store);
    park(&store, STANDBY_WRITE, Arm::Unavailable);
    assert_eq!(
        reconciler(&store).record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            2,
            &wide(),
            &crate::failover::sim::binding(host(SPARE))
        ),
        Err(ReconcileError::Store(StoreError::Unknown))
    );
    assert_eq!(stored_volume(&store, active).live(host(SPARE)), None);
    let elsewhere = Holder {
        volume: vol("vol-0b"),
        ..standby
    };
    assert_eq!(
        enroll_standby(
            &gate,
            sid(),
            &elsewhere,
            &wide(),
            &mut client(&store),
            local
        ),
        Err(StandbyRefusal::Records(StoreError::Absent))
    );
    type Edit = fn(&VolumeRecord) -> VolumeRecord;
    let rows: [(&str, Edit); 3] = [
        ("another origin", |held| VolumeRecord {
            source: CreationSource::Foreign,
            ..held.clone()
        }),
        ("a lineage", |held| VolumeRecord {
            lineage: Lineage::Snapshot,
            ..held.clone()
        }),
        ("below the layout floor", |held| VolumeRecord {
            layout: Layout {
                slots: 2,
                ..held.layout
            },
            ..held.clone()
        }),
    ];
    let attached = activated();
    bump(&attached);
    reconciler(&attached)
        .record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            2,
            &wide(),
            &crate::failover::sim::binding(host(SPARE)),
        )
        .unwrap();
    let held = stored_volume(&attached, active);
    for (name, edit) in rows {
        let store = Shared::new();
        provisioner(&store).create_shard_witnessed(empty()).unwrap();
        client(&store)
            .create(Key::Volume(active), edit(&held))
            .unwrap();
        bump(&store);
        let before = commits(&store, Key::Volume(active));
        assert_eq!(
            reconciler(&store).record_standby(
                &gate,
                sid(),
                active,
                host(SPARE + 1),
                2,
                &wide(),
                &crate::failover::sim::binding(host(SPARE + 1))
            ),
            Err(ReconcileError::Conflict),
            "{name}"
        );
        assert_eq!(
            enroll_standby(&gate, sid(), &standby, &wide(), &mut client(&store), local),
            Err(StandbyRefusal::Tenure),
            "{name}"
        );
        assert_eq!(commits(&store, Key::Volume(active)), before, "{name}");
    }
}

/// The shard record `store` holds now, read without consuming a scheduled arm.
fn shard_held(store: &Shared) -> ShardRecord {
    stored(store).1
}

/// Host `h`'s pair for its live attach in `held`: host ID tag `h` under the attach's own key (KEY-PER-ATTACH).
fn attach_pair(held: &VolumeRecord, h: u64) -> Pair {
    Pair {
        exhid: crate::failover::evidence_tests::exhid(h as u8),
        key: held.attach_key(host(h)).unwrap(),
    }
}

/// [`activated`] at `E = 1` with `hosts` attached as standbys and, for those `enrolled` names, enrolled with their
/// own pairs.
fn standby_world(hosts: &[u64], enrolled: &[u64]) -> Shared {
    let gate = StandbyGate::qualified();
    let store = activated();
    bump(&store);
    let active = record().active;
    for &h in hosts {
        reconciler(&store)
            .record_standby(
                &gate,
                sid(),
                active,
                host(h),
                ERA,
                &wide(),
                &crate::failover::sim::binding(host(h)),
            )
            .unwrap();
    }
    for &h in enrolled {
        edit_volume(&store, active, |held| {
            held.enroll(host(h), attach_pair(held, h), &wide())
                .unwrap()
                .unwrap()
        });
    }
    store
}

const ZONE: Zone = Zone(1);

/// The census slot of the shard at its stored `(g, owner, E)` for `candidate`, reserved under a cap of one with
/// every other host shown lost, so the slot moves to `candidate` whoever held it.
fn slot_for(store: &Shared, candidate: u64) -> Slot {
    reconciler(store)
        .reserve(
            &StandbyGate::qualified(),
            &Population { cap: 1 },
            &wide(),
            ZONE,
            sid(),
            crate::storage::store_tests::target_now(store, sid()),
            &roomy(host(candidate)),
            |_| None,
            |_, _, h| h != host(candidate),
        )
        .unwrap()
}

/// REPORTS-CONFER-NO-AUTHORITY at the census: from equal stores, two candidate reports with the same writer, headroom,
/// shard and role, one whose entry for the shard also claims a completed takeover, a clear watermark and the named
/// standby, reserve the same slot and census through `Reconciler::reserve` and admit the same census through
/// `Population::admit`, and neither reservation writes the shard or volume record. The same holds where the entries
/// decide the admission: the candidate holds no attach of the active volume, the census reserves another shard for
/// it and its gauge has one free attachment slot, so `Census::pending` charges that reservation unless the report
/// lists the other shard in the standby role. A replacement listing of that shard refuses `Headroom` with and
/// without the claims, and a standby listing admits.
#[test]
fn report_claims_change_no_reservation() {
    use crate::failover::report::{
        RecordedRole, Recovery, RecoveryKind, RecoveryOutcome, VolumeEntry, Watermark, tests::bare,
    };
    use crate::failover::standbys::tests::listing;
    let gate = StandbyGate::qualified();
    let candidate = SPARE + 1;
    let active = record().active;
    let claiming = |entry: VolumeEntry| VolumeEntry {
        named: Some(true),
        watermark: Watermark::Clear,
        recovery: Recovery {
            kind: Some(RecoveryKind::Takeover),
            outcome: Some(RecoveryOutcome::Completed),
            ..Recovery::UNAVAILABLE
        },
        ..entry
    };
    let records = |store: &Shared| {
        let counts = (
            commits(store, Key::Shard(sid())),
            commits(store, Key::Volume(active)),
        );
        (stored(store), stored_volume(store, active), counts)
    };
    let known = |held: crate::net::ownership::Shard| {
        let volume = crate::failover::records::VolumeId::new("vol-0c").unwrap();
        let generation = record().generation;
        let active = crate::failover::standbys::ActiveVolume { generation, volume };
        (held.get() == sid().get() + 1).then_some(active)
    };
    let reserving = |store: &Shared, census: &Census, cap, attach, entry| {
        let mut report = roomy(host(candidate));
        report.entries = vec![entry];
        let population = Population { cap };
        let before = records(store);
        let admitted = population.admit(census, &shard_held(store), &report, attach, known, |_| {
            false
        });
        let slot = reconciler(store).reserve(
            &gate,
            &population,
            &wide(),
            ZONE,
            sid(),
            crate::storage::store_tests::target_now(store, sid()),
            &report,
            known,
            |_, _, _| false,
        );
        assert_eq!(records(store), before, "no shard or volume write");
        (admitted, slot, census_held(store))
    };
    let attached = |entry| {
        let store = standby_world(&[candidate], &[candidate]);
        reserving(&store, &Census::empty(ZONE), 1, Attach::Live, entry)
    };
    let neutral = VolumeEntry {
        shard: sid(),
        ..bare("vol-0a", RecordedRole::Standby)
    };
    let live = attached(neutral);
    assert!(live.1.is_ok(), "{:?}", live.1);
    assert_eq!(live, attached(claiming(neutral)));
    let other = crate::net::ownership::Shard::new(sid().get() + 1).unwrap();
    let unattached = |entry| {
        let store = standby_world(&[], &[]);
        let reserved = Entry {
            target: Target::of(&shard_held(&store)),
            host: host(candidate),
        };
        let census = listing(ZONE, other, reserved);
        client(&store)
            .create(Key::Standbys(ZONE), census.clone())
            .unwrap();
        reserving(&store, &census, 2, Attach::Open, entry)
    };
    let listed = |role| VolumeEntry {
        shard: other,
        ..bare("vol-0c", role)
    };
    let charged = unattached(listed(RecordedRole::Replacement));
    let headroom = PopulationRefusal::Headroom;
    assert_eq!(
        (&charged.0, &charged.1),
        (&Err(headroom), &Err(ReconcileError::Population(headroom)))
    );
    assert_eq!(
        charged,
        unattached(claiming(listed(RecordedRole::Replacement)))
    );
    let free = unattached(listed(RecordedRole::Standby));
    assert!(
        matches!(free.0, Ok(Some(_))) && free.1.is_ok(),
        "control: a standby listing of the other shard frees the slot: {free:?}"
    );
    let moved = unattached(VolumeEntry {
        shard: other,
        ..bare("vol-0d", RecordedRole::Standby)
    });
    assert_eq!(
        (&moved.0, &moved.1),
        (&Err(headroom), &Err(ReconcileError::Population(headroom))),
        "a standby listing on another volume than the other shard's active one frees no slot"
    );
    assert_eq!(moved.2, charged.2, "no census write");
}

/// The slot of the shard for `candidate` at its stored `(g, owner, E)`, from a census written to list it alone, as
/// a reconciler wrote it before the shard's record or volume moved under it.
fn listed_slot(store: &Shared, candidate: u64) -> Slot {
    let entry = Entry {
        target: Target::of(&shard_held(store)),
        host: host(candidate),
    };
    let census = crate::failover::standbys::tests::listing(ZONE, sid(), entry);
    let mut writer = client(store);
    let written = match writer.read::<Census>(Key::Standbys(ZONE)) {
        Ok(read) => writer.replace(&read, census),
        Err(_) => writer.create(Key::Standbys(ZONE), census),
    }
    .unwrap();
    Slot::held(&written, sid(), host(candidate)).unwrap()
}

fn census_held(store: &Shared) -> Census {
    let item = store
        .0
        .borrow()
        .current(&Key::Standbys(ZONE))
        .cloned()
        .unwrap();
    Census::decode(&item.value).unwrap()
}

fn entry_of(store: &Shared, standby: u64) -> Option<Entry> {
    Some(Entry {
        target: Target::of(&shard_held(store)),
        host: host(standby),
    })
}

fn slot_held(store: &Shared) -> Entry {
    census_held(store).slot(sid()).unwrap()
}

/// `designate`: volume read, shard read, census read, page 0 read, then the designation write.
const DESIGNATE_WRITE: usize = 4;

/// The designation names an attached and enrolled host the standby by one exact-version write that keeps the
/// tenure, `ck` and the manifest; a retry writes nothing; a later designation replaces the standby and moves the
/// shard's census slot to its host. A slot reserved before the owner's bump refuses `Stale`. `reserve` refuses an
/// unattached host of a volume at its attach limit `Closed` and the owner or a record at `E = 0` `Ineligible`, with no
/// census write. Under a slot the census already lists, an unattached host, an attached host with no enrolled pair,
/// the owner and a record at `E = 0` with the host attached and enrolled refuse `Conflict`, each with no write, and
/// the owner's pair on its attach in a retained format-2 record that shows its detach still serves the designation.
#[test]
fn a_designation_names_an_enrolled_standby_and_replaces_it() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (first, second, unenrolled, unattached) = (SPARE + 1, SPARE + 2, SPARE + 3, SPARE + 4);
    let store = standby_world(&[first, second], &[first, second]);
    let prior = shard_held(&store);
    let designated = reconciler(&store)
        .designate(&gate, &slot_for(&store, first), active)
        .unwrap();
    let expected = ShardRecord {
        standby: Some(host(first)),
        ..prior
    };
    assert_eq!(
        (*designated.value(), shard_held(&store)),
        (expected, expected)
    );
    let commits_now = commits(&store, Key::Shard(sid()));
    reconciler(&store)
        .designate(&gate, &slot_for(&store, first), active)
        .unwrap();
    assert_eq!(
        commits(&store, Key::Shard(sid())),
        commits_now,
        "a retry writes nothing"
    );

    reconciler(&store)
        .designate(&gate, &slot_for(&store, second), active)
        .unwrap();
    assert_eq!(shard_held(&store).standby, Some(host(second)));
    assert_eq!(
        (census_held(&store).len(), census_held(&store).slot(sid())),
        (1, entry_of(&store, second)),
        "the replacement moves the shard's slot"
    );

    let settled = (stored(&store), census_held(&store));
    for (candidate, refusal) in [
        (unattached, PopulationRefusal::Closed),
        (OWNER, PopulationRefusal::Ineligible),
    ] {
        assert_eq!(
            reconciler(&store).reserve(
                &gate,
                &Population { cap: 1 },
                &wide(),
                ZONE,
                sid(),
                crate::storage::store_tests::target_now(&store, sid()),
                &roomy(host(candidate)),
                |_| None,
                |_, _, h| h != host(candidate)
            ),
            Err(ReconcileError::Population(refusal)),
            "{candidate}"
        );
    }
    assert_eq!((stored(&store), census_held(&store)), settled);
    let slot = listed_slot(&store, unattached);
    let before = stored(&store);
    assert_eq!(
        reconciler(&store).designate(&gate, &slot, active),
        Err(ReconcileError::Conflict),
        "an unattached host"
    );
    assert_eq!(stored(&store), before);
    assert_eq!(
        client(&store)
            .create(
                Key::Standbys(Zone(2)),
                crate::failover::standbys::tests::listing(
                    Zone(2),
                    sid(),
                    Entry {
                        target: Target::of(&shard_held(&store)),
                        host: host(OWNER),
                    },
                ),
            )
            .map(drop),
        Err(StoreError::Codec(
            crate::failover::records::CodecError::Field
        )),
        "a census entry naming the owner never reaches the store"
    );
    let reserved = slot_for(&store, first);
    bump(&store);
    let bumped = stored(&store);
    assert_eq!(
        reconciler(&store).designate(&gate, &reserved, active),
        Err(ReconcileError::Stale),
        "a slot reserved before the owner's bump"
    );
    assert_eq!(stored(&store), bumped);
    let attached_only = standby_world(&[unenrolled], &[]);
    let before = stored(&attached_only);
    assert_eq!(
        reconciler(&attached_only).designate(&gate, &slot_for(&attached_only, unenrolled), active),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(stored(&attached_only), before);

    let unbumped = activated();
    edit_volume(&unbumped, active, |held| {
        let mut next = held.clone();
        next.push(EventKind::Attach, host(first), ERA);
        next.enroll(host(first), attach_pair(&next, first), &wide())
            .unwrap()
            .unwrap()
    });
    assert_eq!(
        reconciler(&unbumped).reserve(
            &gate,
            &Population { cap: 1 },
            &wide(),
            ZONE,
            sid(),
            crate::storage::store_tests::target_now(&unbumped, sid()),
            &roomy(host(first)),
            |_| None,
            |_, _, _| false
        ),
        Err(ReconcileError::Population(PopulationRefusal::Ineligible))
    );
    assert_eq!(commits(&unbumped, Key::Standbys(ZONE)), 0);

    let unpaired = standby_world(&[first], &[first]);
    edit_volume(&unpaired, active, |held| VolumeRecord {
        pairs: held
            .pairs
            .iter()
            .filter(|recorded| recorded.host != host(OWNER))
            .copied()
            .collect(),
        fence: held.fence.max((record().generation.get() << 32) | 4),
        ..held.clone()
    });
    let before = stored(&unpaired);
    assert_eq!(
        reconciler(&unpaired).designate(&gate, &slot_for(&unpaired, first), active),
        Err(ReconcileError::Conflict),
        "a volume record without the owner's pair leaves no serving volume"
    );
    assert_eq!(stored(&unpaired), before);

    // A retained format-2 record: the standby's attach and enrollment, then the owner's detach, each format 2.
    let detached = activated();
    bump(&detached);
    name_the_active_volume(&detached, None);
    edit_volume(&detached, active, |held| {
        let mut next = held.clone();
        next.push(EventKind::Attach, host(first), ERA);
        next.enroll(host(first), attach_pair(&next, first), &wide())
            .unwrap()
            .unwrap()
    });
    assert_eq!(stored_format(&detached, active), 2, "enrolled");
    edit_volume(&detached, active, |held| {
        let mut next = held.clone();
        next.push(EventKind::Detach, host(OWNER), ERA);
        next
    });
    let held = stored_volume(&detached, active);
    assert_eq!(stored_format(&detached, active), 2, "owner detached");
    assert_eq!((held.live(host(OWNER)), held.pairs.len()), (None, 2));
    assert_eq!(
        reconciler(&detached)
            .designate(&gate, &slot_for(&detached, first), active)
            .map(|read| read.value().standby),
        Ok(Some(host(first))),
        "the owner's pair on its detached format-2 attach still serves the volume"
    );
    // HOLD-UNDER-NAMED-SHARD: neither the designation nor the reservation accepts a volume whose record
    // names another shard.
    a_designation_refuses_an_active_volume_whose_record_names_another_shard(&gate);
    a_reservation_refuses_an_active_volume_whose_record_names_another_shard_before_any_census_write(
        &gate,
    );
}

/// `reserve` refuses `Stale` and writes no census for a target other than the `(g, owner, E)` the shard record holds.
/// A target read before the owner's bump differs in `E` alone and refuses with no census, with a census that lists
/// the slot at the record's own target, where a reservation at that target takes no write, and with a census that
/// lists the slot at the earlier target. A target that differs from the record's in generation, in owner or in `E`
/// alone refuses the same way.
#[test]
fn a_reserve_at_a_moved_target_refuses_stale_before_any_census_write() {
    let gate = StandbyGate::qualified();
    let first = SPARE + 1;
    let reserve = |store: &Shared, target: Target| {
        reconciler(store).reserve(
            &gate,
            &Population { cap: 1 },
            &wide(),
            ZONE,
            sid(),
            target,
            &roomy(host(first)),
            |_| None,
            |_, _, _| false,
        )
    };
    let held = |store: &Shared| crate::storage::store_tests::target_now(store, sid());
    let refuses = |store: &Shared, target: Target, case: &str| {
        let before = commits(store, Key::Standbys(ZONE));
        assert_eq!(reserve(store, target), Err(ReconcileError::Stale), "{case}");
        assert_eq!(commits(store, Key::Standbys(ZONE)), before, "{case}");
    };

    let store = standby_world(&[first], &[first]);
    let judged = held(&store);
    bump(&store);
    let bumped = Target {
        attempts: judged.attempts + 1,
        ..judged
    };
    assert_eq!(held(&store), bumped);
    assert_eq!(commits(&store, Key::Standbys(ZONE)), 0);
    refuses(&store, judged, "no census");
    let slot = reserve(&store, bumped).unwrap();
    assert_eq!((slot.target(), slot.host()), (bumped, host(first)));
    refuses(&store, judged, "the census lists the record's target");
    for (target, case) in [
        (
            Target {
                generation: ShardGeneration::new(bumped.generation.get() + 1).unwrap(),
                ..bumped
            },
            "another generation",
        ),
        (
            Target {
                owner: host(first),
                ..bumped
            },
            "another owner",
        ),
        (
            Target {
                attempts: bumped.attempts + 1,
                ..bumped
            },
            "another E",
        ),
    ] {
        refuses(&store, target, case);
    }

    let store = standby_world(&[first], &[first]);
    let judged = held(&store);
    let slot = reserve(&store, judged).unwrap();
    assert_eq!((slot.target(), slot.host()), (judged, host(first)));
    bump(&store);
    refuses(&store, judged, "the census lists the judged target");
}

/// `serving` accepts the owner's recorded pair on an ended entry: a designation over a record that ends the
/// owner's attach and keeps its pair writes the standby.
#[test]
fn an_owners_pair_on_an_ended_entry_still_serves_the_designation() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let first = SPARE + 1;
    let store = standby_world(&[first], &[first]);
    edit_volume(&store, active, |held| ended(held, OWNER));
    assert_eq!(stored_volume(&store, active).live(host(OWNER)), None);
    assert_eq!(
        reconciler(&store)
            .designate(&gate, &slot_for(&store, first), active)
            .map(|read| read.value().standby),
        Ok(Some(host(first)))
    );
}

/// ONE-HOST-PER-SLOT with two reconcilers on one shard: the first reserves the slot for X, and the second's
/// reservation for Y refuses `Taken` while X is live. Once the second's evidence shows X lost, it moves the slot to Y
/// and designates Y; the first's designation of X then refuses `Conflict` with no write, so a stale retry never
/// replaces the newer designation, and the first's own retry of its reservation refuses `Taken` while Y is live.
#[test]
fn a_stale_reconciler_cannot_replace_a_newer_designation() {
    let gate = StandbyGate::qualified();
    let cap = Population { cap: 1 };
    let active = record().active;
    let (x, y) = (SPARE + 1, SPARE + 2);
    let store = standby_world(&[x, y], &[x, y]);
    let reserve = |candidate: u64, lost: Option<u64>| {
        reconciler(&store).reserve(
            &gate,
            &cap,
            &wide(),
            ZONE,
            sid(),
            crate::storage::store_tests::target_now(&store, sid()),
            &roomy(host(candidate)),
            |_| None,
            |_, _, h| Some(h.get()) == lost,
        )
    };
    let first = reserve(x, None).unwrap();
    assert_eq!(
        reserve(y, None),
        Err(ReconcileError::Population(PopulationRefusal::Taken))
    );
    let second = reserve(y, Some(x)).unwrap();
    reconciler(&store)
        .designate(&gate, &second, active)
        .unwrap();
    let settled = stored(&store);
    assert_eq!(
        reconciler(&store).designate(&gate, &first, active),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(stored(&store), settled);
    assert_eq!(settled.1.standby, Some(host(y)));
    assert_eq!(
        reserve(x, None),
        Err(ReconcileError::Population(PopulationRefusal::Taken))
    );
}

/// A failed attach: X's slot is reserved and its attach recorded, and the attach request fails for good while X
/// stays live. A second candidate refuses `Taken` until the caller's evidence reports X lost, which a reserved host
/// whose attach failed for good counts as; the slot then moves to Y, Y's designation commits, and X's slot no longer
/// designates.
#[test]
fn a_reserved_host_whose_attach_failed_releases_its_slot_on_the_callers_evidence() {
    let gate = StandbyGate::qualified();
    let cap = Population { cap: 1 };
    let active = record().active;
    let (x, y) = (SPARE + 1, SPARE + 2);
    let store = standby_world(&[y], &[y]);
    let reserve = |candidate: u64, failed: Option<u64>| {
        reconciler(&store).reserve(
            &gate,
            &cap,
            &wide(),
            ZONE,
            sid(),
            crate::storage::store_tests::target_now(&store, sid()),
            &roomy(host(candidate)),
            |_| None,
            |_, _, h| Some(h.get()) == failed,
        )
    };
    let stranded = reserve(x, None).unwrap();
    assert_eq!(stored_volume(&store, active).latest(host(x)), None);
    assert_eq!(
        reserve(y, None),
        Err(ReconcileError::Population(PopulationRefusal::Taken)),
        "a reserved host whose attach is not recorded yet keeps its slot"
    );
    reconciler(&store)
        .record_standby(
            &gate,
            sid(),
            active,
            host(x),
            ERA,
            &wide(),
            &crate::failover::sim::binding(host(x)),
        )
        .unwrap();
    assert_eq!(
        reserve(y, None),
        Err(ReconcileError::Population(PopulationRefusal::Taken))
    );
    let slot = reserve(y, Some(x)).unwrap();
    reconciler(&store).designate(&gate, &slot, active).unwrap();
    assert_eq!(shard_held(&store).standby, Some(host(y)));
    assert_eq!(
        reconciler(&store).designate(&gate, &stranded, active),
        Err(ReconcileError::Conflict)
    );
}

/// ONE-HOST-PER-SLOT through `designate`'s read order: a reconciler holding X's slot reads the shard record, and
/// another reconciler moves the slot to Y and designates Y before the first reads the census. The first reads the
/// census only after the shard record, finds the slot listed for Y and refuses `Conflict` with no write, so Y stays
/// the standby.
#[test]
fn designate_reads_the_census_after_the_shard() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (x, y) = (SPARE + 1, SPARE + 2);
    let store = standby_world(&[x, y], &[x, y]);
    let stale = slot_for(&store, x);
    let inner = store.clone();
    let hook = hooked(&store, Key::Shard(sid()), Point::AfterRead, move || {
        let newer = slot_for(&inner, y);
        reconciler(&inner)
            .designate(&StandbyGate::qualified(), &newer, active)
            .unwrap();
    });
    let mut racing = Reconciler::new(Client::open(AsReconciler(hook), MemLog::default()).unwrap());
    assert_eq!(
        racing.designate(&gate, &stale, active).map(drop),
        Err(ReconcileError::Conflict),
        "the census read after the shard read lists Y"
    );
    assert_eq!(shard_held(&store).standby, Some(host(y)));
    assert_eq!(census_held(&store).slot(sid()), entry_of(&store, y));
}

/// CENSUS-COVERS through `release`'s read order. The census lists an unattached host `first` at the shard's target.
/// Once the inner store returns `release`'s shard read, the hooked step, another reconciler, bumps `E` and moves the
/// slot to a second unattached host `x` at the new target. Both of `release`'s reads precede the bump: it read the
/// census first, so the entry it read and the shard record it read hold one target, and it writes nothing and returns
/// that the slot is listed. The store's census then lists `x` at the new target, which only the step's reservation
/// produces.
#[test]
fn release_reads_the_shard_after_the_census() {
    let gate = StandbyGate::qualified();
    let (x, first) = (SPARE + 1, SPARE + 2);
    let store = standby_world(&[], &[]);
    slot_for(&store, first);
    let inner = store.clone();
    let hook = hooked(&store, Key::Shard(sid()), Point::AfterRead, move || {
        bump(&inner);
        slot_for(&inner, x);
    });
    let mut releasing =
        Reconciler::new(Client::open(AsReconciler(hook), MemLog::default()).unwrap());
    assert_eq!(
        releasing.release(
            &gate,
            ZONE,
            sid(),
            slot_held(&store),
            |_, _, _| false,
            |_, _, _| false
        ),
        Ok(true)
    );
    assert_eq!(census_held(&store).slot(sid()), entry_of(&store, x));
}

/// The owner's bump makes the unattached host's listed target stale. `release` removes the census entry only when
/// both its host and target match the caller's `judged` entry.
#[test]
fn release_drops_only_the_entry_its_caller_judged() {
    let gate = StandbyGate::qualified();
    let (x, first) = (SPARE + 1, SPARE + 2);
    let store = standby_world(&[], &[]);
    slot_for(&store, first);
    let listed = slot_held(&store);
    bump(&store);
    let other_host = Entry {
        host: host(x),
        ..listed
    };
    let other_target = entry_of(&store, first).unwrap();
    for judged in [other_host, other_target] {
        assert_eq!(
            reconciler(&store).release(
                &gate,
                ZONE,
                sid(),
                judged,
                |_, _, _| false,
                |_, _, _| false
            ),
            Ok(true),
            "{judged:?}"
        );
        assert_eq!(census_held(&store).slot(sid()), Some(listed));
    }
    assert_eq!(
        reconciler(&store).release(&gate, ZONE, sid(), listed, |_, _, _| false, |_, _, _| false),
        Ok(false)
    );
    assert_eq!(census_held(&store).slot(sid()), None);
}

/// The attach rule `reserve` and `record_standby` share: a host with a live attach reads `Live`, an unattached host
/// reads `Open` while the volume admits an attach, and `Closed` at `MAX_ATTACHED` live attaches, at `MAX_EVENTS`
/// events with no gone entry, at a next number with no reservation key, or when the pairs and attaches awaiting
/// enrollment reach the owner's pair cap. At `MAX_EVENTS` events, a new host reads `Open` only while the record holds
/// a gone entry that binds an instance and whose removal makes no other host's attach, detach or force-detach that
/// host's latest event; a gone entry that binds none or hides another host's event leaves the new host `Closed`. A
/// host that holds an ended entry, or whose latest event is a format-2 detach or force-detach, reads `Closed`
/// (`OwnEntry`, ATTACH-AFTER-GONE), and a host whose latest entry is gone reads `Open`.
/// For the unattached host z, `Closed::of` names the first bound the record stands at in the order live cap, entry
/// cap, pair cap, so a record at two bounds reads the earlier one; `the_closed_cause_follows_the_attach_rule` checks
/// the host-dependent bounds and the key bounds between them.
#[test]
fn the_attach_rule_reads_live_open_and_closed() {
    use crate::failover::standbys::Closed;
    let active = record().active;
    let (x, y, z) = (SPARE + 1, SPARE + 2, SPARE + 3);
    let one = stored_volume(&standby_world(&[x], &[x]), active);
    assert_eq!(Attach::of(&one, host(x), &wide()), Attach::Live);
    assert_eq!(Attach::of(&one, host(z), &wide()), Attach::Open);
    assert_eq!(Attach::of(&one, host(z), &capped(2)), Attach::Closed);
    assert_eq!(Closed::of(&one, host(z), &wide()), None);
    assert_eq!(Closed::of(&one, host(z), &capped(2)), Some(Closed::PairCap));
    let full = stored_volume(&standby_world(&[x, y], &[x, y]), active);
    assert_eq!(Attach::of(&full, host(z), &wide()), Attach::Closed);
    assert_eq!(
        Attach::of(&full, host(x), &wide()),
        Attach::Live,
        "a live enrolled host that is not the newest attach stays a candidate"
    );
    assert_eq!(Closed::of(&full, host(z), &wide()), Some(Closed::LiveCap));
    assert_eq!(
        Closed::of(&full, host(z), &capped(2)),
        Some(Closed::LiveCap),
        "the live cap reads before the pair cap"
    );
    let mut churned = one.clone();
    while churned.events.len() < crate::failover::records::MAX_EVENTS {
        for kind in [EventKind::Detach, EventKind::Attach] {
            churned.push(kind, host(y), ERA);
        }
    }
    churned
        .events
        .truncate(crate::failover::records::MAX_EVENTS);
    assert_eq!(Attach::of(&churned, host(z), &wide()), Attach::Closed);
    assert_eq!(
        Closed::of(&churned, host(z), &wide()),
        Some(Closed::LiveCap),
        "the live cap reads before the entry cap"
    );
    // Each record ends with y detached, so two hosts stay live and the event count alone decides.
    let detached = |events: usize| {
        let mut record = one.clone();
        while record.events.len() < events {
            let kind = if (events - record.events.len()) % 2 == 1 {
                EventKind::Detach
            } else {
                EventKind::Attach
            };
            record.push(kind, host(y), ERA);
        }
        assert_eq!(
            (record.events.len(), record.live_hosts().count()),
            (events, 2)
        );
        assert_eq!(VolumeRecord::decode(&record.encode()), Ok(record.clone()));
        record
    };
    let cap = crate::failover::records::MAX_EVENTS;
    assert_eq!(
        Attach::of(&detached(cap - 1), host(z), &wide()),
        Attach::Open
    );
    assert_eq!(Attach::of(&detached(cap), host(z), &wide()), Attach::Closed);
    assert_eq!(
        Attach::of(&detached(cap - 1), host(y), &wide()),
        Attach::Closed,
        "a host whose latest event is a detach (ATTACH-AFTER-GONE)"
    );
    let mut forced = detached(cap - 3);
    forced.push(EventKind::Force, host(y), ERA);
    assert_eq!(
        Attach::of(&forced, host(y), &wide()),
        Attach::Closed,
        "a host whose latest event is a force-detach (ATTACH-AFTER-GONE)"
    );
    let ended_full = filled_with_ended(&one);
    assert_eq!(
        VolumeRecord::decode(&ended_full.encode()),
        Ok(ended_full.clone())
    );
    assert_eq!(
        Attach::of(&ended_full, host(z), &wide()),
        Attach::Closed,
        "a full record with no gone entry"
    );
    let mut one_gone = ended_full.clone();
    one_gone.events.last_mut().unwrap().kind = EventKind::Gone;
    assert_eq!(
        Attach::of(&one_gone, host(z), &wide()),
        Attach::Open,
        "a full record with a gone entry"
    );
    let mut unbound_gone = one_gone.clone();
    unbound_gone.events.last_mut().unwrap().instance = None;
    assert_eq!(
        Attach::of(&unbound_gone, host(z), &wide()),
        Attach::Closed,
        "a full record whose only gone entry binds no instance"
    );
    let mut hiding = ended_full.clone();
    let hidden = hiding.events.len() - 2;
    let (shadowed, hider) = (hiding.events[hidden].host, hiding.events.len() - 1);
    hiding.events[hidden].kind = EventKind::Attach;
    hiding.events[hidden].instance = None;
    hiding.events[hider].host = shadowed;
    hiding.events[hider].kind = EventKind::Gone;
    assert_eq!(VolumeRecord::decode(&hiding.encode()), Ok(hiding.clone()));
    assert_eq!(
        Attach::of(&hiding, host(z), &wide()),
        Attach::Closed,
        "a full record whose only gone entry hides another host's attach"
    );
    assert_eq!(
        Attach::of(&hiding, shadowed, &wide()),
        Attach::Open,
        "the hidden host's own attach keeps its older attach hidden"
    );
    for kind in [EventKind::Detach, EventKind::Force] {
        let mut closing = hiding.clone();
        closing.events[hidden].kind = kind;
        closing.forced |= kind == EventKind::Force;
        assert_eq!(VolumeRecord::decode(&closing.encode()), Ok(closing.clone()));
        assert_eq!(
            Attach::of(&closing, host(z), &wide()),
            Attach::Closed,
            "a full record whose only gone entry hides another host's {kind:?}"
        );
        assert_eq!(
            Attach::of(&closing, shadowed, &wide()),
            Attach::Open,
            "the host's own attach follows its gone entry over its {kind:?}"
        );
    }
    assert_eq!(
        Closed::of(&detached(cap), host(z), &wide()),
        Some(Closed::EntryCap)
    );
    assert_eq!(
        Closed::of(&detached(cap), host(z), &capped(2)),
        Some(Closed::EntryCap),
        "the entry cap reads before the pair cap"
    );
    assert_eq!(Closed::of(&detached(cap - 1), host(z), &wide()), None);
    let mut ended = one.clone();
    let at = ended.live(host(x)).unwrap();
    let live = ended.events.iter_mut().find(|event| event.seq == at);
    live.unwrap().kind = EventKind::Ended;
    assert_eq!(VolumeRecord::decode(&ended.encode()), Ok(ended.clone()));
    assert_eq!(
        Attach::of(&ended, host(x), &wide()),
        Attach::Closed,
        "an ended entry that is not gone (ATTACH-AFTER-GONE)"
    );
    let mut released = ended.clone();
    released.pairs.retain(|recorded| recorded.attach != at);
    assert_eq!(
        VolumeRecord::decode(&released.encode()),
        Ok(released.clone())
    );
    assert_eq!(
        Attach::of(&released, host(x), &wide()),
        Attach::Closed,
        "an ended entry whose pair dropped"
    );
    let mut gone = released.clone();
    gone.events
        .iter_mut()
        .find(|event| event.seq == at)
        .unwrap()
        .kind = EventKind::Gone;
    assert_eq!(VolumeRecord::decode(&gone.encode()), Ok(gone.clone()));
    assert_eq!(
        Attach::of(&gone, host(x), &wide()),
        Attach::Open,
        "a gone entry's host"
    );
    let mut detached_after = ended.clone();
    detached_after.push(EventKind::Detach, host(x), ERA);
    assert_eq!(
        VolumeRecord::decode(&detached_after.encode()),
        Ok(detached_after.clone())
    );
    assert_eq!(
        Attach::of(&detached_after, host(x), &wide()),
        Attach::Closed,
        "a detach event after the ended entry"
    );
    let mut last = one.clone();
    last.next = u32::MAX - 2;
    assert_eq!(Attach::of(&last, host(z), &wide()), Attach::Open);
    for next in [u32::MAX - 1, u32::MAX] {
        let mut exhausted = one.clone();
        exhausted.next = next;
        assert_eq!(
            VolumeRecord::decode(&exhausted.encode()),
            Ok(exhausted.clone())
        );
        assert_eq!(
            Attach::of(&exhausted, host(z), &wide()),
            Attach::Closed,
            "{next}: the new attach's number has no key"
        );
        assert_eq!(Attach::of(&exhausted, host(x), &wide()), Attach::Live);
    }
    let mut exhausted = one;
    exhausted.next = u32::MAX;
    assert_eq!(
        Closed::of(&exhausted, host(z), &wide()),
        Some(Closed::EntryCap)
    );
    assert_eq!(Closed::of(&last, host(z), &wide()), None);
}

/// `base` filled to `MAX_EVENTS` entries with ended entries of distinct hosts, each bound to its host's instance, so
/// the record holds no gone entry to shed and keeps `base`'s live attaches and pairs.
fn filled_with_ended(base: &VolumeRecord) -> VolumeRecord {
    let room = crate::failover::records::MAX_EVENTS
        .checked_sub(base.events.len())
        .expect("a base within MAX_EVENTS entries");
    let mut full = base.clone();
    for at in 0..room as u64 {
        let h = host(SPARE + 40 + at);
        full.push(EventKind::Attach, h, ERA)
            .expect("a base with an entry number left for each fill");
        let entry = full.events.last_mut().unwrap();
        entry.instance = Some(crate::failover::sim::instance_of_host(h));
        entry.kind = EventKind::Ended;
    }
    full
}

/// `Closed::of` names the first check of the attach rule that fails, and `Attach::of` reads `Closed` exactly where
/// it names one. Each case states its literal attach verdict and cause: one case or more for each of the five
/// bounds, including bounds that depend on the host (a retained `Ended` entry, a latest detach or force-detach) or
/// on the key the attach takes (a next entry number with no key, a next key or a live unenrolled entry's key that a
/// recorded pair holds), and a full record that sheds a gone entry, where no bound applies. The cases that fail two
/// checks pin the order: own-entry before live-cap, live-cap before entry-cap, entry-cap before the next key's
/// bound, and key-taken before pair-cap for a new attach; for a live unenrolled attach, pair-cap before its key's
/// bound, taken or absent.
#[test]
fn the_closed_cause_follows_the_attach_rule() {
    use crate::failover::bounds::Bounds;
    use crate::failover::records::attachment_key;
    use crate::failover::standbys::Closed;
    let active = record().active;
    let (x, y, z) = (SPARE + 1, SPARE + 2, SPARE + 3);
    let one = stored_volume(&standby_world(&[x], &[x]), active);
    let full = stored_volume(&standby_world(&[x, y], &[x, y]), active);
    let mut absent = one.clone();
    absent.next = u32::MAX - 1;
    let mut taken = one.clone();
    taken.pairs[0].pair.key = attachment_key(taken.next).unwrap();
    let mut unenrolled = one.clone();
    unenrolled.push(EventKind::Attach, host(y), ERA);
    let seq = unenrolled.live(host(y)).unwrap();
    unenrolled.pairs[0].pair.key = attachment_key(seq).unwrap();
    let mut keyless = one.clone();
    keyless.next = u32::MAX - 1;
    keyless.push(EventKind::Attach, host(y), ERA);
    let mut last_key = one.clone();
    last_key.next = u32::MAX - 2;
    last_key.push(EventKind::Attach, host(y), ERA);
    let mut awaiting = one.clone();
    awaiting.pairs.retain(|recorded| recorded.host != host(x));
    assert_eq!(
        (awaiting.pairs.len(), awaiting.live_hosts().count()),
        (1, 2)
    );
    let ended = ended(&one, x);
    let detached = |base: &VolumeRecord, kind| {
        let mut detached = base.clone();
        detached.push(EventKind::Attach, host(z), ERA);
        detached.push(kind, host(z), ERA);
        detached
    };
    let shed = {
        let mut shed = filled_with_ended(&one);
        shed.events.last_mut().unwrap().kind = EventKind::Gone;
        shed
    };
    let mut unshed = shed.clone();
    unshed.events.last_mut().unwrap().instance = None;
    let mut unshed_taken = unshed.clone();
    unshed_taken.pairs[0].pair.key = attachment_key(unshed_taken.next).unwrap();
    let (open, closed) = (Attach::Open, Attach::Closed);
    type Case = (
        &'static str,
        VolumeRecord,
        u64,
        Bounds,
        Attach,
        Option<Closed>,
    );
    let cases: Vec<Case> = vec![
        ("an open record", one.clone(), z, wide(), open, None),
        (
            "an enrolled live attach",
            one.clone(),
            x,
            capped(2),
            Attach::Live,
            None,
        ),
        (
            "three live attaches",
            full.clone(),
            z,
            wide(),
            closed,
            Some(Closed::LiveCap),
        ),
        (
            "a next number with no key",
            absent,
            z,
            wide(),
            closed,
            Some(Closed::EntryCap),
        ),
        (
            "a next key a recorded pair holds",
            taken.clone(),
            z,
            wide(),
            closed,
            Some(Closed::KeyTaken),
        ),
        (
            "a live unenrolled attach whose key another attach's pair holds",
            unenrolled.clone(),
            y,
            wide(),
            closed,
            Some(Closed::KeyTaken),
        ),
        (
            "a retained ended entry",
            ended,
            x,
            wide(),
            closed,
            Some(Closed::OwnEntry),
        ),
        (
            "a latest detach",
            detached(&one, EventKind::Detach),
            z,
            wide(),
            closed,
            Some(Closed::OwnEntry),
        ),
        (
            "a latest force-detach",
            detached(&one, EventKind::Force),
            z,
            wide(),
            closed,
            Some(Closed::OwnEntry),
        ),
        (
            "a full record with no gone entry to shed",
            unshed,
            z,
            wide(),
            closed,
            Some(Closed::EntryCap),
        ),
        (
            "a full record that sheds a gone entry",
            shed,
            z,
            wide(),
            open,
            None,
        ),
        (
            "a pair cap of two",
            one,
            z,
            capped(2),
            closed,
            Some(Closed::PairCap),
        ),
        (
            "a live unenrolled attach whose entry number has no key",
            keyless.clone(),
            y,
            wide(),
            closed,
            Some(Closed::EntryCap),
        ),
        (
            "a live unenrolled attach with a free key beside a keyless next number",
            last_key,
            y,
            wide(),
            Attach::Live,
            None,
        ),
        (
            "a recorded pair and an attach awaiting enrollment at a pair cap of two",
            awaiting.clone(),
            z,
            capped(2),
            closed,
            Some(Closed::PairCap),
        ),
        (
            "a recorded pair and an attach awaiting enrollment below a pair cap of three",
            awaiting,
            z,
            capped(3),
            open,
            None,
        ),
        (
            "own-entry before live-cap",
            detached(&full, EventKind::Detach),
            z,
            wide(),
            closed,
            Some(Closed::OwnEntry),
        ),
        (
            "live-cap before entry-cap",
            filled_with_ended(&full),
            z,
            wide(),
            closed,
            Some(Closed::LiveCap),
        ),
        (
            "entry-cap before the next key",
            unshed_taken,
            z,
            wide(),
            closed,
            Some(Closed::EntryCap),
        ),
        (
            "key-taken before pair-cap",
            taken,
            z,
            capped(2),
            closed,
            Some(Closed::KeyTaken),
        ),
        (
            "pair-cap before a live unenrolled entry's taken key",
            unenrolled,
            y,
            capped(2),
            closed,
            Some(Closed::PairCap),
        ),
        (
            "pair-cap before a live unenrolled entry's keyless number",
            keyless,
            y,
            capped(2),
            closed,
            Some(Closed::PairCap),
        ),
    ];
    for (case, volume, candidate, bounds, verdict, cause) in cases {
        assert_eq!(
            VolumeRecord::decode(&volume.encode()),
            Ok(volume.clone()),
            "{case}"
        );
        let candidate = host(candidate);
        assert_eq!(Closed::of(&volume, candidate, &bounds), cause, "{case}");
        assert_eq!(Attach::of(&volume, candidate, &bounds), verdict, "{case}");
    }
}

/// FEASIBLE-SLOT under the caller's pair cap: `Reconciler::reserve` reads the candidate's attach under the bounds
/// its caller passes. A candidate whose live attach holds a free key and no enrolled pair refuses `Closed`, with no
/// census or volume write, under bounds whose pair cap the recorded pairs reach, and takes the slot under bounds one
/// pair wider.
#[test]
fn reserve_refuses_a_live_unenrolled_attach_at_a_full_pair_set() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (x, y) = (SPARE + 1, SPARE + 2);
    let store = standby_world(&[x, y], &[x]);
    let held = stored_volume(&store, active);
    assert_eq!(held.pairs.len(), 2, "the owner's pair and x's");
    assert!(held.live(host(y)).is_some() && held.enrolled(host(y)).is_none());
    assert_eq!(
        Attach::of(&held, host(y), &capped(3)),
        Attach::Live,
        "y's entry holds a free key"
    );
    let reserve = |bounds: &crate::failover::bounds::Bounds| {
        reconciler(&store).reserve(
            &gate,
            &Population { cap: 1 },
            bounds,
            ZONE,
            sid(),
            crate::storage::store_tests::target_now(&store, sid()),
            &roomy(host(y)),
            |_| None,
            |_, _, _| false,
        )
    };
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        reserve(&capped(2)),
        Err(ReconcileError::Population(PopulationRefusal::Closed)),
        "two recorded pairs fill N_reg = 2"
    );
    assert!(store.0.borrow().current(&Key::Standbys(ZONE)).is_none());
    assert_eq!(commits(&store, Key::Volume(active)), before);
    let slot = reserve(&capped(3)).unwrap();
    assert_eq!(slot.host(), host(y), "N_reg = 3 leaves room for y's pair");
}

/// SLOT-RECLAMATION after a failed replacement attach: the owner's designated standby Y is lost, the slot moves to X,
/// X's attach is recorded, and its attach request fails for good. The volume then records three live attaches, so a
/// host Z that was never attached refuses `Closed` at its reservation and `Conflict` at its attach record, each with
/// no write.
#[test]
fn a_failed_replacement_attach_leaves_no_attach_for_a_new_host() {
    let gate = StandbyGate::qualified();
    let cap = Population { cap: 1 };
    let active = record().active;
    let (y, x, z) = (SPARE + 1, SPARE + 2, SPARE + 3);
    let store = standby_world(&[y], &[y]);
    reconciler(&store)
        .designate(&gate, &slot_for(&store, y), active)
        .unwrap();
    reconciler(&store)
        .reserve(
            &gate,
            &cap,
            &wide(),
            ZONE,
            sid(),
            crate::storage::store_tests::target_now(&store, sid()),
            &roomy(host(x)),
            |_| None,
            |_, _, h| h == host(y),
        )
        .unwrap();
    reconciler(&store)
        .record_standby(
            &gate,
            sid(),
            active,
            host(x),
            ERA,
            &wide(),
            &crate::failover::sim::binding(host(x)),
        )
        .unwrap();
    let before = (stored(&store), census_held(&store));
    let gone = |h: Host| h == host(x) || h == host(y);
    assert_eq!(
        reconciler(&store).reserve(
            &gate,
            &cap,
            &wide(),
            ZONE,
            sid(),
            crate::storage::store_tests::target_now(&store, sid()),
            &roomy(host(z)),
            |_| None,
            |_, _, host| gone(host)
        ),
        Err(ReconcileError::Population(PopulationRefusal::Closed))
    );
    assert_eq!(
        reconciler(&store).record_standby(
            &gate,
            sid(),
            active,
            host(z),
            ERA,
            &wide(),
            &crate::failover::sim::binding(host(z))
        ),
        Err(ReconcileError::Conflict)
    );
    assert_eq!((stored(&store), census_held(&store)), before);
}

/// Restored reconciler journal: a designation whose write has an unknown outcome, retried by a new reconciler
/// process with its own empty watermark log, finds the earlier write when it committed and makes it when it did
/// not, so the record names the host once either way.
#[test]
fn a_restarted_reconciler_converges_on_one_designation() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    for arm in UNKNOWN {
        let store = standby_world(&[SPARE + 1], &[SPARE + 1]);
        let slot = slot_for(&store, SPARE + 1);
        let retried = unknown_then_retry(&store, DESIGNATE_WRITE, arm, || {
            reconciler(&store).designate(&gate, &slot, active)
        })
        .unwrap();
        assert_eq!(retried.value().standby, Some(host(SPARE + 1)), "{arm:?}");
        assert_eq!(
            commits(&store, Key::Shard(sid())),
            2 + 1 + 1,
            "{arm:?}: creation, the bump, the attach record's write-back and one designation"
        );
    }
}

/// A designation replay preserves the shard commit count while coverage page 0 still serves the shard record's
/// generation, and returns `Err(ReconcileError::Conflict)` with the count unchanged once page 0 advances past that
/// generation.
#[test]
fn a_designation_replay_refuses_a_volume_that_no_longer_serves() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = standby_world(&[SPARE + 1], &[SPARE + 1]);
    let slot = slot_for(&store, SPARE + 1);
    let generation = record().generation.get();
    let (created, fenced) = (commits(&store, Key::Shard(sid())), page_fence(&store));
    assert_eq!(
        (stored(&store).1.attempts, fenced),
        (1, (generation << 32) | 2)
    );
    plant_fence(&store, (generation << 32) | 4);
    assert_eq!(
        reconciler(&store).designate(&gate, &slot, active).map(drop),
        Err(ReconcileError::Conflict),
        "a fence of the generation at an attempt above the record's"
    );
    assert_eq!(commits(&store, Key::Shard(sid())), created);
    plant_fence(&store, fenced);
    reconciler(&store).designate(&gate, &slot, active).unwrap();
    let designated = commits(&store, Key::Shard(sid()));
    reconciler(&store).designate(&gate, &slot, active).unwrap();
    assert_eq!(commits(&store, Key::Shard(sid())), designated);
    fence_page(&store, 0, ((record().generation.get() + 1) << 32) | 2);
    assert_eq!(
        reconciler(&store).designate(&gate, &slot, active).map(drop),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(commits(&store, Key::Shard(sid())), designated);
}

#[test]
fn a_designation_is_refused_over_a_page_0_that_reads_unfenced_and_behind_the_seal() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = standby_world(&[SPARE + 1], &[SPARE + 1]);
    let slot = slot_for(&store, SPARE + 1);
    let generation = record().generation.get();
    let (created, fenced) = (commits(&store, Key::Shard(sid())), page_fence(&store));
    for (fence, page) in [
        (0, "no fence"),
        (
            ((generation - 1) << 32) | 2,
            "an earlier generation's session",
        ),
        (generation << 32, "the seal the generation began under"),
        ((generation + 1) << 32, "the next generation's seal"),
    ] {
        plant_fence(&store, fence);
        let refused = reconciler(&store).designate(&gate, &slot, active).map(drop);
        assert_eq!(refused, Err(ReconcileError::Conflict), "{page}");
        assert_eq!(commits(&store, Key::Shard(sid())), created, "{page}");
    }
    plant_fence(&store, fenced);
    let named = reconciler(&store).designate(&gate, &slot, active).unwrap();
    assert_eq!(named.value().standby, Some(host(SPARE + 1)));
}

/// Shard `sid() + n` of the AZ, owned and activated at `E = 1` on a volume attached to its owner alone, whose record
/// the cap tests reserve for.
fn extra_shard(store: &Shared, n: u32) -> crate::net::ownership::Shard {
    let other = crate::net::ownership::Shard::new(sid().get() + n).unwrap();
    let active = vol(&format!("vol-0d{n}"));
    attach_unnamed(store, active, OWNER);
    let created = ShardRecord {
        shard: other,
        active,
        ..empty()
    };
    let mut owner = client(store);
    let read = owner.create_shard(created).unwrap();
    owner.bump(&read).unwrap();
    other
}

/// `reserve`: census read, shard read, volume read, then the census write.
const RESERVE_WRITE: usize = 3;

/// No enrollment slot, with two reconcilers. When no census exists, both read one free place and the second's
/// reservation runs between the first's census read and its create: the first's create fails its condition, and
/// its retry on a fresh read refuses `Full`. Over an existing census with one free place, the same race fails the
/// first's exact-version write, and its retry refuses `Full`. A candidate without headroom refuses before any census
/// write. An entry whose host holds a live attach of the active volume stays across the owner's bump. Once that
/// attach ends, a reservation that moves the entry between `release`'s census read and its write fails that write's
/// condition and keeps the entry; after the first shard's tenure moves with no standby named, `release` drops the
/// entry and the second reconciler's retry takes the place.
#[test]
fn concurrent_reservations_share_one_census_under_the_cap() {
    let gate = StandbyGate::qualified();
    let live = |_: Host| false;
    let store = standby_world(&[SPARE + 1], &[SPARE + 1]);
    let (other, third) = (extra_shard(&store, 1), extra_shard(&store, 2));
    let starved = crate::failover::standbys::tests::report_of(
        host(SPARE + 1),
        crate::failover::report::Gauge::Unavailable,
        crate::failover::report::Gauge::Unavailable,
    );
    let one = Population { cap: 1 };
    let absent = entry_of(&store, SPARE + 1).unwrap();
    assert_eq!(
        reconciler(&store).release(&gate, ZONE, sid(), absent, |_, _, _| false, |_, _, _| false),
        Ok(false),
        "an AZ with no census lists no shard"
    );
    assert_eq!(
        reconciler(&store).reserve(
            &gate,
            &one,
            &wide(),
            ZONE,
            sid(),
            crate::storage::store_tests::target_now(&store, sid()),
            &starved,
            |_| None,
            |_, _, host| live(host)
        ),
        Err(ReconcileError::Population(PopulationRefusal::Headroom))
    );
    assert_eq!(commits(&store, Key::Standbys(ZONE)), 0);

    let racing = store.clone();
    let hook = hooked(&store, Key::Standbys(ZONE), Point::BeforeWrite, move || {
        slot_for(&racing, SPARE + 1);
    });
    let mut loser = Reconciler::new(Client::open(AsReconciler(hook), MemLog::default()).unwrap());
    let condition = Err(ReconcileError::Store(StoreError::Refused(
        Refusal::Condition,
    )));
    let candidate = roomy(host(SPARE + 2));
    assert_eq!(
        loser.reserve(
            &gate,
            &one,
            &wide(),
            ZONE,
            other,
            crate::storage::store_tests::target_now(&store, other),
            &candidate,
            |_| None,
            |_, _, host| live(host)
        ),
        condition
    );
    let full = Err(ReconcileError::Population(PopulationRefusal::Full));
    assert_eq!(
        loser.reserve(
            &gate,
            &one,
            &wide(),
            ZONE,
            other,
            crate::storage::store_tests::target_now(&store, other),
            &candidate,
            |_| None,
            |_, _, host| live(host)
        ),
        full
    );
    let listed = census_held(&store);
    assert_eq!((listed.len(), listed.slot(other)), (1, None));
    assert!(listed.slot(sid()).is_some());

    let two = Population { cap: 2 };
    let racing = store.clone();
    let hook = hooked(&store, Key::Standbys(ZONE), Point::BeforeWrite, move || {
        reconciler(&racing)
            .reserve(
                &StandbyGate::qualified(),
                &Population { cap: 2 },
                &wide(),
                ZONE,
                third,
                crate::storage::store_tests::target_now(&racing, third),
                &roomy(host(SPARE + 3)),
                |_| None,
                |_, _, _| false,
            )
            .unwrap();
    });
    let mut loser = Reconciler::new(Client::open(AsReconciler(hook), MemLog::default()).unwrap());
    assert_eq!(
        loser.reserve(
            &gate,
            &two,
            &wide(),
            ZONE,
            other,
            crate::storage::store_tests::target_now(&store, other),
            &candidate,
            |_| None,
            |_, _, host| live(host)
        ),
        condition
    );
    assert_eq!(
        loser.reserve(
            &gate,
            &two,
            &wide(),
            ZONE,
            other,
            crate::storage::store_tests::target_now(&store, other),
            &candidate,
            |_| None,
            |_, _, host| live(host)
        ),
        full
    );
    assert_eq!(census_held(&store).len(), 2);

    assert_eq!(
        reconciler(&store).release(
            &gate,
            ZONE,
            sid(),
            slot_held(&store),
            |_, _, _| false,
            |_, _, _| false
        ),
        Ok(true)
    );
    bump(&store);
    assert_eq!(
        reconciler(&store).release(
            &gate,
            ZONE,
            sid(),
            slot_held(&store),
            |_, _, _| false,
            |_, _, _| false
        ),
        Ok(true),
        "a host with a live attach of the active volume keeps its entry across the bump"
    );
    edit_volume(&store, record().active, |held| {
        let mut next = ended(held, SPARE + 1);
        next.pairs
            .retain(|recorded| recorded.host != host(SPARE + 1));
        next.fence = next.fence.max((record().generation.get() << 32) | 4);
        next
    });
    edit_volume(&store, record().active, |held| {
        let mut next = held.clone();
        let entry = next
            .events
            .iter_mut()
            .rfind(|event| event.host == host(SPARE + 1));
        entry.unwrap().kind = EventKind::Gone;
        next
    });
    let racing = store.clone();
    let hook = hooked(&store, Key::Standbys(ZONE), Point::BeforeWrite, move || {
        slot_for(&racing, SPARE + 1);
    });
    let mut releasing =
        Reconciler::new(Client::open(AsReconciler(hook), MemLog::default()).unwrap());
    assert_eq!(
        releasing.release(
            &gate,
            ZONE,
            sid(),
            slot_held(&store),
            |_, _, _| false,
            |_, _, _| false
        ),
        Err(ReconcileError::Store(StoreError::Refused(
            Refusal::Condition
        )))
    );
    assert_eq!(census_held(&store).slot(sid()), entry_of(&store, SPARE + 1));
    assert_eq!(
        reconciler(&store).release(
            &gate,
            ZONE,
            sid(),
            slot_held(&store),
            |_, _, _| false,
            |_, _, _| false
        ),
        Ok(true)
    );
    bump(&store);
    assert_eq!(
        reconciler(&store).release(
            &gate,
            ZONE,
            sid(),
            slot_held(&store),
            |_, _, _| false,
            |_, _, _| false
        ),
        Ok(false)
    );
    let slot = loser
        .reserve(
            &gate,
            &two,
            &wide(),
            ZONE,
            other,
            crate::storage::store_tests::target_now(&store, other),
            &candidate,
            |_| None,
            |_, _, host| live(host),
        )
        .unwrap();
    assert_eq!((slot.shard(), slot.host()), (other, host(SPARE + 2)));
    let listed = census_held(&store);
    assert_eq!((listed.len(), listed.slot(sid())), (2, None));
}

/// Restored reconciler journal for the reservation: a reservation whose census create or write has an unknown
/// outcome, retried by a new reconciler process, finds the entry when the write committed and writes it when it did
/// not, so the census lists the shard once for its host at its target. A named standby keeps its entry across
/// `release` after the owner's bump, and a later reservation moves the entry to the record's new target in place.
#[test]
fn a_restarted_reconciler_converges_on_one_reservation() {
    let gate = StandbyGate::qualified();
    let cap = Population { cap: 1 };
    let active = record().active;
    for arm in UNKNOWN {
        let store = standby_world(&[SPARE + 1], &[SPARE + 1]);
        let reserve = || {
            reconciler(&store).reserve(
                &gate,
                &cap,
                &wide(),
                ZONE,
                sid(),
                crate::storage::store_tests::target_now(&store, sid()),
                &roomy(host(SPARE + 1)),
                |_| None,
                |_, _, _| false,
            )
        };
        let slot = unknown_then_retry(&store, RESERVE_WRITE, arm, reserve).unwrap();
        let listed = entry_of(&store, SPARE + 1);
        assert_eq!(
            (Some(slot.target()), census_held(&store).slot(sid())),
            (listed.map(|e| e.target), listed),
            "{arm:?}"
        );
        assert_eq!(commits(&store, Key::Standbys(ZONE)), 1, "{arm:?}");
        reconciler(&store).designate(&gate, &slot, active).unwrap();
        bump(&store);
        assert_eq!(
            reconciler(&store).release(
                &gate,
                ZONE,
                sid(),
                slot_held(&store),
                |_, _, _| false,
                |_, _, _| false
            ),
            Ok(true),
            "{arm:?}"
        );
        let moved = unknown_then_retry(&store, RESERVE_WRITE, arm, reserve).unwrap();
        let bumped = Target::of(&shard_held(&store));
        assert_eq!(
            (moved.target(), census_held(&store).len()),
            (bumped, 1),
            "{arm:?}"
        );
        assert_eq!(commits(&store, Key::Standbys(ZONE)), 2, "{arm:?}");
    }
}

pub(crate) use crate::failover::zone_loop::tests::world::Provisioner;

/// The active volume's loss evidence.
fn lost_active() -> (VolumeId, Health) {
    (record().active, Health::Lost)
}

/// The receipt of the shard's replacement after a new reconciler process judges `others` impaired volumes beside
/// the lost active one, for a replacement of `layout`.
fn receipt_of(store: &Shared, others: usize, layout: Layout) -> Read<Receipt> {
    reconciler(store)
        .replacement(
            &StandbyGate::qualified(),
            sid(),
            lost_active(),
            others,
            layout,
        )
        .unwrap()
        .unwrap()
}

/// [`receipt_of`] for the default layout.
fn receipt_after(store: &Shared, others: usize) -> Read<Receipt> {
    receipt_of(store, others, layout())
}

/// A create by a new reconciler process with `others` impaired volumes beside the lost one.
fn create_beside(
    store: &Shared,
    others: usize,
    provider: &mut impl Provider,
) -> Result<Read<VolumeRecord>, ReconcileError> {
    reconciler(store).create_replacement(&StandbyGate::qualified(), sid(), others, provider)
}

fn create(
    store: &Shared,
    provider: &mut impl Provider,
) -> Result<Read<VolumeRecord>, ReconcileError> {
    create_beside(store, 0, provider)
}

/// The retirement witness of `volume`, a replacement no shard role names and whose record names the shard.
fn retired(store: &Shared, volume: VolumeId) -> Retired {
    reconciler(store).retire(sid(), volume).unwrap()
}

/// A provisioned record of the volume the provider names first, `vol-0c0`, attached to another host before the
/// create, so the create's provisioning finds another value under the returned name.
fn conflicted_world() -> Shared {
    let conflicted = world();
    bump(&conflicted);
    let replacement = vol("vol-0c0");
    reconciler(&conflicted)
        .provision(
            sid(),
            replacement,
            layout(),
            crate::failover::records::Reach::Shared,
        )
        .unwrap();
    edit_volume(&conflicted, replacement, |held| {
        let mut next = VolumeRecord {
            state: VolumeState::Fresh,
            ..held.clone()
        };
        next.push(EventKind::Attach, host(SPARE + 5), ERA);
        next
    });
    conflicted
}

/// `replacement`: shard read, receipt read, then the receipt write.
const RECEIPT_WRITE: usize = 2;
/// `create_replacement` over an open receipt: receipt read, shard read, then the issue write.
const ISSUE_WRITE: usize = 2;
/// `create_replacement` over an open receipt: receipt read, shard read, issue write, provider call, the volume
/// record's create, then the receipt's volume write.
const CREATED_WRITE: usize = 4;

/// Actual volume loss with a lost create response and restarts. An isolated loss of the active volume writes the
/// replacement's receipt at attempt 1 before the create, and the step marks the attempt issued before it calls the
/// provider. The create's response is lost; a new reconciler process reads the issued receipt and repeats the
/// token, and the provider returns the volume it created, so one volume exists, recorded in the receipt and as a
/// provisioned volume record, and every provider call received the receipt's layout. After `record_attach`, a
/// restarted reconciler's step calls no provider and returns the attached volume record. The attach record, spare
/// naming and flip converge after unknown store outcomes, and the shard flips once to the replacement at `g + 1` and
/// `E = 0` with no standby; a reconciler holding the displaced volume's loss report then retains the shard, and the
/// now active replacement refuses retirement, so no abandon can move the receipt. An impaired volume writes no
/// receipt.
#[test]
fn a_volume_loss_provisions_one_replacement_across_reconciler_restarts() {
    let gate = StandbyGate::qualified();
    let store = world();
    bump(&store);
    let lost = shard_held(&store);
    let wide = Layout {
        units: layout().units + 1,
        ..layout()
    };
    let impaired = (lost.active, Health::Impaired);
    assert_eq!(
        reconciler(&store).replacement(&gate, sid(), impaired, 0, wide),
        Ok(None)
    );
    let Decision::Provision(request) = decide(&lost, lost_active(), 0) else {
        panic!("an isolated loss provisions");
    };
    let mut provider = Provisioner {
        lose: 1,
        ..Provisioner::default()
    };
    let receipt = receipt_of(&store, 0, wide);
    assert_eq!(
        (receipt.value().attempt, receipt.value().phase),
        (1, Phase::Open)
    );
    assert_eq!(
        create(&store, &mut provider),
        Err(ReconcileError::Create(CreateError::Unknown))
    );
    let issued = receipt_of(&store, 0, wide);
    assert_eq!(issued.value().phase, Phase::Issued);
    let recorded = create(&store, &mut provider).unwrap();
    let replacement = recorded.value().volume;
    assert_eq!(provider.created, [(receipt.value().token(), replacement)]);
    assert_eq!(
        provider.layouts,
        [
            (receipt.value().token(), wide),
            (receipt.value().token(), wide)
        ]
    );
    assert_eq!(recorded.value().layout, wide);
    assert_eq!(
        receipt_of(&store, 0, wide).value().phase,
        Phase::Created(replacement)
    );

    let attached = unknown_then_retry(&store, ATTACH_WRITE, Arm::Timeout { commit: true }, || {
        reconciler(&store).record_attach(replacement, host(SPARE), ERA)
    })
    .unwrap();
    let calls = provider.calls;
    let after_attach = create(&store, &mut provider).unwrap();
    assert_eq!(after_attach.value().events.len(), 1, "the attached record");
    assert_eq!(provider.calls, calls, "a recorded volume calls no provider");
    let target = Target::of(&lost);
    unknown_then_retry(&store, NAMING_WRITE, Arm::Timeout { commit: false }, || {
        reconciler(&store).add_spare(sid(), target, &attached)
    })
    .unwrap();
    let flipped = unknown_then_retry(&store, FLIP_WRITE, Arm::Timeout { commit: true }, || {
        reconciler(&store).flip(&gate, sid(), target)
    })
    .unwrap();
    assert_eq!(flipped, Flip::Past);
    let after = shard_held(&store);
    assert_eq!(
        (
            after.generation,
            after.active,
            after.owner,
            after.attempts,
            after.standby
        ),
        (request.generation, replacement, host(SPARE), 0, None)
    );
    assert_eq!(decide(&after, lost_active(), 0), Decision::Retain);
    let created = stored_receipt(&store);
    assert_eq!(
        reconciler(&store).retire(sid(), replacement),
        Err(ReconcileError::Named)
    );
    assert_eq!(
        stored_receipt(&store),
        created,
        "an active volume's failure is a loss to decide"
    );
}

/// The shard's receipt as stored.
fn stored_receipt(store: &Shared) -> Receipt {
    client(store)
        .read::<Receipt>(Key::Replacement(sid()))
        .unwrap()
        .value()
        .clone()
}

/// Restored reconciler journal for the receipt writes: the receipt create, the issue write and the volume write each
/// end with an unknown outcome in one process and converge in the next, whichever way the write went, with one
/// receipt at attempt 1 and one provider volume.
#[test]
fn the_receipt_writes_converge_after_unknown_outcomes() {
    for arm in UNKNOWN {
        let store = world();
        bump(&store);
        unknown_then_retry(&store, RECEIPT_WRITE, arm, || {
            reconciler(&store).replacement(
                &StandbyGate::qualified(),
                sid(),
                lost_active(),
                0,
                layout(),
            )
        })
        .unwrap();
        let mut provider = Provisioner::default();
        park(&store, ISSUE_WRITE, arm);
        assert_eq!(
            create(&store, &mut provider),
            Err(ReconcileError::Store(StoreError::Unknown)),
            "{arm:?}"
        );
        assert_eq!(
            provider.calls, 0,
            "{arm:?}: no create before the issue write"
        );
        park(&store, CREATED_WRITE - usize::from(committed(arm)), arm);
        assert_eq!(
            create(&store, &mut provider),
            Err(ReconcileError::Store(StoreError::Unknown)),
            "{arm:?}"
        );
        let made = create(&store, &mut provider).unwrap();
        let receipt = receipt_after(&store, 0);
        assert_eq!(
            (receipt.value().attempt, receipt.value().phase),
            (1, Phase::Created(made.value().volume)),
            "{arm:?}"
        );
        assert_eq!(provider.created.len(), 1, "{arm:?}");
    }
}

/// A failed create: the provider refuses attempt 1's token for good, so the step raises the receipt to attempt 2,
/// whose new token creates the one volume. A volume that failed after its create is retired and abandoned on the
/// caller's evidence, which opens attempt 3, and a retry of that abandon returns the receipt as it is; attempt 3's
/// create makes another volume. Abandoning a retired volume the receipt does not record, or under another attempt,
/// refuses `Stale`, and abandoning beside another impaired volume opens attempt 4 held, as does a refused create
/// beside one. A volume record of another value under the created volume's name refuses `Conflict` on every repeat,
/// with the receipt still issued.
#[test]
fn a_failed_create_raises_the_attempt_and_the_next_token_creates_the_volume() {
    let gate = StandbyGate::qualified();
    let store = world();
    bump(&store);
    let first = receipt_after(&store, 0);
    let mut provider = Provisioner {
        failed: vec![first.value().token()],
        ..Provisioner::default()
    };
    assert_eq!(
        create(&store, &mut provider),
        Err(ReconcileError::Create(CreateError::Failed))
    );
    let second = receipt_after(&store, 0);
    assert_eq!(
        (second.value().attempt, second.value().phase),
        (2, Phase::Open)
    );
    let made = create(&store, &mut provider).unwrap();
    assert_eq!(
        provider.created,
        [(second.value().token(), made.value().volume)]
    );

    let stray = vol("vol-0e");
    reconciler(&store)
        .provision(
            sid(),
            stray,
            layout(),
            crate::failover::records::Reach::Shared,
        )
        .unwrap();
    let before = stored_receipt(&store);
    let earlier = Receipt {
        attempt: 1,
        ..before.clone()
    };
    for (observed, volume) in [
        (&before, retired(&store, stray)),
        (&earlier, retired(&store, made.value().volume)),
    ] {
        assert_eq!(
            reconciler(&store).abandon(&gate, sid(), observed, &volume, 0, false),
            Err(ReconcileError::Stale),
            "{observed:?}"
        );
    }
    assert_eq!(stored_receipt(&store), before);
    let witness = retired(&store, made.value().volume);
    let third = reconciler(&store)
        .abandon(&gate, sid(), &before, &witness, 0, false)
        .unwrap();
    assert_eq!(
        (third.value().attempt, third.value().phase),
        (3, Phase::Open)
    );
    assert_eq!(
        reconciler(&store).abandon(&gate, sid(), &before, &witness, 0, false),
        Ok(third),
        "a retry after the abandon committed"
    );
    let remade = create(&store, &mut provider).unwrap();
    assert_eq!(provider.created.len(), 2);
    assert_ne!(remade.value().volume, made.value().volume);
    let observed = stored_receipt(&store);
    let fourth = reconciler(&store)
        .abandon(
            &gate,
            sid(),
            &observed,
            &retired(&store, remade.value().volume),
            1,
            false,
        )
        .unwrap();
    assert_eq!(
        (
            fourth.value().attempt,
            fourth.value().phase,
            fourth.value().held
        ),
        (4, Phase::Open, true)
    );
    let calls = provider.calls;
    assert_eq!(create(&store, &mut provider), Err(ReconcileError::Held));
    assert_eq!(provider.calls, calls);

    let beside = world();
    bump(&beside);
    receipt_after(&beside, 0);
    let mut unused = Provisioner::default();
    assert_eq!(
        create_beside(&beside, 1, &mut unused),
        Err(ReconcileError::Held)
    );
    let latched = stored_receipt(&beside);
    assert_eq!(
        (latched.attempt, latched.phase, latched.held, unused.calls),
        (1, Phase::Open, true, 0),
        "a create passed another impaired volume latches the hold before any provider call"
    );

    let conflicted = conflicted_world();
    receipt_after(&conflicted, 0);
    let before = stored(&conflicted);
    let mut provider = Provisioner::default();
    for repeat in 0..2 {
        assert_eq!(
            create(&conflicted, &mut provider),
            Err(ReconcileError::Conflict),
            "{repeat}"
        );
        assert_eq!(stored_receipt(&conflicted).phase, Phase::Issued, "{repeat}");
    }
    assert_eq!(stored(&conflicted), before);
}

/// A loss at the last generation a replacement can activate: a shard at `2^32 - 2` whose active volume is lost
/// refuses `Exhausted` with no receipt write, alone or beside an impaired volume, and an impaired volume there is
/// retained with no write.
#[test]
fn a_loss_at_the_last_generation_refuses_exhausted() {
    let gate = StandbyGate::qualified();
    let store = Shared::new();
    let last = ShardRecord {
        generation: ShardGeneration::new(u64::from(u32::MAX - 1)).unwrap(),
        ..empty()
    };
    provisioner(&store).create_shard_witnessed(last).unwrap();
    attach(&mut reconciler(&store), record().active, OWNER);
    bump(&store);
    for others in [0, 1] {
        assert_eq!(
            reconciler(&store).replacement(&gate, sid(), lost_active(), others, layout()),
            Err(ReconcileError::Exhausted),
            "{others}"
        );
    }
    assert_eq!(
        reconciler(&store).replacement(
            &gate,
            sid(),
            (record().active, Health::Impaired),
            0,
            layout()
        ),
        Ok(None)
    );
    assert_eq!(commits(&store, Key::Replacement(sid())), 0);
}

/// Abandon after the shard moved: another spare wins the flip past the lost volume's generation, so the created
/// volume V is retired as unnamed and its abandon refuses `Stale` with the receipt unchanged. Abandon of a created
/// volume the shard names spare follows its removal by `retire_spare`: the receipt opens the next attempt, whose
/// create makes V2, which the shard names spare and flips to, while a stale `add_spare` of V refuses.
#[test]
fn abandon_follows_the_shard_record() {
    let gate = StandbyGate::qualified();
    let store = world();
    bump(&store);
    receipt_after(&store, 0);
    let made = create(&store, &mut Provisioner::default())
        .unwrap()
        .value()
        .volume;
    let observed = stored_receipt(&store);
    let target = Target::of(&shard_held(&store));
    let other = attach(&mut reconciler(&store), vol("vol-0f"), SPARE + 1);
    reconciler(&store).add_spare(sid(), target, &other).unwrap();
    reconciler(&store).flip(&gate, sid(), target).unwrap();
    let witness = retired(&store, made);
    assert_eq!(
        reconciler(&store).abandon(&gate, sid(), &observed, &witness, 0, false),
        Err(ReconcileError::Stale)
    );
    assert_eq!(stored_receipt(&store), observed);

    let store = world();
    bump(&store);
    receipt_after(&store, 0);
    let mut provider = Provisioner::default();
    let made = create(&store, &mut provider).unwrap().value().volume;
    let observed = stored_receipt(&store);
    let target = Target::of(&shard_held(&store));
    let first = reconciler(&store)
        .record_attach(made, host(SPARE), ERA)
        .unwrap();
    reconciler(&store).add_spare(sid(), target, &first).unwrap();
    let witness = reconciler(&store)
        .retire_spare(sid(), &drop_request(sid(), made, target))
        .unwrap();
    assert_eq!(shard_held(&store).spare, None);
    let next = reconciler(&store)
        .abandon(&gate, sid(), &observed, &witness, 0, false)
        .unwrap();
    assert_eq!((next.value().attempt, next.value().phase), (2, Phase::Open));
    let remade = create(&store, &mut provider).unwrap().value().volume;
    assert_ne!(remade, made);
    let second = reconciler(&store)
        .record_attach(remade, host(SPARE + 1), ERA)
        .unwrap();
    assert_eq!(
        reconciler(&store).add_spare(sid(), target, &first),
        Err(ReconcileError::Conflict),
        "the retired volume is no spare again"
    );
    reconciler(&store)
        .add_spare(sid(), target, &second)
        .unwrap();
    assert!(matches!(
        reconciler(&store).flip(&gate, sid(), target),
        Ok(Flip::Flipped(_))
    ));
    assert_eq!(shard_held(&store).active, remade);
}

/// An issued attempt keeps its receipt after another spare's flip passes its generation, since its create may have
/// made a volume: after a lost response, or after a hold that latched during the create and was released. A later
/// generation's receipt waits until the earlier attempt's volume is recorded and retired, and a repeat of the create
/// over the recorded volume returns `Stale` again and leaves the provider's call count unchanged.
#[test]
fn an_attempt_issued_before_another_spare_flipped_is_recorded_before_a_later_receipt() {
    let gate = StandbyGate::qualified();
    for latched in [false, true] {
        let store = world();
        bump(&store);
        receipt_after(&store, 0);
        let mut provider = if latched {
            let mut latching = Latching {
                store: store.clone(),
                inner: Provisioner::default(),
            };
            assert_eq!(
                create(&store, &mut latching),
                Err(ReconcileError::Store(StoreError::Refused(
                    Refusal::Condition
                )))
            );
            reconciler(&store)
                .release_hold(
                    &OperatorRelease::diagnosed(),
                    stored_receipt(&store).request,
                )
                .unwrap();
            latching.inner
        } else {
            let mut lossy = Provisioner {
                lose: 1,
                ..Provisioner::default()
            };
            assert_eq!(
                create(&store, &mut lossy),
                Err(ReconcileError::Create(CreateError::Unknown))
            );
            lossy
        };
        let target = Target::of(&shard_held(&store));
        let other = attach(&mut reconciler(&store), vol("vol-0f"), SPARE + 1);
        reconciler(&store).add_spare(sid(), target, &other).unwrap();
        reconciler(&store).flip(&gate, sid(), target).unwrap();
        let unresolved = stored_receipt(&store);
        let spare_lost = (vol("vol-0f"), Health::Lost);
        let later = || reconciler(&store).replacement(&gate, sid(), spare_lost, 0, layout());
        assert_eq!(later(), Err(ReconcileError::Conflict), "{latched}");
        assert_eq!(stored_receipt(&store), unresolved, "{latched}");

        assert_eq!(
            create(&store, &mut provider),
            Err(ReconcileError::Stale),
            "{latched}"
        );
        let [(token, made)] = provider.created.clone().try_into().unwrap();
        assert_eq!(token, unresolved.token(), "{latched}");
        assert_eq!(
            stored_receipt(&store).phase,
            Phase::Created(made),
            "{latched}"
        );
        assert_eq!(
            stored_volume(&store, made).state,
            VolumeState::Provisioning,
            "{latched}"
        );
        assert_eq!(later(), Err(ReconcileError::Conflict), "{latched}");
        let calls = provider.calls;
        assert_eq!(
            create(&store, &mut provider),
            Err(ReconcileError::Stale),
            "a repeat over the recorded volume, {latched}"
        );
        assert_eq!(provider.calls, calls, "{latched}");
        retired(&store, made);
        let started = later().unwrap().unwrap();
        let next = ShardGeneration::new(shard_held(&store).generation.get() + 1).unwrap();
        assert_eq!(
            (
                started.value().request.generation,
                started.value().attempt,
                started.value().phase
            ),
            (next, 1, Phase::Open),
            "{latched}"
        );
        assert_eq!(provider.created.len(), 1, "{latched}");
    }
}

/// The attempt counter's last value: a refused create of an issued receipt at attempt `u32::MAX` and the abandon of
/// a created one refuse `Conflict` with the receipt unchanged.
#[test]
fn the_last_attempt_refuses_another() {
    let gate = StandbyGate::qualified();
    for phase in [Phase::Issued, Phase::Created(vol("vol-0c0"))] {
        let store = world();
        bump(&store);
        let last = Receipt {
            attempt: u32::MAX,
            phase,
            ..receipt_after(&store, 0).value().clone()
        };
        let read = client(&store)
            .read::<Receipt>(Key::Replacement(sid()))
            .unwrap();
        client(&store).replace(&read, last.clone()).unwrap();
        let result = match phase {
            Phase::Issued => create(
                &store,
                &mut Provisioner {
                    failed: vec![last.token()],
                    ..Provisioner::default()
                },
            )
            .map(drop),
            _ => {
                reconciler(&store)
                    .provision(
                        sid(),
                        vol("vol-0c0"),
                        layout(),
                        crate::failover::records::Reach::Shared,
                    )
                    .unwrap();
                let witness = retired(&store, vol("vol-0c0"));
                reconciler(&store)
                    .abandon(&gate, sid(), &last, &witness, 0, false)
                    .map(drop)
            }
        };
        assert_eq!(result, Err(ReconcileError::Conflict), "{phase:?}");
        assert_eq!(stored_receipt(&store), last, "{phase:?}");
    }
}

/// The create returns each of these errors at its read and leaves the stored receipt and the provider's call count
/// unchanged: `Layout` for an open receipt whose layout is below the floor, and `Stale` for an open receipt, or one
/// that records its volume, whose generation the shard record already holds.
#[test]
fn a_create_refuses_a_receipt_below_the_floor_or_past_its_generation() {
    for (name, edit, refusal) in [
        (
            "below the floor",
            (|receipt: &Receipt| Receipt {
                layout: Layout {
                    units: 1,
                    ..receipt.layout
                },
                ..receipt.clone()
            }) as fn(&Receipt) -> Receipt,
            ReconcileError::Layout(
                Layout {
                    units: 1,
                    ..layout()
                }
                .check_floor()
                .unwrap_err(),
            ),
        ),
        (
            "past its generation",
            |receipt: &Receipt| Receipt {
                request: Request {
                    generation: record().generation,
                    ..receipt.request
                },
                ..receipt.clone()
            },
            ReconcileError::Stale,
        ),
        (
            "created and past its generation",
            |receipt: &Receipt| Receipt {
                request: Request {
                    generation: record().generation,
                    ..receipt.request
                },
                phase: Phase::Created(record().active),
                ..receipt.clone()
            },
            ReconcileError::Stale,
        ),
    ] {
        let store = world();
        bump(&store);
        let stale = edit(&crate::failover::loss::tests::receipt());
        client(&store)
            .create(Key::Replacement(sid()), stale.clone())
            .unwrap();
        let mut provider = Provisioner::default();
        assert_eq!(create(&store, &mut provider), Err(refusal), "{name}");
        assert_eq!(provider.calls, 0, "{name}");
        assert_eq!(stored_receipt(&store), stale, "{name}");
        assert_eq!(commits(&store, Key::Replacement(sid())), 1, "{name}");
    }
}

/// LAYOUT-CREATED at a replacement: a receipt starts, and an open receipt is issued, only for a layout
/// `Layout::check_created` admits. Each refusal comes ahead of the receipt write and of the provider call.
#[test]
fn a_replacement_starts_and_issues_only_a_layout_the_created_rule_admits() {
    use crate::failover::records::{LayoutRefusal, prefix_floor};
    use crate::storage::PREFIX_UNIT_MAX;
    let gate = StandbyGate::qualified();
    let floor = prefix_floor(u64::from(layout().slots), u64::from(layout().entries)).unwrap();
    let few = |units| LayoutRefusal::TooFewDeltaBlocks {
        units,
        least: floor + 6,
    };
    let cases = [
        (floor, few(floor)),
        (floor + 1, few(floor + 1)),
        (floor + 5, few(floor + 5)),
        (
            PREFIX_UNIT_MAX + 1,
            LayoutRefusal::TooWide {
                units: PREFIX_UNIT_MAX + 1,
                max: PREFIX_UNIT_MAX,
            },
        ),
    ];
    for (units, clause) in cases {
        let refused = Layout { units, ..layout() };
        assert_eq!(refused.check_floor(), Ok(()), "{clause:?}");
        let store = world();
        bump(&store);
        assert_eq!(
            reconciler(&store).replacement(&gate, sid(), lost_active(), 0, refused),
            Err(ReconcileError::Layout(clause)),
            "a receipt starts"
        );
        assert_eq!(commits(&store, Key::Replacement(sid())), 0, "{clause:?}");

        let store = world();
        bump(&store);
        let open = Receipt {
            layout: refused,
            ..crate::failover::loss::tests::receipt()
        };
        client(&store)
            .create(Key::Replacement(sid()), open.clone())
            .unwrap();
        let mut provider = Provisioner::default();
        assert_eq!(
            create(&store, &mut provider),
            Err(ReconcileError::Layout(clause)),
            "an open receipt is issued"
        );
        assert_eq!(provider.calls, 0, "{clause:?}");
        assert_eq!(stored_receipt(&store), open, "{clause:?}");
        assert_eq!(commits(&store, Key::Replacement(sid())), 1, "{clause:?}");
    }
    let least = Layout {
        units: floor + 6,
        ..layout()
    };
    let store = world();
    bump(&store);
    let started = receipt_of(&store, 0, least);
    assert_eq!(started.value().layout, least);
    let mut provider = Provisioner::default();
    let created = create(&store, &mut provider).unwrap();
    assert_eq!((provider.calls, created.value().layout), (1, least));
}

#[test]
fn a_stored_volume_of_five_delta_blocks_is_read_and_its_loss_starts_and_creates_a_replacement() {
    use crate::failover::records::{LayoutRefusal, delta_blocks, prefix_floor};
    let floor = prefix_floor(u64::from(layout().slots), u64::from(layout().entries)).unwrap();
    let (five, six) = (floor + 5, floor + 6);
    let narrow = Layout {
        units: five,
        ..layout()
    };
    let store = Shared::new();
    provisioner(&store).create_shard_witnessed(empty()).unwrap();
    let mut step = reconciler(&store);
    step.provision(
        sid(),
        record().active,
        narrow,
        crate::failover::records::Reach::Shared,
    )
    .unwrap();
    step.record_attach(record().active, host(OWNER), ERA)
        .unwrap();
    let active = Key::Volume(record().active);
    let read = client(&store).read::<VolumeRecord>(active).unwrap();
    let stored = read.value().clone();
    assert_eq!(stored.layout, narrow);
    assert_eq!(delta_blocks(&read.value().layout), 5);
    assert_eq!(read.value().layout.check_floor(), Ok(()));
    let refused = LayoutRefusal::TooFewDeltaBlocks {
        units: five,
        least: six,
    };
    assert_eq!(read.value().layout.check_created(), Err(refused));
    bump(&store);
    let replacement = Layout {
        units: six,
        ..layout()
    };
    let started = receipt_of(&store, 0, replacement);
    assert_eq!(started.value().layout, replacement);
    let mut provider = Provisioner::default();
    let created = create(&store, &mut provider).unwrap();
    assert_eq!((provider.calls, created.value().layout), (1, replacement));
    let kept = client(&store).read::<VolumeRecord>(active).unwrap();
    assert_eq!(kept.value(), &stored);
}

/// `Provider::admits` runs ahead of the issue write. At `volume_units = units + 1` it reports
/// `TooWide { units, max: units - 1 }` and the receipt stays open. At `units + 2` the receipt is issued.
#[test]
fn an_open_receipt_is_issued_only_for_a_layout_the_provider_admits() {
    use crate::failover::records::LayoutRefusal;
    let units = layout().units;
    assert_eq!(layout().check_created(), Ok(()));
    let store = world();
    bump(&store);
    let open = crate::failover::loss::tests::receipt();
    client(&store)
        .create(Key::Replacement(sid()), open.clone())
        .unwrap();
    let mut narrow = Provisioner {
        volume_units: Some(units + 1),
        ..Provisioner::default()
    };
    let clause = LayoutRefusal::TooWide {
        units,
        max: units - 1,
    };
    assert_eq!(
        create(&store, &mut narrow),
        Err(ReconcileError::Layout(clause))
    );
    assert_eq!(narrow.calls, 0);
    assert_eq!(stored_receipt(&store), open);
    assert_eq!(commits(&store, Key::Replacement(sid())), 1);
    let mut wide = Provisioner {
        volume_units: Some(units + 2),
        ..Provisioner::default()
    };
    let made = create(&store, &mut wide).unwrap();
    assert_eq!(wide.layouts, [(open.token(), layout())]);
    assert_eq!(
        stored_receipt(&store).phase,
        Phase::Created(made.value().volume)
    );
}

/// After the provider makes the volume at `UNITS` units, its configured capacity changes to `layout().units + 1`,
/// on which `Provider::admits` refuses the receipt's layout. `read_volume` returns the volume's capacity and tag
/// as created, and `create_replacement` returns the volume's record.
#[test]
fn a_recorded_volume_listed_as_created_settles_under_a_provider_spec_that_refuses_its_layout() {
    use crate::failover::loss::ListedLayout;
    use crate::failover::zone_loop::tests::world::UNITS;
    let store = world();
    bump(&store);
    let open = crate::failover::loss::tests::receipt();
    client(&store)
        .create(Key::Replacement(sid()), open)
        .unwrap();
    let mut provider = Provisioner::default();
    let made = create(&store, &mut provider).unwrap().value().volume;
    assert_eq!(stored_receipt(&store).phase, Phase::Created(made));
    assert_eq!((provider.calls, provider.volume_reads), (1, 1));
    provider.volume_units = Some(layout().units + 1);
    assert!(provider.admits(&layout()).is_err());
    let settled = create(&store, &mut provider);
    assert_eq!(settled.map(|record| record.value().volume), Ok(made));
    assert_eq!((provider.calls, provider.volume_reads), (1, 2));
    let as_created = ListedLayout {
        units: UNITS,
        layout: Some(layout()),
    };
    assert_eq!(provider.read_volume(made), Ok(as_created));
}

/// An issued receipt keeps its token under the floor check. The provider refuses the layout, so the create step
/// calls `Provider::settle`, which returns the volume the provider holds for that token, and the provider
/// receives zero creates. The receipt records that volume, and `create_replacement` returns the provider's
/// refusal of its layout on each call.
#[test]
fn an_issued_receipt_of_a_layout_the_created_rule_refuses_settles_its_token() {
    use crate::failover::records::prefix_floor;
    use crate::storage::PREFIX_UNIT_MAX;
    let floor = prefix_floor(u64::from(layout().slots), u64::from(layout().entries)).unwrap();
    for units in [floor, PREFIX_UNIT_MAX + 1] {
        let refused = Layout { units, ..layout() };
        assert_eq!(refused.check_floor(), Ok(()), "{units}");
        assert!(refused.check_created().is_err(), "{units}");
        let store = world();
        bump(&store);
        let issued = Receipt {
            layout: refused,
            phase: Phase::Issued,
            ..crate::failover::loss::tests::receipt()
        };
        client(&store)
            .create(Key::Replacement(sid()), issued.clone())
            .unwrap();
        let volume = vol("vol-0c0");
        let mut provider = Provisioner {
            created: vec![(issued.token(), volume)],
            volume_units: Some(0),
            ..Provisioner::default()
        };
        let clause = provider.admits(&refused).unwrap_err();
        let refusal = Err(ReconcileError::Layout(clause));
        assert_eq!(
            create(&store, &mut provider).map(|_| ()),
            refusal,
            "{units}"
        );
        let made = stored_volume(&store, volume);
        assert_eq!((made.volume, made.shard), (volume, Some(sid())), "{units}");
        assert_eq!((provider.calls, provider.reads), (0, 1), "{units}");
        let created = Receipt {
            phase: Phase::Created(volume),
            ..issued.clone()
        };
        assert_eq!(stored_receipt(&store), created, "{units}");
        assert_eq!(
            create(&store, &mut provider).map(|_| ()),
            refusal,
            "{units}"
        );
        assert_eq!(stored_volume(&store, volume), made, "{units}");
        assert_eq!(stored_receipt(&store), created, "{units}");
        assert_eq!((provider.calls, provider.reads), (0, 1), "{units}");
    }
}

/// A refused create and an abandon reopen the attempt with the receipt's layout, and the reopened attempt's
/// issue applies `Layout::check_created`.
#[test]
fn an_attempt_reopened_over_a_layout_the_created_rule_refuses_is_refused_at_its_issue() {
    use crate::failover::records::{LayoutRefusal, prefix_floor};
    let gate = StandbyGate::qualified();
    let floor = prefix_floor(u64::from(layout().slots), u64::from(layout().entries)).unwrap();
    for units in [floor, floor + 5] {
        let refused = Layout { units, ..layout() };
        let clause = LayoutRefusal::TooFewDeltaBlocks {
            units,
            least: floor + 6,
        };
        let issued = Receipt {
            layout: refused,
            phase: Phase::Issued,
            ..crate::failover::loss::tests::receipt()
        };
        let reopened = |attempt: u32| Receipt {
            attempt,
            phase: Phase::Open,
            ..issued.clone()
        };

        let store = world();
        bump(&store);
        client(&store)
            .create(Key::Replacement(sid()), issued.clone())
            .unwrap();
        let mut unseen = Provisioner::default();
        assert_eq!(unseen.admits(&refused), Ok(()), "{units}: premise");
        assert_eq!(
            create(&store, &mut unseen),
            Err(ReconcileError::Create(CreateError::Failed)),
            "{units}: the issued token holds no volume"
        );
        assert_eq!((unseen.calls, unseen.reads), (0, 1), "{units}");
        assert_eq!(stored_receipt(&store), reopened(2), "{units}");
        assert_eq!(
            create(&store, &mut unseen),
            Err(ReconcileError::Layout(clause)),
            "{units}: the attempt an empty settling read reopened"
        );
        assert_eq!((unseen.calls, unseen.reads), (0, 1), "{units}");
        assert_eq!(stored_receipt(&store), reopened(2), "{units}");
        assert_eq!(commits(&store, Key::Replacement(sid())), 2, "{units}");

        let store = world();
        bump(&store);
        client(&store)
            .create(Key::Replacement(sid()), issued.clone())
            .unwrap();
        let made = vol("vol-0c0");
        let mut provider = Provisioner {
            created: vec![(issued.token(), made)],
            ..Provisioner::default()
        };
        assert_eq!(
            create(&store, &mut provider).map(|made| made.value().volume),
            Err(ReconcileError::Layout(clause)),
            "{units}: the issued token's volume, whose layout the created rule refuses"
        );
        assert_eq!((provider.calls, provider.reads), (0, 1), "{units}");
        let observed = stored_receipt(&store);
        assert_eq!(observed.phase, Phase::Created(made), "{units}");
        let witness = retired(&store, made);
        let next = reconciler(&store)
            .abandon(&gate, sid(), &observed, &witness, 0, false)
            .unwrap();
        assert_eq!(next.value(), &reopened(2), "{units}");
        assert_eq!(
            create(&store, &mut provider),
            Err(ReconcileError::Layout(clause)),
            "{units}: the attempt an abandon reopened"
        );
        assert_eq!((provider.calls, provider.reads), (0, 1), "{units}");
        assert_eq!(stored_receipt(&store), reopened(2), "{units}");
        assert_eq!(commits(&store, Key::Replacement(sid())), 3, "{units}");
    }
}

/// CORRELATED-HOLD latches. A loss beside another impaired volume writes a held receipt, and the create refuses
/// `Held` with no provider call; a restarted reconciler deciding `Provision` after the impairment cleared keeps it
/// held. The operator's release opens it and marks it released, so a later hold of the same replacement, the AZ
/// still impaired, leaves it open and the create makes the one volume, and an abandon of that volume beside an
/// impaired volume opens the next attempt unheld. An open receipt that a later hold reaches latches whatever layout
/// the deciding reconciler passes. A release of a receipt that is not held returns it as it is, so a later hold still
/// latches it. Over a held receipt, a layout other than the receipt's refuses `Conflict`; a release of another
/// replacement refuses `Stale`; and a new receipt of a layout below the floor refuses `Layout` with no write.
#[test]
fn a_correlated_hold_latches_until_the_operator_releases_it() {
    let gate = StandbyGate::qualified();
    let store = world();
    bump(&store);
    let mut provider = Provisioner::default();
    for others in [1, 0] {
        let held = receipt_after(&store, others);
        assert_eq!(
            (held.value().phase, held.value().held),
            (Phase::Open, true),
            "{others}"
        );
        assert_eq!(create(&store, &mut provider), Err(ReconcileError::Held));
    }
    assert_eq!(provider.calls, 0);
    let held = receipt_after(&store, 1);
    let release = OperatorRelease::diagnosed();
    let mut other = held.value().request;
    other.generation = ShardGeneration::new(other.generation.get() + 1).unwrap();
    assert_eq!(
        reconciler(&store).release_hold(&release, other),
        Err(ReconcileError::Stale)
    );
    let released = reconciler(&store)
        .release_hold(&release, held.value().request)
        .unwrap();
    assert_eq!(
        (released.value().phase, released.value().released),
        (Phase::Open, true)
    );
    assert_eq!(receipt_after(&store, 1).value().phase, Phase::Open);
    let made = create_beside(&store, 1, &mut provider).unwrap();
    assert_eq!(provider.created.len(), 1);
    let observed = stored_receipt(&store);
    let reopened = reconciler(&store)
        .abandon(
            &gate,
            sid(),
            &observed,
            &retired(&store, made.value().volume),
            1,
            false,
        )
        .unwrap();
    assert_eq!(
        (
            reopened.value().attempt,
            reopened.value().phase,
            reopened.value().released
        ),
        (2, Phase::Open, true)
    );
    assert_eq!(receipt_after(&store, 1).value().phase, Phase::Open);

    let store = world();
    bump(&store);
    let wider = Layout {
        units: layout().units + 1,
        ..layout()
    };
    let open = receipt_after(&store, 0);
    assert_eq!(open.value().phase, Phase::Open);
    assert_eq!(
        reconciler(&store).release_hold(&release, open.value().request),
        Ok(open),
        "a receipt that is not held returns as it is"
    );
    let latched = receipt_of(&store, 1, wider);
    assert_eq!(
        (
            latched.value().phase,
            latched.value().held,
            latched.value().layout
        ),
        (Phase::Open, true, layout())
    );
    assert_eq!(
        create(&store, &mut Provisioner::default()),
        Err(ReconcileError::Held)
    );
    assert_eq!(
        reconciler(&store).replacement(&gate, sid(), lost_active(), 1, wider),
        Err(ReconcileError::Conflict)
    );

    let store = world();
    bump(&store);
    let below = Layout {
        units: 1,
        ..layout()
    };
    assert_eq!(
        reconciler(&store).replacement(&gate, sid(), lost_active(), 0, below),
        Err(ReconcileError::Layout(below.check_floor().unwrap_err()))
    );
    assert_eq!(commits(&store, Key::Replacement(sid())), 0);
}

/// CORRELATED-HOLD after the create finished: a hold decided over a receipt that records the created volume latches
/// it, keeping the volume, so the create returns `Held` and no volume record while it holds, and neither the spare
/// naming nor the flip advances the held volume: a hold latched before `add_spare` makes it refuse `Held`, and one
/// latched after it makes `flip` refuse `Held`, each with the shard record unchanged. The operator's release returns
/// the receipt to its volume, the create then returns that volume record with no provider call, and the spare naming
/// and the flip proceed. An abandon of the held volume refuses `Held` with the receipt unchanged.
#[test]
fn a_hold_latches_over_a_created_volume_until_the_release() {
    for named_first in [false, true] {
        let store = world();
        bump(&store);
        receipt_after(&store, 0);
        let mut provider = Provisioner::default();
        let made = create(&store, &mut provider).unwrap().value().volume;
        let attached = reconciler(&store)
            .record_attach(made, host(SPARE), ERA)
            .unwrap();
        let target = Target::of(&shard_held(&store));
        if named_first {
            reconciler(&store)
                .add_spare(sid(), target, &attached)
                .unwrap();
        }
        let held = receipt_after(&store, 1);
        assert_eq!(
            (held.value().phase, held.value().held),
            (Phase::Created(made), true)
        );
        assert_eq!(create(&store, &mut provider), Err(ReconcileError::Held));
        let before = shard_held(&store);
        let refused = if named_first {
            reconciler(&store)
                .flip(&StandbyGate::qualified(), sid(), target)
                .map(drop)
        } else {
            reconciler(&store)
                .add_spare(sid(), target, &attached)
                .map(drop)
        };
        assert_eq!(refused, Err(ReconcileError::Held), "{named_first}");
        assert_eq!(shard_held(&store), before, "{named_first}");
        let released = reconciler(&store)
            .release_hold(&OperatorRelease::diagnosed(), held.value().request)
            .unwrap();
        assert_eq!(
            (released.value().phase, released.value().released),
            (Phase::Created(made), true)
        );
        let calls = provider.calls;
        assert_eq!(create(&store, &mut provider).unwrap().value().volume, made);
        assert_eq!(provider.calls, calls);
        if !named_first {
            reconciler(&store)
                .add_spare(sid(), target, &attached)
                .unwrap();
        }
        assert!(matches!(
            reconciler(&store).flip(&StandbyGate::qualified(), sid(), target),
            Ok(Flip::Flipped(_))
        ));
        assert_eq!(shard_held(&store).active, made, "{named_first}");
    }

    let store = world();
    bump(&store);
    receipt_after(&store, 0);
    let made = create(&store, &mut Provisioner::default())
        .unwrap()
        .value()
        .volume;
    let observed = stored_receipt(&store);
    let held = receipt_after(&store, 1).value().clone();
    let witness = retired(&store, made);
    assert_eq!(
        reconciler(&store).abandon(
            &StandbyGate::qualified(),
            sid(),
            &observed,
            &witness,
            0,
            false
        ),
        Err(ReconcileError::Held),
        "an abandon under the hold"
    );
    assert_eq!(stored_receipt(&store), held);
}

#[test]
fn every_hold_of_a_created_receipt_moves_the_shard_version_behind_it() {
    for through_create in [false, true] {
        let store = world();
        bump(&store);
        receipt_after(&store, 0);
        let made = create(&store, &mut Provisioner::default())
            .unwrap()
            .value()
            .volume;
        let mut peer = client(&store);
        let parked = peer.read::<ShardRecord>(Key::Shard(sid())).unwrap();
        if through_create {
            let held = create_beside(&store, 1, &mut Provisioner::default()).map(drop);
            assert_eq!(held, Err(ReconcileError::Held));
        } else {
            assert!(receipt_after(&store, 1).value().held);
        }
        let receipt = stored_receipt(&store);
        assert_eq!((receipt.phase, receipt.held), (Phase::Created(made), true));
        assert_eq!(
            peer.replace(&parked, *parked.value()).map(drop),
            Err(StoreError::Refused(Refusal::Condition)),
            "{through_create}: a shard write parked ahead of the hold commits behind it"
        );
    }
}

#[test]
fn a_latch_over_a_held_receipt_writes_the_hold_s_shard_barrier_again() {
    let store = world();
    bump(&store);
    receipt_after(&store, 0);
    create(&store, &mut Provisioner::default()).unwrap();
    let mut other = client(&store);
    let read = other.read::<Receipt>(Key::Replacement(sid())).unwrap();
    let unbarred = Receipt {
        held: true,
        ..read.value().clone()
    };
    let held = other.replace(&read, unbarred).unwrap();
    let parked = other.read::<ShardRecord>(Key::Shard(sid())).unwrap();
    let request = held.value().request;
    let latched = reconciler(&store)
        .latch(&StandbyGate::qualified(), request)
        .unwrap();
    assert_eq!(
        latched.version(),
        held.version(),
        "the held receipt keeps its version"
    );
    assert_eq!(
        other.replace(&parked, *parked.value()).map(drop),
        Err(StoreError::Refused(Refusal::Condition)),
        "a shard write parked behind a hold with no barrier commits behind the latch"
    );
}

#[test]
fn a_retry_over_a_held_receipt_whose_barrier_never_landed_writes_the_barrier() {
    for through_create in [false, true] {
        let store = world();
        bump(&store);
        receipt_after(&store, 0);
        create(&store, &mut Provisioner::default()).unwrap();
        let mut other = client(&store);
        let read = other.read::<Receipt>(Key::Replacement(sid())).unwrap();
        let unbarred = Receipt {
            held: true,
            ..read.value().clone()
        };
        other.replace(&read, unbarred).unwrap();
        let parked = other.read::<ShardRecord>(Key::Shard(sid())).unwrap();
        if through_create {
            let held = create(&store, &mut Provisioner::default()).map(drop);
            assert_eq!(held, Err(ReconcileError::Held));
        } else {
            assert!(receipt_after(&store, 1).value().held);
        }
        assert_eq!(
            other.replace(&parked, *parked.value()).map(drop),
            Err(StoreError::Refused(Refusal::Condition)),
            "{through_create}: a shard write parked behind a hold with no barrier commits behind the retry"
        );
    }
}

#[test]
fn a_latch_whose_shard_write_back_loses_its_condition_writes_it_back_again() {
    let store = world();
    bump(&store);
    receipt_after(&store, 0);
    create(&store, &mut Provisioner::default()).unwrap();
    let request = stored_receipt(&store).request;
    let parked = client(&store)
        .read::<ShardRecord>(Key::Shard(sid()))
        .unwrap();
    let inner = store.clone();
    let hook = hooked(&store, Key::Shard(sid()), Point::BeforeWrite, move || {
        moved_by_a_peer(&inner);
    });
    let before = commits(&store, Key::Shard(sid()));
    let mut latching = Reconciler::new(Client::open(hook, MemLog::default()).unwrap());
    let latched = latching.latch(&StandbyGate::qualified(), request).unwrap();
    assert!(latched.value().held);
    assert_eq!(
        commits(&store, Key::Shard(sid())),
        before + 2,
        "the peer's commit and the latch's own write-back behind it"
    );
    assert_eq!(
        client(&store).replace(&parked, *parked.value()).map(drop),
        Err(StoreError::Refused(Refusal::Condition))
    );
}

fn moved_by_a_peer(store: &Shared) {
    let mut peer = client(store);
    let read = peer.read::<ShardRecord>(Key::Shard(sid())).unwrap();
    peer.replace(&read, *read.value()).unwrap();
}

struct Outrun(Shared);

impl crate::storage::store::Store for Outrun {
    fn read(
        &mut self,
        key: &Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        self.0.read(key)
    }

    fn write(&mut self, key: &Key, write: &crate::storage::store::Write) -> Outcome {
        if matches!(key, Key::Shard(_)) {
            moved_by_a_peer(&self.0);
        }
        self.0.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.0.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}

#[test]
fn a_latch_whose_every_write_back_loses_its_condition_ends_at_its_bound_with_retry() {
    let store = world();
    bump(&store);
    receipt_after(&store, 0);
    create(&store, &mut Provisioner::default()).unwrap();
    let request = stored_receipt(&store).request;
    let before = commits(&store, Key::Shard(sid()));
    let outrun = Client::open(Outrun(store.clone()), MemLog::default()).unwrap();
    let latched = Reconciler::new(outrun).latch(&StandbyGate::qualified(), request);
    assert_eq!(latched.map(drop), Err(ReconcileError::Retry));
    assert!(stored_receipt(&store).held);
    assert_eq!(
        commits(&store, Key::Shard(sid())),
        before + 4,
        "four rounds, each lost to the peer's commit"
    );
}

#[test]
fn every_hold_whose_write_back_loses_to_the_parked_flip_returns_hold_lost() {
    let gate = StandbyGate::qualified();
    for held_first in [false, true] {
        for path in ["latch", "replacement", "create"] {
            let store = world();
            bump(&store);
            receipt_after(&store, 0);
            let made = create(&store, &mut Provisioner::default()).unwrap();
            let made = made.value().volume;
            let mut names = reconciler(&store);
            let spare = names.record_attach(made, host(SPARE), ERA).unwrap();
            let target = Target::of(&shard_held(&store));
            names.add_spare(sid(), target, &spare).unwrap();
            let arms = store.clone();
            let parks = move || arms.schedule(Arm::Hold);
            let parking = hooked(&store, Key::Shard(sid()), Point::BeforeWrite, parks);
            let mut flipping = Reconciler::new(Client::open(parking, MemLog::default()).unwrap());
            let parked = flipping.flip(&gate, sid(), target);
            assert_eq!(parked, Err(ReconcileError::Store(StoreError::Unknown)));
            if held_first {
                let mut other = client(&store);
                let read = other.read::<Receipt>(Key::Replacement(sid())).unwrap();
                let held = Receipt {
                    held: true,
                    ..read.value().clone()
                };
                other.replace(&read, held).unwrap();
            }
            let request = stored_receipt(&store).request;
            let flip = store.clone();
            let lands = move || {
                let landed = flip.release();
                assert!(matches!(landed[..], [Outcome::Committed(_)]), "{landed:?}");
            };
            let racing = hooked(&store, Key::Shard(sid()), Point::BeforeWrite, lands);
            let mut holding = Reconciler::new(Client::open(racing, MemLog::default()).unwrap());
            let evidence = (shard_held(&store).active, Health::Lost);
            let mut provider = Provisioner::default();
            let held = match path {
                "latch" => holding.latch(&gate, request).map(drop),
                "replacement" => {
                    (holding.replacement(&gate, sid(), evidence, 1, layout())).map(drop)
                }
                _ => (holding.create_replacement(&gate, sid(), 1, &mut provider)).map(drop),
            };
            assert_eq!(held, Err(ReconcileError::HoldLost), "{path} {held_first}");
            assert!(stored_receipt(&store).held, "{path} {held_first}");
            assert_eq!(shard_held(&store).active, made, "{path} {held_first}");
            assert_eq!(provider.calls, 0, "{path} {held_first}");
        }
    }
}

#[test]
fn a_create_whose_hold_barrier_fails_at_its_read_reports_no_store_write() {
    use crate::storage::store::{Item, Store, Unavailable, Write};
    struct Unread(Shared, bool);
    impl Store for Unread {
        fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
            match (key, self.1) {
                (Key::Shard(_), true) => Err(Unavailable),
                _ => self.0.read(key),
            }
        }

        fn write(&mut self, key: &Key, write: &Write) -> Outcome {
            self.0.write(key, write)
        }

        fn namespace(&self) -> crate::failover::records::Namespace {
            self.0.namespace()
        }

        fn request_us(&self) -> Option<u64> {
            self.0.request_us()
        }
    }
    for unread in [false, true] {
        let store = world();
        bump(&store);
        receipt_after(&store, 0);
        create(&store, &mut Provisioner::default()).unwrap();
        assert!(receipt_after(&store, 1).value().held);
        let held = stored_receipt(&store);
        let admitted = (held.request, held.attempt);
        let before = commits(&store, Key::Shard(sid()));
        let client = Client::open(Unread(store.clone(), unread), MemLog::default()).unwrap();
        let mut provider = Provisioner::default();
        let (made, wrote) = Reconciler::new(client).create_attempt(
            &StandbyGate::qualified(),
            admitted,
            1,
            &mut provider,
        );
        let expected = match unread {
            true => ReconcileError::Store(StoreError::Unavailable),
            false => ReconcileError::Held,
        };
        assert_eq!(made.map(drop), Err(expected), "{unread}");
        assert_eq!(wrote, !unread, "{unread}");
        let after = commits(&store, Key::Shard(sid()));
        assert_eq!(after - before, usize::from(!unread), "{unread}");
        assert_eq!(provider.calls, 0, "{unread}");
    }
}

/// CORRELATED-HOLD stops the spare naming and the flip only over the volume the held receipt's create returned. Under
/// a held receipt at `Open`, which records no volume, and under one at `Created` with another volume, `add_spare`
/// names a replacement of the shard, and `flip` activates a spare named before the hold latched; the receipt keeps
/// its value.
#[test]
fn a_held_receipt_stops_a_naming_and_a_flip_only_over_the_volume_it_records() {
    for created in [false, true] {
        let lost = || {
            let store = world();
            bump(&store);
            if created {
                receipt_after(&store, 0);
                create(&store, &mut Provisioner::default()).unwrap();
            }
            store
        };
        let latched = |store: &Shared| {
            let held = receipt_after(store, 1).value().clone();
            assert!(held.held, "{created}");
            assert_eq!(matches!(held.phase, Phase::Created(_)), created);
            assert_ne!(held.phase, Phase::Created(vol("vol-0b")));
            held
        };
        let name = |store: &Shared| {
            let mut reconciler = reconciler(store);
            let spare = attach(&mut reconciler, vol("vol-0b"), SPARE);
            let target = Target::of(&shard_held(store));
            reconciler.add_spare(sid(), target, &spare).map(drop)
        };

        let naming = lost();
        let held = latched(&naming);
        let named = name(&naming);
        assert_eq!(stored_receipt(&naming), held, "{created}");

        let flipping = lost();
        name(&flipping).unwrap();
        let held = latched(&flipping);
        let target = Target::of(&shard_held(&flipping));
        let flipped = reconciler(&flipping)
            .flip(&StandbyGate::qualified(), sid(), target)
            .map(|flip| matches!(flip, Flip::Flipped(_)));
        assert_eq!(stored_receipt(&flipping), held, "{created}");

        assert_eq!((named, flipped), (Ok(()), Ok(true)), "{created}");
        assert_eq!(
            shard_held(&naming).spare,
            Some((vol("vol-0b"), host(SPARE))),
            "{created}"
        );
        assert_eq!(shard_held(&flipping).active, vol("vol-0b"), "{created}");
    }
}

/// The spare naming and the flip pass the hold check only on a receipt they read or on the store's word that the
/// shard has none. A receipt read that returns no value ends each step with the store's error, before the naming
/// write and before the flip write.
#[test]
fn a_failed_receipt_read_ends_a_naming_and_a_flip_before_their_next_write() {
    let naming = world();
    let mut namer = reconciler(&naming);
    let spare = attach(&mut namer, vol("vol-0b"), SPARE);
    let unnamed = shard_held(&naming);
    park(&naming, NAMING_WRITE - 1, Arm::Unavailable);
    let named = namer
        .add_spare(sid(), Target::of(&empty()), &spare)
        .map(drop);

    let (flipping, _) = spared();
    let unflipped = shard_held(&flipping);
    park(&flipping, FLIP_WRITE - 1, Arm::Unavailable);
    let flipped = reconciler(&flipping)
        .flip(&StandbyGate::qualified(), sid(), Target::of(&empty()))
        .map(drop);

    let unavailable = Err(ReconcileError::Store(StoreError::Unavailable));
    assert_eq!((named, flipped), (unavailable, unavailable));
    assert_eq!(shard_held(&naming), unnamed);
    assert_eq!(shard_held(&flipping), unflipped);
    assert!(flipping.0.borrow().flips.is_empty());
}

/// CREATE-AFTER-ISSUE: a reconciler reads an open receipt, and another latches a hold before its issue write. The
/// issue write fails its condition, the provider receives no create, and the receipt stays held.
#[test]
fn a_hold_latched_before_the_issue_write_stops_the_create() {
    let store = world();
    bump(&store);
    receipt_after(&store, 0);
    let latching = store.clone();
    let hook = hooked(
        &store,
        Key::Replacement(sid()),
        Point::BeforeWrite,
        move || {
            receipt_after(&latching, 1);
        },
    );
    let mut racing = Reconciler::new(Client::open(AsReconciler(hook), MemLog::default()).unwrap());
    let mut provider = Provisioner::default();
    assert_eq!(
        racing.create_replacement(&StandbyGate::qualified(), sid(), 0, &mut provider),
        Err(ReconcileError::Store(StoreError::Refused(
            Refusal::Condition
        )))
    );
    assert_eq!(provider.calls, 0);
    let held = receipt_after(&store, 0);
    assert_eq!((held.value().phase, held.value().held), (Phase::Open, true));
}

/// A provider double that latches a correlated hold of the shard's replacement while its create is in flight.
struct Latching {
    store: Shared,
    inner: Provisioner,
}

impl Provider for Latching {
    fn create(&mut self, token: &str, layout: Layout) -> Result<VolumeId, CreateError> {
        receipt_after(&self.store, 1);
        self.inner.create(token, layout)
    }

    fn admits(&self, layout: &Layout) -> Result<(), crate::failover::records::LayoutRefusal> {
        self.inner.admits(layout)
    }

    fn settle(&mut self, token: &str, layout: Layout) -> Result<Option<VolumeId>, SettleError> {
        self.inner.settle(token, layout)
    }

    fn read_volume(
        &mut self,
        volume: VolumeId,
    ) -> Result<crate::failover::loss::ListedLayout, crate::failover::attachments::Unlisted> {
        self.inner.read_volume(volume)
    }
}

/// CORRELATED-HOLD over an issued attempt: a hold latches while the create is in flight, so the step's attempt raise
/// after a refused create, or its volume write after a made one, fails its condition and the receipt stays held at
/// attempt 1. The next create refuses `Held` with no provider call. After the release, attempt 1 repeats its token:
/// the refused one raises the attempt and attempt 2 creates the volume, and the made one returns its volume, so the
/// provider holds one volume either way.
#[test]
fn a_hold_latched_while_an_attempt_is_issued_stops_the_next_create() {
    for refused in [true, false] {
        let store = world();
        bump(&store);
        let token = receipt_after(&store, 0).value().token();
        let mut latching = Latching {
            store: store.clone(),
            inner: Provisioner {
                failed: if refused { vec![token] } else { Vec::new() },
                ..Provisioner::default()
            },
        };
        assert_eq!(
            create(&store, &mut latching),
            Err(ReconcileError::Store(StoreError::Refused(
                Refusal::Condition
            ))),
            "{refused}"
        );
        let held = stored_receipt(&store);
        assert_eq!(
            (held.attempt, held.phase, held.held),
            (1, Phase::Issued, true),
            "{refused}"
        );
        let mut provider = latching.inner;
        assert_eq!(
            create(&store, &mut provider),
            Err(ReconcileError::Held),
            "{refused}"
        );
        assert_eq!(provider.calls, 1, "{refused}");
        reconciler(&store)
            .release_hold(&OperatorRelease::diagnosed(), held.request)
            .unwrap();
        if refused {
            assert_eq!(
                create(&store, &mut provider),
                Err(ReconcileError::Create(CreateError::Failed))
            );
            assert_eq!(stored_receipt(&store).attempt, 2);
        }
        let made = create(&store, &mut provider).unwrap();
        assert_eq!(provider.created.len(), 1, "{refused}");
        assert_eq!(provider.created[0].1, made.value().volume, "{refused}");
        assert_eq!(
            stored_receipt(&store).phase,
            Phase::Created(made.value().volume),
            "{refused}"
        );
    }
}

/// A provider double that, while its create is in flight, lets another reconciler finish the same issued create and
/// its caller run `record_attach`, then answers as `inner` does.
struct Finishing {
    store: Shared,
    inner: Provisioner,
}

impl Provider for Finishing {
    fn create(&mut self, token: &str, layout: Layout) -> Result<VolumeId, CreateError> {
        let made = create(&self.store, &mut self.inner).unwrap();
        reconciler(&self.store)
            .record_attach(made.value().volume, host(SPARE), ERA)
            .unwrap();
        self.inner.create(token, layout)
    }

    fn admits(&self, layout: &Layout) -> Result<(), crate::failover::records::LayoutRefusal> {
        self.inner.admits(layout)
    }

    fn settle(&mut self, token: &str, layout: Layout) -> Result<Option<VolumeId>, SettleError> {
        self.inner.settle(token, layout)
    }

    fn read_volume(
        &mut self,
        volume: VolumeId,
    ) -> Result<crate::failover::loss::ListedLayout, crate::failover::attachments::Unlisted> {
        self.inner.read_volume(volume)
    }
}

/// Two reconcilers repeat one issued create. Reconciler A finishes it and its caller runs `record_attach` while B's
/// create is in flight, so B's provisioning finds the attached record and refuses `Conflict`; B then reads the
/// receipt recording the same volume and returns the attached record. A hold latched while B's create is in flight
/// over a foreign record under the returned name refuses `Stale`, since the receipt moved off B's read.
#[test]
fn a_duplicate_of_a_finished_create_returns_the_recorded_volume() {
    let store = world();
    bump(&store);
    receipt_after(&store, 0);
    let mut lossy = Provisioner {
        lose: 1,
        ..Provisioner::default()
    };
    assert_eq!(
        create(&store, &mut lossy),
        Err(ReconcileError::Create(CreateError::Unknown))
    );
    let mut finishing = Finishing {
        store: store.clone(),
        inner: lossy,
    };
    let duplicate = create(&store, &mut finishing).unwrap();
    assert_eq!(duplicate.value().events.len(), 1, "the attached record");
    assert_eq!(finishing.inner.created.len(), 1);
    assert_eq!(
        stored_receipt(&store).phase,
        Phase::Created(duplicate.value().volume)
    );

    let conflicted = conflicted_world();
    receipt_after(&conflicted, 0);
    let mut latching = Latching {
        store: conflicted.clone(),
        inner: Provisioner::default(),
    };
    assert_eq!(
        create(&conflicted, &mut latching),
        Err(ReconcileError::Stale)
    );
    let held = stored_receipt(&conflicted);
    assert_eq!((held.phase, held.held), (Phase::Issued, true));
}

/// A create of `shard`'s issued or open replacement over `store`, whose provider is the last argument.
type CreateStep = fn(&Shared, crate::net::ownership::Shard, &mut Provisioner) -> Read<VolumeRecord>;

/// Runs `create` for two shards' replacement receipts under one provider and requires that each names its receipt's
/// shard on the volume record it creates: the record the step returns and the stored record name it, the stored
/// record is format 4 after its one create, and the attach record that follows keeps the shard.
fn assert_a_create_names_its_receipt_s_shard(create: CreateStep) {
    let gate = StandbyGate::qualified();
    let store = world();
    bump(&store);
    let other = extra_shard(&store, 1);
    receipt_after(&store, 0);
    let lost = (vol("vol-0d1"), Health::Lost);
    let receipt = reconciler(&store).replacement(&gate, other, lost, 0, layout());
    assert!(matches!(receipt, Ok(Some(_))), "{receipt:?}");
    let mut provider = Provisioner::default();
    for shard in [sid(), other] {
        let created = create(&store, shard, &mut provider);
        let made = created.value().volume;
        assert_eq!(created.value().shard, Some(shard), "the returned record");
        let held = stored_volume(&store, made);
        assert_eq!(
            (held.shard, held.state, stored_format(&store, made)),
            (Some(shard), VolumeState::Provisioning, 4),
            "the stored record of {shard:?}"
        );
        assert_eq!(&held, created.value());
        assert_eq!(commits(&store, Key::Volume(made)), 1, "the one create");
        reconciler(&store)
            .record_attach(made, host(SPARE), ERA)
            .unwrap();
        let attached = stored_volume(&store, made);
        assert_eq!(
            (attached.shard, attached.state, stored_format(&store, made)),
            (Some(shard), VolumeState::Fresh, 4),
            "the attach record of {shard:?}"
        );
    }
    assert_eq!(
        provider
            .created
            .iter()
            .map(|made| made.1)
            .collect::<Vec<_>>(),
        [vol("vol-0c0"), vol("vol-0c1")]
    );
}

/// For each of two shards' replacement receipts, the new volume record names the receipt's shard.
#[test]
fn a_create_under_a_receipt_names_the_receipt_s_shard_on_its_volume() {
    assert_a_create_names_its_receipt_s_shard(|store, shard, provider| {
        reconciler(store)
            .create_replacement(&StandbyGate::qualified(), shard, 0, provider)
            .unwrap()
    });
    let store = world();
    let first = vol("vol-0e");
    let provisioned = reconciler(&store)
        .provision(
            sid(),
            first,
            layout(),
            crate::failover::records::Reach::Shared,
        )
        .unwrap();
    assert_eq!(provisioned.value().shard, Some(sid()));
    assert_eq!(
        (
            stored_volume(&store, first).shard,
            stored_format(&store, first)
        ),
        (Some(sid()), 4),
        "a volume provisioned under no receipt"
    );
}

/// Negative control for the create's naming: a planted create that makes the step's three writes, the issue, the
/// volume record and the receipt's volume, and creates the record `provision` creates, which names no shard.
#[test]
#[should_panic(expected = "the returned record")]
fn negative_control_a_create_that_names_no_shard_fails_the_naming_check() {
    assert_a_create_names_its_receipt_s_shard(|store, shard, provider| {
        let mut writer = client(store);
        let open = writer.read::<Receipt>(Key::Replacement(shard)).unwrap();
        let issue = Receipt {
            phase: Phase::Issued,
            ..open.value().clone()
        };
        let issued = writer.replace(&open, issue).unwrap();
        let (token, layout) = (issued.value().token(), issued.value().layout);
        let volume = provider.create(&token, layout).unwrap();
        let record = client(store)
            .create(Key::Volume(volume), unnamed(volume, layout))
            .unwrap();
        let created = Receipt {
            phase: Phase::Created(volume),
            ..issued.value().clone()
        };
        writer.replace(&issued, created).unwrap();
        record
    });
}

/// The volume the provider names first, under which each case of the create's retry rule stores a record ahead of
/// the retry.
fn first_created() -> VolumeId {
    vol("vol-0c0")
}

/// A store whose replacement receipt reads issued after a create that lost the provider's answer, with the provider
/// that holds the created volume, [`first_created`].
fn issued_world() -> (Shared, Provisioner) {
    let store = world();
    bump(&store);
    receipt_after(&store, 0);
    let mut lossy = Provisioner {
        lose: 1,
        ..Provisioner::default()
    };
    assert_eq!(
        create(&store, &mut lossy),
        Err(ReconcileError::Create(CreateError::Unknown))
    );
    assert_eq!(stored_receipt(&store).phase, Phase::Issued);
    (store, lossy)
}

/// The create's retry takes as its own a stored record that differs from the one it creates by the shard alone: the
/// record another reconciler's create made with no shard, before it stopped short of the receipt's volume write.
/// The retry names the receipt's shard on it by an exact-version write, stores format 4 and records the volume in
/// the receipt.
#[test]
fn a_create_s_retry_names_the_shard_on_the_record_another_create_left_without_one() {
    let (store, mut provider) = issued_world();
    let made = first_created();
    let unnamed = provision_unnamed(&store, made);
    assert_eq!(
        (unnamed.value().shard, stored_format(&store, made)),
        (None, 2),
        "the record of a create that names no shard"
    );
    let retried = create(&store, &mut provider).map(|read| read.value().clone());
    let named = VolumeRecord {
        shard: Some(sid()),
        ..unnamed.value().clone()
    };
    assert_eq!(retried, Ok(named.clone()));
    assert_eq!(stored_volume(&store, made), named);
    assert_eq!(stored_format(&store, made), 4);
    assert_eq!(
        commits(&store, Key::Volume(made)),
        2,
        "the other create and the naming write"
    );
    assert_eq!(stored_receipt(&store).phase, Phase::Created(made));
    assert_eq!(provider.created.len(), 1);
}

/// The retry takes no other record. A stored record under the returned name that names another shard, or that
/// differs from the create's record in its layout, its state and events or its next sequence number, refuses
/// `Conflict` on every repeat and stays as it was, with the receipt still issued.
#[test]
fn a_create_s_retry_refuses_a_record_that_differs_by_more_than_a_missing_shard() {
    let made = first_created();
    let other = crate::net::ownership::Shard::new(sid().get() + 1);
    let created = unnamed;
    let attached = {
        let mut next = VolumeRecord {
            state: VolumeState::Fresh,
            ..created(made, layout())
        };
        next.push(EventKind::Attach, host(SPARE), ERA);
        next
    };
    let wider = Layout {
        units: layout().units + 1,
        ..layout()
    };
    let cases = [
        (
            "another shard",
            VolumeRecord {
                shard: other,
                ..created(made, layout())
            },
        ),
        ("another layout", created(made, wider)),
        ("an attach event", attached),
        (
            "a later sequence number",
            VolumeRecord {
                next: 1,
                ..created(made, layout())
            },
        ),
    ];
    for (what, held) in cases {
        let (store, mut provider) = issued_world();
        let wrote = client(&store).create(Key::Volume(made), held.clone());
        assert_eq!(wrote.map(drop), Ok(()), "{what}");
        for repeat in 0..2 {
            assert_eq!(
                create(&store, &mut provider).map(drop),
                Err(ReconcileError::Conflict),
                "{what}, repeat {repeat}"
            );
            assert_eq!(stored_receipt(&store).phase, Phase::Issued, "{what}");
        }
        assert_eq!(stored_volume(&store, made), held, "{what}");
        assert_eq!(commits(&store, Key::Volume(made)), 1, "{what}");
    }
}

#[test]
fn a_create_that_names_another_shard_refuses_the_record_a_create_under_a_receipt_named() {
    let (store, mut provider) = issued_world();
    let made = first_created();
    let named = VolumeRecord {
        shard: Some(sid()),
        ..creation_replay::provisioning(made, layout())
    };
    let wrote = client(&store).create(Key::Volume(made), named.clone());
    assert_eq!(wrote.map(drop), Ok(()));
    assert_eq!(stored_format(&store, made), 4);
    let other = second_shard(&store);
    for repeat in 0..2 {
        assert_eq!(
            reconciler(&store)
                .provision(
                    other,
                    made,
                    layout(),
                    crate::failover::records::Reach::Shared
                )
                .map(drop),
            Err(ReconcileError::Conflict),
            "a create that names another shard, repeat {repeat}"
        );
        assert_eq!(stored_receipt(&store).phase, Phase::Issued);
        assert_eq!(stored_volume(&store, made), named);
    }
    let retried = create(&store, &mut provider).map(|read| read.value().clone());
    assert_eq!(retried, Ok(named.clone()));
    assert_eq!(stored_volume(&store, made), named);
    assert_eq!(
        commits(&store, Key::Volume(made)),
        1,
        "the one create of the record"
    );
    assert_eq!(stored_receipt(&store).phase, Phase::Created(made));
    assert_eq!(provider.created.len(), 1);
}

/// A create over a receipt that already records its volume returns that volume's record as stored and names no
/// shard on it. The record is the one a create that names no shard left, and that create also wrote the receipt's
/// volume. The step makes no volume write and no provider call, so the record stays in format 2 with no shard.
#[test]
fn a_create_over_a_receipt_that_records_its_volume_names_no_shard_on_the_stored_record() {
    let (store, mut provider) = issued_world();
    let made = first_created();
    let unnamed = provision_unnamed(&store, made);
    let mut writer = client(&store);
    let issued = writer.read::<Receipt>(Key::Replacement(sid())).unwrap();
    let created = Receipt {
        phase: Phase::Created(made),
        ..issued.value().clone()
    };
    writer.replace(&issued, created).unwrap();
    let returned = create(&store, &mut provider).map(|read| read.value().clone());
    assert_eq!(returned.as_ref().map(|record| record.shard), Ok(None));
    assert_eq!(returned.as_ref(), Ok(unnamed.value()));
    assert_eq!(&stored_volume(&store, made), unnamed.value());
    assert_eq!(
        (
            commits(&store, Key::Volume(made)),
            stored_format(&store, made)
        ),
        (1, 2),
        "the one create, which names no shard"
    );
    assert_eq!(stored_receipt(&store).phase, Phase::Created(made));
    assert_eq!(provider.created.len(), 1);
}

/// A decision for a later generation over an earlier generation's held receipt starts that generation's receipt from
/// its own evidence, open for an isolated loss; a decision for an earlier generation than the receipt's refuses the
/// successor write.
#[test]
fn a_later_generation_starts_its_own_receipt() {
    let store = world();
    bump(&store);
    let current = receipt_after(&store, 0).value().clone();
    let earlier = Receipt {
        request: Request {
            generation: shard_held(&store).generation,
            ..current.request
        },
        held: true,
        ..current.clone()
    };
    let later = Receipt {
        request: Request {
            generation: ShardGeneration::new(current.request.generation.get() + 1).unwrap(),
            ..current.request
        },
        ..current.clone()
    };
    for (stored_receipt, expected) in [
        (earlier, Ok(Phase::Open)),
        (
            later,
            Err(ReconcileError::Store(StoreError::Successor(
                crate::failover::records::SuccessorRule::State,
            ))),
        ),
    ] {
        let store = world();
        bump(&store);
        client(&store)
            .create(Key::Replacement(sid()), stored_receipt)
            .unwrap();
        let result = reconciler(&store)
            .replacement(&StandbyGate::qualified(), sid(), lost_active(), 0, layout())
            .map(|read| read.unwrap().value().phase);
        assert_eq!(result, expected);
    }
}

/// A flip from `E = 1` whose shard write is delayed past a standby's reads, which follow the flip's active mark on
/// the displaced volume, and applies before the standby's volume write. The attach and the enrollment each return
/// no witness once the shard record names another volume active, so the standby makes no attach request and no
/// Register on the displaced volume (admitted-set-enrollment-is-not-ownership: a standby's attach record and
/// enrollment wait for a page-0 fence of the shard record's generation; [`StandbyRecorded`] and [`enroll_standby`]
/// act on the shard's active volume). The same holds after an earlier flip that did not commit, which leaves the
/// displaced volume active, so the next flip leaves that volume's record unchanged.
#[test]
fn a_standby_write_across_a_committed_flip_returns_no_witness() {
    use crate::failover::poll::Holder;
    use crate::failover::reconcile::{StandbyRefusal, enroll_standby};
    let gate = StandbyGate::qualified();
    let active = record().active;
    let standby = Holder {
        volume: active,
        host: host(SPARE + 1),
        instance: crate::failover::sim::instance_of_host(host(SPARE + 1)),
    };
    let own = crate::failover::evidence_tests::pair(2, 1, 2);
    for (name, earlier_flip) in [
        ("one flip", false),
        ("after a flip that did not commit", true),
    ] {
        for enrollment in [false, true] {
            let (store, _) = spared();
            if earlier_flip {
                park(&store, FLIP_WRITE, Arm::Timeout { commit: false });
                assert_eq!(
                    reconciler(&store).flip(&gate, sid(), Target::of(&stored(&store).1)),
                    Err(ReconcileError::Store(StoreError::Unknown)),
                    "{name}"
                );
            }
            edit_volume(&store, active, |held| {
                held.enroll(
                    host(OWNER),
                    crate::failover::evidence_tests::pair(1, 1, 1),
                    &wide(),
                )
                .unwrap()
                .unwrap()
            });
            bump(&store);
            fence_page(&store, 0, (record().generation.get() << 32) | 2);
            if enrollment {
                reconciler(&store)
                    .record_standby(
                        &gate,
                        sid(),
                        active,
                        standby.host,
                        2,
                        &wide(),
                        &crate::failover::sim::binding(standby.host),
                    )
                    .unwrap();
            }
            // A displaced volume already active takes no active mark, so the flip's shard write comes one request
            // earlier.
            let flip_write = FLIP_WRITE - usize::from(earlier_flip);
            let marks = commits(&store, Key::Volume(active));
            park(&store, flip_write, Arm::Hold);
            assert_eq!(
                reconciler(&store).flip(&gate, sid(), Target::of(&stored(&store).1)),
                Err(ReconcileError::Store(StoreError::Unknown)),
                "{name}: the flip's shard write is parked"
            );
            assert_eq!(
                commits(&store, Key::Volume(active)),
                marks + usize::from(!earlier_flip),
                "{name}: the flip marks the displaced volume only when it is not yet active"
            );
            assert_eq!(stored(&store).1.active, active, "{name}");
            let racing = store.clone();
            let mut client = Client::open(
                AsReconciler(hooked(
                    &store,
                    Key::Volume(active),
                    Point::BeforeWrite,
                    move || {
                        racing.release();
                    },
                )),
                MemLog::default(),
            )
            .unwrap();
            let witnessed = if enrollment {
                enroll_standby(&gate, sid(), &standby, &wide(), &mut client, |_| {
                    Ok(standby_record(standby.instance.as_str(), own))
                })
                .map(|_| ())
                .map_err(|refusal| assert_eq!(refusal, StandbyRefusal::Tenure, "{name}"))
            } else {
                Reconciler::new(client)
                    .record_standby(
                        &gate,
                        sid(),
                        active,
                        standby.host,
                        2,
                        &wide(),
                        &crate::failover::sim::binding(standby.host),
                    )
                    .map(|_| ())
                    .map_err(|error| assert_eq!(error, ReconcileError::Conflict, "{name}"))
            };
            let shard = stored(&store).1;
            assert_ne!(shard.active, active, "{name}: the parked flip applied");
            assert!(
                witnessed.is_err(),
                "{name}, enrollment {enrollment}: a standby witness on {active:?} while the shard record names {:?} \
                 active at generation {} and page 0 holds no fence of it",
                shard.active,
                shard.generation.get()
            );
            assert_eq!(
                commits(&store, Key::Volume(active)),
                marks + usize::from(!earlier_flip) + 1,
                "{name}, enrollment {enrollment}: the refused step's volume write committed"
            );
            let written = stored_volume(&store, active);
            assert!(
                written.live(standby.host).is_some(),
                "{name}, enrollment {enrollment}: the displaced volume's record holds the standby's attach event"
            );
            assert_eq!(
                written.enrolled(standby.host),
                enrollment.then_some(own),
                "{name}, enrollment {enrollment}: the displaced volume's record holds the standby's pair exactly when \
                 the refused step is its enrollment"
            );
            let settled = commits(&store, Key::Volume(active));
            if enrollment {
                let mut retry =
                    Client::open(AsReconciler(store.clone()), MemLog::default()).unwrap();
                assert_eq!(
                    enroll_standby(&gate, sid(), &standby, &wide(), &mut retry, |_| {
                        panic!("a retry on the displaced volume refuses before persist")
                    }),
                    Err(StandbyRefusal::Tenure),
                    "{name}: the enrollment's retry"
                );
            } else {
                assert_eq!(
                    reconciler(&store).record_standby(
                        &gate,
                        sid(),
                        active,
                        standby.host,
                        2,
                        &wide(),
                        &crate::failover::sim::binding(standby.host)
                    ),
                    Err(ReconcileError::Conflict),
                    "{name}: the attach's retry"
                );
            }
            assert_eq!(
                commits(&store, Key::Volume(active)),
                settled,
                "{name}, enrollment {enrollment}: the retry of the refused step writes nothing"
            );
        }
    }
}

/// SHARD-BARRIER: after the first shard write-back times out, the binder retry finds the committed attach entry and
/// writes the shard record back, advancing the shard version past the version the parked loss flip expects, so that
/// flip's commit fails its version check.
#[test]
fn a_binder_retry_behind_a_lost_write_back_moves_the_shard_version_ahead_of_a_parked_flip() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let standby = host(SPARE + 1);
    let binding = crate::failover::sim::binding(standby);
    for commit in [false, true] {
        let (store, _) = spared();
        edit_volume(&store, active, |held| {
            held.enroll(
                host(OWNER),
                crate::failover::evidence_tests::pair(1, 1, 1),
                &wide(),
            )
            .unwrap()
            .unwrap()
        });
        bump(&store);
        fence_page(&store, 0, (record().generation.get() << 32) | 2);
        park(&store, FLIP_WRITE, Arm::Hold);
        assert_eq!(
            reconciler(&store).flip(&gate, sid(), Target::of(&stored(&store).1)),
            Err(ReconcileError::Store(StoreError::Unknown)),
            "commit {commit}: the flip's shard write is parked"
        );
        let inner = store.clone();
        let lost = hooked(&store, Key::Shard(sid()), Point::BeforeWrite, move || {
            inner.schedule(Arm::Timeout { commit });
        });
        let mut first =
            Reconciler::new(Client::open(AsReconciler(lost), MemLog::default()).unwrap());
        assert_eq!(
            first.record_standby(&gate, sid(), active, standby, 2, &wide(), &binding),
            Err(ReconcileError::Store(StoreError::Unknown)),
            "commit {commit}: the first call's write-back gets no reply"
        );
        assert!(
            stored_volume(&store, active).live(standby).is_some(),
            "commit {commit}: the first call's attach entry committed"
        );
        let shard_writes = commits(&store, Key::Shard(sid()));
        assert_eq!(
            reconciler(&store)
                .record_standby(&gate, sid(), active, standby, 2, &wide(), &binding)
                .map(drop),
            Ok(()),
            "commit {commit}: the retry finds its entry recorded"
        );
        store.release();
        assert_eq!(
            stored(&store).1.active,
            active,
            "commit {commit}: the parked flip commit lost its condition, so the witness's volume stays active"
        );
        assert_eq!(
            commits(&store, Key::Shard(sid())),
            shard_writes + 1,
            "commit {commit}: the retry's write-back is the one shard commit behind the first call"
        );
    }
}

/// SHARD-BARRIER: after the enrollment's shard write-back times out, the retry writes back only the shard record.
#[test]
fn an_enrollment_retry_behind_a_lost_write_back_writes_the_shard_back() {
    use crate::failover::evidence_tests::pair;
    use crate::failover::poll::Holder;
    use crate::failover::reconcile::{StandbyRefusal, enroll_standby};
    let gate = StandbyGate::qualified();
    let active = record().active;
    let standby = Holder {
        volume: active,
        host: host(SPARE),
        instance: crate::failover::sim::instance_of_host(host(SPARE)),
    };
    let own = pair(2, 1, 2);
    let local = |_| Ok(standby_record(standby.instance.as_str(), own));
    for commit in [false, true] {
        let store = activated();
        bump(&store);
        reconciler(&store)
            .record_standby(
                &gate,
                sid(),
                active,
                host(SPARE),
                2,
                &wide(),
                &crate::failover::sim::binding(host(SPARE)),
            )
            .unwrap();
        let inner = store.clone();
        let lost = hooked(&store, Key::Shard(sid()), Point::BeforeWrite, move || {
            inner.schedule(Arm::Timeout { commit });
        });
        let mut first = Client::open(AsReconciler(lost), MemLog::default()).unwrap();
        assert_eq!(
            enroll_standby(&gate, sid(), &standby, &wide(), &mut first, local),
            Err(StandbyRefusal::Write(StoreError::Unknown)),
            "commit {commit}: the enrollment's write-back gets no reply"
        );
        assert_eq!(
            stored_volume(&store, active).enrolled(host(SPARE)),
            Some(own),
            "commit {commit}: the enrollment committed"
        );
        let shard_writes = commits(&store, Key::Shard(sid()));
        let pairs = commits(&store, Key::Volume(active));
        assert_eq!(
            enroll_standby(&gate, sid(), &standby, &wide(), &mut client(&store), local),
            Ok(own),
            "commit {commit}: the retry finds the pair enrolled"
        );
        assert_eq!(
            (
                commits(&store, Key::Shard(sid())),
                commits(&store, Key::Volume(active))
            ),
            (shard_writes + 1, pairs),
            "commit {commit}: the retry writes the shard record back and no second enrollment"
        );
    }
}

/// The retirement step a case enters by.
#[derive(Debug, Clone, Copy)]
enum Step {
    Retire,
    RetireSpare,
}

impl Step {
    fn run(
        self,
        reconciler: &mut Reconciler<AsReconciler<Shared>, MemLog>,
        id: VolumeId,
        target: Target,
    ) -> Result<Retired, ReconcileError> {
        match self {
            Self::Retire => reconciler.retire(sid(), id),
            Self::RetireSpare => reconciler.retire_spare(sid(), &drop_request(sid(), id, target)),
        }
    }
}

/// [`world`] after another writer recorded its active volume in `state`; the shard record still names that volume
/// active.
fn active_volume_recorded(state: VolumeState) -> Shared {
    let store = world();
    edit_volume(&store, record().active, |held| VolumeRecord {
        state,
        ..held.clone()
    });
    store
}

/// Runs `step` for the active volume recorded in `state` and asserts the refusal, then that the shard record keeps
/// its commit count, version and value and the volume record its commit count and state, each read before the step.
fn settling_refuses_the_active_volume(step: Step, state: VolumeState) {
    let case = format!("{step:?} of a volume recorded {state:?}");
    let store = active_volume_recorded(state);
    let active = record().active;
    assert_eq!(
        stored_volume(&store, active).state,
        state,
        "{case}: the volume record"
    );
    let before = stored(&store);
    assert_eq!(before.1.active, active, "{case}: the shard names it active");
    let (shard, volume) = (
        commits(&store, Key::Shard(sid())),
        commits(&store, Key::Volume(active)),
    );

    let result = step.run(&mut reconciler(&store), active, Target::of(&before.1));
    assert_eq!(
        result.map(drop),
        Err(ReconcileError::Named),
        "{case}: the step refuses Named and returns no Retired witness"
    );
    assert_eq!(
        commits(&store, Key::Shard(sid())),
        shard,
        "{case}: no shard write"
    );
    assert_eq!(stored(&store), before, "{case}: the shard record stands");
    assert_eq!(
        commits(&store, Key::Volume(active)),
        volume,
        "{case}: no volume write"
    );
    assert_eq!(
        stored_volume(&store, active).state,
        state,
        "{case}: the volume record stands"
    );
}

/// `retire` of a volume whose record shows it retired reads the shard record and refuses [`ReconcileError::Named`]
/// ahead of the settling write while that record names the volume active, whatever shard the volume record names:
/// a [`Retired`] witness comes only from a shard write that names the volume in no role (RETIRED-IS-FINAL). The
/// refused step leaves the shard record and the volume record at the commit counts read before it.
#[test]
fn retire_refuses_a_retired_volume_the_shard_record_names_active() {
    settling_refuses_the_active_volume(Step::Retire, VolumeState::Retired);
}

/// A deleted volume takes the same path through `retire` as a retired one: the step refuses
/// [`ReconcileError::Named`] ahead of the settling write while the shard record names the volume active, and both
/// records keep their commit counts.
#[test]
fn retire_refuses_a_deleted_volume_the_shard_record_names_active() {
    settling_refuses_the_active_volume(Step::Retire, VolumeState::Deleted);
}

/// `retire_spare` judges a retired volume by its shard read ahead of the settling write, as it judges one short of
/// retired ahead of the spare's removal: it refuses [`ReconcileError::Named`] for the volume the shard record names
/// active, whatever shard the volume record names. Both records keep their commit counts.
#[test]
fn retire_spare_refuses_a_retired_volume_the_shard_record_names_active() {
    settling_refuses_the_active_volume(Step::RetireSpare, VolumeState::Retired);
}

/// `retire_spare` of a deleted volume the shard record names active refuses [`ReconcileError::Named`] at its
/// shard read, as for a retired one, and both records keep their commit counts.
#[test]
fn retire_spare_refuses_a_deleted_volume_the_shard_record_names_active() {
    settling_refuses_the_active_volume(Step::RetireSpare, VolumeState::Deleted);
}

/// For a volume in `Retired` or `Deleted` that the shard record names in no role and whose own record names the
/// shard, `retire` and `retire_spare` obtain the [`Retired`] witness by recommitting the same shard value. The
/// volume record retains its commit count and state.
#[test]
fn each_step_returns_its_witness_for_a_volume_the_shard_record_does_not_name() {
    let unnamed = vol("vol-0c");
    for step in [Step::Retire, Step::RetireSpare] {
        for state in [VolumeState::Retired, VolumeState::Deleted] {
            let case = format!("{step:?} of an unnamed volume recorded {state:?}");
            let store = world();
            attach(&mut reconciler(&store), unnamed, SPARE);
            edit_volume(&store, unnamed, |held| VolumeRecord {
                state,
                ..held.clone()
            });
            assert_eq!(
                stored_volume(&store, unnamed).state,
                state,
                "{case}: the volume record"
            );
            let before = stored(&store);
            assert_eq!(
                before.1,
                empty(),
                "{case}: the shard record names the volume in no role"
            );
            let (shard, volume) = (
                commits(&store, Key::Shard(sid())),
                commits(&store, Key::Volume(unnamed)),
            );

            let result = step.run(&mut reconciler(&store), unnamed, Target::of(&before.1));
            assert_eq!(
                result.map(drop),
                Ok(()),
                "{case}: the step returns its Retired witness"
            );
            assert_eq!(
                commits(&store, Key::Shard(sid())),
                shard + 1,
                "{case}: one shard write"
            );
            let after = stored(&store);
            assert_ne!(after.0, before.0, "{case}: the shard write is committed");
            assert_eq!(after.1, before.1, "{case}: the shard record's value stands");
            assert_eq!(
                commits(&store, Key::Volume(unnamed)),
                volume,
                "{case}: no volume write"
            );
            assert_eq!(
                stored_volume(&store, unnamed).state,
                state,
                "{case}: the volume record stands"
            );
        }
    }
}

/// The shard record `store` holds for `shard`, read without consuming a scheduled arm.
fn stored_shard(store: &Shared, shard: Shard) -> ShardRecord {
    let item = store.0.borrow().current(&Key::Shard(shard)).cloned();
    ShardRecord::decode(&item.unwrap().value).unwrap()
}

/// Shard 8, created with `vol-0f9` active and no spare, beside the shard of [`world`].
fn second_shard(store: &Shared) -> Shard {
    let other = Shard::new(8).unwrap();
    client(store)
        .create_shard(ShardRecord {
            shard: other,
            active: vol("vol-0f9"),
            ..empty()
        })
        .unwrap();
    other
}

/// A retirement of a volume under a shard, over a client that counts its requests; the tenure is the one the
/// stored record of that shard holds.
type RetireStep = fn(
    Client<crate::storage::store::sim::Counting<Shared>, MemLog>,
    Shard,
    VolumeId,
    Target,
) -> Result<(), ReconcileError>;

/// [`Reconciler::retire`].
const RETIRE: RetireStep = |client, shard, volume, _| {
    let retired = Reconciler::new(client).retire(shard, volume);
    retired.map(drop)
};

/// [`Reconciler::retire_spare`], for a request of the spare role at the shard record's tenure.
const RETIRE_SPARE: RetireStep = |client, shard, volume, target| {
    let retired = Reconciler::new(client).retire_spare(shard, &drop_request(shard, volume, target));
    retired.map(drop)
};

/// A planted retirement that makes the step's two reads, refuses `Named` as [`Reconciler::retire`] does, and writes
/// the retired state and the settling shard write whatever shard the volume record names.
const RETIRE_UNDER_ANY_SHARD: RetireStep = |mut writer, shard, volume, _| {
    let read = writer.read::<VolumeRecord>(Key::Volume(volume))?;
    let record = writer.read::<ShardRecord>(Key::Shard(shard))?;
    let retired = read.value().state >= VolumeState::Retired;
    let spare = (record.value().spare).is_some_and(|(spare, _)| spare == volume);
    if record.value().active == volume || (!retired && spare) {
        return Err(ReconcileError::Named);
    }
    if !retired {
        let next = VolumeRecord {
            state: VolumeState::Retired,
            ..read.value().clone()
        };
        writer.replace(&read, next)?;
    }
    let settled = ShardRecord {
        spare: record.value().spare.filter(|_| !spare),
        ..*record.value()
    };
    writer.replace(&record, settled)?;
    Ok(())
};

/// Runs `step` for `volume` under `shard` and returns its result and the reads and writes it made.
fn retirement(
    step: RetireStep,
    store: &Shared,
    shard: Shard,
    volume: VolumeId,
) -> (Result<(), ReconcileError>, (usize, usize)) {
    let (client, requests) = counting(store);
    let target = Target::of(&stored_shard(store, shard));
    (step(client, shard, volume, target), requests.seen())
}

/// Requires that `step` for `volume` under `given` refuses [`ReconcileError::ForeignVolume`] after its volume read
/// and its shard read and before any write: the volume record keeps its value, and it and the records of shard
/// [`sid`] and of shard `other` keep their commit counts.
fn refuses_a_foreign_volume(
    what: &str,
    store: &Shared,
    step: RetireStep,
    (given, other): (Shard, Shard),
    volume: VolumeId,
) {
    let keys = [Key::Volume(volume), Key::Shard(sid()), Key::Shard(other)];
    let before = keys.map(|key| commits(store, key));
    let held = stored_volume(store, volume);
    let (result, requests) = retirement(step, store, given, volume);
    assert_eq!(
        result,
        Err(ReconcileError::ForeignVolume),
        "{what}: the step's result"
    );
    assert_eq!(requests, (2, 0), "{what}: two reads and no write");
    assert_eq!(
        stored_volume(store, volume),
        held,
        "{what}: the volume record"
    );
    assert_eq!(
        keys.map(|key| commits(store, key)),
        before,
        "{what}: the commits of the volume record and of both shard records"
    );
}

fn retires_its_own_volume(
    what: &str,
    store: &Shared,
    step: RetireStep,
    other: Shard,
    (volume, reads): (VolumeId, usize),
) {
    let keys = [Key::Volume(volume), Key::Shard(sid()), Key::Shard(other)];
    let before = keys.map(|key| commits(store, key));
    assert_eq!(stored_volume(store, volume).shard, Some(sid()), "{what}");
    let active = Key::Volume(stored_shard(store, sid()).active);
    let passed = commits(store, active);
    let (result, requests) = retirement(step, store, sid(), volume);
    let passed = commits(store, active) - passed;
    assert_eq!(result, Ok(()), "{what}: the step's result");
    let made = (reads + passed, 2 + passed);
    assert_eq!(requests, made, "{what}: the step's reads and writes");
    assert_eq!(
        stored_volume(store, volume).state,
        VolumeState::Retired,
        "{what}"
    );
    assert_eq!(
        keys.map(|key| commits(store, key)),
        [before[0] + 1, before[1] + 1, before[2]],
        "{what}: one volume write and one write of its own shard's record"
    );
}

/// After shard 7 flips to its replacement, the records of the replacement, which shard 7 names active, and of the
/// volume the flip displaced both name shard 7. Shard 8's record names neither, and `step` under shard 8 refuses
/// each of them and writes nothing. Under shard 7 the same step retires the displaced volume.
fn a_retirement_refuses_a_volume_whose_record_names_another_shard(step: RetireStep) {
    let (store, _) = spared();
    let other = second_shard(&store);
    reconciler(&store)
        .flip(&StandbyGate::qualified(), sid(), Target::of(&empty()))
        .unwrap();
    let (active, displaced) = (vol("vol-0b"), record().active);
    assert_eq!(stored(&store).1.active, active);
    for (what, volume) in [
        ("the active replacement of shard 7 under shard 8", active),
        ("the volume shard 7 displaced under shard 8", displaced),
    ] {
        assert_eq!(stored_volume(&store, volume).shard, Some(sid()), "{what}");
        refuses_a_foreign_volume(what, &store, step, (other, other), volume);
    }
    assert_eq!(
        stored(&store).1.active,
        active,
        "shard 7 still names its replacement active"
    );
    retires_its_own_volume(
        "the volume shard 7 displaced under shard 7",
        &store,
        step,
        other,
        (displaced, 2),
    );
}

/// [`Reconciler::retire`] retires a volume only under the shard its record names (RETIRE-UNDER-NAMED-SHARD): a
/// record of another shard that does not name the volume is no evidence that no shard names it active.
#[test]
fn retire_refuses_a_volume_whose_record_names_another_shard() {
    a_retirement_refuses_a_volume_whose_record_names_another_shard(RETIRE);
}

/// The third case of [`Reconciler::retire_spare`], a volume its shard record names in no role, retires a volume
/// only under the shard its record names.
#[test]
fn retire_spare_refuses_a_volume_in_no_role_whose_record_names_another_shard() {
    a_retirement_refuses_a_volume_whose_record_names_another_shard(RETIRE_SPARE);
}

/// A volume whose record names no shard retires under no shard. The first volume of shard 7, which `provision`
/// recorded and shard 7's record names active, stays short of retired under shard 8, whose record names `vol-0f9`
/// active and no spare. A volume that no shard record names stays short of retired under shard 7, also once shard
/// 7's replacement receipt records it as created, the record a create leaves when its receipt read `Created`
/// before any write named the volume: the receipt does not stand in for the name. A volume provisioned with shard
/// 7 named on its record retires under shard 7.
fn a_retirement_refuses_a_volume_whose_record_names_no_shard(step: RetireStep) {
    let store = unnamed_world();
    let other = second_shard(&store);
    let active = record().active;
    let held = stored_volume(&store, active);
    assert!(held.state < VolumeState::Retired && held.shard.is_none());
    refuses_a_foreign_volume(
        "the first volume of shard 7 under shard 8",
        &store,
        step,
        (other, other),
        active,
    );
    assert_eq!(
        stored(&store).1.active,
        active,
        "the volume's own shard record still names it active"
    );

    let stray = vol("vol-0c");
    attach_unnamed(&store, stray, SPARE);
    refuses_a_foreign_volume(
        "a volume no shard record names",
        &store,
        step,
        (sid(), other),
        stray,
    );
    bump(&store);
    let open = receipt_after(&store, 0);
    let created = Receipt {
        phase: Phase::Created(stray),
        ..open.value().clone()
    };
    client(&store).replace(&open, created).unwrap();
    let returned = create(&store, &mut listing(stray)).unwrap();
    assert_eq!(
        (returned.value().volume, returned.value().shard),
        (stray, None),
        "a create over a receipt that records its volume returns that record and names no shard on it"
    );
    refuses_a_foreign_volume(
        "a volume the shard's receipt records as created",
        &store,
        step,
        (sid(), other),
        stray,
    );

    let own = vol("vol-0e");
    attach(&mut reconciler(&store), own, SPARE);
    retires_its_own_volume(
        "a volume provisioned for shard 7",
        &store,
        step,
        other,
        (own, 3),
    );
}

/// [`Reconciler::retire`] refuses a volume whose record names no shard, under another shard than the one that
/// names it active and under a shard whose receipt records it.
#[test]
fn retire_refuses_a_volume_whose_record_names_no_shard() {
    a_retirement_refuses_a_volume_whose_record_names_no_shard(RETIRE);
}

/// The third case of [`Reconciler::retire_spare`] refuses a volume whose record names no shard.
#[test]
fn retire_spare_refuses_a_volume_in_no_role_whose_record_names_no_shard() {
    a_retirement_refuses_a_volume_whose_record_names_no_shard(RETIRE_SPARE);
}

/// A volume recorded retired or deleted takes no settling write under a shard whose record names it in no role
/// unless its own record names that shard: one that names shard 7 refuses under shard 8, and one that names no
/// shard refuses under shard 7. Neither shard record gains a commit.
/// [`each_step_returns_its_witness_for_a_volume_the_shard_record_does_not_name`] holds the settling write of a
/// volume whose record names the step's shard.
fn a_retirement_refuses_a_retired_volume_whose_record_does_not_name_the_shard(step: RetireStep) {
    for state in [VolumeState::Retired, VolumeState::Deleted] {
        let store = world();
        let other = second_shard(&store);
        let (named, unnamed) = (vol("vol-0c"), vol("vol-0e"));
        attach(&mut reconciler(&store), named, SPARE);
        attach_unnamed(&store, unnamed, SPARE);
        for volume in [named, unnamed] {
            edit_volume(&store, volume, |held| VolumeRecord {
                state,
                ..held.clone()
            });
        }
        assert_eq!(stored_volume(&store, named).shard, Some(sid()));
        refuses_a_foreign_volume(
            &format!("a volume of shard 7 recorded {state:?} under shard 8"),
            &store,
            step,
            (other, other),
            named,
        );
        refuses_a_foreign_volume(
            &format!("a volume that names no shard recorded {state:?} under shard 7"),
            &store,
            step,
            (sid(), other),
            unnamed,
        );
    }
}

/// [`Reconciler::retire`] of a volume already retired makes its settling shard write, and returns its witness,
/// only under the shard the volume record names.
#[test]
fn retire_refuses_a_retired_volume_whose_record_does_not_name_the_shard() {
    a_retirement_refuses_a_retired_volume_whose_record_does_not_name_the_shard(RETIRE);
}

/// The first case of [`Reconciler::retire_spare`], for a volume its shard record names in no role, makes its
/// settling shard write only under the shard the volume record names.
#[test]
fn retire_spare_refuses_a_retired_volume_in_no_role_whose_record_does_not_name_the_shard() {
    a_retirement_refuses_a_retired_volume_whose_record_does_not_name_the_shard(RETIRE_SPARE);
}

/// Negative control for the check of a volume record that names another shard: under the planted retirement, shard
/// 8 retires the replacement that shard 7 names active.
#[test]
#[should_panic(expected = "the active replacement of shard 7 under shard 8: the step's result")]
fn negative_control_a_retirement_under_any_shard_retires_another_shard_s_active_volume() {
    a_retirement_refuses_a_volume_whose_record_names_another_shard(RETIRE_UNDER_ANY_SHARD);
}

/// Negative control for the check of a volume record that names no shard: under the planted retirement, shard 8
/// retires the first volume of shard 7, which shard 7 names active.
#[test]
#[should_panic(expected = "the first volume of shard 7 under shard 8: the step's result")]
fn negative_control_a_retirement_under_any_shard_retires_a_volume_whose_record_names_no_shard() {
    a_retirement_refuses_a_volume_whose_record_names_no_shard(RETIRE_UNDER_ANY_SHARD);
}

/// Negative control for the check on a volume already retired: under the planted retirement, shard 8 makes its
/// settling write for a retired volume of shard 7.
#[test]
#[should_panic(expected = "a volume of shard 7 recorded Retired under shard 8: the step's result")]
fn negative_control_a_retirement_under_any_shard_settles_another_shard_s_retired_volume() {
    a_retirement_refuses_a_retired_volume_whose_record_does_not_name_the_shard(
        RETIRE_UNDER_ANY_SHARD,
    );
}

/// [`Reconciler::retire`] judges a volume recorded retired by the volume's own record, also where its shard record
/// names the volume spare: a retired spare whose record names no shard keeps its slot and takes no write.
/// [`held_retired_write_is_settled_by_its_retry`] holds the retry that clears a retired spare whose record names
/// the shard, and [`retire_spare_clears_a_retired_spare_whatever_shard_its_record_names`] verifies that
/// `retire_spare` clears the shard's spare slot when the volume record has state `VolumeState::Retired` and
/// `shard` is `None`.
#[test]
fn retire_refuses_a_retired_spare_whose_record_names_no_shard() {
    let store = world();
    let other = second_shard(&store);
    let spare = vol("vol-0b");
    attach_unnamed(&store, spare, SPARE);
    name_spare(&store, sid(), spare, SPARE);
    edit_volume(&store, spare, |held| VolumeRecord {
        state: VolumeState::Retired,
        ..held.clone()
    });
    refuses_a_foreign_volume(
        "a retired spare that names no shard",
        &store,
        RETIRE,
        (sid(), other),
        spare,
    );
    assert_eq!(stored(&store).1.spare, Some((spare, host(SPARE))));
}

/// [`Reconciler::retire_spare`] returns [`ReconcileError::ForeignVolume`] for a spare that its shard record names
/// and whose volume record has `shard` set to `None`. The spare keeps its slot.
#[test]
fn retire_spare_refuses_a_spare_whose_record_names_no_shard() {
    let store = world();
    let other = second_shard(&store);
    let spare = vol("vol-0b");
    attach_unnamed(&store, spare, SPARE);
    name_spare(&store, sid(), spare, SPARE);
    let stale = Target::of(&stored(&store).1);
    bump(&store);
    for (what, named) in [("no shard", None), ("shard 8", Some(other))] {
        if named.is_some() {
            edit_volume(&store, spare, |held| VolumeRecord {
                shard: named,
                ..held.clone()
            });
        }
        let (client, requests) = counting(&store);
        assert_eq!(
            RETIRE_SPARE(client, sid(), spare, stale),
            Err(ReconcileError::Stale),
            "a stale request for a spare whose record names {what}"
        );
        assert_eq!(requests.seen(), (2, 0), "a stale request: {what}");
        refuses_a_foreign_volume(
            &format!("a spare of shard 7 whose record names {what}"),
            &store,
            RETIRE_SPARE,
            (sid(), other),
            spare,
        );
    }
    assert_eq!(
        stored(&store).1.spare,
        Some((spare, host(SPARE))),
        "the refused spare keeps its slot"
    );
}

/// Shard 8 names shard 7's first volume as its spare with either `OWNER` or `SPARE` as the holder. The volume
/// record has `shard` set to `None` and shard 7's record names the volume active. `step` under shard 8 returns
/// [`ReconcileError::ForeignVolume`]: shard 7's record still names the volume active, and shard 8's record keeps
/// its spare slot.
fn a_spare_removal_refuses_a_first_volume_that_another_shard_names_spare(step: RetireStep) {
    for holder in [OWNER, SPARE] {
        let store = unnamed_world();
        let other = second_shard(&store);
        let first = record().active;
        name_spare(&store, other, first, holder);
        let held = stored_volume(&store, first);
        assert_eq!((held.state, held.shard), (VolumeState::Fresh, None));
        assert_eq!(stored(&store).1.active, first);
        refuses_a_foreign_volume(
            "shard 7's first volume as shard 8's spare",
            &store,
            step,
            (other, other),
            first,
        );
        assert_eq!(
            stored(&store).1.active,
            first,
            "shard 7 still names its first volume active"
        );
        assert_eq!(
            stored_shard(&store, other).spare,
            Some((first, host(holder))),
            "shard 8 keeps its spare slot"
        );
    }
}

/// [`Reconciler::retire_spare`] under shard 8 returns [`ReconcileError::ForeignVolume`] for the first volume of
/// shard 7, which shard 8's record names spare and shard 7's record names active.
#[test]
fn retire_spare_refuses_a_first_volume_that_another_shard_names_spare() {
    a_spare_removal_refuses_a_first_volume_that_another_shard_names_spare(RETIRE_SPARE);
}

/// A world in which a flip that named its shard on its spare would then fail: the fault the world plants, and the
/// result of that flip.
type FailingFlip = (&'static str, fn(&Shared, Shard, VolumeId));

/// The three ways a flip fails behind its volume-record writes: its shard write times out with no commit, the
/// shard's receipt holds the spare as the volume its create returned, and the owner's bump commits between the
/// flip's shard read and its shard write.
const FAILING_FLIPS: [FailingFlip; 3] = [
    ("a shard write that times out", |store, _, _| {
        park(store, FLIP_WRITE, Arm::Timeout { commit: false });
    }),
    ("a receipt that holds the spare", |store, shard, spare| {
        let record = stored_shard(store, shard);
        let held = Receipt {
            request: Request {
                shard,
                generation: ShardGeneration::new(record.generation.get() + 1).unwrap(),
                ..crate::failover::loss::tests::receipt().request
            },
            phase: Phase::Created(spare),
            held: true,
            ..crate::failover::loss::tests::receipt()
        };
        client(store).create(Key::Replacement(shard), held).unwrap();
    }),
    ("a bump behind the flip's shard read", |store, shard, _| {
        let mut owner = client(store);
        let read = owner.read::<ShardRecord>(Key::Shard(shard)).unwrap();
        owner.bump(&read).unwrap();
        store.schedule(Arm::StaleRead);
    }),
];

/// Shard 8's spare slot names shard 7's first volume under `OWNER`, and the volume's record names no shard. In
/// each world of [`FAILING_FLIPS`] a flip of shard 8 refuses [`ReconcileError::ForeignVolume`] after its shard read
/// and the spare's read, before any write, so the volume's record keeps its value and names no shard.
/// [`Reconciler::retire_spare`] under shard 8 then refuses `ForeignVolume` in two reads and no write: the volume
/// stays fresh, shard 7's record names it active and shard 8's record keeps its spare slot.
#[test]
fn a_flip_leaves_no_name_on_another_shard_s_first_volume_and_the_removal_refuses_it() {
    for (what, fault) in FAILING_FLIPS {
        let store = unnamed_world();
        let other = extra_shard(&store, 1);
        let first = record().active;
        name_spare(&store, other, first, OWNER);
        let second = stored_shard(&store, other);
        let unnamed = stored_volume(&store, first);
        assert_eq!((unnamed.state, unnamed.shard), (VolumeState::Fresh, None));
        let written = commits(&store, Key::Volume(first));
        fault(&store, other, first);
        let (counted, requests) = counting(&store);
        let flipped = FLIP(counted, other, Target::of(&second));
        assert_eq!(
            flipped,
            Err(ReconcileError::ForeignVolume),
            "{what}: shard 8's flip"
        );
        assert_eq!(
            requests.seen(),
            (2, 0),
            "{what}: shard 8's flip makes two reads and no write"
        );
        assert_eq!(
            (
                stored_volume(&store, first),
                commits(&store, Key::Volume(first))
            ),
            (unnamed.clone(), written),
            "{what}: the volume record after the refused flip"
        );
        assert_eq!(
            stored(&store).1.active,
            first,
            "{what}: shard 7's active volume"
        );
        let current = Target::of(&stored_shard(&store, other));
        let removal = Reconciler::new(client(&store))
            .retire_spare(other, &drop_request(other, first, current))
            .map(drop);
        assert_eq!(
            removal,
            Err(ReconcileError::ForeignVolume),
            "{what}: the removal under shard 8"
        );
        assert_eq!(
            (
                stored_volume(&store, first),
                commits(&store, Key::Volume(first)),
                stored(&store).1.active,
                stored_shard(&store, other).spare
            ),
            (unnamed, written, first, Some((first, host(OWNER)))),
            "{what}: the volume record, shard 7's active volume and shard 8's spare slot"
        );
    }
}

/// [`Reconciler::retire_spare`] returns [`ReconcileError::Conflict`] for a named spare in `Provisioning` while the
/// shard's create receipt reads `Issued`. After the create's retry records the volume in the receipt, the same
/// call removes and retires the spare.
#[test]
fn retire_spare_refuses_a_named_spare_of_an_issued_create() {
    let (store, mut provider) = create_in_flight();
    let made = first_created();
    name_spare(&store, sid(), made, SPARE);
    let slot = Some((made, host(SPARE)));
    let before = retirement_commits(&store, made);
    let (held, issued) = (stored_volume(&store, made), stored_receipt(&store));
    assert_eq!(held.state, VolumeState::Provisioning);
    for repeat in 0..2 {
        let (result, requests) = retirement(RETIRE_SPARE, &store, sid(), made);
        assert_eq!(
            result,
            Err(ReconcileError::Conflict),
            "repeat {repeat}: the step's result"
        );
        assert_eq!(
            requests,
            (3, 0),
            "repeat {repeat}: three reads and no write"
        );
        assert_eq!(
            (
                stored_volume(&store, made),
                stored_receipt(&store),
                stored(&store).1.spare
            ),
            (held.clone(), issued.clone(), slot),
            "repeat {repeat}: the volume record, the receipt and the spare slot"
        );
        assert_eq!(
            retirement_commits(&store, made),
            before,
            "repeat {repeat}: the commits of the volume record, the shard record and the receipt"
        );
    }
    let retried = create(&store, &mut provider).map(|read| read.value().clone());
    assert_eq!(retried, Ok(held), "the create's retry");
    assert_eq!(stored_receipt(&store).phase, Phase::Created(made));
    let (result, requests) = retirement(RETIRE_SPARE, &store, sid(), made);
    assert_eq!(
        result,
        Ok(()),
        "the removal once the receipt records the volume"
    );
    assert_eq!(
        requests,
        (4, 5),
        "four reads, the active volume's write-back, the receipt's fence and three writes"
    );
    assert_eq!(
        (stored_volume(&store, made).state, stored(&store).1.spare),
        (VolumeState::Retired, None)
    );
}

#[test]
fn retire_spare_removes_a_fresh_named_spare_beside_an_issued_receipt() {
    let (store, _) = issued_world();
    let spare = vol("vol-0b");
    attach(&mut reconciler(&store), spare, SPARE);
    name_spare(&store, sid(), spare, SPARE);
    assert_eq!(stored_volume(&store, spare).state, VolumeState::Fresh);
    assert_eq!(stored_receipt(&store).phase, Phase::Issued);
    let (result, requests) = retirement(RETIRE_SPARE, &store, sid(), spare);
    assert_eq!(result, Ok(()));
    assert_eq!(requests, (4, 4));
    assert_eq!(
        (stored_volume(&store, spare).state, stored(&store).1.spare),
        (VolumeState::Retired, None)
    );
    assert_eq!(stored_receipt(&store).phase, Phase::Issued);
}

/// The negative control shows that accepting `shard: None` lets one shard retire another shard's first volume.
const REMOVE_A_SPARE_THAT_NAMES_NO_SHARD: RetireStep = |mut writer, shard, volume, target| {
    let read = writer.read::<VolumeRecord>(Key::Volume(volume))?;
    let record = writer.read::<ShardRecord>(Key::Shard(shard))?;
    if record.value().active == volume {
        return Err(ReconcileError::Named);
    }
    if (read.value().shard).is_some_and(|named| named != shard) {
        return Err(ReconcileError::ForeignVolume);
    }
    let removed = writer.retire(&record, &drop_request(shard, volume, target))?;
    let next = VolumeRecord {
        state: VolumeState::Retired,
        ..read.value().clone()
    };
    writer.replace(&read, next)?;
    writer.replace(&removed, *removed.value())?;
    Ok(())
};

/// Negative control for the refusal of a named spare whose volume record has `shard` set to `None`: under
/// [`REMOVE_A_SPARE_THAT_NAMES_NO_SHARD`], shard 8 retires the first volume of shard 7.
#[test]
#[should_panic(expected = "shard 7's first volume as shard 8's spare: the step's result")]
fn negative_control_a_spare_removal_that_passes_no_name_retires_another_shard_s_first_volume() {
    for holder in [OWNER, SPARE] {
        let store = unnamed_world();
        let other = second_shard(&store);
        let first = record().active;
        name_spare(&store, other, first, holder);
        let (planted, _) = retirement(REMOVE_A_SPARE_THAT_NAMES_NO_SHARD, &store, other, first);
        assert_eq!(planted, Ok(()), "the planted removal under holder {holder}");
        assert_eq!(
            (
                stored_volume(&store, first).state,
                stored(&store).1.active,
                stored_shard(&store, other).spare
            ),
            (VolumeState::Retired, first, None),
            "the records after the planted removal under holder {holder}"
        );
    }
    a_spare_removal_refuses_a_first_volume_that_another_shard_names_spare(
        REMOVE_A_SPARE_THAT_NAMES_NO_SHARD,
    );
}

/// For a `Retired` or `Deleted` spare, [`Reconciler::retire_spare`] clears the supplied shard's `spare` slot even
/// when `VolumeRecord::shard` is `None` or names another shard. The call writes only the supplied shard's record.
#[test]
fn retire_spare_clears_a_retired_spare_whatever_shard_its_record_names() {
    for state in [VolumeState::Retired, VolumeState::Deleted] {
        let store = world();
        let other = second_shard(&store);
        let (unnamed, named) = (vol("vol-0b"), vol("vol-0c"));
        attach_unnamed(&store, unnamed, SPARE);
        attach(&mut reconciler(&store), named, SPARE);
        for volume in [unnamed, named] {
            edit_volume(&store, volume, |held| VolumeRecord {
                state,
                ..held.clone()
            });
        }
        name_spare(&store, sid(), unnamed, SPARE);
        name_spare(&store, other, named, SPARE);
        assert_eq!(stored_volume(&store, unnamed).shard, None, "{state:?}");
        assert_eq!(stored_volume(&store, named).shard, Some(sid()), "{state:?}");
        for (what, given, kept, volume, writes) in [
            ("names no shard, under shard 7", sid(), other, unnamed, 2),
            ("names shard 7, under shard 8", other, sid(), named, 1),
        ] {
            let keys = [Key::Volume(volume), Key::Shard(given), Key::Shard(kept)];
            let before = keys.map(|key| commits(&store, key));
            let held = stored_volume(&store, volume);
            let (result, requests) = retirement(RETIRE_SPARE, &store, given, volume);
            assert_eq!(result, Ok(()), "{state:?}, {what}: the step's result");
            assert_eq!(
                requests,
                (3, writes),
                "{state:?}, {what}: the settling write, behind that of a recorded active volume"
            );
            assert_eq!(
                keys.map(|key| commits(&store, key)),
                [before[0], before[1] + 1, before[2]],
                "{state:?}, {what}: one write of the given shard's record"
            );
            assert_eq!(
                stored_volume(&store, volume),
                held,
                "{state:?}, {what}: the volume record"
            );
            assert_eq!(
                stored_shard(&store, given).spare,
                None,
                "{state:?}, {what}: the spare slot"
            );
        }
    }
}

/// Shard 7's spare slot names a `Retired` volume whose record has `shard` set to `None`. The settling shard write
/// of [`Reconciler::retire_spare`] commits and its reply times out, so the call returns
/// `Err(ReconcileError::Store(StoreError::Unknown))`. The retry reads an empty slot and returns
/// `Err(ReconcileError::ForeignVolume)` with zero writes.
#[test]
fn a_retired_unnamed_spare_s_settling_write_is_not_replayed_after_a_lost_reply() {
    let store = world();
    let spare = vol("vol-0b");
    attach_unnamed(&store, spare, SPARE);
    edit_volume(&store, spare, |held| VolumeRecord {
        state: VolumeState::Retired,
        ..held.clone()
    });
    name_spare(&store, sid(), spare, SPARE);
    let held = stored_volume(&store, spare);
    park(&store, SPARE_RETIRED_SETTLE, Arm::Timeout { commit: true });
    let (first, requests) = retirement(RETIRE_SPARE, &store, sid(), spare);
    assert_eq!(
        first,
        Err(ReconcileError::Store(StoreError::Unknown)),
        "the call whose settling write lost its reply"
    );
    assert_eq!(
        requests,
        (3, 2),
        "the call whose settling write lost its reply"
    );
    assert_eq!(stored(&store).1.spare, None, "the settling write committed");
    let (retry, requests) = retirement(RETIRE_SPARE, &store, sid(), spare);
    assert_eq!(retry, Err(ReconcileError::ForeignVolume), "the retry");
    assert_eq!(requests, (2, 0), "the retry");
    assert_eq!(stored_volume(&store, spare), held, "the volume record");
}

/// [`Reconciler::judge_spare`] issues four reads when the shard record names the spare and the spare's volume record
/// names the shard. [`Reconciler::retire_judged`] then issues four writes for a spare that the shard's receipt leaves
/// unrecorded.
#[test]
fn judge_spare_writes_nothing_for_a_named_spare() {
    let unrecorded = {
        let (store, _) = spared();
        (store, vol("vol-0b"), Target::of(&empty()), [1, 2, 0, 1])
    };
    let recorded = {
        let store = world();
        bump(&store);
        receipt_after(&store, 0);
        let made = create(&store, &mut Provisioner::default()).unwrap();
        let made = made.value().volume;
        let target = Target::of(&shard_held(&store));
        let attached = reconciler(&store)
            .record_attach(made, host(SPARE), ERA)
            .unwrap();
        reconciler(&store)
            .add_spare(sid(), target, &attached)
            .unwrap();
        assert_eq!(stored_receipt(&store).phase, Phase::Created(made));
        (store, made, target, [1, 2, 1, 1])
    };
    for (store, spare, target, writes) in [unrecorded, recorded] {
        let request = drop_request(sid(), spare, target);
        let keys = [
            Key::Volume(spare),
            Key::Shard(sid()),
            Key::Replacement(sid()),
            Key::Volume(record().active),
        ];
        let before = keys.map(|key| commits(&store, key));
        let held = stored_volume(&store, spare);
        assert_eq!(held.shard, Some(sid()));
        assert_eq!(stored(&store).1.spare, Some((spare, host(SPARE))));
        let (client, requests) = counting(&store);
        let mut reconciler = Reconciler::new(client);
        let Ok(judged) = reconciler.judge_spare(sid(), &request) else {
            panic!("judge_spare refuses the spare {spare:?}");
        };
        assert_eq!(requests.seen(), (4, 0), "judge_spare: four reads");
        assert_eq!(
            keys.map(|key| commits(&store, key)),
            before,
            "judge_spare: the commits of the volume, the shard and the receipt"
        );
        assert_eq!(stored_volume(&store, spare), held, "judge_spare");
        assert_eq!(
            stored(&store).1.spare,
            Some((spare, host(SPARE))),
            "judge_spare"
        );
        let retired = reconciler.retire_judged(judged);
        assert_eq!(retired.map(drop), Ok(()), "retire_judged");
        let made: usize = writes.iter().sum();
        assert_eq!(
            requests.seen(),
            (4, made),
            "retire_judged: its writes and no read"
        );
        assert_eq!(
            keys.map(|key| commits(&store, key)),
            [
                before[0] + writes[0],
                before[1] + writes[1],
                before[2] + writes[2],
                before[3] + writes[3]
            ],
            "retire_judged"
        );
        assert_eq!(
            (stored_volume(&store, spare).state, stored(&store).1.spare),
            (VolumeState::Retired, None),
            "retire_judged"
        );
    }
}

/// A naming of a volume, held by a host, as the spare of a shard's tenure, over a client that counts its requests.
type NameStep = fn(
    Client<crate::storage::store::sim::Counting<Shared>, MemLog>,
    Shard,
    Target,
    &AttachRecorded,
    (VolumeId, Host),
) -> Result<(), ReconcileError>;

/// [`Reconciler::add_spare`].
const ADD_SPARE: NameStep = |client, shard, target, attached, _| {
    let named = Reconciler::new(client).add_spare(shard, target, attached);
    named.map(drop)
};

/// A planted naming that makes the step's reads and its `Stale`, `Conflict` and `Held` refusals as
/// [`Reconciler::add_spare`] does, and writes the spare slot whatever shard the volume record names.
const NAME_UNDER_ANY_SHARD: NameStep = |mut writer, shard, target, _, spare| {
    let read = writer.read::<ShardRecord>(Key::Shard(shard))?;
    if Target::of(read.value()) != target {
        return Err(ReconcileError::Stale);
    }
    let held = read.value().spare;
    if read.value().active == spare.0 || held.is_some_and(|current| current != spare) {
        return Err(ReconcileError::Conflict);
    }
    let candidate = writer.read::<VolumeRecord>(Key::Volume(spare.0))?;
    if !crate::failover::reconcile::unused(candidate.value(), spare.1) {
        return Err(ReconcileError::Conflict);
    }
    if held == Some(spare) {
        return Ok(());
    }
    match writer.read::<Receipt>(Key::Replacement(shard)) {
        Err(StoreError::Absent) => {}
        receipt => {
            let receipt = receipt?;
            if receipt.value().held && receipt.value().phase == Phase::Created(spare.0) {
                return Err(ReconcileError::Held);
            }
        }
    }
    let next = ShardRecord {
        spare: Some(spare),
        ..*read.value()
    };
    writer.replace(&read, next)?;
    Ok(())
};

/// Runs `step` to name `spare`, whose attach to its host `attached` witnesses, the spare of `shard` at the tenure the
/// stored record of that shard holds, and returns its result and the reads and writes it made.
fn naming(
    step: NameStep,
    store: &Shared,
    shard: Shard,
    attached: &AttachRecorded,
    spare: (VolumeId, u64),
) -> (Result<(), ReconcileError>, (usize, usize)) {
    let (client, requests) = counting(store);
    let target = Target::of(&stored_shard(store, shard));
    let named = step(client, shard, target, attached, (spare.0, host(spare.1)));
    (named, requests.seen())
}

/// Requires that `step` for `spare` under `given` refuses [`ReconcileError::ForeignVolume`] after its shard read and
/// its volume read, before its receipt read and any write: the volume record keeps its value, the record of `given`
/// keeps its spare slot, and the volume record and the records of shard [`sid`] and of shard `other` keep their
/// commit counts.
fn refuses_to_name_a_foreign_volume(
    what: &str,
    store: &Shared,
    step: NameStep,
    (given, other): (Shard, Shard),
    attached: &AttachRecorded,
    spare: (VolumeId, u64),
) {
    let keys = [Key::Volume(spare.0), Key::Shard(sid()), Key::Shard(other)];
    let before = keys.map(|key| commits(store, key));
    let held = stored_volume(store, spare.0);
    let slot = stored_shard(store, given).spare;
    let (result, requests) = naming(step, store, given, attached, spare);
    assert_eq!(
        result,
        Err(ReconcileError::ForeignVolume),
        "{what}: the step's result"
    );
    assert_eq!(requests, (2, 0), "{what}: two reads and no write");
    assert_eq!(
        stored_volume(store, spare.0),
        held,
        "{what}: the volume record"
    );
    assert_eq!(
        stored_shard(store, given).spare,
        slot,
        "{what}: the spare slot of the given shard"
    );
    assert_eq!(
        keys.map(|key| commits(store, key)),
        before,
        "{what}: the commits of the volume record and of both shard records"
    );
}

/// Requires that `step` names `spare`, whose record names shard [`sid`] and which that shard's record names in no
/// role, the spare of that shard in three reads and one write: one commit of the shard's record, whose spare slot
/// then holds it. The volume record and the record of shard `other` keep their commit counts.
fn names_its_own_volume(
    what: &str,
    store: &Shared,
    step: NameStep,
    other: Shard,
    attached: &AttachRecorded,
    spare: (VolumeId, u64),
) {
    let keys = [Key::Volume(spare.0), Key::Shard(sid()), Key::Shard(other)];
    let before = keys.map(|key| commits(store, key));
    assert_eq!(stored_volume(store, spare.0).shard, Some(sid()), "{what}");
    let (result, requests) = naming(step, store, sid(), attached, spare);
    assert_eq!(result, Ok(()), "{what}");
    assert_eq!(requests, (3, 1), "{what}");
    assert_eq!(
        stored_shard(store, sid()).spare,
        Some((spare.0, host(spare.1))),
        "{what}"
    );
    assert_eq!(
        keys.map(|key| commits(store, key)),
        [before[0], before[1] + 1, before[2]],
        "{what}: one write of its own shard's record"
    );
}

/// Two shards do not name one volume spare: a replacement provisioned for shard 7, whose record names shard 7, is
/// refused under shard 8 and named under shard 7. It is refused under shard 8 again while shard 7 names it spare,
/// and once shard 7's flip made it active, when its record still reads unused.
fn a_naming_refuses_a_volume_whose_record_names_another_shard(step: NameStep) {
    let store = world();
    let other = extra_shard(&store, 1);
    let spare = (vol("vol-0b"), SPARE);
    let attached = attach(&mut reconciler(&store), spare.0, spare.1);
    assert_eq!(stored_volume(&store, spare.0).shard, Some(sid()));
    refuses_to_name_a_foreign_volume(
        "a replacement of shard 7 under shard 8",
        &store,
        step,
        (other, other),
        &attached,
        spare,
    );
    names_its_own_volume(
        "a replacement of shard 7 under shard 7",
        &store,
        step,
        other,
        &attached,
        spare,
    );
    refuses_to_name_a_foreign_volume(
        "the spare of shard 7 under shard 8",
        &store,
        step,
        (other, other),
        &attached,
        spare,
    );
    reconciler(&store)
        .flip(&StandbyGate::qualified(), sid(), Target::of(&empty()))
        .unwrap();
    assert_eq!(stored(&store).1.active, spare.0);
    refuses_to_name_a_foreign_volume(
        "the active replacement of shard 7 under shard 8",
        &store,
        step,
        (other, other),
        &attached,
        spare,
    );
}

/// [`Reconciler::add_spare`] names a volume spare only under the shard its record names (NAME-UNDER-NAMED-SHARD):
/// an unused record is no evidence that no other shard names the volume.
#[test]
fn add_spare_refuses_a_volume_whose_record_names_another_shard() {
    a_naming_refuses_a_volume_whose_record_names_another_shard(ADD_SPARE);
}

/// A volume whose record names no shard is named spare under no shard. The first volume of shard 8, which
/// `provision` recorded and shard 8's record names active, is refused under shard 7. A volume that no shard record
/// names is refused under shard 7, also once shard 7's replacement receipt records it as created, the record a
/// create leaves when its receipt read `Created` before any write named the volume: the receipt does not stand in
/// for the name. A volume provisioned with shard 7 named on its record is named under shard 7.
fn a_naming_refuses_a_volume_whose_record_names_no_shard(step: NameStep) {
    let store = world();
    let other = extra_shard(&store, 1);
    let first = (vol("vol-0d1"), OWNER);
    let attached = reconciler(&store).record_attach(first.0, host(first.1), ERA);
    let held = stored_volume(&store, first.0);
    assert!(held.shard.is_none() && stored_shard(&store, other).active == first.0);
    refuses_to_name_a_foreign_volume(
        "the first volume of shard 8 under shard 7",
        &store,
        step,
        (sid(), other),
        &attached.unwrap(),
        first,
    );

    let stray = (vol("vol-0c"), SPARE);
    let attached = attach_unnamed(&store, stray.0, stray.1);
    refuses_to_name_a_foreign_volume(
        "a volume no shard record names",
        &store,
        step,
        (sid(), other),
        &attached,
        stray,
    );
    bump(&store);
    let open = receipt_after(&store, 0);
    let created = Receipt {
        phase: Phase::Created(stray.0),
        ..open.value().clone()
    };
    client(&store).replace(&open, created).unwrap();
    let returned = create(&store, &mut listing(stray.0)).unwrap();
    assert_eq!(
        (returned.value().volume, returned.value().shard),
        (stray.0, None),
        "a create over a receipt that records its volume returns that record and names no shard on it"
    );
    refuses_to_name_a_foreign_volume(
        "a volume the shard's receipt records as created",
        &store,
        step,
        (sid(), other),
        &attached,
        stray,
    );

    let own = (vol("vol-0e"), SPARE);
    let attached = attach(&mut reconciler(&store), own.0, own.1);
    names_its_own_volume(
        "a volume provisioned for shard 7",
        &store,
        step,
        other,
        &attached,
        own,
    );
}

/// [`Reconciler::add_spare`] refuses a volume whose record names no shard: another shard's first volume, and a
/// volume its own shard's receipt records.
#[test]
fn add_spare_refuses_a_volume_whose_record_names_no_shard() {
    a_naming_refuses_a_volume_whose_record_names_no_shard(ADD_SPARE);
}

/// Negative control for the check of a volume record that names another shard: under the planted naming, shard 8
/// names a replacement of shard 7 its spare.
#[test]
#[should_panic(expected = "a replacement of shard 7 under shard 8: the step's result")]
fn negative_control_a_naming_under_any_shard_names_another_shard_s_replacement() {
    a_naming_refuses_a_volume_whose_record_names_another_shard(NAME_UNDER_ANY_SHARD);
}

/// Negative control for the check of a volume record that names no shard: under the planted naming, shard 7 names
/// the volume that shard 8 names active its spare.
#[test]
#[should_panic(expected = "the first volume of shard 8 under shard 7: the step's result")]
fn negative_control_a_naming_under_any_shard_names_a_volume_whose_record_names_no_shard() {
    a_naming_refuses_a_volume_whose_record_names_no_shard(NAME_UNDER_ANY_SHARD);
}

/// [`Reconciler::add_spare`] judges the volume record's shard only for a spare it would write: a shard record that
/// already names the volume spare returns as it is, in two reads and no write, where the volume's record names no
/// shard and where it names another shard.
/// [`a_flip_refuses_a_spare_whose_record_names_another_shard_before_any_write`] holds the flip that then refuses
/// the second, and [`a_flip_refuses_a_spare_whose_record_names_no_shard_before_any_write`] the flip that refuses
/// the first.
#[test]
fn add_spare_returns_a_shard_record_that_already_names_the_spare_whatever_shard_its_record_names() {
    let other = Shard::new(sid().get() + 1);
    for (what, shard) in [("no shard", None), ("another shard", other)] {
        let store = world();
        let spare = (vol("vol-0b"), SPARE);
        let attached = attach_unnamed(&store, spare.0, spare.1);
        edit_volume(&store, spare.0, |held| VolumeRecord {
            shard,
            ..held.clone()
        });
        name_spare(&store, sid(), spare.0, spare.1);
        let keys = [Key::Volume(spare.0), Key::Shard(sid())];
        let before = keys.map(|key| commits(&store, key));
        let (result, requests) = naming(ADD_SPARE, &store, sid(), &attached, spare);
        assert_eq!(result, Ok(()), "a spare whose record names {what}");
        assert_eq!(requests, (2, 0), "a spare whose record names {what}");
        assert_eq!(
            keys.map(|key| commits(&store, key)),
            before,
            "a spare whose record names {what}"
        );
        assert_eq!(
            (stored(&store).1.spare, stored_volume(&store, spare.0).shard),
            (Some((spare.0, host(spare.1))), shard),
            "a spare whose record names {what}"
        );
    }
}

/// Two shards cannot both name and activate one volume. Shard 7 and shard 8 each run `add_spare` and then `flip`
/// for `vol-0b`, a replacement provisioned for shard 7. Shard 7 names it and flips to it. Shard 8's naming is
/// refused, so its flip finds no spare, and its record keeps its tenure, its active volume and an empty spare
/// slot. The same two steps under shard 7 alone are the control: they name and activate the volume.
#[test]
fn two_shards_cannot_both_name_and_activate_one_volume() {
    use crate::failover::flip::FlipRefusal;
    let store = world();
    let other = extra_shard(&store, 1);
    let spare = vol("vol-0b");
    let mut reconciler = reconciler(&store);
    let attached = attach(&mut reconciler, spare, SPARE);
    let (first, second) = (stored_shard(&store, sid()), stored_shard(&store, other));
    let tenures = [(sid(), Target::of(&first)), (other, Target::of(&second))];
    let named = tenures.map(|(shard, target)| {
        let named = reconciler.add_spare(shard, target, &attached);
        named.map(drop)
    });
    let gate = StandbyGate::qualified();
    let flips = tenures.map(|(shard, target)| {
        let flipped = reconciler.flip(&gate, shard, target);
        flipped.map(|flip| matches!(flip, Flip::Flipped(_)))
    });
    assert_eq!(named, [Ok(()), Err(ReconcileError::ForeignVolume)]);
    assert_eq!(
        flips,
        [
            Ok(true),
            Err(ReconcileError::Store(StoreError::Flip(
                FlipRefusal::NoSpare
            )))
        ]
    );
    let after = stored_shard(&store, sid());
    assert_eq!(
        (
            after.active,
            after.owner,
            after.generation.get(),
            after.spare
        ),
        (spare, host(SPARE), first.generation.get() + 1, None),
        "shard 7 flipped to the volume"
    );
    assert_eq!(
        stored_shard(&store, other),
        second,
        "shard 8's record stands as it was, and names the volume in no role"
    );
    assert_eq!(stored_volume(&store, spare).shard, Some(sid()));
}

/// Creating shard 8 with shard 7's active volume, under another host, preserves shard 7's ownership. `flip_for`
/// under shard 8 returns `ForeignVolume` and `retire` returns `Named`. The volume record still names shard 7 and
/// keeps its value, shard 7's poll continues, and shard 7's flip commits.
#[test]
fn a_shard_created_over_another_shard_s_first_volume_takes_nothing_from_it_through_its_flip() {
    use crate::failover::attachments::InstanceId;
    use crate::failover::poll::{Holder, Reads, Verdict, fresh};
    use crate::failover::poll_tests::{listed, owner, polled};
    let other = Shard::new(sid().get() + 1).unwrap();
    let first = record().active;
    let serving = owner();
    let second_owner = Holder {
        volume: first,
        host: host(SPARE),
        instance: InstanceId::new("i-0aaaaaaaaaaaaaaa0").unwrap(),
    };
    let store = world();
    let mut reconciler = reconciler(&store);
    bump(&store);
    let created = ShardRecord {
        shard: other,
        active: first,
        owner: host(SPARE),
        ..empty()
    };
    client(&store).create_shard(created).unwrap();
    let provisioned = stored_volume(&store, first);
    let both = listed(&[serving.instance.as_str(), second_owner.instance.as_str()]);
    let second = stored_shard(&store, other);
    let asked = fresh(
        &second_owner,
        &Reads {
            shard: Some(&second),
            volume: Some(&provisioned),
            listed: Some(&both),
            peers: &[],
        },
    );
    let Verdict::Retire(request) = asked else {
        panic!("the fresh checks of shard 8's owner answered {asked:?}");
    };
    assert!(
        matches!(request.trigger(), Trigger::Attachment(Mismatch::Foreign(_))),
        "{:?}",
        request.trigger()
    );
    let spare = attach_for(&mut reconciler, other, vol("vol-0e"), SPARE);
    reconciler
        .add_spare(other, Target::of(&second), &spare)
        .unwrap();
    let flipped = reconciler
        .flip_for(&OperatorRelease::diagnosed(), other, &request)
        .map(|flip| matches!(flip, Flip::Flipped(_)));
    let retired = reconciler.retire(other, first).map(drop);
    assert_eq!(
        (flipped, retired),
        (
            Err(ReconcileError::ForeignVolume),
            Err(ReconcileError::Named)
        ),
        "shard 8's flip and retirement"
    );
    let displaced = stored_volume(&store, first);
    assert_eq!(
        (displaced.shard, &displaced),
        (Some(sid()), &provisioned),
        "the volume record names shard 7 and takes no write"
    );
    let tenure = stored_shard(&store, sid());
    let own = listed(&[serving.instance.as_str()]);
    let verdict = polled(
        &serving,
        Target::of(&tenure),
        Ok(()),
        &Reads {
            shard: Some(&tenure),
            volume: Some(&displaced),
            listed: Some(&own),
            peers: &[],
        },
    );
    assert_eq!(verdict, Verdict::Continue, "shard 7's poll");
    let mine = attach(&mut reconciler, vol("vol-0b"), 21);
    reconciler
        .add_spare(sid(), Target::of(&tenure), &mine)
        .unwrap();
    let own_flip = reconciler
        .flip(&StandbyGate::qualified(), sid(), Target::of(&tenure))
        .map(|flip| matches!(flip, Flip::Flipped(_)));
    assert_eq!(
        (own_flip, stored_shard(&store, sid()).active),
        (Ok(true), vol("vol-0b")),
        "shard 7's own flip"
    );
}

#[test]
fn the_operator_s_naming_names_an_unnamed_active_volume_under_the_one_shard_that_names_it() {
    use crate::failover::poll::{Reads, Verdict, fresh};
    use crate::failover::poll_tests::{listed, owner};
    let release = OperatorRelease::diagnosed();
    let store = unnamed_world();
    let other = second_shard(&store);
    let first = record().active;
    let unnamed = stored_volume(&store, first);
    let key = Key::Volume(first);
    let holder = owner();
    let own = listed(&[holder.instance.as_str()]);
    let tenure = stored_shard(&store, sid());
    let judged = |volume: &VolumeRecord| {
        let reads = Reads {
            shard: Some(&tenure),
            volume: Some(volume),
            listed: Some(&own),
            peers: &[],
        };
        fresh(&holder, &reads)
    };
    let mut reconciler = reconciler(&store);
    assert_eq!((unnamed.shard, judged(&unnamed)), (None, Verdict::Deposed));
    assert_eq!(
        reconciler.name_active(&release, other, first).map(drop),
        Err(ReconcileError::Conflict),
        "a shard whose record names another active volume"
    );
    assert_eq!(
        (stored_volume(&store, first), commits(&store, key)),
        (unnamed.clone(), 2),
        "the refusal writes nothing"
    );
    let named = VolumeRecord {
        shard: Some(sid()),
        ..unnamed
    };
    for repeat in 0..2 {
        let returned = reconciler.name_active(&release, sid(), first);
        assert_eq!(
            returned.map(Read::into_value),
            Ok(named.clone()),
            "repeat {repeat}"
        );
        assert_eq!(
            (stored_volume(&store, first), commits(&store, key)),
            (named.clone(), 3),
            "repeat {repeat}: one naming write"
        );
    }
    assert_eq!(judged(&named), Verdict::Continue);
    let twice = ShardRecord {
        shard: Shard::new(other.get() + 1).unwrap(),
        ..empty()
    };
    client(&store).create_shard(twice).unwrap();
    assert_eq!(
        reconciler
            .name_active(&release, twice.shard, first)
            .map(drop),
        Err(ReconcileError::ForeignVolume),
        "a second shard record that names the volume active"
    );
    assert_eq!(
        (stored_volume(&store, first), commits(&store, key)),
        (named, 3)
    );
}

#[test]
fn the_record_a_cut_create_left_retires_under_the_shard_it_names_and_is_taken_by_no_create() {
    let store = Shared::new();
    let left = vol("vol-0c");
    let cut = provisioner(&store).provision_first(
        sid(),
        left,
        layout(),
        (host(OWNER), ERA),
        Reach::Shared,
        None,
    );
    assert_eq!(cut.map(drop), Ok(()), "the cut create's volume record");
    assert_eq!(
        reconciler(&store).retire(sid(), left).map(drop),
        Err(ReconcileError::Store(StoreError::Absent)),
        "ahead of the shard record"
    );
    create_first(&store, empty()).unwrap();
    let other = second_shard(&store);
    let stood = stored_volume(&store, left);
    assert_eq!(
        reconciler(&store).retire(other, left).map(drop),
        Err(ReconcileError::ForeignVolume),
        "under another shard"
    );
    assert_eq!(
        (stored_volume(&store, left), stored(&store).1.active),
        (stood.clone(), record().active),
        "the record stands, and the shard stands on another volume"
    );
    reconciler(&store).retire(sid(), left).unwrap();
    let retired = VolumeRecord {
        state: VolumeState::Retired,
        ..stood
    };
    assert_eq!(stored_volume(&store, left), retired);
    for shard in [sid(), other] {
        let taken = provisioner(&store).provision_first(
            shard,
            left,
            layout(),
            (host(OWNER), ERA),
            Reach::Shared,
            None,
        );
        assert_eq!(taken.map(drop), Err(ReconcileError::Conflict), "{shard:?}");
    }
    assert_eq!(stored_volume(&store, left), retired);
}

/// The retry of `create_replacement` over an issued receipt: receipt read, shard read, provider call, the volume
/// record's create, then the receipt's volume write. It makes no issue write.
const REISSUED_CREATED_WRITE: usize = CREATED_WRITE - 1;

/// [`issued_world`] after a retry of its create that stored the volume record and lost the receipt's volume write:
/// the receipt still reads issued and names no volume, the record of [`first_created`] is the one the create
/// stored, provisioning and naming the receipt's shard, and the shard record names the volume in no role.
fn create_in_flight() -> (Shared, Provisioner) {
    let (store, mut provider) = issued_world();
    park(
        &store,
        REISSUED_CREATED_WRITE,
        Arm::Timeout { commit: false },
    );
    assert_eq!(
        create(&store, &mut provider).map(drop),
        Err(ReconcileError::Store(StoreError::Unknown))
    );
    let made = first_created();
    let wrote = VolumeRecord {
        shard: Some(sid()),
        ..creation_replay::provisioning(made, layout())
    };
    assert_eq!(stored_volume(&store, made), wrote);
    assert_eq!(stored_receipt(&store).phase, Phase::Issued);
    let tenure = stored(&store).1;
    assert!(tenure.active != made && tenure.spare.is_none());
    (store, provider)
}

/// The commits of the record of `volume`, of the record of shard [`sid`] and of that shard's receipt.
fn retirement_commits(store: &Shared, volume: VolumeId) -> [usize; 3] {
    [
        Key::Volume(volume),
        Key::Shard(sid()),
        Key::Replacement(sid()),
    ]
    .map(|key| commits(store, key))
}

/// A create under shard 7's receipt stored its volume record and stopped short of the receipt's volume write, so
/// the receipt reads issued and the shard record names the volume in no role. `step` for that volume under shard
/// 7 refuses `Conflict` on every repeat, after its volume, shard and receipt reads and before any write. The
/// create's retry then finds the record it stored and records the volume in the receipt, and `step` retires the
/// volume under that receipt.
fn a_retirement_refuses_the_volume_of_an_issued_create(step: RetireStep) {
    let (store, mut provider) = create_in_flight();
    let other = second_shard(&store);
    let made = first_created();
    let before = retirement_commits(&store, made);
    let (held, issued) = (stored_volume(&store, made), stored_receipt(&store));
    for repeat in 0..2 {
        let what = format!("the volume of an issued create, repeat {repeat}");
        let (result, requests) = retirement(step, &store, sid(), made);
        assert_eq!(
            result,
            Err(ReconcileError::Conflict),
            "{what}: the step's result"
        );
        assert_eq!(requests, (3, 0), "{what}: three reads and no write");
        assert_eq!(
            (stored_volume(&store, made), stored_receipt(&store)),
            (held.clone(), issued.clone()),
            "{what}: the volume record and the receipt"
        );
        assert_eq!(
            retirement_commits(&store, made),
            before,
            "{what}: the commits of the volume record, the shard record and the receipt"
        );
    }
    let retried = create(&store, &mut provider).map(|read| read.value().clone());
    assert_eq!(
        retried,
        Ok(held),
        "the create's retry takes the record it stored"
    );
    assert_eq!(stored_receipt(&store).phase, Phase::Created(made));
    assert_eq!(provider.created.len(), 1);
    assert_eq!(
        commits(&store, Key::Volume(made)),
        before[0],
        "the one create of the record"
    );
    retires_its_own_volume(
        "the volume once its receipt records it",
        &store,
        step,
        other,
        (made, 3),
    );
}

/// [`Reconciler::retire`] writes no retired state on the volume of a create whose receipt still reads issued
/// (RETIRE-AFTER-ISSUED-CREATE): the create's retry would find a retired record under the name its token returns
/// and refuse `Conflict` on every repeat, with the receipt issued for good.
#[test]
fn retire_refuses_the_volume_of_an_issued_create() {
    a_retirement_refuses_the_volume_of_an_issued_create(RETIRE);
}

/// The third case of [`Reconciler::retire_spare`], a volume its shard record names in no role, writes no retired
/// state on the volume of a create whose receipt still reads issued.
#[test]
fn retire_spare_refuses_a_volume_in_no_role_of_an_issued_create() {
    a_retirement_refuses_the_volume_of_an_issued_create(RETIRE_SPARE);
}

/// A store that holds a volume short of active whose record names shard 7 and that no shard record names, with
/// the phase of shard 7's receipt, `None` where the shard has none. The volume is [`first_created`] beside a
/// receipt and `vol-0c` beside none.
type ReceiptCase = fn() -> (Shared, Option<Phase>);

/// A volume short of active whose record names shard 7 and that no shard record names retires under each state
/// of shard 7's receipt but an issued one, in three reads and two writes, and the receipt keeps its commit count:
///
/// - the shard has no receipt;
/// - the receipt records the volume, as after a create that finished;
/// - the receipt records another volume: the provider forgot the token of the create that stored the volume's
///   record, so the create's retry made and recorded a second volume;
/// - the receipt reads open at the next attempt: the provider answered the retry of that create `Failed`.
///
/// The last two take a provider that breaks its contract, by forgetting a token or by refusing one that made a
/// volume. In both the receipt moved off the attempt whose create stored the record, so no create's retry takes
/// that record again.
fn a_retirement_passes_a_receipt_that_does_not_read_issued(step: RetireStep) {
    let absent = || {
        let store = world();
        let volume = vol("vol-0c");
        let made = reconciler(&store).provision(
            sid(),
            volume,
            layout(),
            crate::failover::records::Reach::Shared,
        );
        assert_eq!(made.map(drop), Ok(()));
        assert_eq!(commits(&store, Key::Replacement(sid())), 0);
        (store, None)
    };
    let recorded = || {
        let store = world();
        bump(&store);
        receipt_after(&store, 0);
        let made = create(&store, &mut Provisioner::default()).unwrap();
        assert_eq!(made.value().volume, first_created());
        (store, Some(Phase::Created(first_created())))
    };
    let forgotten = || {
        let (store, mut provider) = create_in_flight();
        provider.created[0].0.clear();
        let second = create(&store, &mut provider).unwrap().value().volume;
        assert_ne!(second, first_created());
        (store, Some(Phase::Created(second)))
    };
    let refused = || {
        let (store, mut provider) = create_in_flight();
        provider.failed.push(stored_receipt(&store).token());
        assert_eq!(
            create(&store, &mut provider).map(drop),
            Err(ReconcileError::Create(CreateError::Failed))
        );
        assert_eq!(stored_receipt(&store).attempt, 2);
        (store, Some(Phase::Open))
    };
    let cases: [(&str, ReceiptCase); 4] = [
        ("a shard with no receipt", absent),
        ("a receipt that records the volume", recorded),
        ("a receipt that records another volume", forgotten),
        ("a receipt open at the next attempt", refused),
    ];
    for (what, world_of) in cases {
        let (store, phase) = world_of();
        let other = second_shard(&store);
        let volume = match phase {
            None => vol("vol-0c"),
            Some(_) => first_created(),
        };
        let receipt = commits(&store, Key::Replacement(sid()));
        let held = (receipt > 0).then(|| stored_receipt(&store));
        assert_eq!(held.as_ref().map(|held| held.phase), phase, "{what}");
        assert_eq!(
            stored_volume(&store, volume).state,
            VolumeState::Provisioning,
            "{what}"
        );
        retires_its_own_volume(what, &store, step, other, (volume, 3));
        assert_eq!(
            commits(&store, Key::Replacement(sid())),
            receipt,
            "{what}: no receipt write"
        );
    }
}

/// [`Reconciler::retire`] refuses for the shard's receipt only while it reads issued.
#[test]
fn retire_passes_a_receipt_that_does_not_read_issued() {
    a_retirement_passes_a_receipt_that_does_not_read_issued(RETIRE);
}

/// The third case of [`Reconciler::retire_spare`] refuses for the shard's receipt only while it reads issued.
#[test]
fn retire_spare_passes_a_receipt_that_does_not_read_issued() {
    a_retirement_passes_a_receipt_that_does_not_read_issued(RETIRE_SPARE);
}

/// A volume at or past active is the product of no create still issued, and `step` reads no receipt for it: the
/// volume a flip of shard 7 displaced, whose record the flip left active and naming shard 7, retires in two reads
/// and two writes while shard 7's receipt reads issued, and the repeat for the retired record settles in two
/// reads and one write. The receipt keeps its value and its commit count.
fn a_retirement_at_or_past_active_reads_no_receipt(step: RetireStep) {
    let (store, _) = spared();
    let other = second_shard(&store);
    bump(&store);
    receipt_after(&store, 0);
    let mut lossy = Provisioner {
        lose: 1,
        ..Provisioner::default()
    };
    assert_eq!(
        create(&store, &mut lossy),
        Err(ReconcileError::Create(CreateError::Unknown))
    );
    let target = Target::of(&stored(&store).1);
    reconciler(&store)
        .flip(&StandbyGate::qualified(), sid(), target)
        .unwrap();
    let displaced = record().active;
    let issued = stored_receipt(&store);
    let receipt = commits(&store, Key::Replacement(sid()));
    assert_eq!(issued.phase, Phase::Issued);
    assert_eq!(stored_volume(&store, displaced).state, VolumeState::Active);
    retires_its_own_volume(
        "a displaced volume beside an issued receipt",
        &store,
        step,
        other,
        (displaced, 2),
    );
    let what = "a retired volume beside an issued receipt";
    let active = Key::Volume(stored_shard(&store, sid()).active);
    let passed = commits(&store, active);
    let (result, requests) = retirement(step, &store, sid(), displaced);
    let passed = commits(&store, active) - passed;
    assert_eq!(result, Ok(()), "{what}: the step's result");
    let made = (2 + passed, 1 + passed);
    assert_eq!(requests, made, "{what}: two reads and the settling write");
    assert_eq!(
        (
            stored_receipt(&store),
            commits(&store, Key::Replacement(sid()))
        ),
        (issued, receipt),
        "the receipt stands"
    );
}

/// [`Reconciler::retire`] reads the shard's receipt only for a volume short of active.
#[test]
fn retire_at_or_past_active_reads_no_receipt() {
    a_retirement_at_or_past_active_reads_no_receipt(RETIRE);
}

/// [`Reconciler::retire_spare`] reads the shard's receipt for a volume in no role only short of active.
#[test]
fn retire_spare_at_or_past_active_reads_no_receipt() {
    a_retirement_at_or_past_active_reads_no_receipt(RETIRE_SPARE);
}

/// The volume of an issued create whose record names no shard, as a create that names none stored it, refuses
/// [`ReconcileError::ForeignVolume`] under its receipt's shard after the volume and shard reads: the check of the
/// shard the record names comes first, and the step reads no receipt for a record that names none. The create's
/// retry names the shard on the record and records the volume, and `step` then retires it.
fn a_retirement_refuses_an_issued_create_s_volume_that_names_no_shard(step: RetireStep) {
    let (store, mut provider) = issued_world();
    let other = second_shard(&store);
    let made = first_created();
    provision_unnamed(&store, made);
    assert_eq!(stored_receipt(&store).phase, Phase::Issued);
    refuses_a_foreign_volume(
        "the volume of an issued create that names no shard",
        &store,
        step,
        (sid(), other),
        made,
    );
    let retried = create(&store, &mut provider).unwrap();
    assert_eq!(retried.value().shard, Some(sid()));
    assert_eq!(stored_receipt(&store).phase, Phase::Created(made));
    retires_its_own_volume(
        "the volume once the create's retry named and recorded it",
        &store,
        step,
        other,
        (made, 3),
    );
}

/// [`Reconciler::retire`] refuses a record that names no shard ahead of the receipt read.
#[test]
fn retire_refuses_an_issued_create_s_volume_that_names_no_shard() {
    a_retirement_refuses_an_issued_create_s_volume_that_names_no_shard(RETIRE);
}

/// The third case of [`Reconciler::retire_spare`] refuses a record that names no shard ahead of the receipt read.
#[test]
fn retire_spare_refuses_an_issued_create_s_volume_in_no_role_that_names_no_shard() {
    a_retirement_refuses_an_issued_create_s_volume_that_names_no_shard(RETIRE_SPARE);
}

/// A planted retirement, as another writer of the store: the reads and the refusals of [`Reconciler::retire`],
/// `Named` and then `ForeignVolume`, then a read of the shard's receipt, and `Conflict` where `refuses` holds
/// for the volume record and the receipt's phase, `None` for a shard with no receipt. It then writes the retired
/// state and the settling shard write as `retire` does.
fn planted_retirement(
    mut writer: Client<crate::storage::store::sim::Counting<Shared>, MemLog>,
    (shard, volume): (Shard, VolumeId),
    refuses: fn(&VolumeRecord, Option<Phase>) -> bool,
) -> Result<(), ReconcileError> {
    let read = writer.read::<VolumeRecord>(Key::Volume(volume))?;
    let record = writer.read::<ShardRecord>(Key::Shard(shard))?;
    let retired = read.value().state >= VolumeState::Retired;
    let spare = (record.value().spare).is_some_and(|(spare, _)| spare == volume);
    if record.value().active == volume || (!retired && spare) {
        return Err(ReconcileError::Named);
    }
    if read.value().shard != Some(shard) {
        return Err(ReconcileError::ForeignVolume);
    }
    let phase = match writer.read::<Receipt>(Key::Replacement(shard)) {
        Err(StoreError::Absent) => None,
        receipt => Some(receipt?.value().phase),
    };
    if refuses(read.value(), phase) {
        return Err(ReconcileError::Conflict);
    }
    if !retired {
        let next = VolumeRecord {
            state: VolumeState::Retired,
            ..read.value().clone()
        };
        writer.replace(&read, next)?;
    }
    let settled = ShardRecord {
        spare: record.value().spare.filter(|_| !spare),
        ..*record.value()
    };
    writer.replace(&record, settled)?;
    Ok(())
}

/// The planted retirement that refuses under no receipt: it judges the volume by its record and the shard record
/// alone.
const RETIRE_UNDER_ANY_RECEIPT: RetireStep =
    |writer, shard, volume, _| planted_retirement(writer, (shard, volume), |_, _| false);

/// The planted retirement that refuses beside an issued receipt whatever state the volume record reads: the
/// rule without its clause on the volume's state.
const RETIRE_REFUSING_AT_ANY_STATE: RetireStep = |writer, shard, volume, _| {
    planted_retirement(writer, (shard, volume), |_, phase| {
        phase == Some(Phase::Issued)
    })
};

/// The planted retirement that refuses every volume short of active whatever the shard's receipt reads: the rule
/// without its clause on the receipt's phase.
const RETIRE_REFUSING_UNDER_ANY_PHASE: RetireStep = |writer, shard, volume, _| {
    planted_retirement(writer, (shard, volume), |held, _| {
        held.state < VolumeState::Active
    })
};

/// The planted retirement that refuses a volume short of active under every receipt the shard has.
const RETIRE_REFUSING_UNDER_ANY_RECEIPT: RetireStep = |writer, shard, volume, _| {
    planted_retirement(writer, (shard, volume), |held, phase| {
        held.state < VolumeState::Active && phase.is_some()
    })
};

/// The planted retirement that refuses a volume short of active unless the shard's receipt, where it has one,
/// records that volume.
const RETIRE_REFUSING_ANOTHER_VOLUME_S_RECEIPT: RetireStep = |writer, shard, volume, _| {
    planted_retirement(writer, (shard, volume), |held, phase| {
        let passes = phase.is_none_or(|phase| phase == Phase::Created(held.volume));
        held.state < VolumeState::Active && !passes
    })
};

/// The planted retirement that refuses a volume short of active under a receipt that records no volume, open or
/// issued.
const RETIRE_REFUSING_AN_OPEN_RECEIPT: RetireStep = |writer, shard, volume, _| {
    planted_retirement(writer, (shard, volume), |held, phase| {
        held.state < VolumeState::Active && matches!(phase, Some(Phase::Open | Phase::Issued))
    })
};

/// Negative control for the receipt read: the planted retirement that reads past every receipt retires the volume
/// of the issued create.
#[test]
#[should_panic(expected = "the volume of an issued create, repeat 0: the step's result")]
fn negative_control_a_retirement_under_any_receipt_retires_the_volume_of_an_issued_create() {
    a_retirement_refuses_the_volume_of_an_issued_create(RETIRE_UNDER_ANY_RECEIPT);
}

/// Negative control for the clause on the volume's state: the planted retirement that judges the receipt at every
/// state refuses the volume a flip displaced.
#[test]
#[should_panic(expected = "a displaced volume beside an issued receipt: the step's result")]
fn negative_control_a_retirement_that_refuses_at_any_state_keeps_a_displaced_volume() {
    a_retirement_at_or_past_active_reads_no_receipt(RETIRE_REFUSING_AT_ANY_STATE);
}

/// Negative control for the clause on the receipt's phase: the planted retirement that refuses under every phase
/// refuses a volume of a shard that has no receipt.
#[test]
#[should_panic(expected = "a shard with no receipt: the step's result")]
fn negative_control_a_retirement_that_refuses_under_any_phase_keeps_a_volume_no_create_awaits() {
    a_retirement_passes_a_receipt_that_does_not_read_issued(RETIRE_REFUSING_UNDER_ANY_PHASE);
}

/// Negative controls for the phase the clause names, one for each receipt the passing test holds: a planted
/// retirement that refuses under every receipt keeps the volume its receipt records; one that passes only the
/// receipt of its own volume keeps a volume beside a receipt of another; and one that refuses an open receipt as
/// it refuses an issued one keeps a volume whose receipt reads open at the next attempt.
#[test]
#[should_panic(expected = "a receipt that records the volume: the step's result")]
fn negative_control_a_retirement_that_refuses_under_any_receipt_keeps_a_recorded_volume() {
    a_retirement_passes_a_receipt_that_does_not_read_issued(RETIRE_REFUSING_UNDER_ANY_RECEIPT);
}

#[test]
#[should_panic(expected = "a receipt that records another volume: the step's result")]
fn negative_control_a_retirement_that_passes_only_its_volume_s_receipt_keeps_a_forgotten_volume() {
    a_retirement_passes_a_receipt_that_does_not_read_issued(
        RETIRE_REFUSING_ANOTHER_VOLUME_S_RECEIPT,
    );
}

#[test]
#[should_panic(expected = "a receipt open at the next attempt: the step's result")]
fn negative_control_a_retirement_that_refuses_an_open_receipt_keeps_a_refused_create_s_volume() {
    a_retirement_passes_a_receipt_that_does_not_read_issued(RETIRE_REFUSING_AN_OPEN_RECEIPT);
}

/// The owner's verified instance in these tests.
const OWNER_INSTANCE: &str = "i-0123456789abcdef0";

/// A standby attach record's binding for `h` that also binds the owner's live entry, with `listing`.
fn binding_of<'a>(
    h: u64,
    owner: &'a [crate::failover::attachments::Peer],
    listing: Option<&'a [String]>,
) -> crate::failover::reconcile::Binding<'a> {
    crate::failover::reconcile::Binding {
        unbound: owner,
        listing,
        ..crate::failover::sim::binding(host(h))
    }
}

fn row(
    of: Host,
    lookup: Option<crate::failover::attachments::InstanceId>,
) -> Vec<crate::failover::attachments::Peer> {
    let peer = |instance| crate::failover::attachments::Peer { host: of, instance };
    lookup.map(peer).into_iter().collect()
}

fn owner_peer() -> [crate::failover::attachments::Peer; 1] {
    [crate::failover::attachments::Peer {
        host: host(OWNER),
        instance: crate::failover::attachments::InstanceId::new(OWNER_INSTANCE).unwrap(),
    }]
}

#[test]
fn a_standby_attach_entry_binds_its_instance_and_the_owners() {
    use crate::failover::poll::{Holder, Reads, Verdict, poll};
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = activated();
    bump(&store);
    let owner = owner_peer();
    let before = stored_volume(&store, active);
    assert_eq!(before.events[0].instance, None);
    let unwritten = commits(&store, Key::Volume(active));
    let unreadable = vec![OWNER_INSTANCE.to_owned(), "i-NOT-AN-ID".to_owned()];
    let blank = vec![OWNER_INSTANCE.to_owned(), String::new()];
    let shown = vec![
        OWNER_INSTANCE.to_owned(),
        instance_of_host(host(SPARE)).as_str().to_owned(),
    ];
    for (rows, what) in [
        (&unreadable, "a listing row that is no instance ID"),
        (&blank, "an empty listing row"),
        (&shown, "the listing already shows the new entry's instance"),
    ] {
        assert_eq!(
            reconciler(&store)
                .record_standby(
                    &gate,
                    sid(),
                    active,
                    host(SPARE),
                    ERA,
                    &wide(),
                    &binding_of(SPARE, &owner, Some(rows)),
                )
                .map(drop),
            Err(ReconcileError::Conflict),
            "{what}, on a record with room"
        );
    }
    assert_eq!(commits(&store, Key::Volume(active)), unwritten);
    assert_eq!(stored_volume(&store, active), before);
    reconciler(&store)
        .record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            ERA,
            &wide(),
            &binding_of(SPARE, &owner, None),
        )
        .unwrap();
    assert_eq!(commits(&store, Key::Volume(active)), unwritten + 1);
    let after = stored_volume(&store, active);
    assert_eq!(after.next, before.next + 1);
    let entry = *after.events.last().unwrap();
    assert_eq!(
        (entry.seq, entry.kind, entry.host, entry.instance),
        (
            before.next,
            EventKind::Attach,
            host(SPARE),
            Some(instance_of_host(host(SPARE)))
        )
    );
    assert_eq!(after.events[0].instance, Some(owner[0].instance));
    assert_eq!(stored_format(&store, active), 4);
    let written = commits(&store, Key::Volume(active));
    assert!(
        reconciler(&store)
            .record_standby(
                &gate,
                sid(),
                active,
                host(SPARE),
                ERA,
                &wide(),
                &binding_of(SPARE, &owner, None)
            )
            .is_ok()
    );
    let mut other = crate::failover::sim::binding(host(SPARE));
    other.instance = instance_of_host(host(SPARE + 9));
    assert_eq!(
        reconciler(&store).record_standby(&gate, sid(), active, host(SPARE), ERA, &wide(), &other),
        Err(ReconcileError::Conflict),
        "a retry under another instance"
    );
    assert_eq!(commits(&store, Key::Volume(active)), written);

    let shard = stored(&store).1;
    let holder = Holder {
        volume: active,
        host: host(OWNER),
        instance: owner[0].instance,
    };
    let entries = [crate::failover::evidence::Registrant {
        cntlid: 1,
        pair: crate::failover::evidence_tests::pair(1, 1, 1),
        holder: true,
    }];
    let report = crate::failover::evidence_tests::report(&entries);
    let listing = vec![
        OWNER_INSTANCE.to_owned(),
        instance_of_host(host(SPARE)).as_str().to_owned(),
    ];
    let verdict = |volume: &VolumeRecord| {
        poll(
            &holder,
            (shard.shard, Target::of(&shard)),
            crate::failover::evidence_tests::pair(1, 1, 1),
            crate::failover::records::attachment_seq(
                crate::failover::evidence_tests::pair(1, 1, 1).key,
            ),
            Ok(&report),
            &Reads {
                shard: Some(&shard),
                volume: Some(volume),
                listed: Some(&listing),
                peers: &[],
            },
            &wide(),
        )
    };
    assert_eq!(verdict(&after), Verdict::Continue);
    let mut unbound = after.clone();
    unbound.events.last_mut().unwrap().instance = None;
    assert!(
        matches!(
            verdict(&unbound),
            Verdict::Retire(retirement) if retirement.trigger()
                == &Trigger::Attachment(Mismatch::Foreign(listing[1].clone()))
        ),
        "control: an entry recorded without its instance"
    );
}

/// ATTACH-AFTER-GONE at the attach record: a host whose entry is ended, with its pair or without it, conflicts with no
/// write; once the entry is gone the host takes a new entry under a new number.
#[test]
fn a_host_takes_a_new_entry_only_after_its_entry_is_gone() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = standby_world(&[SPARE], &[SPARE]);
    let first = stored_volume(&store, active).live(host(SPARE)).unwrap();
    edit_volume(&store, active, |held| ended(held, SPARE));
    let record_again = |store: &Shared| {
        reconciler(store).record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            ERA,
            &wide(),
            &crate::failover::sim::binding(host(SPARE)),
        )
    };
    let fresh = crate::failover::reconcile::Binding {
        instance: crate::failover::sim::instance_of_host(host(SPARE + 60)),
        ..crate::failover::sim::binding(host(SPARE))
    };
    let record_fresh = |store: &Shared| {
        reconciler(store).record_standby(&gate, sid(), active, host(SPARE), ERA, &wide(), &fresh)
    };
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        record_again(&store).map(drop),
        Err(ReconcileError::Conflict),
        "ended with its pair"
    );
    assert_eq!(
        record_fresh(&store).map(drop),
        Err(ReconcileError::Conflict),
        "ended with its pair, under an instance no entry binds"
    );
    edit_volume(&store, active, |held| VolumeRecord {
        pairs: held
            .pairs
            .iter()
            .filter(|p| p.host != host(SPARE))
            .copied()
            .collect(),
        ..held.clone()
    });
    let dropped = commits(&store, Key::Volume(active));
    assert_eq!(dropped, before + 1);
    assert_eq!(
        record_again(&store).map(drop),
        Err(ReconcileError::Conflict),
        "ended, pair dropped"
    );
    assert_eq!(
        record_fresh(&store).map(drop),
        Err(ReconcileError::Conflict),
        "ended, pair dropped, under an instance no entry binds"
    );
    assert_eq!(commits(&store, Key::Volume(active)), dropped);
    edit_volume(&store, active, |held| gone(held, SPARE));
    let released = stored_volume(&store, active);
    assert_eq!(
        released.event(first).map(|entry| entry.kind),
        Some(EventKind::Gone)
    );
    let marked = commits(&store, Key::Volume(active));
    record_again(&store).unwrap();
    let again = stored_volume(&store, active);
    assert_eq!(commits(&store, Key::Volume(active)), marked + 1);
    assert_eq!(again.live(host(SPARE)), Some(released.next));
    assert_eq!(again.events[..released.events.len()], released.events[..]);
}

/// One attach, end and gone cycle of `h` on the active volume: the standby attach record, the end in place and the
/// gone mark, as the reconciler's steps leave them.
fn cycle(store: &Shared, h: u64) {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let listing: Vec<String> = vec![OWNER_INSTANCE.to_owned()];
    reconciler(store)
        .record_standby(
            &gate,
            sid(),
            active,
            host(h),
            ERA,
            &wide(),
            &binding_of(h, &owner_peer(), Some(&listing)),
        )
        .unwrap();
    edit_volume(store, active, |held| ended(held, h));
    edit_volume(store, active, |held| gone(held, h));
}

/// A store whose active volume's record holds `MAX_EVENTS` entries: the owner's live entry, fourteen standby entries
/// of `hosts[..14]`, each ended and gone, and the ended entry of `hosts[14]`, under a fence raised to an activated
/// session. A record of 15 entries takes the 16th with no removal. Returns the store and the hosts.
fn full_record() -> (Shared, Vec<u64>) {
    use crate::failover::records::MAX_EVENTS;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = activated();
    bump(&store);
    let hosts: Vec<u64> = (0..15).map(|at| SPARE + 10 + at).collect();
    for &h in &hosts[..14] {
        cycle(&store, h);
    }
    let fifteen = stored_volume(&store, active);
    assert_eq!(fifteen.events.len(), MAX_EVENTS - 1);
    let listing: Vec<String> = vec![OWNER_INSTANCE.to_owned()];
    reconciler(&store)
        .record_standby(
            &gate,
            sid(),
            active,
            host(hosts[14]),
            ERA,
            &wide(),
            &binding_of(hosts[14], &[], Some(&listing)),
        )
        .unwrap();
    let full = stored_volume(&store, active);
    assert_eq!(full.events.len(), MAX_EVENTS, "15 entries take the 16th");
    assert_eq!(full.events[..fifteen.events.len()], fifteen.events[..]);
    edit_volume(&store, active, |held| ended(held, hosts[14]));
    edit_volume(&store, active, |held| VolumeRecord {
        fence: (record().generation.get() << 32) | 4,
        ..held.clone()
    });
    (store, hosts)
}

/// `held` after a standby attach of `h` at number `held.next`, bound to its test instance, with the entry numbered
/// `removed` gone from it.
fn shed_into(held: &VolumeRecord, removed: u32, h: u64) -> VolumeRecord {
    let mut next = held.clone();
    next.events.retain(|event| event.seq != removed);
    next.push(EventKind::Attach, host(h), ERA).unwrap();
    next.events.last_mut().unwrap().instance =
        Some(crate::failover::sim::instance_of_host(host(h)));
    next
}

/// HistoryBound: fourteen standby attaches each ended and gone and a fifteenth ended in place fill the record to
/// `MAX_EVENTS` with the owner's live entry. The seventeenth attach of the volume's life removes exactly the oldest
/// gone entry whose instance a complete listing of the tick does not show, keeps every other entry, the force mark,
/// the fence and the pairs, takes number 16 and leaves `next` at 17, in one write. Its oldest gone entry leaves when
/// the listing shows only the owner, and stays when the listing shows its instance, so the next gone entry leaves. A
/// full record whose gone entries the listing all shows, with no complete listing, or with a listing row that is no
/// instance ID, refuses with no write.
#[test]
fn a_full_record_sheds_its_oldest_unlisted_gone_entry() {
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let newcomer = SPARE + 40;
    let attach = |store: &Shared, listing: Option<&[String]>| {
        reconciler(store).record_standby(
            &gate,
            sid(),
            active,
            host(newcomer),
            ERA,
            &wide(),
            &binding_of(newcomer, &[], listing),
        )
    };
    let (store, hosts) = full_record();
    let full = stored_volume(&store, active);
    assert_eq!(full.fence, (record().generation.get() << 32) | 4);
    let gone: Vec<u32> = full
        .events
        .iter()
        .filter(|event| event.kind == EventKind::Gone)
        .map(|event| event.seq)
        .collect();
    assert_eq!(gone.len(), 14);
    let before = commits(&store, Key::Volume(active));
    let every: Vec<String> = hosts[..14]
        .iter()
        .map(|&h| instance_of_host(host(h)).as_str().to_owned())
        .chain([OWNER_INSTANCE.to_owned()])
        .collect();
    let unreadable: Vec<String> = vec![OWNER_INSTANCE.to_owned(), "i-NOT-AN-ID".to_owned()];
    let blank: Vec<String> = vec![OWNER_INSTANCE.to_owned(), String::new()];
    let newcomer_listed: Vec<String> = vec![
        OWNER_INSTANCE.to_owned(),
        instance_of_host(host(newcomer)).as_str().to_owned(),
    ];
    for (listing, what) in [
        (None, "no complete listing"),
        (
            Some(every.as_slice()),
            "the listing shows every gone entry's instance",
        ),
        (
            Some(unreadable.as_slice()),
            "a listing row that is no instance ID",
        ),
        (Some(blank.as_slice()), "an empty listing row"),
        (
            Some(newcomer_listed.as_slice()),
            "the listing already shows the new entry's instance",
        ),
    ] {
        assert_eq!(
            attach(&store, listing).map(drop),
            Err(ReconcileError::Conflict),
            "{what}"
        );
    }
    assert_eq!(commits(&store, Key::Volume(active)), before);
    assert_eq!(stored_volume(&store, active), full);

    let owner_only: Vec<String> = vec![OWNER_INSTANCE.to_owned()];
    attach(&store, Some(&owner_only)).unwrap();
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    let shed = stored_volume(&store, active);
    assert_eq!(shed, shed_into(&full, gone[0], newcomer));
    assert_eq!((shed.next, shed.live(host(newcomer))), (17, Some(16)));

    let (store, _) = full_record();
    let before = commits(&store, Key::Volume(active));
    let oldest_listed: Vec<String> = vec![
        OWNER_INSTANCE.to_owned(),
        instance_of_host(host(hosts[0])).as_str().to_owned(),
    ];
    attach(&store, Some(&oldest_listed)).unwrap();
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    assert_eq!(
        stored_volume(&store, active),
        shed_into(&full, gone[1], newcomer),
        "the listed oldest gone entry stays and the next one leaves"
    );
}

/// In the full `MAX_EVENTS` history, exactly the hosts in `entries` have `Gone` events with unlisted instances.
/// A marked host's `Detach` event immediately follows its `Gone` event. The returned listing contains
/// `OWNER_INSTANCE` and the instances used to fill the remaining history slots.
fn marked_gone_history(entries: &[(u64, bool)]) -> (VolumeRecord, Vec<String>) {
    use crate::failover::attachments::InstanceId;
    use crate::failover::records::MAX_EVENTS;
    use crate::failover::sim::instance_of_host;
    let mut held = stored_volume(&activated(), record().active);
    held.events[0].instance = InstanceId::new(OWNER_INSTANCE);
    let gone_entry = |held: &mut VolumeRecord, h: u64| {
        let seq = held.push(EventKind::Attach, host(h), ERA).unwrap();
        let entry = held
            .events
            .iter_mut()
            .find(|entry| entry.seq == seq)
            .unwrap();
        (entry.kind, entry.instance) = (EventKind::Gone, Some(instance_of_host(host(h))));
    };
    for &(h, marked) in entries {
        gone_entry(&mut held, h);
        if marked {
            held.push(EventKind::Detach, host(h), ERA).unwrap();
        }
    }
    let mut listing = vec![OWNER_INSTANCE.to_owned()];
    let mut further = SPARE + 20;
    while held.events.len() < MAX_EVENTS {
        gone_entry(&mut held, further);
        listing.push(instance_of_host(host(further)).as_str().to_owned());
        further += 1;
    }
    assert_eq!(VolumeRecord::decode(&held.encode()), Ok(held.clone()));
    (held, listing)
}

fn gone_seq(held: &VolumeRecord, h: u64) -> u32 {
    let gone = |entry: &&AttachmentEvent| entry.host == host(h) && entry.kind == EventKind::Gone;
    held.events.iter().find(gone).unwrap().seq
}

/// The full record contains both an unlisted `Gone` and a takeover-fence `Detach` for the marked host.
/// The unmarked host's unlisted `Gone` has a higher `seq` than the marked host's `Gone`.
/// A new standby's attach sheds the unmarked entry, and the marked host keeps its `Gone` and stays open.
/// When the listing includes the unmarked instance, the attach sheds the marked host's `Gone` and commits.
/// The bare mark is then that host's latest event and closes it to new attaches.
#[test]
fn a_full_record_sheds_an_unmarked_gone_entry_ahead_of_one_behind_its_host_s_mark() {
    use crate::failover::sim::instance_of_host;
    use crate::failover::standbys::own_entry_closed;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (marked, unmarked, newcomer) = (SPARE + 9, SPARE + 10, SPARE + 40);
    let (held, listing) = marked_gone_history(&[(marked, true), (unmarked, false)]);
    let (behind, clear) = (gone_seq(&held, marked), gone_seq(&held, unmarked));
    assert!(behind < clear, "{held:?}");
    assert!(!own_entry_closed(&held, host(marked)), "{held:?}");
    let attach = |store: &Shared, listing: &[String]| {
        reconciler(store).record_standby(
            &gate,
            sid(),
            active,
            host(newcomer),
            ERA,
            &wide(),
            &binding_of(newcomer, &owner_peer(), Some(listing)),
        )
    };

    let store = seeded_with(held.clone());
    let before = commits(&store, Key::Volume(active));
    attach(&store, &listing).unwrap();
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    let shed = stored_volume(&store, active);
    assert_eq!(
        shed,
        shed_into(&held, clear, newcomer),
        "the unmarked gone entry leaves"
    );
    assert_eq!(
        shed.event(behind).map(|entry| entry.kind),
        Some(EventKind::Gone)
    );
    assert!(!own_entry_closed(&shed, host(marked)), "{shed:?}");
    assert_eq!(shed.live(host(newcomer)), Some(16));

    let unmarked_listed: Vec<String> = (listing.iter().cloned())
        .chain([instance_of_host(host(unmarked)).as_str().to_owned()])
        .collect();
    let store = seeded_with(held.clone());
    let before = commits(&store, Key::Volume(active));
    attach(&store, &unmarked_listed).unwrap();
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    let shed = stored_volume(&store, active);
    assert_eq!(
        shed,
        shed_into(&held, behind, newcomer),
        "the only shed is the marked entry"
    );
    let (latest, mark) = shed.latest(host(marked)).unwrap();
    assert_eq!((mark.kind, mark.instance), (EventKind::Detach, None));
    assert_eq!(
        shed.latest_entry(host(marked)).map(|(seq, _)| seq),
        Some(latest)
    );
    assert!(own_entry_closed(&shed, host(marked)), "{shed:?}");
    assert_eq!(Attach::of(&shed, host(marked), &wide()), Attach::Closed);
    assert_eq!(shed.live(host(newcomer)), Some(16));
}

/// Each reclaimed host has an unlisted `Gone` before its takeover-fence `Detach`. The earlier host's `Gone` has the
/// lower `seq`. Together, these two entries account for all unlisted `Gone` entries in the full record.
/// The later host's standby attach sheds its own `Gone`, because the same write appends its `Attach` after its mark.
/// A third host's attach on the same record can shed only an entry behind another host's mark.
/// That attach sheds the lower-numbered `Gone` and leaves the earlier host closed by its bare mark.
#[test]
fn a_standby_attach_at_the_cap_sheds_its_own_gone_entry_behind_its_mark_ahead_of_another_host_s() {
    use crate::failover::standbys::own_entry_closed;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (earlier, later, third) = (SPARE + 9, SPARE + 10, SPARE + 40);
    let (held, listing) = marked_gone_history(&[(earlier, true), (later, true)]);
    let (first, own) = (gone_seq(&held, earlier), gone_seq(&held, later));
    assert!(first < own, "{held:?}");
    for h in [earlier, later] {
        assert!(!own_entry_closed(&held, host(h)), "{held:?}");
    }
    assert_eq!(Attach::of(&held, host(later), &wide()), Attach::Open);
    let attach = |store: &Shared, h: u64| {
        reconciler(store).record_standby(
            &gate,
            sid(),
            active,
            host(h),
            ERA,
            &wide(),
            &binding_of(h, &owner_peer(), Some(&listing)),
        )
    };

    let store = seeded_with(held.clone());
    let before = commits(&store, Key::Volume(active));
    attach(&store, later).unwrap();
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    let shed = stored_volume(&store, active);
    assert_eq!(
        shed,
        shed_into(&held, own, later),
        "the attaching host's own gone entry leaves"
    );
    assert_eq!(
        shed.event(first).map(|entry| entry.kind),
        Some(EventKind::Gone)
    );
    assert!(!own_entry_closed(&shed, host(earlier)), "{shed:?}");
    assert_eq!(shed.live(host(later)), Some(16));

    let store = seeded_with(held.clone());
    let before = commits(&store, Key::Volume(active));
    attach(&store, third).unwrap();
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    let shed = stored_volume(&store, active);
    assert_eq!(
        shed,
        shed_into(&held, first, third),
        "the lower-numbered marked entry leaves"
    );
    assert!(own_entry_closed(&shed, host(earlier)), "{shed:?}");
    assert!(!own_entry_closed(&shed, host(later)), "{shed:?}");
    assert_eq!(shed.live(host(third)), Some(16));
}

#[test]
fn a_full_record_sheds_the_second_gone_entry_of_a_marked_host_ahead_of_another_host_s_only_one() {
    use crate::failover::sim::instance_of_host;
    use crate::failover::standbys::own_entry_closed;
    let active = record().active;
    let (once, twice, newcomer) = (SPARE + 9, SPARE + 10, SPARE + 40);
    let (mut held, mut listing) =
        marked_gone_history(&[(once, true), (twice, false), (twice, true)]);
    let former = instance_of_host(host(SPARE + 11));
    let first = gone_seq(&held, twice);
    let entry = held.events.iter_mut().find(|entry| entry.seq == first);
    entry.unwrap().instance = Some(former);
    listing.push(former.as_str().to_owned());
    let (second, _) = held.latest_entry(host(twice)).unwrap();
    assert!(gone_seq(&held, once) < second && first < second, "{held:?}");

    let store = seeded_with(held.clone());
    let owner = owner_peer();
    let binding = binding_of(newcomer, &owner, Some(&listing));
    reconciler(&store)
        .record_standby(
            &StandbyGate::qualified(),
            sid(),
            active,
            host(newcomer),
            ERA,
            &wide(),
            &binding,
        )
        .unwrap();
    let shed = stored_volume(&store, active);
    assert_eq!(shed, shed_into(&held, second, newcomer));
    for marked in [once, twice] {
        assert!(!own_entry_closed(&shed, host(marked)), "{shed:?}");
    }
}

/// A store holding the shard created from [`empty`] and `held` as its active volume's record, with page 0 fenced and
/// `E = 1`.
fn seeded_with(held: VolumeRecord) -> Shared {
    let store = Shared::new();
    provisioner(&store).create_shard_witnessed(empty()).unwrap();
    client(&store)
        .create(Key::Volume(held.volume), held)
        .unwrap();
    fence_page(&store, 0, (record().generation.get() << 32) | 2);
    bump(&store);
    store
}

/// The owner's activated volume record followed by `hidden`'s two attaches, the second gone, then gone entries of
/// `others`, each bound to its host's test instance. With `unbound`, the first of the others' gone entries binds
/// no instance.
fn gone_history(hidden: u64, others: &[u64], unbound: bool) -> VolumeRecord {
    use crate::failover::sim::instance_of_host;
    let mut held = stored_volume(&activated(), record().active);
    held.push(EventKind::Attach, host(hidden), ERA);
    for h in [hidden].iter().chain(others) {
        held.push(EventKind::Attach, host(*h), ERA);
        let entry = held.events.last_mut().unwrap();
        entry.instance = Some(instance_of_host(host(*h)));
        entry.kind = EventKind::Gone;
    }
    if unbound {
        held.events[3].instance = None;
    }
    assert_eq!(VolumeRecord::decode(&held.encode()), Ok(held.clone()));
    held
}

fn owner_bound(mut held: VolumeRecord) -> VolumeRecord {
    let seq = held.live(host(OWNER)).unwrap();
    let entry = held.events.iter_mut().find(|event| event.seq == seq);
    entry.unwrap().instance = Some(owner_peer()[0].instance);
    held
}

/// A full record whose lowest unlisted gone entry hides an older attach of its host, so that removing it would make
/// the older attach live, which the successor rule refuses: the write removes the next unlisted gone entry and binds
/// nothing to the hidden attach. With every other gone instance listed a new host refuses with no write, and a new
/// attach of the hidden host itself takes the removal, since its own entry hides the older attach.
#[test]
fn a_full_record_skips_a_gone_entry_whose_removal_revives_an_attach() {
    use crate::failover::records::MAX_EVENTS;
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (hidden, newcomer) = (SPARE + 9, SPARE + 40);
    let others: Vec<u64> = (0..13).map(|at| SPARE + 20 + at).collect();
    let held = gone_history(hidden, &others, false);
    assert_eq!(held.events.len(), MAX_EVENTS);
    assert_eq!(
        (held.live(host(hidden)), held.event(1).unwrap().kind),
        (None, EventKind::Attach)
    );
    let unbound = [
        owner_peer()[0],
        crate::failover::attachments::Peer {
            host: host(hidden),
            instance: crate::failover::attachments::InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap(),
        },
    ];
    let record_on = |store: &Shared, h: u64, listing: &[String]| {
        reconciler(store).record_standby(
            &gate,
            sid(),
            active,
            host(h),
            ERA,
            &wide(),
            &binding_of(h, &unbound, Some(listing)),
        )
    };
    let owner_only = vec![OWNER_INSTANCE.to_owned()];
    let store = seeded_with(held.clone());
    let before = commits(&store, Key::Volume(active));
    record_on(&store, newcomer, &owner_only).unwrap();
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    let shed = stored_volume(&store, active);
    assert_eq!(shed.events[0].instance, Some(unbound[0].instance));
    assert_eq!(shed.event(2).map(|entry| entry.kind), Some(EventKind::Gone));
    assert_eq!(shed.event(3), None, "the next unlisted gone entry leaves");
    assert_eq!(shed.event(1).map(|entry| entry.instance), Some(None));
    assert_eq!(
        (shed.live(host(hidden)), shed.live(host(newcomer))),
        (None, Some(16))
    );

    let others_listed: Vec<String> = others
        .iter()
        .map(|&h| instance_of_host(host(h)).as_str().to_owned())
        .chain([OWNER_INSTANCE.to_owned()])
        .collect();
    let store = seeded_with(owner_bound(held.clone()));
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        record_on(&store, newcomer, &others_listed).map(drop),
        Err(ReconcileError::Conflict),
        "only the entry that hides an attach is unlisted"
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
    record_on(&store, hidden, &others_listed).unwrap();
    let again = stored_volume(&store, active);
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    assert_eq!((again.event(2), again.live(host(hidden))), (None, Some(16)));
    assert_eq!(
        again.event(1).map(|entry| (entry.kind, entry.instance)),
        Some((EventKind::Attach, None)),
        "the hidden attach stays unbound"
    );
    assert_eq!(again.events[0].instance, Some(unbound[0].instance));

    for kind in [EventKind::Detach, EventKind::Force] {
        let mut closing = held.clone();
        closing.events[1].kind = kind;
        closing.forced |= kind == EventKind::Force;
        assert_eq!(VolumeRecord::decode(&closing.encode()), Ok(closing.clone()));
        assert_eq!(Attach::of(&closing, host(hidden), &wide()), Attach::Open);
        let store = seeded_with(closing);
        record_on(&store, newcomer, &owner_only).unwrap();
        let shed = stored_volume(&store, active);
        assert_eq!(
            (shed.event(2).map(|entry| entry.kind), shed.event(3)),
            (Some(EventKind::Gone), None),
            "the gone entry over the host's {kind:?} stays and the next one leaves"
        );
        assert_eq!(
            Attach::of(&shed, host(hidden), &wide()),
            Attach::Open,
            "{kind:?}"
        );
    }
}

/// A gone entry that binds no instance stays in a full record, since no listing can show its instance absent: the
/// write removes the next gone entry, and a record whose only unlisted gone entry binds no instance refuses with no
/// write.
#[test]
fn a_full_record_keeps_a_gone_entry_that_binds_no_instance() {
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let newcomer = SPARE + 40;
    let others: Vec<u64> = (0..13).map(|at| SPARE + 20 + at).collect();
    let held = gone_history(SPARE + 9, &others, true);
    assert_eq!(held.events[3].instance, None);
    assert_eq!(Attach::of(&held, host(newcomer), &wide()), Attach::Open);
    let mut unbound = held.clone();
    for event in unbound
        .events
        .iter_mut()
        .filter(|event| event.kind == EventKind::Gone)
    {
        event.instance = None;
    }
    assert_eq!(
        Attach::of(&unbound, host(newcomer), &wide()),
        Attach::Closed,
        "a full record whose gone entries bind no instance admits no new attach"
    );
    let owner = owner_peer();
    let attach = |store: &Shared, listing: &[String]| {
        reconciler(store).record_standby(
            &gate,
            sid(),
            active,
            host(newcomer),
            ERA,
            &wide(),
            &binding_of(newcomer, &owner, Some(listing)),
        )
    };
    let listed: Vec<String> = [SPARE + 9]
        .iter()
        .chain(&others[1..])
        .map(|&h| instance_of_host(host(h)).as_str().to_owned())
        .chain([OWNER_INSTANCE.to_owned()])
        .collect();
    let store = seeded_with(owner_bound(held.clone()));
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        attach(&store, &listed).map(drop),
        Err(ReconcileError::Conflict),
        "the only unlisted gone entry binds no instance"
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
    let listed: Vec<String> = [SPARE + 9]
        .iter()
        .chain(&others[2..])
        .map(|&h| instance_of_host(host(h)).as_str().to_owned())
        .chain([OWNER_INSTANCE.to_owned()])
        .collect();
    attach(&store, &listed).unwrap();
    let shed = stored_volume(&store, active);
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    assert_eq!(shed.event(3).map(|entry| entry.instance), Some(None));
    assert_eq!(shed.event(4), None);
    assert_eq!(shed.events[0].instance, Some(owner[0].instance));
}

#[test]
fn a_full_record_sheds_a_gone_entry_whose_instance_a_live_entry_binds() {
    a_full_record_sheds_a_gone_entry_of_the_owner_s_instance(true);
}

#[test]
fn a_full_record_sheds_a_gone_entry_whose_instance_the_same_write_binds_to_a_live_entry() {
    a_full_record_sheds_a_gone_entry_of_the_owner_s_instance(false);
}

fn a_full_record_sheds_a_gone_entry_of_the_owner_s_instance(bound: bool) {
    use crate::failover::records::MAX_EVENTS;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let newcomer = SPARE + 40;
    let owner = owner_peer();
    let own = owner[0].instance;
    let mut held = stored_volume(&activated(), active);
    held.pairs.clear();
    (held.events[0].kind, held.events[0].instance) = (EventKind::Gone, Some(own));
    while held.events.len() < MAX_EVENTS {
        held.push(EventKind::Attach, host(OWNER), ERA);
        let entry = held.events.last_mut().unwrap();
        entry.instance = Some(own);
        if held.events.len() < MAX_EVENTS {
            held.events.last_mut().unwrap().kind = EventKind::Gone;
        }
    }
    held.events.last_mut().unwrap().instance = bound.then_some(own);
    let pair = attach_pair(&held, OWNER);
    let held = held.enroll(host(OWNER), pair, &wide()).unwrap().unwrap();
    assert_eq!(VolumeRecord::decode(&held.encode()), Ok(held.clone()));
    let live = held.live(host(OWNER)).unwrap();
    let gone = |held: &VolumeRecord| {
        let gone = held
            .events
            .iter()
            .filter(|event| event.kind == EventKind::Gone);
        gone.count()
    };
    assert_eq!((gone(&held), live), (MAX_EVENTS - 1, MAX_EVENTS as u32 - 1));
    let store = seeded_with(held.clone());
    let listing = [OWNER_INSTANCE.to_owned()];
    let recorded = reconciler(&store)
        .record_standby(
            &gate,
            sid(),
            active,
            host(newcomer),
            ERA,
            &wide(),
            &binding_of(newcomer, &owner, Some(&listing)),
        )
        .map(drop);
    assert_eq!(recorded, Ok(()));
    let shed = stored_volume(&store, active);
    assert_eq!(
        (shed.events.len(), gone(&shed)),
        (MAX_EVENTS, MAX_EVENTS - 2)
    );
    assert_eq!(shed.event(0), None, "the oldest gone entry leaves");
    let live_bound = held.event(live).map(|entry| AttachmentEvent {
        instance: Some(own),
        ..*entry
    });
    assert_eq!(shed.event(live).copied(), live_bound);
    assert!(shed.live(host(newcomer)).is_some());
}

const STANDBY: u64 = SPARE + 40;

fn full_behind_the_owner_s_gone_entry(
    middle: &[(u64, crate::failover::attachments::InstanceId)],
) -> VolumeRecord {
    use crate::failover::records::MAX_EVENTS;
    let own = owner_peer()[0].instance;
    let mut held = stored_volume(&activated(), record().active);
    held.pairs.clear();
    (held.events[0].kind, held.events[0].instance) = (EventKind::Gone, Some(own));
    for &(h, instance) in middle {
        held.push(EventKind::Attach, host(h), ERA).unwrap();
        let entry = held.events.last_mut().unwrap();
        (entry.kind, entry.instance) = (EventKind::Gone, Some(instance));
    }
    held.push(EventKind::Attach, host(OWNER), ERA).unwrap();
    held.events.last_mut().unwrap().instance = Some(own);
    let pair = attach_pair(&held, OWNER);
    let held = held.enroll(host(OWNER), pair, &wide()).unwrap().unwrap();
    assert_eq!(VolumeRecord::decode(&held.encode()), Ok(held.clone()));
    assert_eq!(held.events.len(), MAX_EVENTS);
    held
}

fn fence_peers() -> [crate::failover::attachments::Peer; 2] {
    use crate::failover::attachments::Peer;
    use crate::failover::sim::instance_of_host;
    let standby = Peer {
        host: host(STANDBY),
        instance: instance_of_host(host(STANDBY)),
    };
    [owner_peer()[0], standby]
}

fn fence_room(held: &VolumeRecord, listing: &[String], attached: bool) -> bool {
    use crate::failover::reconcile::mark_room;
    let peers = fence_peers();
    let own = Some(peers[0].instance);
    let mut shown = listing.to_vec();
    if attached {
        shown.push(peers[1].instance.as_str().to_owned());
    }
    mark_room(held, (host(STANDBY), host(OWNER)), own, &peers, &shown)
}

fn fence_room_behind(recorded: &VolumeRecord, listing: &[String]) -> bool {
    fence_room(recorded, listing, false) && fence_room(recorded, listing, true)
}

fn record_the_standby(store: &Shared, listing: &[String]) -> Result<(), ReconcileError> {
    let recorded = reconciler(store).record_standby(
        &StandbyGate::qualified(),
        sid(),
        record().active,
        host(STANDBY),
        ERA,
        &wide(),
        &binding_of(STANDBY, &owner_peer(), Some(listing)),
    );
    recorded.map(drop)
}

#[test]
fn a_full_record_s_shed_leaves_the_fence_the_owner_s_gone_entry_while_another_entry_can_go() {
    let theirs = fence_peers()[1].instance;
    let held = full_behind_the_owner_s_gone_entry(&[(STANDBY, theirs); 14]);
    let (first, second) = (held.events[0].seq, held.events[1].seq);
    let listing = [OWNER_INSTANCE.to_owned()];
    assert!(fence_room(&held, &listing, false));
    let store = seeded_with(held);
    assert_eq!(record_the_standby(&store, &listing), Ok(()));
    let shed = stored_volume(&store, record().active);
    assert!(shed.event(first).is_some(), "the owner's gone entry stays");
    assert_eq!(
        shed.event(second),
        None,
        "the standby's oldest gone entry leaves"
    );
    assert!(fence_room_behind(&shed, &listing));
}

#[test]
fn a_full_record_whose_one_shed_is_the_owner_s_gone_entry_takes_it_from_the_fence() {
    use crate::failover::sim::instance_of_host;
    let other = |at: u64| (SPARE + at, instance_of_host(host(SPARE + at)));
    let others: Vec<_> = (1..=14).map(other).collect();
    let held = full_behind_the_owner_s_gone_entry(&others);
    let first = held.events[0].seq;
    let shown = others.iter().map(|(_, id)| id.as_str().to_owned());
    let listing: Vec<String> = shown.chain([OWNER_INSTANCE.to_owned()]).collect();
    assert!(fence_room(&held, &listing, false));
    let store = seeded_with(held.clone());
    assert_eq!(record_the_standby(&store, &listing), Ok(()));
    let shed = stored_volume(&store, held.volume);
    assert_eq!(shed.event(first), None, "the one entry the write may shed");
    assert!(!fence_room(&shed, &listing, false));
    let unlisted = &listing[1..];
    let store = seeded_with(held.clone());
    assert_eq!(record_the_standby(&store, unlisted), Ok(()));
    let shed = stored_volume(&store, held.volume);
    assert_eq!(shed.event(first), None, "the owner's gone entry leaves");
    let second = held.events[1].seq;
    assert!(shed.event(second).is_some(), "the other host's entry stays");
    assert!(fence_room_behind(&shed, unlisted));
}

#[test]
fn a_first_record_removes_the_fewest_gone_entries_that_leave_the_owner_s_mark_its_row() {
    use crate::failover::attachments::InstanceId;
    use crate::failover::records::MAX_EVENTS;
    use crate::failover::sim::instance_of_host;
    use crate::failover::standbys::Closed;
    use crate::storage::seeded::SplitMix64;
    let own = owner_peer()[0].instance;
    let theirs = fence_peers()[1].instance;
    let third = instance_of_host(host(SPARE + 1));
    let stray = InstanceId::new("i-0fffffffffffffff0").unwrap();
    let pool = [own, third, stray];
    let mut rng = SplitMix64::new(0x4513);
    let mut draw = |bound: u64| rng.below(bound);
    let (mut plain, mut extra, mut swapped, mut tight) = (0, 0, 0, 0);
    let (mut refused, mut barred, mut unjudged) = (0, 0, 0);
    for _ in 0..4000 {
        let mut held = stored_volume(&activated(), record().active);
        held.pairs.clear();
        let (renewed, heavy) = (draw(2) == 0, draw(4));
        let first = match renewed {
            true => EventKind::Gone,
            false => EventKind::Attach,
        };
        (held.events[0].kind, held.events[0].instance) = (first, Some(own));
        let len = MAX_EVENTS - draw(3) as usize;
        while held.events.len() + usize::from(renewed) < len {
            let of = match draw(3) {
                0 if renewed => OWNER,
                0 | 1 => STANDBY,
                _ => SPARE + 1,
            };
            held.push(EventKind::Attach, host(of), ERA).unwrap();
            let entry = held.events.last_mut().unwrap();
            (entry.kind, entry.instance) = match (of, draw(10)) {
                (OWNER, _) => (EventKind::Gone, Some(own)),
                (_, 0..=3) => (EventKind::Detach, None),
                (_, at) if at + heavy >= 10 => (EventKind::Gone, Some(theirs)),
                (_, at) => (EventKind::Gone, Some(pool[at as usize % 3])),
            };
        }
        if renewed {
            held.push(EventKind::Attach, host(OWNER), ERA).unwrap();
            held.events.last_mut().unwrap().instance = Some(own);
        }
        let pair = attach_pair(&held, OWNER);
        let Ok(Some(held)) = held.enroll(host(OWNER), pair, &wide()) else {
            continue;
        };
        if VolumeRecord::decode(&held.encode()) != Ok(held.clone()) {
            continue;
        }
        let shown = [own, third, stray].into_iter().filter(|_| draw(2) == 0);
        let listing: Vec<String> = shown.map(|id| id.as_str().to_owned()).collect();
        let least = usize::from(held.events.len() == MAX_EVENTS);
        let sheds = |record: &VolumeRecord, at: usize| {
            let gone = record.events[at].instance.unwrap();
            gone == own || listing.iter().all(|id| id != gone.as_str())
        };
        let candidates = |record: &VolumeRecord| -> Vec<u32> {
            let removable = record.removable_gone(host(STANDBY));
            let seqs = removable.filter(|&at| sheds(record, at));
            seqs.map(|at| record.events[at].seq).collect()
        };
        let all = candidates(&held);
        let store = seeded_with(held.clone());
        if record_the_standby(&store, &listing).is_err() {
            let bounds = wide();
            let (tenure, entry) = (stored_shard(&store, sid()), (host(STANDBY), Some(theirs)));
            let open = Closed::reserving(&held, &tenure, entry, &bounds).is_none();
            assert!(
                !open || (least == 1 && all.is_empty()),
                "{held:?} {listing:?}"
            );
            refused += usize::from(open);
            continue;
        }
        let after = stored_volume(&store, held.volume);
        let pushed = *after.events.last().unwrap();
        let fits = |set: &[u32]| {
            let mut other = held.clone();
            let leaves = |seq: &u32| {
                let at = other.events.iter().position(|entry| entry.seq == *seq);
                let free = candidates(&other).contains(seq);
                at.filter(|_| free)
                    .map(|at| other.events.remove(at))
                    .is_some()
            };
            if !set.iter().all(leaves) {
                return false;
            }
            other.next = after.next;
            other.events.push(pushed);
            fence_room_behind(&other, &listing)
        };
        let most = match all.len() > 10 {
            true => 2,
            false => all.len(),
        };
        let sized = (0u32..1 << all.len()).filter(|mask| mask.count_ones() as usize <= most);
        let sets = sized.map(|mask| {
            let chosen = (0..all.len()).filter(|at| mask & (1 << at) != 0);
            chosen.map(|at| all[at]).collect::<Vec<u32>>()
        });
        let fewest = sets
            .filter(|set| set.len() >= least && fits(set))
            .map(|set| set.len())
            .min();
        let removed = held.events.len() + 1 - after.events.len();
        barred += usize::from(!fence_room(&held, &listing, false));
        let Some(fewest) = fewest else {
            if most < all.len() {
                unjudged += 1;
                continue;
            }
            assert_eq!(removed, least, "{held:?} {listing:?}");
            assert!(!fence_room_behind(&after, &listing));
            tight += 1;
            continue;
        };
        assert!(fence_room_behind(&after, &listing), "{held:?} {listing:?}");
        assert_eq!(removed, fewest, "{held:?} {listing:?}");
        plain += usize::from(fewest == least);
        extra += usize::from(fewest > least);
        swapped += usize::from(fewest == 1 && least == 1 && !fits(&all[..1]));
    }
    let counts = [plain, extra, swapped, tight, refused, barred, unjudged];
    let [plain, extra, swapped, tight, refused, barred, unjudged] = counts;
    assert!(plain > 2000 && extra > 30 && swapped > 5, "{counts:?}");
    assert!(tight > 5 && refused > 0 && barred > 0, "{counts:?}");
    assert!(unjudged < 20, "{counts:?}");
}

fn around_the_owner_s_attach(
    ahead: &[(u64, crate::failover::attachments::InstanceId)],
    behind: &[(u64, crate::failover::attachments::InstanceId)],
) -> VolumeRecord {
    let own = owner_peer()[0].instance;
    let mut held = stored_volume(&activated(), record().active);
    held.pairs.clear();
    held.events.clear();
    let gone = |held: &mut VolumeRecord, entries: &[(u64, _)]| {
        for &(h, instance) in entries {
            held.push(EventKind::Attach, host(h), ERA).unwrap();
            let entry = held.events.last_mut().unwrap();
            (entry.kind, entry.instance) = (EventKind::Gone, Some(instance));
        }
    };
    gone(&mut held, ahead);
    held.push(EventKind::Attach, host(OWNER), ERA).unwrap();
    held.events.last_mut().unwrap().instance = Some(own);
    gone(&mut held, behind);
    let pair = attach_pair(&held, OWNER);
    let held = held.enroll(host(OWNER), pair, &wide()).unwrap().unwrap();
    assert_eq!(VolumeRecord::decode(&held.encode()), Ok(held.clone()));
    held
}

#[test]
fn a_first_record_removes_each_gone_entry_the_owner_s_mark_needs_gone_and_no_more() {
    use crate::failover::records::MAX_EVENTS;
    let theirs = fence_peers()[1].instance;
    let listing = [OWNER_INSTANCE.to_owned()];
    for (ahead, behind, removed) in [(0, 14, 1), (15, 0, 2)] {
        let held = around_the_owner_s_attach(
            &[(STANDBY, theirs); 15][..ahead],
            &[(STANDBY, theirs); 14][..behind],
        );
        assert_eq!(held.events.len(), ahead + behind + 1);
        let store = seeded_with(held.clone());
        assert_eq!(record_the_standby(&store, &listing), Ok(()));
        let after = stored_volume(&store, held.volume);
        assert_eq!(after.events.len(), MAX_EVENTS - 1, "{ahead} ahead");
        assert!(fence_room_behind(&after, &listing), "{ahead} ahead");
        let oldest = held
            .events
            .iter()
            .filter(|entry| entry.host == host(STANDBY));
        let left: Vec<u32> = oldest.take(removed).map(|entry| entry.seq).collect();
        let stays = |seq: &u32| after.event(*seq).is_some();
        assert!(!left.iter().any(stays), "{ahead} ahead: {after:?}");
    }
    let roomy = around_the_owner_s_attach(&[], &[(STANDBY, theirs); 13]);
    let store = seeded_with(roomy.clone());
    assert_eq!(record_the_standby(&store, &listing), Ok(()));
    let after = stored_volume(&store, roomy.volume);
    assert_eq!(after.events.len(), roomy.events.len() + 1);
    let third = SPARE + 2;
    let bound = crate::failover::sim::instance_of_host(host(third));
    let mut held = around_the_owner_s_attach(&[], &[]);
    held.push(EventKind::Attach, host(third), ERA).unwrap();
    held.events.last_mut().unwrap().instance = Some(bound);
    for _ in 0..14 {
        held.push(EventKind::Attach, host(STANDBY), ERA).unwrap();
        let entry = held.events.last_mut().unwrap();
        (entry.kind, entry.instance) = (EventKind::Gone, Some(theirs));
    }
    assert_eq!(held.events.len(), MAX_EVENTS);
    let both = [OWNER_INSTANCE.to_owned(), bound.as_str().to_owned()];
    let store = seeded_with(held.clone());
    assert_eq!(record_the_standby(&store, &both), Ok(()));
    let after = stored_volume(&store, held.volume);
    assert_eq!(
        after.events.len(),
        MAX_EVENTS - 2,
        "a row for each of the two owed marks"
    );
    assert!(fence_room_behind(&after, &both));
    let gone = held
        .events
        .iter()
        .filter(|entry| entry.host == host(STANDBY));
    let left: Vec<u32> = gone.take(3).map(|entry| entry.seq).collect();
    assert!(!left.iter().any(|seq| after.event(*seq).is_some()));
}

/// FENCE-ROOM over a full record whose candidates exclude each other: the detach of a former host, its gone entry
/// on an instance that nothing lists, the owner's enrolled attach, the former host's gone entry on the attaching
/// standby's instance, a second enrolled attach and eleven bare detaches. The removal of the first gone entry leaves
/// the former host's detach directly ahead of its other gone entry, which no write then removes, and the successor
/// holds one row for the two marks. The removal of the second alone leaves the detach and the first gone entry at
/// the head of the record, a row for each mark. The write removes the second.
#[test]
fn a_first_record_removes_the_one_gone_entry_that_leaves_two_marks_their_rows() {
    use crate::failover::attachments::InstanceId;
    use crate::failover::records::MAX_EVENTS;
    use crate::failover::sim::instance_of_host;
    let own = owner_peer()[0].instance;
    let theirs = fence_peers()[1].instance;
    let (former, displaced, idle) = (SPARE + 1, SPARE + 2, SPARE + 3);
    let second = instance_of_host(host(displaced));
    let stray = InstanceId::new("i-0fffffffffffffff0").unwrap();
    let mut held = stored_volume(&activated(), record().active);
    held.pairs.clear();
    held.events.clear();
    let entry = |held: &mut VolumeRecord, h: u64, kind: EventKind, instance| {
        held.push(EventKind::Attach, host(h), ERA).unwrap();
        let pushed = held.events.last_mut().unwrap();
        (pushed.kind, pushed.instance) = (kind, instance);
    };
    entry(&mut held, former, EventKind::Detach, None);
    entry(&mut held, former, EventKind::Gone, Some(stray));
    entry(&mut held, OWNER, EventKind::Attach, Some(own));
    entry(&mut held, former, EventKind::Gone, Some(theirs));
    entry(&mut held, displaced, EventKind::Attach, Some(second));
    for _ in 0..11 {
        entry(&mut held, idle, EventKind::Detach, None);
    }
    for enrolled in [OWNER, displaced] {
        let pair = attach_pair(&held, enrolled);
        held = (held.enroll(host(enrolled), pair, &wide()).unwrap()).unwrap();
    }
    assert_eq!(VolumeRecord::decode(&held.encode()), Ok(held.clone()));
    assert_eq!(held.events.len(), MAX_EVENTS);
    let (on_stray, on_theirs) = (held.events[1].seq, held.events[3].seq);
    let listing = [OWNER_INSTANCE.to_owned(), second.as_str().to_owned()];
    let store = seeded_with(held.clone());
    assert_eq!(record_the_standby(&store, &listing), Ok(()));
    let after = stored_volume(&store, held.volume);
    assert_eq!(after.events.len(), MAX_EVENTS);
    assert!(
        after.event(on_stray).is_some(),
        "the first gone entry stays"
    );
    assert_eq!(after.event(on_theirs), None, "the second gone entry leaves");
    assert!(fence_room_behind(&after, &listing));
}

#[test]
fn a_full_record_keeps_the_one_gone_entry_that_admits_a_relisted_instance_s_detach() {
    use crate::failover::reconcile::relist_ready;
    use crate::failover::records::MAX_EVENTS;
    use crate::failover::sim::instance_of_host;
    let own = owner_peer()[0].instance;
    let bystander = SPARE + 1;
    let stray = instance_of_host(host(bystander));
    let ahead = [[(bystander, stray)].as_slice(), &[(OWNER, own); 14]].concat();
    let held = around_the_owner_s_attach(&ahead, &[]);
    assert_eq!(held.events.len(), MAX_EVENTS);
    let (witness, redundant) = (held.events[0].seq, held.events[1].seq);
    let listing = [OWNER_INSTANCE.to_owned()];
    let store = seeded_with(held.clone());
    assert_eq!(record_the_standby(&store, &listing), Ok(()));
    let after = stored_volume(&store, held.volume);
    assert!(
        after.event(witness).is_some(),
        "the bystander's entry stays"
    );
    assert_eq!(
        after.event(redundant),
        None,
        "the owner's oldest gone entry"
    );
    assert_eq!(after.events.len(), MAX_EVENTS);
    assert!(fence_room_behind(&after, &listing));
    let relisted = relist_ready(&after, host(bystander), &fence_peers(), &[], &[]);
    assert_eq!(relisted, Some((witness, stray)));
}

#[test]
fn a_full_record_keeps_the_gone_entry_whose_instance_only_a_contradicted_row_holds() {
    use crate::failover::attachments::{InstanceId, Peer};
    use crate::failover::reconcile::{Binding, relist_ready};
    use crate::failover::records::MAX_EVENTS;
    use crate::failover::sim::instance_of_host;
    let own = owner_peer()[0].instance;
    let (bystander, displaced) = (SPARE + 1, SPARE + 2);
    let stray = instance_of_host(host(bystander));
    let moved = InstanceId::new("i-0ddddddddddddddd0").unwrap();
    let ahead = [[(bystander, stray)].as_slice(), &[(OWNER, own); 13]].concat();
    let mut held = around_the_owner_s_attach(&ahead, &[]);
    held.push(EventKind::Attach, host(displaced), ERA).unwrap();
    let pair = attach_pair(&held, displaced);
    let held = held
        .enroll(host(displaced), pair, &wide())
        .unwrap()
        .unwrap();
    let held = ended(&held, displaced);
    assert_eq!(VolumeRecord::decode(&held.encode()), Ok(held.clone()));
    assert_eq!(held.events.len(), MAX_EVENTS);
    assert!(held.records_pair_of(host(displaced)));
    let (witness, redundant) = (held.events[0].seq, held.events[1].seq);
    let of_displaced = |instance| row(host(displaced), Some(instance));
    let rows = [owner_peer()[0], of_displaced(stray)[0]];
    let listing = [OWNER_INSTANCE.to_owned()];
    let gate = StandbyGate::qualified();
    let shed = |stated: &[Peer]| {
        let store = seeded_with(held.clone());
        let binding = Binding {
            stated,
            ..binding_of(STANDBY, &rows, Some(&listing[..]))
        };
        let recorded = reconciler(&store).record_standby(
            &gate,
            sid(),
            held.volume,
            host(STANDBY),
            ERA,
            &wide(),
            &binding,
        );
        assert_eq!(recorded.map(drop), Ok(()));
        let after = stored_volume(&store, held.volume);
        assert_eq!(after.events.len(), MAX_EVENTS);
        let kept = [witness, redundant].map(|seq| after.event(seq).is_some());
        let relisted = relist_ready(&after, host(bystander), &rows, stated, stated);
        (kept, relisted)
    };
    let held_by_row = ([false, true], None);
    assert_eq!(shed(&[]), held_by_row);
    assert_eq!(shed(&of_displaced(stray)), held_by_row);
    let released = ([true, false], Some((witness, stray)));
    assert_eq!(shed(&of_displaced(moved)), released);
}

/// One instance binds at most one attach or ended entry: a standby attach under the instance of another host's live
/// or ended entry conflicts with no write, and so does one whose binding of the owner's live entry repeats the new
/// entry's instance, or names two instances for the owner.
#[test]
fn a_standby_attach_refuses_an_instance_another_entry_binds() {
    use crate::failover::attachments::Peer;
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = activated();
    bump(&store);
    let owner = owner_peer();
    let attach = |store: &Shared, h: u64, binding: &crate::failover::reconcile::Binding<'_>| {
        reconciler(store).record_standby(&gate, sid(), active, host(h), ERA, &wide(), binding)
    };
    attach(&store, SPARE, &binding_of(SPARE, &owner, None)).unwrap();
    let twin = crate::failover::reconcile::Binding {
        instance: instance_of_host(host(SPARE)),
        ..crate::failover::sim::binding(host(SPARE + 1))
    };
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        attach(&store, SPARE + 1, &twin).map(drop),
        Err(ReconcileError::Conflict),
        "a live entry's instance"
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
    edit_volume(&store, active, |held| ended(held, SPARE));
    let ended_at = commits(&store, Key::Volume(active));
    assert_eq!(
        attach(&store, SPARE + 1, &twin).map(drop),
        Err(ReconcileError::Conflict),
        "an ended entry's instance"
    );
    assert_eq!(commits(&store, Key::Volume(active)), ended_at);

    let store = activated();
    bump(&store);
    let held = stored_volume(&store, active);
    let clash = [Peer {
        host: host(OWNER),
        instance: instance_of_host(host(SPARE)),
    }];
    let split = [
        owner[0],
        Peer {
            host: host(OWNER),
            instance: instance_of_host(host(SPARE + 7)),
        },
    ];
    for (unbound, what) in [
        (
            &clash[..],
            "the owner's binding repeats the new entry's instance",
        ),
        (&split[..], "two instances named for the owner"),
    ] {
        assert_eq!(
            attach(&store, SPARE, &binding_of(SPARE, unbound, None)).map(drop),
            Err(ReconcileError::Conflict),
            "{what}"
        );
    }
    assert_eq!(stored_volume(&store, active), held);
}

/// The write binds each live entry without an instance to the instance `unbound` names for its host, whatever the
/// order of its rows, with rows for other hosts and identical repeats. A write whose `unbound` omits a live entry
/// that binds none, or names one instance for two such entries, conflicts with no write, and so does a retry over the
/// recorded host's own live entry that binds no instance.
#[test]
fn a_standby_attach_binds_each_live_entry_unbound_names() {
    use crate::failover::attachments::{InstanceId, Peer};
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let legacy = SPARE + 5;
    let legacy_instance = InstanceId::new("i-0ddddddddddddddd0").unwrap();
    let seeded = || {
        let store = activated();
        bump(&store);
        edit_volume(&store, active, |held| {
            let mut next = held.clone();
            next.push(EventKind::Attach, host(legacy), ERA);
            next
        });
        store
    };
    let instance_of = |held: &VolumeRecord, h: u64| {
        let at = held.live(host(h)).unwrap();
        held.event(at).unwrap().instance
    };
    let stray = Peer {
        host: host(SPARE + 30),
        instance: instance_of_host(host(SPARE + 30)),
    };
    let named = [
        stray,
        Peer {
            host: host(legacy),
            instance: legacy_instance,
        },
        owner_peer()[0],
        owner_peer()[0],
    ];
    let store = seeded();
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        reconciler(&store)
            .record_standby(
                &gate,
                sid(),
                active,
                host(legacy),
                ERA,
                &wide(),
                &binding_of(legacy, &named, None),
            )
            .map(drop),
        Err(ReconcileError::Conflict),
        "a retry over the host's own entry that binds no instance"
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
    reconciler(&store)
        .record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            ERA,
            &wide(),
            &binding_of(SPARE, &named, None),
        )
        .unwrap();
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    let held = stored_volume(&store, active);
    assert_eq!(
        [OWNER, legacy, SPARE].map(|h| instance_of(&held, h)),
        [
            Some(owner_peer()[0].instance),
            Some(legacy_instance),
            Some(instance_of_host(host(SPARE)))
        ]
    );

    let store = seeded();
    let unwritten = stored_volume(&store, active);
    let before = commits(&store, Key::Volume(active));
    let one_for_both = [
        Peer {
            host: host(OWNER),
            instance: legacy_instance,
        },
        Peer {
            host: host(legacy),
            instance: legacy_instance,
        },
    ];
    for (unbound, what) in [
        (&named[..2], "the owner omitted"),
        (&one_for_both[..], "one instance named for two live entries"),
    ] {
        assert_eq!(
            reconciler(&store)
                .record_standby(
                    &gate,
                    sid(),
                    active,
                    host(SPARE),
                    ERA,
                    &wide(),
                    &binding_of(SPARE, unbound, None),
                )
                .map(drop),
            Err(ReconcileError::Conflict),
            "{what}"
        );
    }
    assert_eq!(commits(&store, Key::Volume(active)), before);
    assert_eq!(stored_volume(&store, active), unwritten);
}

#[test]
fn a_standby_attach_binds_an_unbound_entry_only_under_a_listing_that_admits_its_instance() {
    use crate::failover::attachments::{InstanceId, Peer};
    let gate = StandbyGate::qualified();
    let active = record().active;
    let third = SPARE + 5;
    let third_instance = InstanceId::new("i-0ddddddddddddddd0").unwrap();
    let wrong = InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap();
    let stranger = "i-0fffffffffffffff0".to_owned();
    let rows = |ids: &[&str]| -> Vec<String> { ids.iter().map(|id| (*id).to_owned()).collect() };
    let owner_as = |instance: InstanceId| {
        [Peer {
            host: host(OWNER),
            instance,
        }]
    };
    let attempt = |beside_third: bool, named: InstanceId, listing: Option<&[String]>| {
        let store = activated();
        bump(&store);
        if beside_third {
            edit_volume(&store, active, |held| {
                let mut next = held.clone();
                next.push(EventKind::Attach, host(third), ERA);
                next.events.last_mut().unwrap().instance = Some(third_instance);
                next
            });
        }
        let before = (
            commits(&store, Key::Volume(active)),
            stored_volume(&store, active),
        );
        let recorded = reconciler(&store)
            .record_standby(
                &gate,
                sid(),
                active,
                host(SPARE),
                ERA,
                &wide(),
                &binding_of(SPARE, &owner_as(named), listing),
            )
            .map(drop);
        let held = stored_volume(&store, active);
        let owner = held
            .event(held.live(host(OWNER)).unwrap())
            .unwrap()
            .instance;
        let after = (commits(&store, Key::Volume(active)), held);
        (recorded, owner, before == after)
    };
    let own = owner_peer()[0].instance;
    for (beside_third, named, listing, what) in [
        (false, own, Some(rows(&[OWNER_INSTANCE])), "listed"),
        (false, own, Some(rows(&[])), "an empty listing"),
        (false, wrong, Some(rows(&[])), "wrong, an empty listing"),
        (
            true,
            own,
            Some(rows(&[third_instance.as_str()])),
            "every listed instance bound",
        ),
        (false, wrong, None, "wrong, no listing"),
    ] {
        let (recorded, owner, unwritten) = attempt(beside_third, named, listing.as_deref());
        assert_eq!(recorded, Ok(()), "{what}");
        assert_eq!((owner, unwritten), (Some(named), false), "{what}");
    }
    for (beside_third, named, listing, what) in [
        (
            false,
            wrong,
            rows(&[OWNER_INSTANCE]),
            "wrong beside the owner's listed instance",
        ),
        (
            true,
            wrong,
            rows(&[third_instance.as_str(), OWNER_INSTANCE]),
            "wrong beside a bound entry's instance and the owner's",
        ),
        (false, own, rows(&[&stranger]), "unlisted beside a stranger"),
        (
            false,
            own,
            rows(&[OWNER_INSTANCE, &stranger]),
            "listed beside a stranger",
        ),
    ] {
        let (recorded, owner, unwritten) = attempt(beside_third, named, Some(&listing));
        assert_eq!(recorded, Err(ReconcileError::RowUnlisted), "{what}");
        assert_eq!((owner, unwritten), (None, true), "{what}");
    }
}

/// The owner's and third host's live entries both start unbound.
#[test]
fn a_standby_attach_counts_a_listed_instance_that_a_row_gives_another_unbound_entry_as_bound() {
    use crate::failover::attachments::{InstanceId, Peer};
    let gate = StandbyGate::qualified();
    let active = record().active;
    let third = SPARE + 5;
    let third_instance = InstanceId::new("i-0ddddddddddddddd0").unwrap();
    let wrong = InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap();
    let peer = |h: u64, instance| Peer {
        host: host(h),
        instance,
    };
    let rows = [peer(OWNER, wrong), peer(third, third_instance)];
    let one_wrong = [peer(OWNER, owner_peer()[0].instance), peer(third, wrong)];
    let bound =
        |held: &VolumeRecord, h: u64| held.event(held.live(host(h)).unwrap()).unwrap().instance;
    let ids =
        |listed: &[&str]| -> Vec<String> { listed.iter().map(|id| (*id).to_owned()).collect() };
    let all = [OWNER_INSTANCE, third_instance.as_str(), wrong.as_str()];
    for (rows, listing, admitted) in [
        (&rows, ids(&[third_instance.as_str(), wrong.as_str()]), true),
        (&rows, ids(&[]), true),
        (&rows, ids(&[third_instance.as_str()]), true),
        (
            &rows,
            ids(&[third_instance.as_str(), OWNER_INSTANCE]),
            false,
        ),
        (&one_wrong, ids(&all), false),
    ] {
        let store = activated();
        bump(&store);
        edit_volume(&store, active, |held| {
            let mut next = held.clone();
            next.push(EventKind::Attach, host(third), ERA);
            next
        });
        let before = stored_volume(&store, active);
        assert_eq!((bound(&before, OWNER), bound(&before, third)), (None, None));
        let recorded = reconciler(&store)
            .record_standby(
                &gate,
                sid(),
                active,
                host(SPARE),
                ERA,
                &wide(),
                &binding_of(SPARE, rows, Some(&listing)),
            )
            .map(drop);
        let held = stored_volume(&store, active);
        if admitted {
            assert_eq!(recorded, Ok(()), "{listing:?}");
            let binds = (bound(&held, OWNER), bound(&held, third));
            let named = (Some(rows[0].instance), Some(rows[1].instance));
            assert_eq!(binds, named, "{listing:?}");
        } else {
            assert_eq!(recorded, Err(ReconcileError::RowUnlisted), "{listing:?}");
            assert_eq!(held, before, "{listing:?}");
            let seq = before.live(host(third)).unwrap();
            let ended = reconciler(&store)
                .end_attach_bound(
                    &gate,
                    ZONE,
                    sid(),
                    active,
                    host(third),
                    seq,
                    rows,
                    &listing,
                    &[],
                    crate::failover::reconcile::Judged::Exempt,
                )
                .map(drop);
            assert_eq!(ended, Err(ReconcileError::RowUnlisted), "{listing:?}");
            assert_eq!(stored_volume(&store, active), before, "{listing:?}");
        }
    }
    let unnamed = [peer(third, third_instance)];
    let tentative = ids(&[third_instance.as_str()]);
    for (listing, refusal) in [
        (ids(&[OWNER_INSTANCE]), ReconcileError::RowUnlisted),
        (tentative, ReconcileError::RowUnlisted),
        (ids(&[]), ReconcileError::Conflict),
    ] {
        let store = activated();
        bump(&store);
        edit_volume(&store, active, |held| {
            let mut next = held.clone();
            next.push(EventKind::Attach, host(third), ERA);
            next
        });
        let before = stored_volume(&store, active);
        let recorded = reconciler(&store)
            .record_standby(
                &gate,
                sid(),
                active,
                host(SPARE),
                ERA,
                &wide(),
                &binding_of(SPARE, &unnamed, Some(&listing)),
            )
            .map(drop);
        assert_eq!(recorded, Err(refusal), "{listing:?}");
        assert_eq!(stored_volume(&store, active), before, "{listing:?}");
    }
}

#[test]
fn a_standby_attach_reads_no_listed_instance_for_a_host_whose_newest_entry_is_gone() {
    use crate::failover::attachments::{InstanceId, Peer};
    let older = SPARE + 5;
    let older_instance = InstanceId::new("i-0ddddddddddddddd0").unwrap();
    let wrong = InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap();
    let other = InstanceId::new("i-0fffffffffffffff0").unwrap();
    let peer = |h: u64, instance| Peer {
        host: host(h),
        instance,
    };
    let rows = [peer(OWNER, wrong), peer(older, older_instance)];
    let listing = [older_instance.as_str().to_owned()];
    let cases = [
        (None, Ok(())),
        (Some(Some(other)), Err(ReconcileError::RowUnlisted)),
        (Some(None), Err(ReconcileError::RowUnlisted)),
    ];
    for (gone, expected) in cases {
        let mut seed = stored_volume(&activated(), record().active);
        seed.push(EventKind::Attach, host(older), ERA);
        seed.events.last_mut().unwrap().kind = EventKind::Ended;
        if let Some(bound) = gone {
            seed.push(EventKind::Attach, host(older), ERA);
            let newest = seed.events.last_mut().unwrap();
            (newest.kind, newest.instance) = (EventKind::Gone, bound);
        }
        assert_eq!(VolumeRecord::decode(&seed.encode()), Ok(seed.clone()));
        let store = seeded_with(seed);
        let before = stored_volume(&store, record().active);
        let binding = binding_of(SPARE, &rows, Some(&listing));
        let gate = StandbyGate::qualified();
        let recorded = reconciler(&store)
            .record_standby(
                &gate,
                sid(),
                before.volume,
                host(SPARE),
                ERA,
                &wide(),
                &binding,
            )
            .map(drop);
        assert_eq!(recorded, expected, "{gone:?}");
        let held = stored_volume(&store, before.volume);
        match expected {
            Ok(()) => assert!(held.live(host(SPARE)).is_some()),
            Err(_) => assert_eq!(held, before, "{gone:?}"),
        }
    }
}

#[test]
fn a_standby_attach_reads_no_listed_instance_from_two_rows_of_a_host_that_disagree() {
    use crate::failover::attachments::{InstanceId, Peer};
    let gate = StandbyGate::qualified();
    let active = record().active;
    let older = SPARE + 5;
    let older_instance = InstanceId::new("i-0ddddddddddddddd0").unwrap();
    let wrong = InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap();
    let other = InstanceId::new("i-0fffffffffffffff0").unwrap();
    let peer = |h: u64, instance| Peer {
        host: host(h),
        instance,
    };
    let (owner, named) = (peer(OWNER, wrong), peer(older, older_instance));
    let listing = [older_instance.as_str().to_owned()];
    let cases: [(&[Peer], Result<(), ReconcileError>); 4] = [
        (&[owner, named], Ok(())),
        (&[owner, named, named], Ok(())),
        (
            &[owner, named, peer(older, other)],
            Err(ReconcileError::RowUnlisted),
        ),
        (
            &[peer(OWNER, older_instance), named],
            Err(ReconcileError::RowUnlisted),
        ),
    ];
    for (rows, expected) in cases {
        let mut seed = stored_volume(&activated(), active);
        seed.push(EventKind::Attach, host(older), ERA);
        seed.events.last_mut().unwrap().kind = EventKind::Ended;
        let store = seeded_with(seed);
        let before = stored_volume(&store, active);
        assert!(before.bound_by_lookup(host(older)));
        let binding = binding_of(SPARE, rows, Some(&listing));
        let recorded = reconciler(&store)
            .record_standby(&gate, sid(), active, host(SPARE), ERA, &wide(), &binding)
            .map(drop);
        assert_eq!(recorded, expected, "{rows:?}");
        let held = stored_volume(&store, active);
        let owner = held.event(held.live(host(OWNER)).unwrap()).unwrap();
        match expected {
            Ok(()) => assert_eq!(owner.instance, Some(wrong), "{rows:?}"),
            Err(_) => assert_eq!(held, before, "{rows:?}"),
        }
    }
}

#[test]
fn a_standby_attach_reads_the_listed_instance_of_an_entry_that_binds_none_from_its_hosts_row() {
    use crate::failover::attachments::{InstanceId, Peer};
    let gate = StandbyGate::qualified();
    let active = record().active;
    let older = SPARE + 5;
    let older_instance = InstanceId::new("i-0ddddddddddddddd0").unwrap();
    let wrong = InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap();
    let own = owner_peer()[0].instance;
    let ended = |held: &VolumeRecord| {
        let mut next = held.clone();
        next.push(EventKind::Attach, host(older), ERA);
        next.events.last_mut().unwrap().kind = EventKind::Ended;
        next
    };
    let detached = |held: &VolumeRecord| {
        let mut next = held.clone();
        next.push(EventKind::Attach, host(older), ERA);
        next.push(EventKind::Detach, host(older), ERA);
        next
    };
    let of_older = |held: &VolumeRecord| -> Vec<_> {
        let older = held.events.iter().filter(|event| event.host == host(older));
        older.map(|event| (event.kind, event.instance)).collect()
    };
    type Seed<'a> = &'a dyn Fn(&VolumeRecord) -> VolumeRecord;
    for (shape, seed) in [("ended", &ended as Seed<'_>), ("detached", &detached)] {
        let listings = [
            (own, vec![older_instance.as_str().to_owned()], Ok(())),
            (
                wrong,
                vec![
                    older_instance.as_str().to_owned(),
                    OWNER_INSTANCE.to_owned(),
                ],
                Err(ReconcileError::RowUnlisted),
            ),
        ];
        for (named, listing, expected) in listings {
            let store = seeded_with(seed(&stored_volume(&activated(), active)));
            let before = stored_volume(&store, active);
            assert!(before.bound_by_lookup(host(older)), "{shape}");
            let unbound = [
                Peer {
                    host: host(OWNER),
                    instance: named,
                },
                Peer {
                    host: host(older),
                    instance: older_instance,
                },
            ];
            let binding = binding_of(SPARE, &unbound, Some(&listing));
            let recorded = reconciler(&store)
                .record_standby(&gate, sid(), active, host(SPARE), ERA, &wide(), &binding)
                .map(drop);
            assert_eq!(recorded, expected, "{shape}");
            let held = stored_volume(&store, active);
            assert_eq!(of_older(&held), of_older(&before), "{shape}");
            if expected.is_ok() {
                let owner = held.event(held.live(host(OWNER)).unwrap()).unwrap();
                assert_eq!(owner.instance, Some(own), "{shape}");
                assert!(held.live(host(SPARE)).is_some(), "{shape}");
            } else {
                assert_eq!(held, before, "{shape}");
            }
        }
    }
}

/// ATTACH-AFTER-GONE over retained format-2 events: a host whose latest event is a detach, with or without its
/// earlier attach's pair, or a force-detach, takes no new entry, and the step conflicts with no write.
#[test]
fn a_host_whose_latest_event_is_a_detach_or_force_detach_takes_no_new_entry() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (paired, unpaired, forced) = (SPARE + 1, SPARE + 2, SPARE + 3);
    let store = activated();
    bump(&store);
    name_the_active_volume(&store, None);
    edit_volume(&store, active, |held| {
        let mut next = held.clone();
        next.push(EventKind::Attach, host(paired), ERA);
        let mut next = next
            .enroll(host(paired), attach_pair(&next, paired), &wide())
            .unwrap()
            .unwrap();
        next.push(EventKind::Detach, host(paired), ERA);
        next.push(EventKind::Attach, host(unpaired), ERA);
        next.push(EventKind::Detach, host(unpaired), ERA);
        next.push(EventKind::Attach, host(forced), ERA);
        next.push(EventKind::Force, host(forced), ERA);
        next
    });
    assert_eq!(stored_format(&store, active), 2);
    let held = stored_volume(&store, active);
    assert!(held.forced);
    let before = commits(&store, Key::Volume(active));
    for h in [paired, unpaired, forced] {
        assert_eq!(
            reconciler(&store)
                .record_standby(
                    &gate,
                    sid(),
                    active,
                    host(h),
                    ERA,
                    &wide(),
                    &crate::failover::sim::binding(host(h)),
                )
                .map(drop),
            Err(ReconcileError::Conflict),
            "host {h}"
        );
    }
    assert_eq!(commits(&store, Key::Volume(active)), before);
    assert_eq!(stored_volume(&store, active), held);
}

/// A standby attach record whose write's outcome is unknown, retried by a second reconciler, leaves one entry for the
/// host and one witness, on a record with room and on a full record that sheds a gone entry. A committed write's
/// retry finds the entry with no owner peer and no listing and writes nothing; an uncommitted write's retry makes the
/// write once.
#[test]
fn an_unknown_standby_attach_write_leaves_one_entry() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let owner = owner_peer();
    let owner_only: Vec<String> = vec![OWNER_INSTANCE.to_owned()];
    for commit in [true, false] {
        let (full, _) = full_record();
        let roomy = activated();
        bump(&roomy);
        for (store, h, listing) in [
            (&roomy, SPARE, None),
            (&full, SPARE + 40, Some(owner_only.as_slice())),
        ] {
            let attach = |binding: &crate::failover::reconcile::Binding<'_>| {
                reconciler(store).record_standby(
                    &gate,
                    sid(),
                    active,
                    host(h),
                    ERA,
                    &wide(),
                    binding,
                )
            };
            let before = commits(store, Key::Volume(active));
            park(store, STANDBY_WRITE, Arm::Timeout { commit });
            assert_eq!(
                attach(&binding_of(h, &owner, listing)).map(drop),
                Err(ReconcileError::Store(StoreError::Unknown)),
                "commit {commit}"
            );
            assert_eq!(
                commits(store, Key::Volume(active)),
                before + usize::from(commit)
            );
            let retry = if commit {
                binding_of(h, &[], None)
            } else {
                binding_of(h, &owner, listing)
            };
            attach(&retry).unwrap();
            assert_eq!(
                commits(store, Key::Volume(active)),
                before + 1,
                "commit {commit}"
            );
            let held = stored_volume(store, active);
            assert_eq!(
                held.events
                    .iter()
                    .filter(|event| event.host == host(h))
                    .count(),
                1
            );
            assert!(held.live(host(h)).is_some());
            assert_eq!(held.events[0].instance, Some(owner[0].instance));
        }
    }
}

/// The complete listing of the active volume a tick reads in the slot-reuse tests: the owner's instance alone.
fn owner_listing() -> Vec<String> {
    vec![OWNER_INSTANCE.to_owned()]
}

/// The complete listing of the active volume the slot-reuse scripts leave: the shard owner's instance and the instance
/// of every attach or ended entry, since a script detaches an instance only before its gone mark.
fn attached_now(store: &Shared) -> Vec<String> {
    let owner = stored(store).1.owner;
    let mut listing = vec![match owner == host(OWNER) {
        true => OWNER_INSTANCE.to_owned(),
        false => crate::failover::sim::instance_of_host(owner)
            .as_str()
            .to_owned(),
    }];
    for event in stored_volume(store, record().active).events {
        if let (EventKind::Attach | EventKind::Ended, Some(instance)) = (event.kind, event.instance)
        {
            let listed = instance.as_str().to_owned();
            if !listing.contains(&listed) {
                listing.push(listed);
            }
        }
    }
    listing
}

/// Records `h`'s standby attach, binding the owner's entry, and enrolls its pair under its attach's key.
fn attach_enrolled(store: &Shared, h: u64) {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let listing = attached_now(store);
    reconciler(store)
        .record_standby(
            &gate,
            sid(),
            active,
            host(h),
            ERA,
            &wide(),
            &binding_of(h, &owner_peer(), Some(&listing)),
        )
        .unwrap();
    edit_volume(store, active, |held| {
        held.enroll(host(h), attach_pair(held, h), &wide())
            .unwrap()
            .unwrap()
    });
}

/// The owner's drop of `h`'s ended pair after a Report showed its key absent: an exact-version write under the
/// unchanged fence, which the successor rule admits because the prior record holds the entry ended.
fn drop_ended_pair(store: &Shared, h: u64) {
    edit_volume(store, record().active, |held| VolumeRecord {
        pairs: held
            .pairs
            .iter()
            .filter(|p| p.host != host(h))
            .copied()
            .collect(),
        ..held.clone()
    });
}

fn latest_seq(store: &Shared, h: u64) -> u32 {
    stored_volume(store, record().active)
        .latest(host(h))
        .map_or(0, |(seq, _)| seq)
}

/// Slot-reuse tests count listings as settled at or after time 400.
const SETTLE: Settle = Settle {
    requested: 100,
    settle: 300,
};

/// The detach witness of `h`'s ended entry, then its gone mark over two settled listings of every attachment but the
/// witnessed one.
fn detach_and_release(store: &Shared, h: u64) {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let witness = reconciler(store)
        .detachable(ZONE, &shard_held(store), active, host(h), &[], &[])
        .unwrap();
    let (seq, entry) = stored_volume(store, active)
        .latest(host(h))
        .map(|(seq, entry)| (seq, entry.instance))
        .unwrap();
    assert_eq!(
        (
            witness.volume(),
            witness.host(),
            witness.seq(),
            Some(witness.instance())
        ),
        (active, host(h), seq, entry)
    );
    let detached = witness.instance().as_str().to_owned();
    let clean: Vec<String> = attached_now(store)
        .into_iter()
        .filter(|listed| *listed != detached)
        .collect();
    let listings = [
        Listing {
            at: 400,
            instances: &clean,
        },
        Listing {
            at: 800,
            instances: &clean,
        },
    ];
    reconciler(store)
        .release_attach(
            &gate,
            &shard_held(store),
            shard_held(store).standby,
            &[],
            &witness,
            &listings,
            SETTLE,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted),
        )
        .unwrap();
    assert_eq!(
        stored_volume(store, active)
            .latest(host(h))
            .map(|(_, event)| event.kind),
        Some(EventKind::Gone)
    );
}

/// The volume and history bounds hold, and the shard keeps the volume active at its generation, which nothing
/// retired.
fn bounded(store: &Shared, generation: ShardGeneration) {
    use crate::failover::records::{MAX_ATTACHED, MAX_EVENTS};
    let held = stored_volume(store, record().active);
    assert!(held.live_hosts().count() <= MAX_ATTACHED, "{held:?}");
    assert!(held.events.len() <= MAX_EVENTS, "{held:?}");
    assert!(
        matches!(held.state, VolumeState::Fresh | VolumeState::Active),
        "{held:?}"
    );
    let (_, shard) = stored(store);
    assert_eq!(
        (shard.generation, shard.active),
        (generation, record().active)
    );
}

/// END-RECORDED-FIRST: `end_attach` refuses the owner, the named standby and a third host's live attach at `E = 0`
/// with no write; for a third host at `E > 0` it ends the live entry in place with its pair recorded, frees the slot
/// for a new host, reports no naming, and a retry returns the witness with no write. Under a moved tenure the census
/// entry reserved for that host stays while its attach is live and leaves once it ended.
#[test]
fn end_attach_ends_only_a_third_hosts_attach() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (named, third, newcomer) = (SPARE, SPARE + 1, SPARE + 2);
    let unbumped = activated();
    edit_volume(&unbumped, active, |held| {
        let mut next = held.clone();
        next.push(EventKind::Attach, host(third), ERA).unwrap();
        next.events.last_mut().unwrap().instance =
            Some(crate::failover::sim::instance_of_host(host(third)));
        next
    });
    let before = commits(&unbumped, Key::Volume(active));
    assert_eq!(
        reconciler(&unbumped)
            .end_attach(
                &gate,
                sid(),
                record().active,
                host(third),
                latest_seq(&unbumped, third)
            )
            .map(drop),
        Err(ReconcileError::Conflict),
        "E = 0"
    );
    assert_eq!(commits(&unbumped, Key::Volume(active)), before);
    assert!(stored_volume(&unbumped, active).live(host(third)).is_some());
    let store = standby_world(&[named, third], &[named, third]);
    let held = stored_volume(&store, active);
    let owner = held.live(host(OWNER)).unwrap();
    assert!(
        held.event(owner)
            .is_some_and(|entry| entry.instance.is_some())
    );
    assert_eq!(
        held.enrolled(host(OWNER)).map(|pair| pair.key),
        crate::failover::records::attachment_key(owner)
    );
    let slot = slot_for(&store, third);
    crate::failover::takeover::tests::designate(&store, Some(host(named)));
    let before_end = commits(&store, Key::Volume(active));
    for h in [OWNER, named] {
        assert_eq!(
            reconciler(&store)
                .end_attach(
                    &gate,
                    sid(),
                    record().active,
                    host(h),
                    latest_seq(&store, h)
                )
                .map(drop),
            Err(ReconcileError::Conflict),
            "host {h}"
        );
    }
    assert_eq!(commits(&store, Key::Volume(active)), before_end);
    assert_eq!(
        Attach::of(&stored_volume(&store, active), host(newcomer), &wide()),
        Attach::Closed
    );
    crate::failover::takeover::tests::designate(&store, None);
    bump(&store);
    assert_eq!(
        reconciler(&store).release(
            &gate,
            ZONE,
            sid(),
            slot_held(&store),
            |_, _, _| false,
            |_, _, _| false
        ),
        Ok(true),
        "the census entry of a host whose attach is live stays"
    );
    assert_eq!(
        census_held(&store).slot(sid()).map(|entry| entry.host),
        Some(slot.host())
    );
    let pair = stored_volume(&store, active).enrolled(host(third)).unwrap();
    let before_end = commits(&store, Key::Volume(active));
    let live = latest_seq(&store, third);
    for (volume, seq) in [(vol("vol-0e0e0e0e"), live), (active, live + 1)] {
        assert_eq!(
            reconciler(&store)
                .end_attach(&gate, sid(), volume, host(third), seq)
                .map(drop),
            Err(ReconcileError::Conflict),
            "{volume:?}, entry {seq}"
        );
    }
    assert_eq!(commits(&store, Key::Volume(active)), before_end);
    assert!(stored_volume(&store, active).live(host(third)).is_some());
    let ended = reconciler(&store)
        .end_attach(
            &gate,
            sid(),
            record().active,
            host(third),
            latest_seq(&store, third),
        )
        .unwrap();
    assert!(!ended.named());
    let held = stored_volume(&store, active);
    assert_eq!(held.live(host(third)), None);
    assert_eq!(
        held.latest(host(third)).map(|(_, event)| event.kind),
        Some(EventKind::Ended)
    );
    assert!(
        held.recorded().any(|recorded| *recorded == pair),
        "the pair stays recorded"
    );
    assert_eq!(
        Attach::of(&held, host(newcomer), &wide()),
        Attach::Open,
        "the slot is free"
    );
    let written = commits(&store, Key::Volume(active));
    assert_eq!(
        reconciler(&store).end_attach(
            &gate,
            sid(),
            record().active,
            host(third),
            latest_seq(&store, third)
        ),
        Ok(ended)
    );
    assert_eq!(commits(&store, Key::Volume(active)), written);
    assert_eq!(
        reconciler(&store).release(
            &gate,
            ZONE,
            sid(),
            slot_held(&store),
            |_, _, _| false,
            |_, _, _| false
        ),
        Ok(false),
        "the ended host's entry leaves as a host with no live attach"
    );
    assert_eq!(census_held(&store).slot(sid()), None);
}

/// An end write of unknown outcome, retried by a second reconciler, leaves one ended entry and one witness.
#[test]
fn an_unknown_end_write_leaves_one_ended_entry() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = standby_world(&[SPARE], &[SPARE]);
    let seq = latest_seq(&store, SPARE);
    park(&store, 2, Arm::Timeout { commit: true });
    assert_eq!(
        reconciler(&store)
            .end_attach(&gate, sid(), active, host(SPARE), seq)
            .map(drop),
        Err(ReconcileError::Store(StoreError::Unknown))
    );
    let written = commits(&store, Key::Volume(active));
    let ended = reconciler(&store)
        .end_attach(&gate, sid(), active, host(SPARE), seq)
        .unwrap();
    assert!(!ended.named());
    assert_eq!(commits(&store, Key::Volume(active)), written);
    let held = stored_volume(&store, active);
    assert_eq!(
        held.events
            .iter()
            .filter(|event| event.host == host(SPARE) && event.kind == EventKind::Ended)
            .count(),
        1
    );
}

#[test]
fn a_flip_parked_at_the_version_an_end_read_is_refused_behind_the_returned_end() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let third = SPARE + 1;
    for found_ended in [false, true] {
        let (store, _) = spared();
        edit_volume(&store, active, |held| {
            let mut next = held.clone();
            next.push(EventKind::Attach, host(third), ERA).unwrap();
            next.events.last_mut().unwrap().instance =
                Some(crate::failover::sim::instance_of_host(host(third)));
            next
        });
        if found_ended {
            edit_volume(&store, active, |held| ended(held, third));
        }
        bump(&store);
        park(&store, FLIP_WRITE, Arm::Hold);
        assert_eq!(
            reconciler(&store).flip(&gate, sid(), Target::of(&stored(&store).1)),
            Err(ReconcileError::Store(StoreError::Unknown)),
            "found ended {found_ended}: the flip's shard write is parked"
        );
        let volume_writes = commits(&store, Key::Volume(active));
        let ended = reconciler(&store).end_attach(
            &gate,
            sid(),
            active,
            host(third),
            latest_seq(&store, third),
        );
        assert_eq!(ended.map(|ended| ended.named()), Ok(false));
        assert_eq!(
            commits(&store, Key::Volume(active)),
            volume_writes + usize::from(!found_ended),
            "found ended {found_ended}"
        );
        assert_eq!(
            store.release(),
            [Outcome::NotCommitted(Refusal::Condition)],
            "found ended {found_ended}: the parked flip commit"
        );
        assert_eq!(stored(&store).1.active, active);
    }
}

#[test]
fn a_designation_sent_behind_both_writes_of_an_end_is_refused_and_names_no_ended_host() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = standby_world(&[SPARE], &[SPARE]);
    let slot = slot_for(&store, SPARE);
    for arm in [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Pass, Arm::Hold] {
        store.schedule(arm);
    }
    assert_eq!(
        reconciler(&store).designate(&gate, &slot, active).map(drop),
        Err(ReconcileError::Store(StoreError::Unknown)),
        "the designation's shard write is parked"
    );
    let seq = latest_seq(&store, SPARE);
    let ended = reconciler(&store).end_attach(&gate, sid(), active, host(SPARE), seq);
    assert_eq!(ended.map(|ended| ended.named()), Ok(false));
    assert_eq!(
        store.release(),
        [Outcome::NotCommitted(Refusal::Condition)],
        "the parked designation"
    );
    assert_eq!(stored(&store).1.standby, None);
    assert!(stored_volume(&store, active).live(host(SPARE)).is_none());
}

#[test]
fn an_end_whose_write_back_is_refused_or_unanswered_returns_no_witness() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    for found_ended in [false, true] {
        for answer in [None, Some(false), Some(true)] {
            let case = format!("found ended {found_ended}, unanswered write-back {answer:?}");
            let store = standby_world(&[SPARE], &[SPARE]);
            let seq = latest_seq(&store, SPARE);
            if found_ended {
                reconciler(&store)
                    .end_attach(&gate, sid(), active, host(SPARE), seq)
                    .unwrap();
            }
            let inner = store.clone();
            let hook = hooked(
                &store,
                Key::Shard(sid()),
                Point::BeforeWrite,
                move || match answer {
                    None => bump(&inner),
                    Some(commit) => inner.schedule(Arm::Timeout { commit }),
                },
            );
            let mut first =
                Reconciler::new(Client::open(AsReconciler(hook), MemLog::default()).unwrap());
            let refused = match answer {
                None => ReconcileError::Conflict,
                Some(_) => ReconcileError::Store(StoreError::Unknown),
            };
            assert_eq!(
                first.end_attach(&gate, sid(), active, host(SPARE), seq),
                Err(refused),
                "{case}"
            );
            let held = stored_volume(&store, active);
            let kind = held.event(seq).map(|event| event.kind);
            assert_eq!(kind, Some(EventKind::Ended), "{case}: the end write stands");
            let shard_writes = commits(&store, Key::Shard(sid()));
            let volume_writes = commits(&store, Key::Volume(active));
            let retried = reconciler(&store).end_attach(&gate, sid(), active, host(SPARE), seq);
            assert_eq!(retried.map(|ended| ended.named()), Ok(false), "{case}");
            assert_eq!(
                (
                    commits(&store, Key::Shard(sid())),
                    commits(&store, Key::Volume(active))
                ),
                (shard_writes + 1, volume_writes),
                "{case}: the retry writes the shard record alone"
            );
        }
    }
}

#[test]
fn a_delayed_end_retry_keeps_the_hosts_later_attach_live() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = standby_world(&[SPARE], &[SPARE]);
    let first = latest_seq(&store, SPARE);
    park(&store, 2, Arm::Timeout { commit: true });
    assert_eq!(
        reconciler(&store)
            .end_attach(&gate, sid(), active, host(SPARE), first)
            .map(drop),
        Err(ReconcileError::Store(StoreError::Unknown))
    );
    drop_ended_pair(&store, SPARE);
    detach_and_release(&store, SPARE);
    attach_enrolled(&store, SPARE);
    let later = stored_volume(&store, active).live(host(SPARE));
    assert!(later.is_some_and(|later| later > first));
    let written = commits(&store, Key::Volume(active));
    assert_eq!(
        reconciler(&store)
            .end_attach(&gate, sid(), active, host(SPARE), first)
            .map(drop),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(commits(&store, Key::Volume(active)), written);
    assert_eq!(stored_volume(&store, active).live(host(SPARE)), later);
}

/// A designation computed before the end commits after the end's write: `end_attach` reports the shard record
/// naming the ended host, a retry of the end returns the same witness with no write, `need_of` asks for a standby,
/// and a retry of the designation from its reserved slot refuses. With no host shown lost, a fresh host's
/// reservation takes the slot of the named standby that holds no live attach, and the fresh host is then attached,
/// enrolled and designated. Control: while the named standby's attach is live, the same reservation refuses
/// `Taken`. Nothing retires.
#[test]
fn a_designation_racing_the_end_is_reported_and_retires_nothing() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let fresh = SPARE + 1;
    let store = standby_world(&[SPARE], &[SPARE]);
    let generation = stored(&store).1.generation;
    let slot = slot_for(&store, SPARE);
    let reserve_fresh = |store: &Shared| {
        reconciler(store).reserve(
            &gate,
            &Population { cap: 1 },
            &wide(),
            ZONE,
            sid(),
            crate::storage::store_tests::target_now(store, sid()),
            &roomy(host(fresh)),
            |_| None,
            |_, _, _| false,
        )
    };
    let control = standby_world(&[SPARE], &[SPARE]);
    slot_for(&control, SPARE);
    crate::failover::takeover::tests::designate(&control, Some(host(SPARE)));
    assert_eq!(
        reserve_fresh(&control).map(drop),
        Err(ReconcileError::Population(PopulationRefusal::Taken)),
        "control: a named standby whose attach is live keeps its slot"
    );
    let racing = store.clone();
    let hook = hooked(&store, Key::Volume(active), Point::AfterWrite, move || {
        crate::failover::takeover::tests::designate(&racing, Some(host(SPARE)));
    });
    let mut ending = Reconciler::new(Client::open(AsReconciler(hook), MemLog::default()).unwrap());
    let seq = latest_seq(&store, SPARE);
    assert_eq!(
        ending.end_attach(&gate, sid(), active, host(SPARE), seq),
        Err(ReconcileError::Conflict),
        "the designation moved the shard record ahead of the write-back"
    );
    let written = commits(&store, Key::Volume(active));
    let ended = reconciler(&store).end_attach(&gate, sid(), active, host(SPARE), seq);
    assert_eq!(
        ended.map(|ended| ended.named()),
        Ok(true),
        "a retry over the ended entry of a named host"
    );
    assert_eq!(commits(&store, Key::Volume(active)), written);
    let (_, shard) = stored(&store);
    assert_eq!(shard.standby, Some(host(SPARE)));
    let volume = stored_volume(&store, active);
    assert_eq!(
        crate::failover::standbys::need_of(&shard, &volume, |_| false),
        Some(crate::failover::standbys::Need::Standby)
    );
    let designated = commits(&store, Key::Shard(sid()));
    assert_eq!(
        reconciler(&store).designate(&gate, &slot, active).map(drop),
        Err(ReconcileError::Conflict),
        "the replay of a designation whose host's attach ended"
    );
    assert_eq!(commits(&store, Key::Shard(sid())), designated);
    bounded(&store, generation);

    let slot = reserve_fresh(&store).unwrap();
    assert_eq!(slot.host(), host(fresh));
    attach_enrolled(&store, fresh);
    reconciler(&store).designate(&gate, &slot, active).unwrap();
    let (_, shard) = stored(&store);
    assert_eq!(shard.standby, Some(host(fresh)));
    assert_eq!(
        crate::failover::standbys::need_of(&shard, &stored_volume(&store, active), |_| false),
        None
    );
    bounded(&store, generation);
}

/// A designation and the takeover it allows both commit after the end's write: the reread names the ended host
/// owner with no standby, and `end_attach` reports it through the owner alone.
#[test]
fn a_takeover_racing_the_end_is_reported() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = standby_world(&[SPARE], &[SPARE]);
    let racing = store.clone();
    let hook = hooked(&store, Key::Volume(active), Point::AfterWrite, move || {
        crate::failover::takeover::tests::designate(&racing, Some(host(SPARE)));
        let mut other = client(&racing);
        let read = other.read::<ShardRecord>(Key::Shard(sid())).unwrap();
        other
            .take_over(&read, Target::of(read.value()), host(SPARE))
            .unwrap();
    });
    let mut ending = Reconciler::new(Client::open(AsReconciler(hook), MemLog::default()).unwrap());
    let seq = latest_seq(&store, SPARE);
    assert_eq!(
        ending.end_attach(&gate, sid(), active, host(SPARE), seq),
        Err(ReconcileError::Conflict),
        "the takeover moved the shard record ahead of the write-back"
    );
    let (_, shard) = stored(&store);
    assert_eq!((shard.owner, shard.standby), (host(SPARE), None));
    let ended = reconciler(&store).end_attach(&gate, sid(), active, host(SPARE), seq);
    assert_eq!(ended.map(|ended| ended.named()), Ok(true));
    assert_eq!(
        stored_volume(&store, active)
            .latest(host(SPARE))
            .map(|(_, event)| event.kind),
        Some(EventKind::Ended)
    );
}

/// `end_attach` leaves live, with no write, a third host's entry that binds no instance and one whose recorded pair
/// carries a key other than its number's: the deposed owner whose first attach no standby record bound, and a pair
/// whose key a later attach would take.
#[test]
fn end_attach_keeps_an_unbound_entry_and_a_pair_under_another_key() {
    use crate::failover::records::attachment_key;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let mut unbound = stored_volume(&standby_world(&[SPARE], &[SPARE]), active);
    let owner_entry = unbound.live(host(OWNER)).unwrap();
    unbound
        .events
        .iter_mut()
        .find(|event| event.seq == owner_entry)
        .unwrap()
        .instance = None;
    let store = seeded_with(unbound);
    crate::failover::takeover::tests::designate(&store, Some(host(SPARE)));
    let read = client(&store)
        .read::<ShardRecord>(Key::Shard(sid()))
        .unwrap();
    client(&store)
        .take_over(&read, Target::of(read.value()), host(SPARE))
        .unwrap();
    assert_eq!(
        stored_volume(&store, active)
            .latest(host(OWNER))
            .map(|(_, event)| (event.kind, event.instance)),
        Some((EventKind::Attach, None))
    );
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        reconciler(&store)
            .end_attach(
                &gate,
                sid(),
                record().active,
                host(OWNER),
                latest_seq(&store, OWNER)
            )
            .map(drop),
        Err(ReconcileError::Conflict),
        "an entry that binds no instance"
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);

    let store = standby_world(&[SPARE], &[]);
    let seq = stored_volume(&store, active).live(host(SPARE)).unwrap();
    let later = attachment_key(seq + 4).unwrap();
    edit_volume(&store, active, |held| {
        let pair = Pair {
            exhid: crate::failover::evidence_tests::exhid(SPARE as u8),
            key: later,
        };
        let mut next = held.clone();
        next.pairs.push(crate::failover::records::RecordedPair {
            host: host(SPARE),
            attach: seq,
            pair,
            limits: None,
        });
        next
    });
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        reconciler(&store)
            .end_attach(
                &gate,
                sid(),
                record().active,
                host(SPARE),
                latest_seq(&store, SPARE)
            )
            .map(drop),
        Err(ReconcileError::Conflict),
        "a pair under a key a later attach would take"
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
    assert_eq!(stored_volume(&store, active).live(host(SPARE)), Some(seq));

    let store = activated();
    bump(&store);
    cycle(&store, SPARE + 7);
    let spent = stored_volume(&store, active)
        .latest(host(SPARE + 7))
        .map(|(seq, _)| seq)
        .unwrap();
    reconciler(&store)
        .record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            ERA,
            &wide(),
            &binding_of(SPARE, &owner_peer(), Some(&owner_listing())),
        )
        .unwrap();
    let seq = stored_volume(&store, active).live(host(SPARE)).unwrap();
    edit_volume(&store, active, |held| {
        let mut next = held.clone();
        next.pairs.push(crate::failover::records::RecordedPair {
            host: host(SPARE),
            attach: seq,
            pair: Pair {
                exhid: crate::failover::evidence_tests::exhid(SPARE as u8),
                key: attachment_key(spent).unwrap(),
            },
            limits: None,
        });
        next
    });
    reconciler(&store)
        .end_attach(
            &gate,
            sid(),
            record().active,
            host(SPARE),
            latest_seq(&store, SPARE),
        )
        .unwrap();
    assert_eq!(
        stored_volume(&store, active)
            .latest(host(SPARE))
            .map(|(_, event)| event.kind),
        Some(EventKind::Ended),
        "a pair under the key of an earlier entry that is no live attach"
    );
}

/// An unbound entry counts toward `MAX_ATTACHED`. At the cap, the reconciler rejects the attach that would bind the
/// entry and record another host's attach in the same write. Once another live attach ends, the same standby attach
/// commits and binds the entry, allowing `end_attach` to close it.
#[test]
fn an_unbound_entry_at_the_live_cap_keeps_its_slot_until_another_attach_ends() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (named, third, fourth) = (SPARE, SPARE + 1, SPARE + 2);
    let mut unbound = stored_volume(&standby_world(&[named, third], &[named, third]), active);
    let entry = unbound.live(host(third)).unwrap();
    let event = unbound.events.iter_mut().find(|event| event.seq == entry);
    event.unwrap().instance = None;
    let store = seeded_with(unbound);
    crate::failover::takeover::tests::designate(&store, Some(host(named)));
    let attach = |h: u64| {
        let binding = crate::failover::sim::binding(host(h));
        reconciler(&store)
            .record_standby(&gate, sid(), active, host(h), ERA, &wide(), &binding)
            .map(drop)
    };
    let end = |h: u64, seq: u32| {
        reconciler(&store)
            .end_attach(&gate, sid(), active, host(h), seq)
            .map(drop)
    };
    let before = commits(&store, Key::Volume(active));
    assert_eq!(end(third, entry), Err(ReconcileError::Conflict));
    assert_eq!(attach(third), Err(ReconcileError::Conflict));
    assert_eq!(attach(fourth), Err(ReconcileError::Conflict));
    assert_eq!(commits(&store, Key::Volume(active)), before);

    crate::failover::takeover::tests::designate(&store, None);
    assert_eq!(end(named, latest_seq(&store, named)), Ok(()));
    assert_eq!(attach(fourth), Ok(()));
    let bound = stored_volume(&store, active);
    assert_eq!(
        bound.event(entry).and_then(|event| event.instance),
        Some(crate::failover::sim::instance_of_host(host(third)))
    );
    assert_eq!(attach(third), Ok(()));
    assert_eq!(end(third, entry), Ok(()));
    assert_eq!(stored_volume(&store, active).live(host(third)), None);
}

/// END-BINDS at the end write. `end_attach` leaves a third host's entry that binds no instance live, and
/// `end_attach_bound` ends it only with an instance it can bind to it: an instance that another host's live attach
/// binds refuses with no write, and so does one an ended entry binds, since the ended entry's detach would go to
/// an attachment another entry of the record admits. With an instance no attach or ended entry binds, the step's
/// one write ends the entry and binds it. The ended entry then names its instance: the detach
/// witness carries it, the owner's listing check admits it from the record with no peer of the owner's own
/// lookup, and a retry returns the witness with no write.
#[test]
fn end_attach_bound_binds_a_free_instance_to_an_unbound_entry_and_ends_it() {
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (named, third) = (SPARE, SPARE + 1);
    let mut unbound = stored_volume(&standby_world(&[named, third], &[named]), active);
    let entry = unbound.live(host(third)).unwrap();
    let event = unbound.events.iter_mut().find(|event| event.seq == entry);
    event.unwrap().instance = None;
    let store = seeded_with(unbound);
    crate::failover::takeover::tests::designate(&store, Some(host(named)));
    let end = |h: u64, lookup: Option<u64>| {
        let lookup = lookup.map(|of| instance_of_host(host(of)));
        let seq = latest_seq(&store, h);
        reconciler(&store)
            .end_attach_bound(
                &gate,
                ZONE,
                sid(),
                active,
                host(h),
                seq,
                &row(host(h), lookup),
                &[],
                &[],
                crate::failover::reconcile::Judged::Exempt,
            )
            .map(drop)
    };
    let stands = |what: &str| {
        let held = stored_volume(&store, active);
        let event = held.event(entry).unwrap();
        assert_eq!(
            (event.kind, event.instance),
            (EventKind::Attach, None),
            "{what}"
        );
    };

    let before = commits(&store, Key::Volume(active));
    assert_eq!(end(third, None), Err(ReconcileError::Conflict));
    stands("no instance to bind");
    assert_eq!(end(third, Some(named)), Err(ReconcileError::Conflict));
    stands("an instance a live attach binds");
    assert_eq!(commits(&store, Key::Volume(active)), before);

    crate::failover::takeover::tests::designate(&store, None);
    assert_eq!(end(named, None), Ok(()));
    let ended = stored_volume(&store, active);
    let (_, other) = ended.latest(host(named)).unwrap();
    let bound = Some(instance_of_host(host(named)));
    assert_eq!((other.kind, other.instance), (EventKind::Ended, bound));
    let before = commits(&store, Key::Volume(active));
    assert_eq!(end(third, Some(named)), Err(ReconcileError::Conflict));
    stands("an instance an ended entry binds");
    assert_eq!(commits(&store, Key::Volume(active)), before);

    assert_eq!(end(third, Some(third)), Ok(()));
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    let held = stored_volume(&store, active);
    let own = instance_of_host(host(third));
    let event = held.event(entry).unwrap();
    assert_eq!((event.kind, event.instance), (EventKind::Ended, Some(own)));
    assert!(!held.bound_by_lookup(host(third)));
    assert!(held.instances_beside(host(OWNER)).any(|id| *id == own));
    let witness = reconciler(&store)
        .detachable(ZONE, &shard_held(&store), active, host(third), &[], &[])
        .unwrap();
    assert_eq!((witness.seq(), witness.instance()), (entry, own));
    assert_eq!(end(third, Some(third)), Ok(()));
    assert_eq!(end(third, None), Ok(()));
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
}

#[test]
fn end_attach_bound_ends_an_unbound_entry_only_under_a_listing_that_admits_the_rows() {
    use crate::failover::attachments::{InstanceId, Peer};
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (named, third) = (SPARE, SPARE + 1);
    let (owner, standby, own) = (
        instance_of_host(host(OWNER)),
        instance_of_host(host(named)),
        instance_of_host(host(third)),
    );
    let wrong = InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap();
    let stranger = InstanceId::new("i-0fffffffffffffff0").unwrap();
    let peer = |h: u64, instance| Peer {
        host: host(h),
        instance,
    };
    let ids = |listed: &[InstanceId]| -> Vec<String> {
        listed.iter().map(|id| id.as_str().to_owned()).collect()
    };
    let attempt = |unbound: &[u64], rows: &[Peer], listing: &[InstanceId]| {
        let mut held = stored_volume(&standby_world(&[named, third], &[named]), active);
        for &h in unbound {
            let seq = held.live(host(h)).unwrap();
            let event = held.events.iter_mut().find(|event| event.seq == seq);
            event.unwrap().instance = None;
        }
        let entry = held.live(host(third)).unwrap();
        let store = seeded_with(held.clone());
        let before = commits(&store, Key::Volume(active));
        let ended = reconciler(&store)
            .end_attach_bound(
                &gate,
                ZONE,
                sid(),
                active,
                host(third),
                entry,
                rows,
                &ids(listing),
                &[],
                crate::failover::reconcile::Judged::Exempt,
            )
            .map(drop);
        let stored = stored_volume(&store, active);
        let event = *stored.event(entry).unwrap();
        let wrote = commits(&store, Key::Volume(active)) - before;
        assert_eq!(wrote == 0, stored == held);
        for &other in unbound.iter().filter(|&&other| other != third) {
            let live = stored.live(host(other)).unwrap();
            assert_eq!(stored.event(live).unwrap().instance, None);
        }
        (ended, event.kind, event.instance, wrote)
    };
    let ends = |bound: InstanceId| (Ok(()), EventKind::Ended, Some(bound), 1);
    let refused = (Err(ReconcileError::RowUnlisted), EventKind::Attach, None, 0);
    let third_alone: &[u64] = &[third];
    let both: &[u64] = &[OWNER, third];

    let listed = [owner, standby, own];
    assert_eq!(
        attempt(third_alone, &[peer(third, own)], &listed),
        ends(own)
    );
    assert_eq!(attempt(third_alone, &[peer(third, own)], &[]), ends(own));
    let gone = [owner, standby];
    assert_eq!(attempt(third_alone, &[peer(third, own)], &gone), ends(own));
    assert_eq!(
        attempt(third_alone, &[peer(third, wrong)], &gone),
        ends(wrong)
    );

    assert_eq!(
        attempt(third_alone, &[peer(third, wrong)], &listed),
        refused
    );
    let beside = [owner, standby, stranger];
    assert_eq!(attempt(third_alone, &[peer(third, own)], &beside), refused);

    let rows = [peer(OWNER, wrong), peer(third, owner)];
    assert_eq!(attempt(both, &rows, &[owner, standby, own]), refused);
    assert_eq!(attempt(both, &rows, &[owner, standby]), ends(owner));
    let unnamed = [peer(third, owner)];
    assert_eq!(attempt(both, &unnamed, &[owner, standby, own]), refused);
    assert_eq!(attempt(both, &unnamed, &[owner, standby]), ends(owner));
    assert_eq!(attempt(both, &unnamed, &[standby]), ends(owner));
    assert_eq!(attempt(both, &unnamed, &[]), ends(owner));

    let unshown = [peer(third, wrong)];
    assert_eq!(attempt(both, &unshown, &[owner, standby]), refused);
    assert_eq!(attempt(both, &unshown, &[standby]), ends(wrong));

    let named = [peer(OWNER, owner), peer(third, own)];
    assert_eq!(attempt(both, &named, &[owner, standby, own]), ends(own));
    let twice = [peer(third, own), peer(third, wrong)];
    let unnamed = (Err(ReconcileError::Conflict), EventKind::Attach, None, 0);
    assert_eq!(attempt(third_alone, &twice, &listed), unnamed);
    let taken = [peer(third, owner)];
    assert_eq!(attempt(third_alone, &taken, &[owner, standby]), unnamed);
    assert_eq!(attempt(third_alone, &taken, &beside), unnamed);
    assert_eq!(attempt(third_alone, &taken, &listed), unnamed);

    let bound = (Ok(()), EventKind::Ended, Some(own), 1);
    let owner_alone: &[u64] = &[OWNER];
    assert_eq!(
        attempt(owner_alone, &[peer(third, wrong)], &[stranger]),
        bound
    );
}

#[test]
fn end_attach_bound_refuses_a_listing_row_that_is_no_instance_id_for_an_unbound_entry() {
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (named, third) = (SPARE, SPARE + 1);
    let own = instance_of_host(host(third));
    let rows = row(host(third), Some(own));
    let listing = [own.as_str().to_owned(), String::new()];
    for unbound in [true, false] {
        let mut held = stored_volume(&standby_world(&[named, third], &[named]), active);
        let entry = held.live(host(third)).unwrap();
        if unbound {
            let event = held.events.iter_mut().find(|event| event.seq == entry);
            event.unwrap().instance = None;
        }
        let store = seeded_with(held.clone());
        let ended = reconciler(&store)
            .end_attach_bound(
                &gate,
                ZONE,
                sid(),
                active,
                host(third),
                entry,
                &rows,
                &listing,
                &[],
                crate::failover::reconcile::Judged::Exempt,
            )
            .map(drop);
        let stored = stored_volume(&store, active);
        match unbound {
            true => assert_eq!((ended, stored), (Err(ReconcileError::Conflict), held)),
            false => assert_eq!(
                (ended, stored.event(entry).unwrap().kind),
                (Ok(()), EventKind::Ended)
            ),
        }
    }
}

#[test]
fn end_attach_bound_ends_a_listed_and_an_omitted_unbound_entry_in_either_order() {
    use crate::failover::attachments::Peer;
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (detached, attached) = (SPARE, SPARE + 1);
    let rows = [detached, attached].map(|h| Peer {
        host: host(h),
        instance: instance_of_host(host(h)),
    });
    let listing = [OWNER, attached].map(|h| instance_of_host(host(h)).as_str().to_owned());
    for order in [[detached, attached], [attached, detached]] {
        let mut held = stored_volume(&standby_world(&[detached, attached], &[]), active);
        for h in [detached, attached] {
            let seq = held.live(host(h)).unwrap();
            let event = held.events.iter_mut().find(|event| event.seq == seq);
            event.unwrap().instance = None;
        }
        let store = seeded_with(held);
        let before = commits(&store, Key::Volume(active));
        for (ended, h) in order.into_iter().enumerate() {
            let seq = latest_seq(&store, h);
            let end = reconciler(&store)
                .end_attach_bound(
                    &gate,
                    ZONE,
                    sid(),
                    active,
                    host(h),
                    seq,
                    &rows,
                    &listing,
                    &[],
                    crate::failover::reconcile::Judged::Exempt,
                )
                .map(drop);
            assert_eq!(end, Ok(()), "{order:?}");
            assert_eq!(commits(&store, Key::Volume(active)), before + ended + 1);
            let held = stored_volume(&store, active);
            for (at, other) in order.into_iter().enumerate() {
                let (_, event) = held.latest(host(other)).unwrap();
                let bound = (EventKind::Ended, Some(instance_of_host(host(other))));
                let expected = if at <= ended {
                    bound
                } else {
                    (EventKind::Attach, None)
                };
                assert_eq!((event.kind, event.instance), expected, "{order:?}");
            }
        }
    }
}

#[test]
fn a_row_that_names_the_relisted_instance_of_another_host_s_gone_entry_binds_no_entry() {
    use crate::failover::attachments::{InstanceId, Peer};
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (named, third, gone) = (SPARE, SPARE + 1, SPARE + 5);
    let gone_instance = InstanceId::new("i-0ddddddddddddddd0").unwrap();
    let peer = |h: u64, instance| Peer {
        host: host(h),
        instance,
    };
    let with_gone = |mut held: VolumeRecord| {
        held.push(EventKind::Attach, host(gone), ERA);
        let entry = held.events.last_mut().unwrap();
        (entry.kind, entry.instance) = (EventKind::Gone, Some(gone_instance));
        held
    };
    let id = |instance: InstanceId| instance.as_str().to_owned();
    let bound_in = |held: &VolumeRecord, h: u64| held.latest(host(h)).unwrap().1.instance;

    let rows = [peer(third, gone_instance)];
    let beside = [OWNER, named].map(|h| id(instance_of_host(host(h))));
    for relisted in [true, false] {
        let mut held = stored_volume(&standby_world(&[named, third], &[named]), active);
        let entry = held.live(host(third)).unwrap();
        let event = held.events.iter_mut().find(|event| event.seq == entry);
        event.unwrap().instance = None;
        let held = with_gone(held);
        let store = seeded_with(held.clone());
        let mut listing = beside.to_vec();
        listing.extend(relisted.then(|| id(gone_instance)));
        let ended = reconciler(&store)
            .end_attach_bound(
                &gate,
                ZONE,
                sid(),
                active,
                host(third),
                entry,
                &rows,
                &listing,
                &[],
                crate::failover::reconcile::Judged::Exempt,
            )
            .map(drop);
        let stored = stored_volume(&store, active);
        match relisted {
            true => assert_eq!((ended, stored), (Err(ReconcileError::RowUnlisted), held)),
            false => assert_eq!(
                (ended, bound_in(&stored, third)),
                (Ok(()), Some(gone_instance))
            ),
        }
    }

    let rows = [peer(OWNER, gone_instance)];
    for relisted in [true, false] {
        let store = seeded_with(with_gone(stored_volume(&activated(), active)));
        let before = stored_volume(&store, active);
        let listing: Vec<String> = relisted.then(|| id(gone_instance)).into_iter().collect();
        let binding = binding_of(SPARE, &rows, Some(&listing));
        let recorded = reconciler(&store)
            .record_standby(&gate, sid(), active, host(SPARE), ERA, &wide(), &binding)
            .map(drop);
        let stored = stored_volume(&store, active);
        match relisted {
            true => assert_eq!(
                (recorded, stored),
                (Err(ReconcileError::RowUnlisted), before)
            ),
            false => assert_eq!(
                (recorded, bound_in(&stored, OWNER)),
                (Ok(()), Some(gone_instance))
            ),
        }
    }
}

#[test]
fn true_rows_refuse_no_binding_write_and_one_wrong_row_binds_no_entry_that_the_listing_contradicts()
{
    use crate::failover::attachments::{InstanceId, Peer};
    use crate::failover::sim::instance_of_host;
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Row {
        True,
        Absent,
        Unheld,
        Of(u64),
    }
    type Entry = (bool, Row, bool);
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (ending, third) = (SPARE, SPARE + 1);
    let unheld = InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap();
    let own = |h: u64| instance_of_host(host(h));
    let named = |h: u64, row: Row| match row {
        Row::True => Some(own(h)),
        Row::Absent => None,
        Row::Unheld => Some(unheld),
        Row::Of(other) => Some(own(other)),
    };
    let states = |h: u64| -> Vec<Entry> {
        let others = [OWNER, ending, third].into_iter().filter(|&o| o != h);
        let rows = [Row::True, Row::Absent, Row::Unheld].into_iter();
        let rows: Vec<Row> = rows.chain(others.map(Row::Of)).collect();
        let bound = [true, false].into_iter();
        let of = bound.flat_map(|bound| rows.iter().map(move |&row| (bound, row)));
        of.flat_map(|(bound, row)| [true, false].map(|listed| (bound, row, listed)))
            .collect()
    };
    let scene = |base: &VolumeRecord, world: &[(u64, Entry)], stray: bool| {
        let mut held = base.clone();
        for &(h, _) in world.iter().filter(|(_, entry)| !entry.0) {
            let seq = held.live(host(h)).unwrap();
            let event = held.events.iter_mut().find(|event| event.seq == seq);
            event.unwrap().instance = None;
        }
        let rows = world.iter().filter_map(|&(h, (_, row, _))| {
            let instance = named(h, row)?;
            Some(Peer {
                host: host(h),
                instance,
            })
        });
        let listed = world.iter().filter(|(_, entry)| entry.2);
        let listing = listed.map(|&(h, _)| own(h).as_str().to_owned());
        let stray = stray.then(|| unheld.as_str().to_owned());
        (
            held,
            rows.collect::<Vec<Peer>>(),
            listing.chain(stray).collect::<Vec<String>>(),
        )
    };
    let judged = |world: &[(u64, Entry)]| {
        let is = |row: Row| move |&&(_, entry): &&(u64, Entry)| entry.1 == row;
        let all_true = world.iter().filter(is(Row::True)).count() == world.len();
        let absent = world.iter().filter(is(Row::Absent)).count();
        let wrong = |&&(_, (_, row, _)): &&(u64, Entry)| !matches!(row, Row::True | Row::Absent);
        let mut wrong = world.iter().filter(wrong);
        let one = wrong
            .next()
            .filter(|_| absent == 0 && wrong.next().is_none());
        (all_true, one.copied())
    };
    let bound_in = |held: &VolumeRecord, h: u64| {
        let (_, event) = held.latest(host(h)).unwrap();
        event.instance
    };
    let by_wrong_row = |seeded: &VolumeRecord, stored: &VolumeRecord, (h, entry): (u64, Entry)| {
        let given = bound_in(seeded, h).is_none() && bound_in(stored, h) == named(h, entry.1);
        (given, entry.1 != Row::Unheld || entry.2)
    };

    let base = stored_volume(&standby_world(&[ending, third], &[]), active);
    let (mut ends, mut held_back, mut hidden) = (0, 0, 0);
    let worlds = |hosts: &[u64]| -> Vec<Vec<(u64, Entry)>> {
        let mut worlds = vec![Vec::new()];
        for &h in hosts {
            let wider = worlds.iter().flat_map(|world| {
                let entries = states(h).into_iter();
                entries.map(move |entry| [world.as_slice(), &[(h, entry)]].concat())
            });
            worlds = wider.collect();
        }
        worlds
    };
    for stray in [false, true] {
        for world in worlds(&[OWNER, ending, third]) {
            let stuck = world[1].1;
            if stuck.0 {
                continue;
            }
            let (held, rows, listing) = scene(&base, &world, stray);
            let store = seeded_with(held.clone());
            let seq = held.live(host(ending)).unwrap();
            let ended = reconciler(&store)
                .end_attach_bound(
                    &gate,
                    ZONE,
                    sid(),
                    active,
                    host(ending),
                    seq,
                    &rows,
                    &listing,
                    &[],
                    crate::failover::reconcile::Judged::Exempt,
                )
                .map(drop);
            let stored = stored_volume(&store, active);
            assert_eq!(ended.is_err(), stored == held, "{world:?}, {stray}");
            let (all_true, one) = judged(&world);
            if all_true && stray {
                let refused = Err(ReconcileError::RowUnlisted);
                assert_eq!(ended, refused, "{world:?}");
                held_back += 1;
            } else if all_true {
                assert_eq!(ended, Ok(()), "{world:?}");
                assert_eq!(bound_in(&stored, ending), Some(own(ending)), "{world:?}");
                ends += 1;
            }
            if let Some(wrong) = one {
                let (given, shown) = by_wrong_row(&held, &stored, wrong);
                assert!(!(given && shown), "{world:?}, {stray}");
                hidden += usize::from(given);
            }
            if stuck.1 == Row::Absent {
                assert_eq!(ended, Err(ReconcileError::Conflict), "{world:?}");
            }
        }
    }
    assert_eq!((ends, held_back, hidden), (32, 32, 32));

    let base = stored_volume(&standby_world(&[ending], &[]), active);
    let (mut records, mut held_back, mut hidden) = (0, 0, 0);
    for stray in [false, true] {
        for world in worlds(&[OWNER, ending]) {
            let (held, rows, listing) = scene(&base, &world, stray);
            let store = seeded_with(held.clone());
            let binding = binding_of(third, &rows, Some(&listing));
            let recorded = reconciler(&store)
                .record_standby(&gate, sid(), active, host(third), ERA, &wide(), &binding)
                .map(drop);
            let stored = stored_volume(&store, active);
            assert_eq!(recorded.is_err(), stored == held, "{world:?}, {stray}");
            let (all_true, one) = judged(&world);
            let binds = world.iter().any(|(_, entry)| !entry.0);
            if all_true && stray && binds {
                let refused = Err(ReconcileError::RowUnlisted);
                assert_eq!(recorded, refused, "{world:?}");
                held_back += 1;
            } else if all_true {
                assert_eq!(recorded, Ok(()), "{world:?}, {stray}");
                for &(h, _) in &world {
                    assert_eq!(bound_in(&stored, h), Some(own(h)), "{world:?}");
                }
                records += 1;
            }
            if let Some(wrong) = one {
                let (given, shown) = by_wrong_row(&held, &stored, wrong);
                assert!(!(given && shown), "{world:?}, {stray}");
                hidden += usize::from(given);
            }
            let unfilled = |&(_, entry): &(u64, Entry)| !entry.0 && entry.1 == Row::Absent;
            if world.iter().any(unfilled) {
                assert!(recorded.is_err(), "{world:?}");
            }
        }
    }
    assert_eq!((records, held_back, hidden), (20, 12, 16));
}

#[test]
fn end_attach_bound_reads_no_listed_instance_from_two_rows_of_a_host_that_disagree() {
    use crate::failover::attachments::{InstanceId, Peer};
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (named, third, older) = (SPARE, SPARE + 1, SPARE + 5);
    let older_instance = InstanceId::new("i-0ddddddddddddddd0").unwrap();
    let wrong = InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap();
    let other = InstanceId::new("i-0fffffffffffffff0").unwrap();
    let peer = |h: u64, instance| Peer {
        host: host(h),
        instance,
    };
    let (stuck, listed) = (peer(third, wrong), peer(older, older_instance));
    let listing = [
        instance_of_host(host(OWNER)).as_str().to_owned(),
        instance_of_host(host(named)).as_str().to_owned(),
        older_instance.as_str().to_owned(),
    ];
    let cases: [(&[Peer], Result<(), ReconcileError>); 4] = [
        (&[stuck, listed], Ok(())),
        (&[stuck, listed, listed], Ok(())),
        (
            &[stuck, listed, peer(older, other)],
            Err(ReconcileError::RowUnlisted),
        ),
        (
            &[peer(third, older_instance), listed],
            Err(ReconcileError::RowUnlisted),
        ),
    ];
    for (rows, expected) in cases {
        let mut held = stored_volume(&standby_world(&[named, third], &[named]), active);
        let entry = held.live(host(third)).unwrap();
        let event = held.events.iter_mut().find(|event| event.seq == entry);
        event.unwrap().instance = None;
        held.push(EventKind::Attach, host(older), ERA);
        held.events.last_mut().unwrap().kind = EventKind::Ended;
        assert!(held.bound_by_lookup(host(older)));
        let store = seeded_with(held.clone());
        let ended = reconciler(&store)
            .end_attach_bound(
                &gate,
                ZONE,
                sid(),
                active,
                host(third),
                entry,
                rows,
                &listing,
                &[],
                crate::failover::reconcile::Judged::Exempt,
            )
            .map(drop);
        assert_eq!(ended, expected, "{rows:?}");
        let stored = stored_volume(&store, active);
        let event = stored.event(entry).unwrap();
        match expected {
            Ok(()) => assert_eq!(
                (event.kind, event.instance),
                (EventKind::Ended, Some(wrong)),
                "{rows:?}"
            ),
            Err(_) => assert_eq!(stored, held, "{rows:?}"),
        }
    }
}

/// A stored record can hold an ended entry that names no instance, though no end leaves one. Its readers refuse it
/// what an instance is needed for and leave it as it is: `detachable` gives no witness, `release_attach` marks
/// nothing gone under a witness made for the host's instance, an end over it returns its witness and binds
/// nothing, with or without an instance to bind, and the host takes no new attach while the entry stands
/// (`Closed::OwnEntry`). The owner's listing check gets no instance for it from the record: the host is one the
/// owner's caller binds through its own lookup (`bound_by_lookup`).
#[test]
fn an_ended_entry_that_names_no_instance_takes_no_witness_no_gone_mark_and_no_instance() {
    use crate::failover::sim::instance_of_host;
    use crate::failover::standbys::Closed;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (named, third) = (SPARE, SPARE + 1);
    let mut unnamed = stored_volume(&standby_world(&[named, third], &[named]), active);
    let entry = unnamed.live(host(third)).unwrap();
    let event = unnamed.events.iter_mut().find(|event| event.seq == entry);
    let event = event.unwrap();
    (event.kind, event.instance) = (EventKind::Ended, None);
    let store = seeded_with(unnamed.clone());
    crate::failover::takeover::tests::designate(&store, Some(host(named)));
    let own = instance_of_host(host(third));
    let before = commits(&store, Key::Volume(active));

    let witness =
        reconciler(&store).detachable(ZONE, &shard_held(&store), active, host(third), &[], &[]);
    assert_eq!(witness.map(drop), Err(ReconcileError::Conflict));
    let forged = Detachable::forged(ZONE, active, host(third), entry, own);
    let clean = |at: u64| Listing { at, instances: &[] };
    let timing = Settle {
        requested: 0,
        settle: 300,
    };
    let two = [clean(400), clean(700)];
    let released = reconciler(&store).release_attach(
        &gate,
        &shard_held(&store),
        shard_held(&store).standby,
        &[],
        &forged,
        &two,
        timing,
        &[],
        &[],
        || Err(crate::failover::attachments::Unlisted),
    );
    assert_eq!(released.map(drop), Err(ReconcileError::Conflict));
    for lookup in [None, Some(own)] {
        let rows = row(host(third), lookup);
        let ended = reconciler(&store).end_attach_bound(
            &gate,
            ZONE,
            sid(),
            active,
            host(third),
            entry,
            &rows,
            &[],
            &[],
            crate::failover::reconcile::Judged::Exempt,
        );
        assert_eq!(ended.map(drop), Ok(()));
    }
    assert_eq!(commits(&store, Key::Volume(active)), before);
    let held = stored_volume(&store, active);
    assert_eq!(held, unnamed);
    assert_eq!(
        Closed::of(&held, host(third), &wide()),
        Some(Closed::OwnEntry)
    );
    assert!(held.bound_by_lookup(host(third)));
    assert!(!held.instances_beside(host(OWNER)).any(|id| *id == own));
}

/// The entries `end_binds` admits, clause by clause, over one record: the owner's entry, a named standby's live
/// attach and a third host's live attach that binds no instance. It admits that entry for an instance no attach or
/// ended entry binds, and for one a gone entry binds. It refuses an instance a live attach binds and one an ended
/// entry binds. And it refuses wherever `end_ready` refuses an entry for more than its instance, so the two cannot
/// differ on what an end may take: a host with no entry, a latest entry that is ended, and a pair under a key
/// that is neither the entry's own nor a spent one. An entry that binds an instance is `end_ready`'s alone.
#[test]
fn end_binds_admits_an_unbound_attach_for_a_free_instance_and_refuses_where_end_ready_refuses() {
    use crate::failover::reconcile::{end_binds, end_ready, end_unbound};
    use crate::failover::records::attachment_key;
    use crate::failover::sim::instance_of_host;
    let active = record().active;
    let (named, third) = (SPARE, SPARE + 1);
    let world = standby_world(&[named, third], &[named]);
    let mut base = stored_volume(&world, active);
    let entry = base.live(host(third)).unwrap();
    let at = |held: &VolumeRecord, seq: u32| held.events.iter().position(|e| e.seq == seq).unwrap();
    let unbound = at(&base, entry);
    base.events[unbound].instance = None;
    let peer = at(&base, base.live(host(named)).unwrap());
    let (own, other) = (instance_of_host(host(third)), instance_of_host(host(named)));
    assert_eq!(base.events[peer].instance, Some(other));

    assert_eq!(end_ready(&base, host(third)), None);
    assert_eq!(end_binds(&base, host(third), own), Some(entry));
    assert_eq!(
        end_binds(&base, host(third), other),
        None,
        "a live attach binds it"
    );
    let mut ended = base.clone();
    ended.events[peer].kind = EventKind::Ended;
    assert_eq!(
        end_binds(&ended, host(third), other),
        None,
        "an ended entry binds it"
    );
    let mut gone = base.clone();
    gone.events[peer].kind = EventKind::Gone;
    assert_eq!(end_binds(&gone, host(third), other), Some(entry));

    let mut bound = base.clone();
    bound.events[unbound].instance = Some(own);
    assert_eq!(end_ready(&bound, host(third)), Some(entry));
    assert_eq!(
        end_binds(&bound, host(third), instance_of_host(host(99))),
        None
    );

    let mut closed = base.clone();
    closed.events[unbound].kind = EventKind::Ended;
    let mut pinned = base.clone();
    pinned.pairs.push(RecordedPair {
        host: host(third),
        attach: entry,
        pair: Pair {
            exhid: crate::failover::evidence_tests::exhid(third as u8),
            key: attachment_key(entry + 4).unwrap(),
        },
        limits: None,
    });
    let refusals = [
        (&base, host(99), "a host with no entry"),
        (&closed, host(third), "a latest entry that is ended"),
        (
            &pinned,
            host(third),
            "a pair under a key a later attach would take",
        ),
    ];
    for (held, of, what) in refusals {
        // The refusal stands once the entry binds an instance, so it is none of `end_ready`'s for the instance.
        let mut named_instance = held.clone();
        for event in &mut named_instance.events {
            event.instance = event.instance.or(Some(own));
        }
        assert_eq!(end_ready(&named_instance, of), None, "{what}");
        assert_eq!(end_binds(held, of, own), None, "{what}");
    }

    // `end_unbound`, which the end step builds from, is `end_binds` for an instance no entry binds, on each
    // record above.
    let free = instance_of_host(host(98));
    let records = [
        (&base, third, "the entry that binds none"),
        (&ended, third, "beside an ended entry"),
        (&gone, third, "beside a gone entry"),
        (&bound, third, "an entry that binds an instance"),
        (&closed, third, "a latest entry that is ended"),
        (&pinned, third, "a pair under a foreign key"),
        (&base, 99, "a host with no entry"),
    ];
    for (held, of, what) in records {
        let admitted = end_binds(held, host(of), free);
        assert_eq!(end_unbound(held, host(of)), admitted, "{what}");
    }
}

/// The binding end writes exactly where `end_binds` admits the entry, so the plan, which asks `end_binds` of the
/// surveyed record, and the step, whose write the successor rule judges, cannot differ: one record for each
/// clause of `end_binds`, the step run on a store that holds it. Where `end_binds` refuses, the step writes
/// nothing, the record stands and no store error returns; where it admits, the one write ends the entry under
/// the instance.
#[test]
fn the_binding_end_writes_exactly_where_end_binds_admits() {
    use crate::failover::reconcile::end_binds;
    use crate::failover::records::attachment_key;
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (named, third) = (SPARE, SPARE + 1);
    let mut base = stored_volume(&standby_world(&[named, third], &[]), active);
    let entry = base.live(host(third)).unwrap();
    let at = |held: &VolumeRecord, seq: u32| held.events.iter().position(|e| e.seq == seq).unwrap();
    let unbound = at(&base, entry);
    base.events[unbound].instance = None;
    let peer = at(&base, base.live(host(named)).unwrap());
    let (own, other) = (instance_of_host(host(third)), instance_of_host(host(named)));
    let with = |at: usize, kind: EventKind| {
        let mut held = base.clone();
        held.events[at].kind = kind;
        held
    };
    let mut pinned = base.clone();
    pinned.pairs.push(RecordedPair {
        host: host(third),
        attach: entry,
        pair: Pair {
            exhid: crate::failover::evidence_tests::exhid(third as u8),
            key: attachment_key(entry + 4).unwrap(),
        },
        limits: None,
    });
    let cases = [
        (base.clone(), third, own, true, "a free instance"),
        (
            pinned,
            third,
            own,
            false,
            "a pair under a key a later attach would take",
        ),
        (base.clone(), third, other, false, "a live attach binds it"),
        (
            with(peer, EventKind::Ended),
            third,
            other,
            false,
            "an ended entry binds it",
        ),
        (
            with(peer, EventKind::Gone),
            third,
            other,
            true,
            "a gone entry held it",
        ),
        (base.clone(), 99, own, false, "a host with no entry"),
        (
            with(unbound, EventKind::Ended),
            third,
            own,
            false,
            "a latest entry that is ended",
        ),
    ];
    for (held, of, lookup, admitted, what) in cases {
        let admits = end_binds(&held, host(of), lookup);
        assert_eq!(admits, admitted.then_some(entry), "{what}");
        let store = seeded_with(held.clone());
        let before = commits(&store, Key::Volume(active));
        let ended = reconciler(&store).end_attach_bound(
            &gate,
            ZONE,
            sid(),
            active,
            host(of),
            entry,
            &row(host(of), Some(lookup)),
            &[],
            &[],
            crate::failover::reconcile::Judged::Exempt,
        );
        let wrote = commits(&store, Key::Volume(active)) - before;
        assert_eq!(wrote, usize::from(admitted), "{what}: {ended:?}");
        let stored = stored_volume(&store, active);
        if admitted {
            assert_eq!(ended.map(drop), Ok(()), "{what}");
            let event = stored.event(entry).unwrap();
            assert_eq!(
                (event.kind, event.instance),
                (EventKind::Ended, Some(lookup)),
                "{what}"
            );
        } else {
            let store_error = matches!(ended, Err(ReconcileError::Store(_)));
            assert!(!store_error, "{what}: {ended:?}");
            assert_eq!(stored, held, "{what}");
        }
    }
}

/// A record whose attach and ended entries already share an instance takes no standby attach, though the new
/// entry's instance is free: the successor rule judges the instances a write gives and leaves the record's own
/// pairs to the step. Control: the same record with the two entries on their own instances takes the attach.
#[test]
fn a_standby_attach_refuses_a_record_whose_own_entries_share_an_instance() {
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (named, third, fresh) = (SPARE, SPARE + 1, SPARE + 2);
    let apart = stored_volume(&standby_world(&[named], &[]), active);
    let mut shared = apart.clone();
    let seq = shared.push(EventKind::Ended, host(third), ERA).unwrap();
    let twin = shared.events.iter_mut().find(|event| event.seq == seq);
    twin.unwrap().instance = Some(instance_of_host(host(named)));
    let mut own = shared.clone();
    let twin = own.events.iter_mut().find(|event| event.seq == seq);
    twin.unwrap().instance = Some(instance_of_host(host(third)));
    for (held, taken, what) in [
        (
            shared,
            false,
            "an ended entry shares a live attach's instance",
        ),
        (own, true, "each entry binds its own instance"),
    ] {
        let store = seeded_with(held.clone());
        let before = commits(&store, Key::Volume(active));
        let binding = crate::failover::sim::binding(host(fresh));
        let recorded = reconciler(&store)
            .record_standby(&gate, sid(), active, host(fresh), ERA, &wide(), &binding)
            .map(drop);
        let wrote = commits(&store, Key::Volume(active)) - before;
        if taken {
            assert_eq!((recorded, wrote), (Ok(()), 1), "{what}");
        } else {
            assert_eq!(
                (recorded, wrote),
                (Err(ReconcileError::Conflict), 0),
                "{what}"
            );
            assert_eq!(stored_volume(&store, active), held, "{what}");
        }
    }
}

/// A stored record that already holds two entries on one instance stays writable by every move that gives that
/// instance to no further entry, and is refused like any other record where a write gives an entry an instance
/// bound elsewhere. The record holds a live attach and an ended entry of another host on one instance, beside a
/// live attach that binds none. Each move goes through `Client::replace` on a store that holds the record. Five
/// commit: a new attach that arrives unbound, which leaves every binding as it was; the gone mark of the ended
/// entry, which releases one of the two bindings; the end of the live attach that binds the instance; a first
/// instance that no entry holds for the unbound attach; and a new attach that arrives bound to an instance no
/// entry holds. Three are refused under `SuccessorRule::Events` with no request to the store and the stored
/// record as it was: the unbound attach takes the held instance as it stays an attach, the same in the write
/// that ends it, and a new attach arrives bound to it.
#[test]
fn a_record_that_holds_two_entries_on_one_instance_takes_every_move_but_a_further_binding_of_it() {
    use crate::failover::records::SuccessorRule;
    use crate::failover::sim::instance_of_host;
    let active = record().active;
    let (named, twin, mover, fresh) = (SPARE, SPARE + 1, SPARE + 2, SPARE + 3);
    let held_instance = instance_of_host(host(named));
    let mut held = stored_volume(&standby_world(&[named, mover], &[]), active);
    let entry = |held: &mut VolumeRecord, seq: u32, kind: EventKind, instance: Option<_>| {
        let event = held.events.iter_mut().find(|event| event.seq == seq);
        let event = event.unwrap();
        (event.kind, event.instance) = (kind, instance);
    };
    let (binder, unbound) = (
        held.live(host(named)).unwrap(),
        held.live(host(mover)).unwrap(),
    );
    entry(&mut held, unbound, EventKind::Attach, None);
    let ended = held.push(EventKind::Ended, host(twin), ERA).unwrap();
    entry(&mut held, ended, EventKind::Ended, Some(held_instance));
    let moved = |seq: u32, kind: EventKind, instance: Option<_>| {
        let mut next = held.clone();
        entry(&mut next, seq, kind, instance);
        next
    };
    let arrived = |instance: Option<_>| {
        let mut next = held.clone();
        let seq = next.push(EventKind::Attach, host(fresh), ERA).unwrap();
        entry(&mut next, seq, EventKind::Attach, instance);
        next
    };
    let free = Some(instance_of_host(host(fresh)));
    let (attach, end, gone) = (EventKind::Attach, EventKind::Ended, EventKind::Gone);
    let moves = [
        ("a new attach arrives unbound", arrived(None), true),
        (
            "the ended entry that binds it goes gone",
            moved(ended, gone, Some(held_instance)),
            true,
        ),
        (
            "the live attach that binds it ends",
            moved(binder, end, Some(held_instance)),
            true,
        ),
        (
            "the unbound attach takes an instance no entry holds",
            moved(unbound, attach, free),
            true,
        ),
        (
            "a new attach arrives bound to an instance no entry holds",
            arrived(free),
            true,
        ),
        (
            "the unbound attach takes it as it stays an attach",
            moved(unbound, attach, Some(held_instance)),
            false,
        ),
        (
            "the unbound attach takes it in the write that ends it",
            moved(unbound, end, Some(held_instance)),
            false,
        ),
        (
            "a new attach arrives bound to it",
            arrived(Some(held_instance)),
            false,
        ),
    ];
    let key = Key::Volume(active);
    for (what, next, admitted) in moves {
        let store = seeded_with(held.clone());
        let mut writer = client(&store);
        let read = writer.read::<VolumeRecord>(key).unwrap();
        let requests = store.0.borrow().requests(&key);
        let before = commits(&store, key);
        let written = writer.replace(&read, next.clone()).map(drop);
        let wrote = commits(&store, key) - before;
        if admitted {
            assert_eq!((written, wrote), (Ok(()), 1), "{what}");
            assert_eq!(stored_volume(&store, active), next, "{what}");
        } else {
            let refused = Err(StoreError::Successor(SuccessorRule::Events));
            assert_eq!((written, wrote), (refused, 0), "{what}");
            assert_eq!(store.0.borrow().requests(&key), requests, "{what}");
            assert_eq!(stored_volume(&store, active), held, "{what}");
        }
    }
}

/// `binding_refusal` reads one refusal as the step's own `Conflict`: the successor rule's refusal of the events
/// where the step's walk finds the shared instance. That refusal with no shared instance stays the store's error,
/// and so does every other error, which the walk is not asked about.
#[test]
fn binding_refusal_reads_the_rules_refusal_of_a_shared_instance_as_a_conflict() {
    use crate::failover::reconcile::binding_refusal;
    use crate::failover::records::SuccessorRule;
    let events = StoreError::Successor(SuccessorRule::Events);
    assert_eq!(binding_refusal(events, || true), ReconcileError::Conflict);
    assert_eq!(
        binding_refusal(events, || false),
        ReconcileError::Store(events)
    );
    let others = [
        StoreError::Successor(SuccessorRule::Pairs),
        StoreError::Refused(Refusal::Condition),
        StoreError::Unknown,
        StoreError::Withdrawn,
    ];
    for other in others {
        let unasked =
            || -> bool { panic!("the walk runs behind the rule's refusal of the events alone") };
        assert_eq!(
            binding_refusal(other, unasked),
            ReconcileError::Store(other),
            "{other:?}"
        );
    }
}

/// KEY-PER-ATTACH at the end write: an entry stays live while its pair carries a key that an attach holds or can
/// still take. The record holds the owner's entry 0, a gone entry 1, two live unenrolled standby attaches at 2 and 3
/// and the next number 4. The first standby's pair under the key of the other live attach, under the key of the next
/// number, under a later number's key, and under another epoch's key with the gone entry's incarnation each refuse
/// with no write. Under the gone entry's own key the entry ends.
#[test]
fn end_attach_keeps_an_entry_whose_pairs_key_an_attach_holds_or_can_take() {
    use crate::failover::records::attachment_key;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let world = || {
        let store = activated();
        bump(&store);
        cycle(&store, SPARE + 7);
        for h in [SPARE, SPARE + 1] {
            reconciler(&store)
                .record_standby(
                    &gate,
                    sid(),
                    active,
                    host(h),
                    ERA,
                    &wide(),
                    &binding_of(h, &owner_peer(), Some(&owner_listing())),
                )
                .unwrap();
        }
        let held = stored_volume(&store, active);
        assert_eq!(
            (
                held.event(1).map(|event| event.kind),
                held.live(host(SPARE)),
                held.live(host(SPARE + 1)),
                held.next
            ),
            (Some(EventKind::Gone), Some(2), Some(3), 4)
        );
        store
    };
    let another_epoch = ReservationKey::new(Epoch::new(2).unwrap(), Incarnation::new(2).unwrap());
    for (key, ends, what) in [
        (
            attachment_key(3).unwrap(),
            false,
            "the key of another live attach",
        ),
        (
            attachment_key(4).unwrap(),
            false,
            "the key of the next number",
        ),
        (
            attachment_key(9).unwrap(),
            false,
            "the key of a later number",
        ),
        (
            another_epoch,
            false,
            "the gone entry's incarnation under another epoch",
        ),
        (attachment_key(1).unwrap(), true, "the gone entry's own key"),
    ] {
        let store = world();
        edit_volume(&store, active, |held| {
            let mut next = held.clone();
            next.pairs.push(RecordedPair {
                host: host(SPARE),
                attach: 2,
                pair: Pair {
                    exhid: crate::failover::evidence_tests::exhid(SPARE as u8),
                    key,
                },
                limits: None,
            });
            next
        });
        let before = commits(&store, Key::Volume(active));
        let ended = reconciler(&store)
            .end_attach(
                &gate,
                sid(),
                record().active,
                host(SPARE),
                latest_seq(&store, SPARE),
            )
            .map(drop);
        let kind = stored_volume(&store, active)
            .latest(host(SPARE))
            .map(|(_, event)| event.kind);
        if ends {
            assert_eq!(
                (ended, kind, commits(&store, Key::Volume(active))),
                (Ok(()), Some(EventKind::Ended), before + 1),
                "{what}"
            );
        } else {
            assert_eq!(
                (ended, kind, commits(&store, Key::Volume(active))),
                (
                    Err(ReconcileError::Conflict),
                    Some(EventKind::Attach),
                    before
                ),
                "{what}"
            );
        }
    }
}

/// DETACH-AFTER-DROP and GONE-AFTER-CLEAN-LISTINGS: `release_attach` refuses a live entry and an ended entry that
/// keeps its pair, and no detach witness exists for the second; after the owner's drop the witness carries the
/// entry's instance. `release_attach` then refuses each listing set that fails the settle rule or shows the instance
/// or an unreadable record, each with no write, accepts two clean listings exactly at the settle bounds in reversed
/// order, and a retry writes nothing. Once the host attaches the same instance again and that entry ends, the earlier
/// witness refuses with no write, and the new entry's witness carries another number.
#[test]
fn an_ended_entry_is_detached_after_its_pair_drops_and_gone_after_two_clean_listings() {
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = standby_world(&[SPARE], &[SPARE]);
    fn at(at: u64, instances: &[String]) -> Listing<'_> {
        Listing { at, instances }
    }
    let clean = owner_listing();
    let settled = [at(400, &clean), at(700, &clean)];
    let seq = stored_volume(&store, active).live(host(SPARE)).unwrap();
    let early = Detachable::forged(
        ZONE,
        active,
        host(SPARE),
        seq,
        instance_of_host(host(SPARE)),
    );
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        reconciler(&store).release_attach(
            &gate,
            &shard_held(&store),
            shard_held(&store).standby,
            &[],
            &early,
            &settled,
            SETTLE,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted)
        ),
        Err(ReconcileError::Conflict),
        "a live entry"
    );
    reconciler(&store)
        .end_attach(
            &gate,
            sid(),
            record().active,
            host(SPARE),
            latest_seq(&store, SPARE),
        )
        .unwrap();
    assert_eq!(
        reconciler(&store)
            .detachable(ZONE, &shard_held(&store), active, host(SPARE), &[], &[])
            .map(drop),
        Err(ReconcileError::Conflict),
        "the ended entry keeps its pair"
    );
    let pinned = commits(&store, Key::Volume(active));
    assert_eq!(pinned, before + 1);
    assert_eq!(
        reconciler(&store).release_attach(
            &gate,
            &shard_held(&store),
            shard_held(&store).standby,
            &[],
            &early,
            &settled,
            SETTLE,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted)
        ),
        Err(ReconcileError::Conflict),
        "an ended entry that keeps its pair"
    );
    assert_eq!(commits(&store, Key::Volume(active)), pinned);
    drop_ended_pair(&store, SPARE);
    let witness = reconciler(&store)
        .detachable(ZONE, &shard_held(&store), active, host(SPARE), &[], &[])
        .unwrap();
    assert_eq!(witness, early);
    let shown = vec![
        OWNER_INSTANCE.to_owned(),
        instance_of_host(host(SPARE)).as_str().to_owned(),
    ];
    let unreadable = vec![OWNER_INSTANCE.to_owned(), String::new()];
    let malformed = vec![
        OWNER_INSTANCE.to_owned(),
        format!("{} ", instance_of_host(host(SPARE)).as_str()),
    ];
    let before = commits(&store, Key::Volume(active));
    let timing = |requested, settle| Settle { requested, settle };
    for (what, listings, settle) in [
        ("no listing", vec![], SETTLE),
        ("one listing", vec![at(400, &clean)], SETTLE),
        (
            "three listings",
            vec![at(400, &clean), at(700, &clean), at(1000, &clean)],
            SETTLE,
        ),
        (
            "closer than the settle time",
            vec![at(400, &clean), at(600, &clean)],
            SETTLE,
        ),
        (
            "too soon after the request",
            vec![at(300, &clean), at(700, &clean)],
            SETTLE,
        ),
        (
            "a request after both listings",
            vec![at(400, &clean), at(800, &clean)],
            timing(900, 300),
        ),
        (
            "one listing twice under a zero settle time",
            vec![at(400, &clean), at(400, &clean)],
            timing(100, 0),
        ),
        (
            "two listings under a zero settle time",
            vec![at(400, &clean), at(700, &clean)],
            timing(100, 0),
        ),
        (
            "too soon after the request, reversed",
            vec![at(800, &clean), at(300, &clean)],
            SETTLE,
        ),
        (
            "a malformed spelling of the instance",
            vec![at(400, &clean), at(800, &malformed)],
            SETTLE,
        ),
        (
            "the later listing shows the instance",
            vec![at(400, &clean), at(800, &shown)],
            SETTLE,
        ),
        (
            "the earlier listing shows the instance",
            vec![at(400, &shown), at(800, &clean)],
            SETTLE,
        ),
        (
            "the earlier listing shows the instance, reversed",
            vec![at(800, &clean), at(400, &shown)],
            SETTLE,
        ),
        (
            "an unreadable record in the earlier listing",
            vec![at(400, &unreadable), at(800, &clean)],
            SETTLE,
        ),
        (
            "an unreadable record in the later listing",
            vec![at(400, &clean), at(800, &unreadable)],
            SETTLE,
        ),
        (
            "an unreadable record in both listings",
            vec![at(400, &unreadable), at(800, &unreadable)],
            SETTLE,
        ),
    ] {
        assert_eq!(
            reconciler(&store).release_attach(
                &gate,
                &shard_held(&store),
                shard_held(&store).standby,
                &[],
                &witness,
                &listings,
                settle,
                &[],
                &[],
                || Err(crate::failover::attachments::Unlisted)
            ),
            Err(ReconcileError::Conflict),
            "{what}"
        );
    }
    assert_eq!(commits(&store, Key::Volume(active)), before);
    let listings = [at(700, &clean), at(400, &clean)];
    reconciler(&store)
        .release_attach(
            &gate,
            &shard_held(&store),
            shard_held(&store).standby,
            &[],
            &witness,
            &listings,
            SETTLE,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted),
        )
        .unwrap();
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    reconciler(&store)
        .release_attach(
            &gate,
            &shard_held(&store),
            shard_held(&store).standby,
            &[],
            &witness,
            &listings,
            SETTLE,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted),
        )
        .unwrap();
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);
    let other = Detachable::forged(
        ZONE,
        active,
        host(SPARE),
        witness.seq(),
        instance_of_host(host(OWNER)),
    );
    assert_eq!(
        reconciler(&store).release_attach(
            &gate,
            &shard_held(&store),
            shard_held(&store).standby,
            &[],
            &other,
            &listings,
            SETTLE,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted)
        ),
        Err(ReconcileError::Conflict),
        "a witness of another instance under the gone entry's number"
    );
    for (what, refused) in [
        (
            "the detach witness of a gone entry",
            reconciler(&store)
                .detachable(ZONE, &shard_held(&store), active, host(SPARE), &[], &[])
                .map(drop),
        ),
        (
            "the end of a gone entry",
            reconciler(&store)
                .end_attach(
                    &gate,
                    sid(),
                    record().active,
                    host(SPARE),
                    latest_seq(&store, SPARE),
                )
                .map(drop),
        ),
        (
            "the end of a host with no entry",
            reconciler(&store)
                .end_attach(
                    &gate,
                    sid(),
                    record().active,
                    host(SPARE + 30),
                    latest_seq(&store, SPARE + 30),
                )
                .map(drop),
        ),
    ] {
        assert_eq!(refused, Err(ReconcileError::Conflict), "{what}");
    }
    assert_eq!(commits(&store, Key::Volume(active)), before + 1);

    reconciler(&store)
        .record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            ERA,
            &wide(),
            &crate::failover::sim::binding(host(SPARE)),
        )
        .unwrap();
    reconciler(&store)
        .end_attach(
            &gate,
            sid(),
            record().active,
            host(SPARE),
            latest_seq(&store, SPARE),
        )
        .unwrap();
    let again = commits(&store, Key::Volume(active));
    assert_eq!(
        reconciler(&store).release_attach(
            &gate,
            &shard_held(&store),
            shard_held(&store).standby,
            &[],
            &witness,
            &listings,
            SETTLE,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted)
        ),
        Err(ReconcileError::Conflict),
        "the witness of the earlier entry"
    );
    assert_eq!(commits(&store, Key::Volume(active)), again);
    assert_eq!(
        stored_volume(&store, active)
            .latest(host(SPARE))
            .map(|(_, event)| event.kind),
        Some(EventKind::Ended)
    );
    let fresh = reconciler(&store)
        .detachable(ZONE, &shard_held(&store), active, host(SPARE), &[], &[])
        .unwrap();
    assert_eq!(fresh.instance(), witness.instance());
    assert!(fresh.seq() > witness.seq());
    let mismatched = Detachable::forged(
        ZONE,
        active,
        host(SPARE),
        fresh.seq(),
        instance_of_host(host(OWNER)),
    );
    assert_eq!(
        reconciler(&store).release_attach(
            &gate,
            &shard_held(&store),
            shard_held(&store).standby,
            &[],
            &mismatched,
            &listings,
            SETTLE,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted)
        ),
        Err(ReconcileError::Conflict),
        "a witness of another instance under the ended entry's number"
    );
    let late = [at(1400, &clean), at(1700, &clean)];
    let after = Settle {
        requested: 1000,
        settle: 300,
    };
    reconciler(&store)
        .release_attach(
            &gate,
            &shard_held(&store),
            shard_held(&store).standby,
            &[],
            &fresh,
            &late,
            after,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted),
        )
        .unwrap();
    let gone = commits(&store, Key::Volume(active));
    assert_eq!(
        reconciler(&store).release_attach(
            &gate,
            &shard_held(&store),
            shard_held(&store).standby,
            &[],
            &witness,
            &late,
            after,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted)
        ),
        Err(ReconcileError::Conflict),
        "the earlier witness against the later gone entry"
    );
    assert_eq!(commits(&store, Key::Volume(active)), gone);
    // HOLD-UNDER-NAMED-SHARD: no step on an attach entry acts on a volume whose record names another shard.
    the_steps_on_an_attach_entry_refuse_a_volume_whose_record_names_another_shard(&gate);
}

/// A gone mark of unknown outcome, retried by a second reconciler with the same witness, leaves one gone entry.
#[test]
fn an_unknown_gone_write_leaves_one_gone_entry() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    for commit in [false, true] {
        let store = standby_world(&[SPARE], &[SPARE]);
        reconciler(&store)
            .end_attach(
                &gate,
                sid(),
                record().active,
                host(SPARE),
                latest_seq(&store, SPARE),
            )
            .unwrap();
        drop_ended_pair(&store, SPARE);
        let witness = reconciler(&store)
            .detachable(ZONE, &shard_held(&store), active, host(SPARE), &[], &[])
            .unwrap();
        let clean = owner_listing();
        let listings = [
            Listing {
                at: 400,
                instances: &clean,
            },
            Listing {
                at: 700,
                instances: &clean,
            },
        ];
        let before = commits(&store, Key::Volume(active));
        park(&store, 2, Arm::Timeout { commit });
        assert_eq!(
            reconciler(&store).release_attach(
                &gate,
                &shard_held(&store),
                shard_held(&store).standby,
                &[],
                &witness,
                &listings,
                SETTLE,
                &[],
                &[],
                || Err(crate::failover::attachments::Unlisted)
            ),
            Err(ReconcileError::Store(StoreError::Unknown)),
            "commit {commit}"
        );
        assert_eq!(
            stored_volume(&store, active)
                .latest(host(SPARE))
                .map(|(_, event)| event.kind),
            Some(if commit {
                EventKind::Gone
            } else {
                EventKind::Ended
            })
        );
        reconciler(&store)
            .release_attach(
                &gate,
                &shard_held(&store),
                shard_held(&store).standby,
                &[],
                &witness,
                &listings,
                SETTLE,
                &[],
                &[],
                || Err(crate::failover::attachments::Unlisted),
            )
            .unwrap();
        assert_eq!(
            commits(&store, Key::Volume(active)),
            before + 1,
            "commit {commit}"
        );
    }
}

/// A record that binds one instance to a live entry and to another host's ended entry with no pair yields no detach
/// witness for the ended entry, and neither does one that binds it to another host's ended entry that keeps its pair.
/// Once that pair dropped, the witness exists.
#[test]
fn a_shared_instance_yields_no_detach_witness() {
    use crate::failover::sim::instance_of_host;
    let active = record().active;
    let mut held = stored_volume(&standby_world(&[SPARE], &[]), active);
    held.push(EventKind::Attach, host(SPARE + 1), ERA);
    let entry = held.events.last_mut().unwrap();
    entry.instance = Some(instance_of_host(host(SPARE)));
    entry.kind = EventKind::Ended;
    assert_eq!(VolumeRecord::decode(&held.encode()), Ok(held.clone()));
    let store = seeded_with(held);
    assert_eq!(
        reconciler(&store)
            .detachable(ZONE, &shard_held(&store), active, host(SPARE + 1), &[], &[])
            .map(drop),
        Err(ReconcileError::Conflict)
    );

    let mut held = stored_volume(&standby_world(&[SPARE], &[SPARE]), active);
    held = ended(&held, SPARE);
    assert!(held.pinned(host(SPARE), 1).is_some());
    held.push(EventKind::Attach, host(SPARE + 1), ERA);
    let entry = held.events.last_mut().unwrap();
    entry.instance = Some(instance_of_host(host(SPARE)));
    entry.kind = EventKind::Ended;
    assert_eq!(VolumeRecord::decode(&held.encode()), Ok(held.clone()));
    let store = seeded_with(held);
    assert_eq!(
        reconciler(&store)
            .detachable(ZONE, &shard_held(&store), active, host(SPARE + 1), &[], &[])
            .map(drop),
        Err(ReconcileError::Conflict),
        "another host's ended entry that keeps its pair binds the instance"
    );
    drop_ended_pair(&store, SPARE);
    let witness = reconciler(&store)
        .detachable(ZONE, &shard_held(&store), active, host(SPARE + 1), &[], &[])
        .unwrap();
    assert_eq!(
        (witness.seq(), witness.instance()),
        (2, instance_of_host(host(SPARE))),
        "once that pair dropped, no live or paired entry binds the instance"
    );
}

#[test]
fn a_gone_mark_refuses_an_instance_a_live_host_holds_through_the_lookup() {
    use crate::failover::attachments::Peer;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let ended = standby_world(&[SPARE], &[SPARE]);
    let seq = latest_seq(&ended, SPARE);
    let end = reconciler(&ended).end_attach(&gate, sid(), active, host(SPARE), seq);
    end.unwrap();
    drop_ended_pair(&ended, SPARE);
    let mut held = stored_volume(&ended, active);
    let own = held.live(host(OWNER)).unwrap();
    let entry = held.events.iter_mut().find(|entry| entry.seq == own);
    entry.unwrap().instance = None;
    let store = seeded_with(held.clone());
    let witness = reconciler(&store)
        .detachable(ZONE, &shard_held(&store), active, host(SPARE), &[], &[])
        .unwrap();
    let clean = owner_listing();
    let listings = [400, 700].map(|at| Listing {
        at,
        instances: &clean,
    });
    let mark = |peers: &[Peer]| {
        let newest = || Err(crate::failover::attachments::Unlisted);
        let record = shard_held(&store);
        reconciler(&store).release_attach(
            &gate,
            &record,
            record.standby,
            &[],
            &witness,
            &listings,
            SETTLE,
            peers,
            &[],
            newest,
        )
    };
    let row = |of: u64| Peer {
        host: host(of),
        instance: witness.instance(),
    };
    assert_eq!(mark(&[row(OWNER)]), Err(ReconcileError::Conflict));
    assert_eq!(stored_volume(&store, active), held);
    assert_eq!(mark(&[row(SPARE)]), Ok(()), "the host's own row");
    let latest = stored_volume(&store, active);
    let latest = latest.latest(host(SPARE)).map(|(_, event)| event.kind);
    assert_eq!(latest, Some(EventKind::Gone));
}

/// DETACH-RELISTED: a host whose latest entry is gone and binds an instance no attach or ended entry binds yields a
/// `Relisted` witness. Control: the same gone entry while a live entry, or another host's ended entry, binds its
/// instance yields none, and so does a latest entry that is ended, live or absent.
#[test]
fn a_gone_entry_yields_a_relisted_witness_only_while_no_live_or_ended_entry_binds_its_instance() {
    use crate::failover::sim::instance_of_host;
    let active = record().active;
    let base = stored_volume(&standby_world(&[SPARE], &[]), active);
    let with = |kind: EventKind, by: Option<(u64, EventKind)>| {
        let mut held = base.clone();
        let seq = held.live(host(SPARE)).unwrap();
        held.events.iter_mut().find(|e| e.seq == seq).unwrap().kind = kind;
        if let Some((h, other)) = by {
            held.push(EventKind::Attach, host(h), ERA);
            let entry = held.events.last_mut().unwrap();
            entry.instance = Some(instance_of_host(host(SPARE)));
            entry.kind = other;
        }
        held
    };
    let witness = |held: VolumeRecord| {
        let store = seeded_with(held);
        reconciler(&store)
            .relisted(
                ZONE,
                &shard_held(&store),
                active,
                host(SPARE),
                &[],
                &[],
                &[],
            )
            .map(|w| (w.seq(), w.instance()))
    };
    let gone = with(EventKind::Gone, None);
    let seq = gone.latest(host(SPARE)).unwrap().0;
    assert_eq!(witness(gone), Ok((seq, instance_of_host(host(SPARE)))));
    let refused = Err(ReconcileError::Conflict);
    assert_eq!(
        witness(with(EventKind::Gone, Some((SPARE + 1, EventKind::Attach)))),
        refused,
        "a live entry binds it"
    );
    assert_eq!(
        witness(with(EventKind::Gone, Some((SPARE + 1, EventKind::Ended)))),
        refused,
        "an ended entry binds it"
    );
    assert_eq!(witness(with(EventKind::Ended, None)), refused, "ended");
    assert_eq!(witness(with(EventKind::Attach, None)), refused, "live");
    let store = seeded_with(base.clone());
    assert_eq!(
        reconciler(&store)
            .relisted(
                ZONE,
                &shard_held(&store),
                active,
                host(SPARE + 9),
                &[],
                &[],
                &[]
            )
            .map(drop),
        Err(ReconcileError::Conflict),
        "no entry"
    );
}

/// A directory row that names the entry's instance for another host identifies that host as a holder while it has a
/// live attach or a recorded pair, and `detachable` and `relisted` then return `Err(ReconcileError::Conflict)`. When
/// the other host's entry is `Ended` and its pair is absent, both calls succeed with the same directory row.
#[test]
fn an_instance_a_row_names_for_another_live_or_paired_host_takes_no_detach_witness() {
    use crate::failover::attachments::Peer;
    use crate::failover::sim::instance_of_host;
    let active = record().active;
    let (own, other) = (host(SPARE), host(SPARE + 1));
    let bound = instance_of_host(own);
    let base = stored_volume(&standby_world(&[SPARE, SPARE + 1], &[SPARE + 1]), active);
    let seq = base.live(own).unwrap();
    for (standing, paired, named, holds) in [
        (EventKind::Attach, false, bound, true),
        (EventKind::Ended, true, bound, true),
        (EventKind::Ended, false, bound, false),
        (EventKind::Attach, false, instance_of_host(other), false),
    ] {
        let row = format!("{standing:?}, paired {paired}, {named:?}");
        let peers = [Peer {
            host: other,
            instance: named,
        }];
        let world = |kind: EventKind| {
            let mut held = base.clone();
            for entry in &mut held.events {
                if entry.host == own {
                    entry.kind = kind;
                } else if entry.host == other {
                    (entry.kind, entry.instance) = (standing, None);
                }
            }
            held.pairs.retain(|pair| pair.host != other || paired);
            seeded_with(held)
        };
        let expected = match holds {
            true => Err(ReconcileError::Conflict),
            false => Ok((seq, bound)),
        };
        let store = world(EventKind::Gone);
        let relisted =
            reconciler(&store).relisted(ZONE, &shard_held(&store), active, own, &peers, &[], &[]);
        let relisted = relisted.map(|witness| (witness.seq(), witness.instance()));
        assert_eq!(relisted, expected, "{row}: relisted");

        let store = world(EventKind::Ended);
        let detachable =
            reconciler(&store).detachable(ZONE, &shard_held(&store), active, own, &peers, &[]);
        let detachable = detachable.map(|witness| (witness.seq(), witness.instance()));
        assert_eq!(detachable, expected, "{row}: detachable");
    }
}

/// Four standby replacements in a row, each through record, attach, enroll, designation, the end of the replaced
/// standby, the owner's pair drop, the detach witness and the gone mark; then owner loss and the last standby's
/// takeover; then two more replacements, the second the deposed owner attached again under a new entry and key;
/// then further replacements until the record sheds its oldest gone entries at `MAX_EVENTS`. The volume stays active at its generation, live entries never exceed
/// `MAX_ATTACHED`, entries never exceed `MAX_EVENTS`, and the last designation succeeds. Control: without
/// `end_attach` the fourth attach of the volume's life refuses `Closed`.
#[test]
fn a_volume_outlives_repeated_replacement_across_a_takeover() {
    use crate::failover::records::MAX_EVENTS;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let control = standby_world(&[SPARE, SPARE + 1], &[SPARE, SPARE + 1]);
    assert_eq!(
        reconciler(&control)
            .record_standby(
                &gate,
                sid(),
                active,
                host(SPARE + 2),
                ERA,
                &wide(),
                &crate::failover::sim::binding(host(SPARE + 2))
            )
            .map(drop),
        Err(ReconcileError::Conflict),
        "control: the fourth attach of the volume's life without an end"
    );
    assert_eq!(
        Attach::of(&stored_volume(&control, active), host(SPARE + 2), &wide()),
        Attach::Closed
    );

    let store = activated();
    bump(&store);
    let generation = stored(&store).1.generation;
    let designate = |store: &Shared, h: u64| {
        let slot = slot_for(store, h);
        reconciler(store).designate(&gate, &slot, active).unwrap();
        assert_eq!(stored(store).1.standby, Some(host(h)));
    };
    let replace = |store: &Shared, old: Option<u64>, new: u64| {
        attach_enrolled(store, new);
        bounded(store, generation);
        designate(store, new);
        if let Some(old) = old {
            let ended = reconciler(store)
                .end_attach(
                    &gate,
                    sid(),
                    record().active,
                    host(old),
                    latest_seq(store, old),
                )
                .unwrap();
            assert!(!ended.named());
            drop_ended_pair(store, old);
            detach_and_release(store, old);
        }
        bounded(store, generation);
    };
    let standbys = [SPARE, SPARE + 1, SPARE + 2, SPARE + 3, SPARE + 4];
    replace(&store, None, standbys[0]);
    assert_eq!(standbys.windows(2).len(), 4);
    for pair in standbys.windows(2) {
        replace(&store, Some(pair[0]), pair[1]);
    }
    let successor = standbys[4];
    let read = client(&store)
        .read::<ShardRecord>(Key::Shard(sid()))
        .unwrap();
    client(&store)
        .take_over(&read, Target::of(read.value()), host(successor))
        .unwrap();
    assert_eq!(stored(&store).1.owner, host(successor));
    let old_key = stored_volume(&store, active)
        .attach_key(host(OWNER))
        .unwrap();
    let ended = reconciler(&store)
        .end_attach(
            &gate,
            sid(),
            record().active,
            host(OWNER),
            latest_seq(&store, OWNER),
        )
        .unwrap();
    assert!(!ended.named());
    drop_ended_pair(&store, OWNER);
    detach_and_release(&store, OWNER);
    bounded(&store, generation);
    replace(&store, None, SPARE + 5);
    replace(&store, Some(SPARE + 5), OWNER);
    let held = stored_volume(&store, active);
    let key = held
        .attach_key(host(OWNER))
        .expect("the deposed owner holds a live attach again");
    assert_ne!(
        key, old_key,
        "the deposed owner's new attach takes a new key"
    );
    assert_eq!(held.enrolled(host(OWNER)).map(|pair| pair.key), Some(key));
    assert_eq!(stored(&store).1.standby, Some(host(OWNER)));

    let mut old = OWNER;
    for new in SPARE + 6..SPARE + 16 {
        replace(&store, Some(old), new);
        old = new;
    }
    let held = stored_volume(&store, active);
    assert_eq!(held.events.len(), MAX_EVENTS);
    assert!(held.next as usize > MAX_EVENTS + 1, "{held:?}");
    assert!(
        held.event(0).is_none(),
        "the oldest gone entry, whose instance no listing shows, leaves first"
    );
    assert_eq!(stored(&store).1.standby, Some(host(old)));
}

/// A failed attach: the entry is recorded, the attach request errors, the entry is ended, and the listing later
/// shows the instance attached. The owner's poll continues over it, the host's enrollment refuses `Unattached`, the
/// detach witness exists at once since the attach never enrolled, and the entry goes only after two clean listings.
#[test]
fn a_failed_attach_ends_and_goes_only_after_clean_listings() {
    use crate::failover::attachments::InstanceId;
    use crate::failover::poll::{Holder, Reads, Verdict, poll};
    use crate::failover::reconcile::{StandbyRefusal, enroll_standby};
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = activated();
    bump(&store);
    let listing = owner_listing();
    reconciler(&store)
        .record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            ERA,
            &wide(),
            &binding_of(SPARE, &owner_peer(), Some(&listing)),
        )
        .unwrap();
    assert_eq!(
        reconciler(&store)
            .detachable(ZONE, &shard_held(&store), active, host(SPARE), &[], &[])
            .map(drop),
        Err(ReconcileError::Conflict),
        "a live attach has no detach witness"
    );
    reconciler(&store)
        .end_attach(
            &gate,
            sid(),
            record().active,
            host(SPARE),
            latest_seq(&store, SPARE),
        )
        .unwrap();
    let late = vec![
        OWNER_INSTANCE.to_owned(),
        instance_of_host(host(SPARE)).as_str().to_owned(),
    ];
    let shard = stored(&store).1;
    let volume = stored_volume(&store, active);
    let entries = [crate::failover::evidence::Registrant {
        cntlid: 1,
        pair: crate::failover::evidence_tests::pair(1, 1, 1),
        holder: true,
    }];
    let holder = Holder {
        volume: active,
        host: host(OWNER),
        instance: InstanceId::new(OWNER_INSTANCE).unwrap(),
    };
    assert_eq!(
        poll(
            &holder,
            (shard.shard, Target::of(&shard)),
            crate::failover::evidence_tests::pair(1, 1, 1),
            crate::failover::records::attachment_seq(
                crate::failover::evidence_tests::pair(1, 1, 1).key
            ),
            Ok(&crate::failover::evidence_tests::report(&entries)),
            &Reads {
                shard: Some(&shard),
                volume: Some(&volume),
                listed: Some(&late),
                peers: &[],
            },
            &wide(),
        ),
        Verdict::Continue,
        "the late attachment of an ended entry retires nothing"
    );
    let standby = Holder {
        host: host(SPARE),
        instance: instance_of_host(host(SPARE)),
        ..holder
    };
    assert_eq!(
        enroll_standby(&gate, sid(), &standby, &wide(), &mut client(&store), |_| {
            panic!("an ended attach persists nothing")
        }),
        Err(StandbyRefusal::Enrollment(
            crate::failover::records::Enrollment::Unattached
        ))
    );
    let witness = reconciler(&store)
        .detachable(ZONE, &shard_held(&store), active, host(SPARE), &[], &[])
        .unwrap();
    assert_eq!(witness.instance(), instance_of_host(host(SPARE)));
    let clean = owner_listing();
    assert_eq!(
        reconciler(&store).release_attach(
            &gate,
            &shard_held(&store),
            shard_held(&store).standby,
            &[],
            &witness,
            &[
                Listing {
                    at: 400,
                    instances: &clean
                },
                Listing {
                    at: 800,
                    instances: &late
                }
            ],
            SETTLE,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted)
        ),
        Err(ReconcileError::Conflict),
        "the listing still shows the late attachment"
    );
    detach_and_release(&store, SPARE);
}

/// The owner's poll of the active volume over the records `store` holds now and `listing`, with no caller-bound
/// peer, under a Report in which the owner's pair holds and each pair of `beside` is registered without holding.
fn owners_poll(
    store: &Shared,
    listing: &[String],
    beside: &[Pair],
) -> crate::failover::poll::Verdict {
    use crate::failover::evidence_tests::{entry, pair, report};
    use crate::failover::poll::{Holder, Reads, poll};
    let own = pair(1, 1, 1);
    let shard = stored(store).1;
    let volume = stored_volume(store, shard.active);
    let mut entries = vec![entry(1, own, true)];
    entries.extend(
        beside
            .iter()
            .enumerate()
            .map(|(at, &registered)| entry(2 + at as u16, registered, false)),
    );
    poll(
        &Holder {
            volume: shard.active,
            host: host(OWNER),
            instance: crate::failover::attachments::InstanceId::new(OWNER_INSTANCE).unwrap(),
        },
        (shard.shard, Target::of(&shard)),
        own,
        crate::failover::records::attachment_seq(own.key),
        Ok(&report(&entries)),
        &Reads {
            shard: Some(&shard),
            volume: Some(&volume),
            listed: Some(listing),
            peers: &[],
        },
        &wide(),
    )
}

/// The owner's retirement request on `trigger` under the records `store` holds now.
fn owner_retires(store: &Shared, trigger: Trigger) -> crate::failover::poll::Verdict {
    let shard = stored(store).1;
    crate::failover::poll::Verdict::Retire(
        Retirement::new(
            shard.shard,
            shard.active,
            Role::Active,
            Target::of(&shard),
            trigger,
        )
        .unwrap(),
    )
}

/// GONE-AFTER-CLEAN-LISTINGS rests on a premise of [`Settle`] that `release_attach` cannot check: the settle time
/// covers the span an owner's poll holds a listing before it reads the volume record. A poll that reads the listing
/// of the still-attached instance and then the volume record before the gone mark continues, and so does a poll whose
/// listing follows the detach. A poll that holds the earlier listing across the gone mark judges the instance against
/// a record that no longer admits it and requests the volume's retirement on `Attachment(Foreign)`.
#[test]
fn a_poll_that_holds_a_listing_across_the_gone_mark_requests_retirement() {
    use crate::failover::poll::Verdict;
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let store = activated();
    bump(&store);
    attach_enrolled(&store, SPARE);
    reconciler(&store)
        .end_attach(
            &gate,
            sid(),
            record().active,
            host(SPARE),
            latest_seq(&store, SPARE),
        )
        .unwrap();
    drop_ended_pair(&store, SPARE);
    let spare = instance_of_host(host(SPARE)).as_str().to_owned();
    let attached = attached_now(&store);
    assert_eq!(attached, [OWNER_INSTANCE.to_owned(), spare.clone()]);
    assert_eq!(
        owners_poll(&store, &attached, &[]),
        Verdict::Continue,
        "the record read before the gone mark admits the ended entry's instance"
    );
    detach_and_release(&store, SPARE);
    assert_eq!(attached_now(&store), owner_listing());
    assert_eq!(
        owners_poll(&store, &owner_listing(), &[]),
        Verdict::Continue,
        "a listing taken after the detach"
    );
    assert_eq!(
        owners_poll(&store, &attached, &[]),
        owner_retires(&store, Trigger::Attachment(Mismatch::Foreign(spare))),
        "a listing held across the gone mark shows an instance the record no longer admits"
    );
}

/// A gone entry's key reads as an ended key after the entry left the record. The seventeenth attach of the volume's
/// life sheds the oldest gone entry; a registrant under that entry's key, a late Register of the attach it recorded,
/// passes the owner's poll before the shed and after it. Control: a registrant under the key of the next unused
/// number, which no entry has taken, retires on `ForeignRegistrant`.
#[test]
fn a_shed_gone_entrys_key_still_reads_as_an_ended_key() {
    use crate::failover::evidence::NotSole;
    use crate::failover::poll::Verdict;
    use crate::failover::records::{Registration, attachment_key};
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (store, hosts) = full_record();
    let full = stored_volume(&store, active);
    let oldest = full
        .events
        .iter()
        .find(|event| event.kind == EventKind::Gone)
        .map(|event| event.seq)
        .unwrap();
    assert_eq!(
        full.event(oldest).map(|event| event.host),
        Some(host(hosts[0]))
    );
    let late = Pair {
        exhid: crate::failover::evidence_tests::exhid(hosts[0] as u8),
        key: attachment_key(oldest).unwrap(),
    };
    assert_eq!(full.registrant(&late), Registration::Ended);
    assert_eq!(
        owners_poll(&store, &attached_now(&store), &[late]),
        Verdict::Continue,
        "the retained gone entry's key"
    );
    let newcomer = SPARE + 40;
    let listing = owner_listing();
    reconciler(&store)
        .record_standby(
            &gate,
            sid(),
            active,
            host(newcomer),
            ERA,
            &wide(),
            &binding_of(newcomer, &[], Some(&listing)),
        )
        .unwrap();
    let shed = stored_volume(&store, active);
    assert!(shed.event(oldest).is_none(), "the oldest gone entry left");
    assert_eq!(shed.registrant(&late), Registration::Ended);
    assert_eq!(
        owners_poll(&store, &attached_now(&store), &[late]),
        Verdict::Continue,
        "the shed entry's key is still an ended attach's"
    );
    let unused = Pair {
        key: attachment_key(shed.next).unwrap(),
        ..late
    };
    assert_eq!(shed.registrant(&unused), Registration::Unknown);
    assert_eq!(
        owners_poll(&store, &attached_now(&store), &[unused]),
        owner_retires(&store, Trigger::Report(NotSole::ForeignRegistrant)),
        "control: a key no entry has taken is a foreign registrant's"
    );
}

#[test]
fn a_paired_entry_s_release_leaves_it_gone_with_its_instance_for_a_full_record_s_first_record_to_remove()
 {
    use crate::failover::records::{MAX_ATTACHED, MAX_EVENTS};
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = activated();
    bump(&store);
    let filler: Vec<u64> = (0..13).map(|at| SPARE + 10 + at).collect();
    for &h in &filler {
        cycle(&store, h);
    }
    let (third, other, slot) = (SPARE, SPARE + 1, SPARE + 40);
    for h in [third, other] {
        let listing = attached_now(&store);
        let binding = binding_of(h, &[], Some(&listing));
        reconciler(&store)
            .record_standby(&gate, sid(), active, host(h), ERA, &wide(), &binding)
            .unwrap();
        edit_volume(&store, active, |held| {
            let pair = attach_pair(held, h);
            held.enroll(host(h), pair, &wide()).unwrap().unwrap()
        });
    }
    let full = stored_volume(&store, active);
    assert_eq!(
        (full.events.len(), full.live_hosts().count()),
        (MAX_EVENTS, MAX_ATTACHED)
    );
    let shown = |store: &Shared| -> Vec<String> {
        let gone = filler.iter().map(|&h| instance_of_host(host(h)));
        let gone = gone.map(|instance| instance.as_str().to_owned());
        attached_now(store).into_iter().chain(gone).collect()
    };
    let record_slot = |store: &Shared, listing: &[String]| {
        let binding = binding_of(slot, &[], Some(listing));
        reconciler(store).record_standby(&gate, sid(), active, host(slot), ERA, &wide(), &binding)
    };
    let seq = latest_seq(&store, third);
    reconciler(&store)
        .end_attach(&gate, sid(), active, host(third), seq)
        .unwrap();
    let ended = stored_volume(&store, active);
    let kind = |held: &VolumeRecord| held.event(seq).map(|entry| entry.kind);
    assert_eq!(kind(&ended), Some(EventKind::Ended));
    assert!(
        ended.pinned(host(third), seq).is_some(),
        "the end keeps the pair"
    );
    let witness =
        reconciler(&store).detachable(ZONE, &shard_held(&store), active, host(third), &[], &[]);
    assert_eq!(
        witness.err(),
        Some(ReconcileError::Conflict),
        "the pair stands: no detach witness, so no release"
    );
    let candidate = (host(slot), Some(instance_of_host(host(slot))));
    let open = Attach::reserving(&ended, &shard_held(&store), candidate, &wide());
    assert_eq!(open, Attach::Open, "the ended attach left a live place");
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        record_slot(&store, &shown(&store)).map(drop),
        Err(ReconcileError::Conflict),
        "the pair keeps the entry ended"
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
    drop_ended_pair(&store, third);
    detach_and_release(&store, third);
    let released = stored_volume(&store, active);
    let entry = released.event(seq).unwrap();
    assert_eq!(
        (entry.kind, entry.instance),
        (EventKind::Gone, Some(instance_of_host(host(third))))
    );
    let listing = shown(&store);
    assert_eq!(
        record_slot(&store, &listing).map(|written| written.removed()),
        Ok(1)
    );
    let after = stored_volume(&store, active);
    assert_eq!(kind(&after), None, "the released entry left");
    let gone = |entry: &&AttachmentEvent| entry.kind == EventKind::Gone;
    assert_eq!(
        after.events.iter().filter(gone).count(),
        filler.len(),
        "each listed gone entry stays"
    );
    assert!(after.live(host(slot)).is_some());
}

/// A failed attach that lands after its entry's detach request. While the entry is ended, its listed instance is
/// expected state: the owner's poll continues, and the gone mark refuses until two settled listings omit the instance
/// again. [`Settle`] leaves the landing of every request to the caller: an attachment that lands after the gone mark
/// is an instance no attach or ended entry binds, so the owner's poll requests retirement on `Attachment(Foreign)`,
/// and the host takes no new entry while a listing shows its instance.
#[test]
fn a_failed_attach_that_lands_after_its_detach_request_blocks_the_gone_mark() {
    use crate::failover::poll::Verdict;
    use crate::failover::sim::instance_of_host;
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = activated();
    bump(&store);
    let clean = owner_listing();
    let record_spare = |listing: &[String]| {
        reconciler(&store).record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            ERA,
            &wide(),
            &binding_of(SPARE, &owner_peer(), Some(listing)),
        )
    };
    record_spare(&clean).unwrap();
    reconciler(&store)
        .end_attach(
            &gate,
            sid(),
            record().active,
            host(SPARE),
            latest_seq(&store, SPARE),
        )
        .unwrap();
    let witness = reconciler(&store)
        .detachable(ZONE, &shard_held(&store), active, host(SPARE), &[], &[])
        .unwrap();
    let spare = instance_of_host(host(SPARE)).as_str().to_owned();
    let landed = vec![OWNER_INSTANCE.to_owned(), spare.clone()];
    assert_eq!(
        owners_poll(&store, &landed, &[]),
        Verdict::Continue,
        "the attachment landed while its entry is ended"
    );
    let before = commits(&store, Key::Volume(active));
    for (first, second, what) in [
        (
            &clean,
            &landed,
            "the later listing shows the landed attachment",
        ),
        (&landed, &clean, "the earlier listing shows it"),
        (&landed, &landed, "both listings show it"),
    ] {
        let listings = [
            Listing {
                at: 400,
                instances: first,
            },
            Listing {
                at: 800,
                instances: second,
            },
        ];
        assert_eq!(
            reconciler(&store).release_attach(
                &gate,
                &shard_held(&store),
                shard_held(&store).standby,
                &[],
                &witness,
                &listings,
                SETTLE,
                &[],
                &[],
                || Err(crate::failover::attachments::Unlisted)
            ),
            Err(ReconcileError::Conflict),
            "{what}"
        );
    }
    assert_eq!(commits(&store, Key::Volume(active)), before);
    detach_and_release(&store, SPARE);
    assert_eq!(
        owners_poll(&store, &clean, &[]),
        Verdict::Continue,
        "the entry went after two clean listings"
    );
    assert_eq!(
        owners_poll(&store, &landed, &[]),
        owner_retires(&store, Trigger::Attachment(Mismatch::Foreign(spare))),
        "an attachment that lands after the gone mark is outside every entry"
    );
    let before = commits(&store, Key::Volume(active));
    assert_eq!(
        record_spare(&landed).map(drop),
        Err(ReconcileError::Conflict),
        "the host takes no new entry while a listing shows its instance"
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
    record_spare(&clean).unwrap();
    assert_eq!(
        owners_poll(&store, &landed, &[]),
        Verdict::Continue,
        "the host's new entry binds the instance again"
    );
}

/// With no owner past its fencing boundary to drop ended pairs, successors that each attach, enroll, stop and are
/// ended fill the pair cap: the next attach refuses `Closed` with no write, and nothing retires.
#[test]
fn ended_successors_fill_the_pair_cap_and_the_next_attach_refuses() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let store = activated();
    bump(&store);
    let generation = stored(&store).1.generation;
    let cap = wide().pair_cap();
    let successors: Vec<u64> = (0..cap as u64 - 1).map(|at| SPARE + 20 + at).collect();
    for &h in &successors {
        attach_enrolled(&store, h);
        reconciler(&store)
            .end_attach(
                &gate,
                sid(),
                record().active,
                host(h),
                latest_seq(&store, h),
            )
            .unwrap();
        bounded(&store, generation);
    }
    let held = stored_volume(&store, active);
    assert_eq!(held.pairs.len(), cap);
    let next = SPARE + 60;
    assert_eq!(Attach::of(&held, host(next), &wide()), Attach::Closed);
    let before = commits(&store, Key::Volume(active));
    let listing = owner_listing();
    assert_eq!(
        reconciler(&store)
            .record_standby(
                &gate,
                sid(),
                active,
                host(next),
                ERA,
                &wide(),
                &binding_of(next, &owner_peer(), Some(&listing))
            )
            .map(drop),
        Err(ReconcileError::Conflict)
    );
    assert_eq!(commits(&store, Key::Volume(active)), before);
    bounded(&store, generation);
}

/// The names the cases of HOLD-UNDER-NAMED-SHARD plant on the active volume's record, each with whether a standby
/// step passes over it: none, as a shard's first volume has it, the shard's own, and another shard's.
fn names_on_the_active_volume() -> [(Option<Shard>, bool); 3] {
    [(None, true), (Some(sid()), true), (another_shard(), false)]
}

/// Names `named` on the stored record of the active volume, as another writer does; `None` writes nothing. The
/// stored record then names `named`.
fn name_the_active_volume(store: &Shared, named: Option<Shard>) {
    if stored_volume(store, record().active).shard != named {
        edit_volume(store, record().active, |held| VolumeRecord {
            shard: named,
            ..held.clone()
        });
    }
    assert_eq!(stored_volume(store, record().active).shard, named);
}

/// The commit counts of the active volume's record and of the shard record.
fn pair_commits(store: &Shared) -> (usize, usize) {
    (
        commits(store, Key::Volume(record().active)),
        commits(store, Key::Shard(sid())),
    )
}

/// HOLD-UNDER-NAMED-SHARD at the standby's attach step, over one shard record and one active volume whose owner
/// serves. Where the volume record names another shard, the readiness read is false before the step and after it and
/// `record_standby` refuses `Conflict`, with both records at their commit counts and no entry of the standby. Where
/// it names no shard or its own, the readiness read is true and the step writes the standby's live attach entry at
/// its era, bound to its instance.
fn a_standby_attach_refuses_an_active_volume_whose_record_names_another_shard(gate: &StandbyGate) {
    let (active, standby) = (record().active, host(SPARE + 1));
    for (named, passes) in names_on_the_active_volume() {
        let store = standby_world(&[], &[]);
        name_the_active_volume(&store, named);
        let before = pair_commits(&store);
        let ready_before = reconciler(&store).standby_ready(sid(), active, standby);
        let attached = (reconciler(&store).record_standby(
            gate,
            sid(),
            active,
            standby,
            ERA,
            &wide(),
            &crate::failover::sim::binding(standby),
        ))
        .map(drop);
        let ready = reconciler(&store).standby_ready(sid(), active, standby);
        let (attach, written, answer) = match passes {
            true => (Ok(()), (before.0 + 1, before.1 + 1), Readiness::Ready),
            false => (Err(ReconcileError::Conflict), before, Readiness::Refused),
        };
        assert_eq!(
            (ready_before, attached, ready, pair_commits(&store)),
            (Ok(answer), attach, Ok(answer), written),
            "naming {named:?}"
        );
        let held = stored_volume(&store, active);
        let entry = (held.live(standby))
            .and_then(|seq| held.event(seq))
            .map(|event| (event.era, event.instance));
        let bound = Some(crate::failover::sim::instance_of_host(standby));
        assert_eq!(
            entry,
            passes.then_some((ERA, bound)),
            "naming {named:?}: the standby's live entry"
        );
    }
}

/// HOLD-UNDER-NAMED-SHARD at the standby's enrollment, over one shard record and one active volume that holds the
/// standby's attach. Where the volume record names another shard, `records_admit_standby` is false and
/// `enroll_standby` refuses `Tenure` after its volume read and its shard read, with no `persist` and both records
/// at their commit counts. Where it names no shard or its own, the enrollment persists the local record and writes
/// the pair.
fn a_standby_enrollment_refuses_an_active_volume_whose_record_names_another_shard(
    gate: &StandbyGate,
) {
    use crate::failover::poll::Holder;
    use crate::failover::reconcile::{StandbyRefusal, enroll_standby, records_admit_standby};
    use crate::storage::store::sim::{Recorder, Request};
    let active = record().active;
    let holder = Holder {
        volume: active,
        host: host(SPARE + 1),
        instance: crate::failover::sim::instance_of_host(host(SPARE + 1)),
    };
    for (named, passes) in names_on_the_active_volume() {
        let store = standby_world(&[SPARE + 1], &[]);
        name_the_active_volume(&store, named);
        let held = stored_volume(&store, active);
        let own = attach_pair(&held, SPARE + 1);
        let admitted = records_admit_standby(&stored(&store).1, &held, holder.host);
        let recorder = Recorder::new(&store);
        let persisted = std::cell::Cell::new(false);
        let before = pair_commits(&store);
        let enrolled = enroll_standby(
            gate,
            sid(),
            &holder,
            &wide(),
            &mut Client::open(recorder.clone(), MemLog::default()).unwrap(),
            |key| {
                assert_eq!(key, own.key, "naming {named:?}");
                persisted.set(true);
                Ok(standby_record(holder.instance.as_str(), own))
            },
        );
        let requests = recorder.take();
        let (pair, written) = match passes {
            true => (Ok(own), (before.0 + 1, before.1 + 1)),
            false => (Err(StandbyRefusal::Tenure), before),
        };
        assert_eq!(
            (admitted, enrolled, persisted.get(), pair_commits(&store)),
            (passes, pair, passes, written),
            "naming {named:?}"
        );
        match passes {
            true => assert_eq!(
                stored_volume(&store, active).enrolled(holder.host),
                Some(own),
                "naming {named:?}"
            ),
            false => assert_eq!(
                requests,
                [
                    Request::Read(Key::Volume(active)),
                    Request::Read(Key::Shard(sid()))
                ],
                "the refusal follows the two record reads"
            ),
        }
    }
}

/// HOLD-UNDER-NAMED-SHARD at the designation, over one shard record, one active volume that enrolls the standby's
/// pair and a census that lists the standby's slot. Where the volume record names another shard, `designate`
/// refuses `Conflict` with both records at their commit counts. Where it names no shard or its own, the
/// designation names the host standby by its one shard write.
fn a_designation_refuses_an_active_volume_whose_record_names_another_shard(gate: &StandbyGate) {
    let active = record().active;
    for (named, passes) in names_on_the_active_volume() {
        let store = standby_world(&[SPARE + 1], &[SPARE + 1]);
        let slot = slot_for(&store, SPARE + 1);
        name_the_active_volume(&store, named);
        let (before, prior) = (pair_commits(&store), shard_held(&store));
        let designated =
            (reconciler(&store).designate(gate, &slot, active)).map(|read| *read.value());
        let (designation, stored_now, written) = match passes {
            true => {
                let next = ShardRecord {
                    standby: Some(host(SPARE + 1)),
                    ..prior
                };
                (Ok(next), next, (before.0, before.1 + 1))
            }
            false => (Err(ReconcileError::Conflict), prior, before),
        };
        assert_eq!(
            (designated, shard_held(&store), pair_commits(&store)),
            (designation, stored_now, written),
            "naming {named:?}"
        );
    }
}

/// HOLD-UNDER-NAMED-SHARD at the census reservation (FEASIBLE-SLOT), over one shard record and one active volume that
/// enrolls the candidate's pair. Where the volume record names another shard, `reserve` refuses `Conflict` before
/// any census write: the AZ holds no census behind the refusal, so it takes no place under the population cap of
/// one, and both records stand at their commit counts. Where it names no shard or its own, the reservation writes
/// the census with the candidate's slot at the record's `(g, owner, E)`.
fn a_reservation_refuses_an_active_volume_whose_record_names_another_shard_before_any_census_write(
    gate: &StandbyGate,
) {
    let candidate = SPARE + 1;
    for (named, passes) in names_on_the_active_volume() {
        let store = standby_world(&[candidate], &[candidate]);
        name_the_active_volume(&store, named);
        let target = crate::storage::store_tests::target_now(&store, sid());
        let before = pair_commits(&store);
        let reserved = (reconciler(&store).reserve(
            gate,
            &Population { cap: 1 },
            &wide(),
            ZONE,
            sid(),
            target,
            &roomy(host(candidate)),
            |_| None,
            |_, _, _| false,
        ))
        .map(|slot| (slot.target(), slot.host()));
        let reservation = match passes {
            true => Ok((target, host(candidate))),
            false => Err(ReconcileError::Conflict),
        };
        let census = commits(&store, Key::Standbys(ZONE));
        assert_eq!(
            (reserved, census > 0, pair_commits(&store)),
            (reservation, passes, before),
            "naming {named:?}: {census} census commits"
        );
    }
}

/// HOLD-UNDER-NAMED-SHARD at a standby step's replay, over one shard record and one active volume. Each step first
/// completes over a record that names no shard. Another shard's name then lands on the record, and the same call
/// refuses with both records at their commit counts: `record_standby` over its recorded attach and `designate` over
/// its written designation refuse `Conflict`, where a replay returns its witness with no write, and `enroll_standby`
/// over its enrolled pair refuses `Tenure` with no `persist`.
fn a_replayed_standby_step_refuses_once_the_active_volume_s_record_names_another_shard(
    gate: &StandbyGate,
) {
    use crate::failover::poll::Holder;
    use crate::failover::reconcile::{StandbyRefusal, enroll_standby};
    let (active, standby) = (record().active, host(SPARE + 1));

    let store = standby_world(&[], &[]);
    let attach = || {
        (reconciler(&store).record_standby(
            gate,
            sid(),
            active,
            standby,
            ERA,
            &wide(),
            &crate::failover::sim::binding(standby),
        ))
        .map(drop)
    };
    assert_eq!(attach(), Ok(()), "the attach over no name");
    name_the_active_volume(&store, another_shard());
    let before = pair_commits(&store);
    assert_eq!(
        (attach(), pair_commits(&store)),
        (Err(ReconcileError::Conflict), before),
        "the attach replayed"
    );

    let store = standby_world(&[SPARE + 1], &[]);
    let holder = Holder {
        volume: active,
        host: standby,
        instance: crate::failover::sim::instance_of_host(standby),
    };
    let own = attach_pair(&stored_volume(&store, active), SPARE + 1);
    let persists = std::cell::Cell::new(0);
    let enroll = || {
        enroll_standby(gate, sid(), &holder, &wide(), &mut client(&store), |key| {
            assert_eq!(key, own.key);
            persists.set(persists.get() + 1);
            Ok(standby_record(holder.instance.as_str(), own))
        })
    };
    assert_eq!(
        (enroll(), persists.get()),
        (Ok(own), 1),
        "the enrollment over no name"
    );
    name_the_active_volume(&store, another_shard());
    let before = pair_commits(&store);
    assert_eq!(
        (enroll(), persists.get(), pair_commits(&store)),
        (Err(StandbyRefusal::Tenure), 1, before),
        "the enrollment replayed"
    );

    let store = standby_world(&[SPARE + 1], &[SPARE + 1]);
    let slot = slot_for(&store, SPARE + 1);
    let designate =
        || (reconciler(&store).designate(gate, &slot, active)).map(|read| read.value().standby);
    assert_eq!(
        designate(),
        Ok(Some(standby)),
        "the designation over no name"
    );
    name_the_active_volume(&store, another_shard());
    let before = pair_commits(&store);
    assert_eq!(
        (designate(), pair_commits(&store)),
        (Err(ReconcileError::Conflict), before),
        "the designation replayed"
    );
}

/// HOLD-UNDER-NAMED-SHARD at the steps on an attach entry of the active volume, a row of
/// `an_ended_entry_is_detached_after_its_pair_drops_and_gone_after_two_clean_listings`. A third host's entry stands
/// live, then ended with its pair dropped and its detach witness taken, then gone; each state is made over a
/// record that names no shard, and the name is planted behind it. Where the volume record names another shard,
/// `end_attach` refuses `ForeignVolume` for the live entry and for the ended one, `detachable` gives no witness,
/// `release_attach` marks nothing gone over the earlier witness and two settled listings, and `relisted` gives no
/// witness for the gone entry, each with no write. The stores hold no census, so no entry there is the exit of
/// the shard's own candidate, which the case below holds. Where it names no shard or its own, the live entry ends, the
/// ended one returns its end with no write, the witness is the earlier one, the entry turns gone, and the gone
/// entry has its witness.
fn the_steps_on_an_attach_entry_refuse_a_volume_whose_record_names_another_shard(
    gate: &StandbyGate,
) {
    let active = record().active;
    let third = host(SPARE);
    let clean = owner_listing();
    let settled = [
        Listing {
            at: 400,
            instances: &clean,
        },
        Listing {
            at: 700,
            instances: &clean,
        },
    ];
    let kind =
        |store: &Shared| (stored_volume(store, active).latest(third)).map(|(_, event)| event.kind);
    let written = |store: &Shared| commits(store, Key::Volume(active));
    let foreign: Result<(), ReconcileError> = Err(ReconcileError::ForeignVolume);
    for (named, passes) in names_on_the_active_volume() {
        let live = standby_world(&[SPARE], &[SPARE]);
        let seq = latest_seq(&live, SPARE);
        let end = |store: &Shared| {
            (reconciler(store).end_attach(gate, sid(), active, third, seq)).map(drop)
        };
        name_the_active_volume(&live, named);
        let before = written(&live);
        let (ended, state, commits_after) = match passes {
            true => (Ok(()), EventKind::Ended, before + 1),
            false => (foreign, EventKind::Attach, before),
        };
        assert_eq!(
            (end(&live), kind(&live), written(&live)),
            (ended, Some(state), commits_after),
            "naming {named:?}: the live entry"
        );

        let ended = standby_world(&[SPARE], &[SPARE]);
        end(&ended).unwrap();
        drop_ended_pair(&ended, SPARE);
        let witness = reconciler(&ended)
            .detachable(ZONE, &shard_held(&ended), active, third, &[], &[])
            .unwrap();
        name_the_active_volume(&ended, named);
        let before = written(&ended);
        let again = end(&ended);
        let given =
            reconciler(&ended).detachable(ZONE, &shard_held(&ended), active, third, &[], &[]);
        let unreleased = written(&ended);
        let released = reconciler(&ended).release_attach(
            gate,
            &shard_held(&ended),
            shard_held(&ended).standby,
            &[],
            &witness,
            &settled,
            SETTLE,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted),
        );
        let expected = match passes {
            true => (Ok(()), Ok(witness), Ok(()), EventKind::Gone, before + 1),
            false => (
                foreign,
                Err(ReconcileError::ForeignVolume),
                foreign,
                EventKind::Ended,
                before,
            ),
        };
        assert_eq!(unreleased, before, "naming {named:?}: the ended entry");
        assert_eq!(
            (
                again,
                given,
                released,
                kind(&ended).unwrap(),
                written(&ended)
            ),
            expected,
            "naming {named:?}: the ended entry"
        );

        let gone = standby_world(&[SPARE], &[SPARE]);
        end(&gone).unwrap();
        drop_ended_pair(&gone, SPARE);
        let witness = reconciler(&gone)
            .detachable(ZONE, &shard_held(&gone), active, third, &[], &[])
            .unwrap();
        reconciler(&gone)
            .release_attach(
                gate,
                &shard_held(&gone),
                shard_held(&gone).standby,
                &[],
                &witness,
                &settled,
                SETTLE,
                &[],
                &[],
                || Err(crate::failover::attachments::Unlisted),
            )
            .unwrap();
        name_the_active_volume(&gone, named);
        let before = written(&gone);
        let relisted =
            (reconciler(&gone).relisted(ZONE, &shard_held(&gone), active, third, &[], &[], &[]))
                .map(drop);
        let expected = match passes {
            true => Ok(()),
            false => foreign,
        };
        assert_eq!(
            (relisted, written(&gone)),
            (expected, before),
            "naming {named:?}: the gone entry"
        );
    }
}

#[test]
fn a_first_record_reads_an_unread_listing_as_showing_every_instance() {
    use crate::failover::reconcile::{UNREAD, shed_of};
    let peers = fence_peers();
    let theirs = peers[1].instance;
    let held = around_the_owner_s_attach(&[(STANDBY, theirs); 15], &[]);
    let entry = (host(STANDBY), Some(theirs));
    let shard = record();
    let fence = (&shard, true, &peers[..]);
    let unread = shed_of(&held, entry, fence, Some(UNREAD), &[]);
    assert_eq!(unread, Err(ReconcileError::Conflict));
    let read = shed_of(&held, entry, fence, Some(&[]), &[]);
    assert_eq!(read.map(|shed| shed.gone.len()), Ok(2), "control");
}

#[test]
fn a_first_record_beside_a_pending_receipt_leaves_the_marks_their_rows_whichever_live_host_is_exempt()
 {
    use crate::failover::reconcile::SurveyedReceipt;
    use crate::failover::records::MAX_EVENTS;
    use crate::failover::sim::instance_of_host;
    let (own, theirs) = (owner_peer()[0].instance, instance_of_host(host(STANDBY)));
    let mut held = stored_volume(&activated(), record().active);
    held.pairs.clear();
    held.events[0].instance = Some(own);
    held.push(EventKind::Attach, host(STANDBY), ERA).unwrap();
    held.events.last_mut().unwrap().instance = Some(theirs);
    for h in [OWNER, STANDBY] {
        let pair = attach_pair(&held, h);
        held = held.enroll(host(h), pair, &wide()).unwrap().unwrap();
    }
    for _ in 0..2 {
        held.push(EventKind::Attach, host(78), ERA).unwrap();
        let entry = held.events.last_mut().unwrap();
        (entry.kind, entry.instance) = (EventKind::Gone, Some(theirs));
    }
    while held.events.len() < MAX_EVENTS - 1 {
        held.push(EventKind::Detach, host(77), ERA).unwrap();
    }
    let listing = [own, theirs].map(|id| id.as_str().to_owned());
    for (pends, left) in [(false, MAX_EVENTS), (true, MAX_EVENTS - 2)] {
        let store = seeded_with(held.clone());
        let mut steps = reconciler(&store);
        let gate = StandbyGate::qualified();
        let version = pends.then(|| {
            let lost = (held.volume, Health::Lost);
            let read = steps.replacement(&gate, sid(), lost, 0, layout());
            read.unwrap().unwrap().version()
        });
        let entry = (sid(), held.volume, host(SPARE), ERA);
        let peers = owner_peer();
        let binding = binding_of(SPARE, &peers, Some(&listing));
        let surveyed = Some((SurveyedReceipt(version), None));
        let recorded = steps.record_standby_over(&gate, entry, &wide(), &binding, surveyed);
        assert!(recorded.is_ok(), "pends {pends}: {recorded:?}");
        let after = stored_volume(&store, held.volume);
        assert_eq!(after.events.len(), left, "pends {pends}: {after:?}");
    }
}

/// What stands beside the candidate's attach entry in one row of the exit's case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Beside {
    /// The census lists the shard's slot on the candidate alone, the other shard's record names the candidate in
    /// no role, and the entry pins no pair.
    Exit,
    /// No census stands.
    NoCensus,
    /// The census lists no slot of the shard, and the other shard's slot on another host.
    SlotAbsent,
    /// The census lists the shard's slot on another host.
    SlotElsewhere,
    /// The census lists the other shard's slot on the candidate as well.
    OtherSlot,
    /// The other shard's record names the candidate standby.
    OtherStandby,
    /// The other shard's record names the candidate owner.
    OtherOwner,
    /// The other shard's record names the candidate holder of its spare.
    OtherSpare,
    /// No record of the other shard stands.
    OtherAbsent,
    /// The candidate's entry pins a pair, as an enrolled attach does.
    Pinned,
    /// The candidate's latest entry pins no pair, and an earlier entry of the candidate, ended with no instance,
    /// still pins the pair the candidate enrolled under it.
    EarlierPair,
    /// The candidate's entry binds no instance.
    Unbound,
    /// What stands is the row of the exit, and the step's read of the census fails as unavailable.
    CensusUnread,
    /// What stands is the row of the exit, and the step's read of the other shard's record fails as unavailable.
    OtherUnread,
}

/// Writes what `row` holds beside the candidate's entry: the zone's census and the record of the shard after
/// shard 7, which the active volume's record is about to name.
fn stand_beside(store: &Shared, row: Beside) {
    use crate::failover::standbys::tests::{joined, listing};
    let (candidate, other) = (host(SPARE), another_shard().unwrap());
    let own = entry_of(store, SPARE).unwrap();
    let census = match row {
        Beside::NoCensus => None,
        Beside::SlotElsewhere => Some(listing(
            ZONE,
            sid(),
            Entry {
                host: host(21),
                ..own
            },
        )),
        Beside::SlotAbsent => Some(listing(
            ZONE,
            other,
            Entry {
                host: host(21),
                ..own
            },
        )),
        Beside::OtherSlot => Some(joined(&listing(ZONE, sid(), own), other, own).unwrap()),
        _ => Some(listing(ZONE, sid(), own)),
    };
    if let Some(census) = census {
        client(store).create(Key::Standbys(ZONE), census).unwrap();
    }
    let named = ShardRecord {
        shard: other,
        standby: None,
        spare: None,
        ..shard_held(store)
    };
    let named = match row {
        Beside::OtherAbsent => None,
        Beside::OtherStandby => Some(ShardRecord {
            standby: Some(candidate),
            ..named
        }),
        Beside::OtherOwner => Some(ShardRecord {
            owner: candidate,
            ..named
        }),
        Beside::OtherSpare => Some(ShardRecord {
            spare: Some((vol("vol-0c"), candidate)),
            ..named
        }),
        _ => Some(named),
    };
    if let Some(named) = named {
        crate::storage::store_tests::seed_shard(store, named);
    }
}

/// A recording store that answers a read of its key, where it holds one, as unavailable.
struct Unread(crate::storage::store::sim::Recorder, Option<Key>);

impl crate::storage::store::Store for Unread {
    fn read(
        &mut self,
        key: &Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        match self.1 == Some(*key) {
            true => Err(crate::storage::store::Unavailable),
            false => self.0.read(key),
        }
    }

    fn write(&mut self, key: &Key, write: &crate::storage::store::Write) -> Outcome {
        self.0.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.0.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}

/// The exit under HOLD-UNDER-NAMED-SHARD at the steps on an attach entry. Shard 7's record names the volume
/// active, a third host's entry of it stands live, ended or gone, each state made over a record that names no
/// shard, and the volume's record then takes the name of the shard after shard 7. Each judged call runs through
/// a store that records its requests, and the case states the write requests of each call, committed or not.
///
/// In the row of the exit the zone's census lists shard 7's slot on that host alone, the other shard's record
/// names the host in no role, the host holds no pair and its entry binds its instance. `end_attach_bound` ends
/// the live entry by a write of the volume record and then of shard 7's record, and returns the end of the ended
/// one behind a write of shard 7's record alone. `detachable` gives its witness and writes nothing.
/// `release_attach` marks the entry gone over that witness and two settled listings by one write of the volume
/// record, and a retry over the gone entry succeeds and writes nothing. `relisted` gives the witness of the gone
/// entry and writes nothing.
///
/// In eleven other rows each step refuses `ForeignVolume` and sends no write request to any key: with no census,
/// with a census that lists no slot of the shard, with the shard's slot on another host, with the other shard's
/// slot on the host as well, with the other shard's record naming the host standby, owner or holder of its
/// spare, with no record of the other shard, with a pair pinned to the entry, with a pair pinned to an earlier
/// entry of the host, which the detach of the later entry's instance would leave recorded, and over an entry
/// that binds no instance, whose end would take its instance from the directory's row for the host. The end step
/// is handed that row: on a volume whose record names the shard, the end binds the row's instance to such an
/// entry at its one write (`end_attach_bound_binds_a_free_instance_to_an_unbound_entry_and_ends_it`).
/// The two rows with a pair hold no gone entry, since a gone mark follows the drop of the host's pair, so
/// `relisted` and the retry of the gone mark over a gone entry are judged in the other rows. `end_attach`, which
/// takes no zone, refuses the live entry in the row of the exit too.
///
/// Two more rows stand what the row of the exit stands and fail one read of the step's own store as unavailable,
/// the census in the one and the other shard's record in the other. There each step returns the store's error
/// and sends no write request, and the entry stays as it was, where a step that reads a failed read as a refuted
/// exit refuses `ForeignVolume`. `end_attach` makes neither read and refuses `ForeignVolume` in both.
#[test]
fn under_another_shard_s_name_the_steps_on_an_attach_entry_act_for_the_shard_s_own_candidate_alone()
{
    use crate::failover::reconcile::Judged;
    use crate::storage::store::sim::{Recorder, Request};
    use crate::storage::store::{Store, Write};
    let gate = &StandbyGate::qualified();
    let active = record().active;
    let third = host(SPARE);
    let clean = vec![
        crate::failover::sim::instance_of_host(host(OWNER))
            .as_str()
            .to_owned(),
    ];
    let last = || Ok(clean.clone());
    let settled = [400, 700].map(|at| Listing {
        at,
        instances: &clean,
    });
    let kind =
        |store: &Shared| (stored_volume(store, active).latest(third)).map(|(_, event)| event.kind);
    let foreign: Result<(), ReconcileError> = Err(ReconcileError::ForeignVolume);
    let (volume_key, shard_key) = (Key::Volume(active), Key::Shard(sid()));
    // A reconciler over a store that records its requests, from behind its client's opening, and that fails the
    // one read `row` names.
    let recorded = |store: &Shared, row: Beside| {
        let recorder = Recorder::new(store);
        let unread = match row {
            Beside::CensusUnread => Some(Key::Standbys(ZONE)),
            Beside::OtherUnread => another_shard().map(Key::Shard),
            _ => None,
        };
        let failing = Unread(recorder.clone(), unread);
        let opened = Client::open(AsReconciler(failing), MemLog::default()).unwrap();
        recorder.take();
        (Reconciler::new(opened), recorder)
    };
    // The keys of the write requests sent since the last take, in order, committed or not.
    let writes = |recorder: &Recorder| -> Vec<Key> {
        let sent = recorder.take().into_iter();
        sent.filter_map(|request| match request {
            Request::Write(key, _) => Some(key),
            Request::Read(_) | Request::Device(_) => None,
        })
        .collect()
    };
    let peers = [crate::failover::attachments::Peer {
        host: third,
        instance: crate::failover::sim::instance_of_host(third),
    }];
    // The listing the end step is handed: the host's instance, which the row above accounts for.
    let shown = [peers[0].instance.as_str().to_owned()];
    // Stores `held` as the active volume's record by a write that asks no successor rule.
    let plant = |store: &Shared, held: VolumeRecord| {
        use crate::storage::store::{Store, Tracked, Write};
        let key = Key::Volume(active);
        let item = store.0.borrow().current(&key).cloned().unwrap();
        let write = Write::Exact {
            expect: item.version,
            value: held.encoded(&key).unwrap(),
        };
        let written = store.clone().write(&key, &write);
        assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    };
    // The world of one row with the third host's entry in `state` and the other shard's name on the volume
    // record.
    let world = |row: Beside, state: EventKind| {
        let enrolled: &[u64] = match row {
            Beside::Pinned | Beside::EarlierPair => &[SPARE],
            _ => &[],
        };
        let store = standby_world(&[SPARE], enrolled);
        if row == Beside::EarlierPair {
            // The enrolled entry turns into an ended one that binds no instance, which takes no detach and no
            // gone mark and so keeps its pair, and a later entry of the host binds the instance.
            let mut held = stored_volume(&store, active);
            let (earlier, era) = held
                .latest(third)
                .map(|(seq, event)| (seq, event.era))
                .unwrap();
            let later = held.push(EventKind::Attach, third, era).unwrap();
            for event in held.events.iter_mut().filter(|event| event.host == third) {
                let binds = event.seq == later;
                event.instance = binds.then(|| crate::failover::sim::instance_of_host(third));
                if event.seq == earlier {
                    event.kind = EventKind::Ended;
                }
            }
            plant(&store, held);
            let held = stored_volume(&store, active);
            assert!(held.pinned(third, earlier).is_some());
            assert_eq!(held.pinned(third, later), None);
        }
        if state != EventKind::Attach {
            let seq = latest_seq(&store, SPARE);
            (reconciler(&store).end_attach(gate, sid(), active, third, seq)).unwrap();
        }
        if state == EventKind::Gone {
            detach_and_release(&store, SPARE);
        }
        if row == Beside::Unbound {
            let mut held = stored_volume(&store, active);
            let latest = held.events.iter_mut().rfind(|event| event.host == third);
            latest.unwrap().instance = None;
            plant(&store, held);
        }
        stand_beside(&store, row);
        name_the_active_volume(&store, another_shard());
        assert_eq!(kind(&store), Some(state), "{row:?}");
        store
    };
    let rows = [
        Beside::Exit,
        Beside::NoCensus,
        Beside::SlotAbsent,
        Beside::SlotElsewhere,
        Beside::OtherSlot,
        Beside::OtherStandby,
        Beside::OtherOwner,
        Beside::OtherSpare,
        Beside::OtherAbsent,
        Beside::Pinned,
        Beside::EarlierPair,
        Beside::Unbound,
        Beside::CensusUnread,
        Beside::OtherUnread,
    ];
    for row in rows {
        let exits = row == Beside::Exit;
        // What a step that does not take the entry returns: the store's error where its read failed.
        let refusal = match row {
            Beside::CensusUnread | Beside::OtherUnread => {
                ReconcileError::Store(StoreError::Unavailable)
            }
            _ => ReconcileError::ForeignVolume,
        };
        let refused: Result<(), ReconcileError> = Err(refusal);
        let live = world(row, EventKind::Attach);
        let seq = latest_seq(&live, SPARE);
        let (mut step, sent) = recorded(&live, row);
        let plain = step.end_attach(gate, sid(), active, third, seq).map(drop);
        assert_eq!(
            (plain, writes(&sent), kind(&live)),
            (foreign, vec![], Some(EventKind::Attach)),
            "{row:?}: the end that takes no zone"
        );
        let end = |store: &Shared| {
            let (mut step, sent) = recorded(store, row);
            let ended = step.end_attach_bound(
                gate,
                ZONE,
                sid(),
                active,
                third,
                seq,
                &peers,
                &shown,
                &[],
                Judged::Exempt,
            );
            (ended.map(drop), writes(&sent))
        };
        let expected = match exits {
            true => ((Ok(()), vec![volume_key, shard_key]), EventKind::Ended),
            false => ((refused, vec![]), EventKind::Attach),
        };
        assert_eq!(
            (end(&live), kind(&live).unwrap()),
            expected,
            "{row:?}: the live entry"
        );

        let ended = world(row, EventKind::Ended);
        let again = end(&ended);
        let (mut step, sent) = recorded(&ended, row);
        let given = step.detachable(ZONE, &shard_held(&ended), active, third, &[], &[]);
        let given = (given, writes(&sent));
        let instance = crate::failover::sim::instance_of_host(third);
        let witness = Detachable::forged(ZONE, active, third, seq, instance);
        let release = |store: &Shared| {
            let (mut step, sent) = recorded(store, row);
            let held = shard_held(store);
            let released = step.release_attach(
                gate,
                &held,
                held.standby,
                &[],
                &witness,
                &settled,
                SETTLE,
                &[],
                &[],
                last,
            );
            (released, writes(&sent))
        };
        let released = release(&ended);
        let retried = release(&ended);
        let state = kind(&ended).unwrap();
        let expected = match exits {
            true => (
                (Ok(()), vec![shard_key]),
                (Ok(witness), vec![]),
                (Ok(()), vec![volume_key]),
                (Ok(()), vec![]),
                EventKind::Gone,
            ),
            false => (
                (refused, vec![]),
                (Err(refusal), vec![]),
                (refused, vec![]),
                (refused, vec![]),
                EventKind::Ended,
            ),
        };
        assert_eq!(
            (again, given, released, retried, state),
            expected,
            "{row:?}: the ended entry"
        );

        if matches!(row, Beside::Pinned | Beside::EarlierPair) {
            continue;
        }
        let gone = world(row, EventKind::Gone);
        let (mut step, sent) = recorded(&gone, row);
        let relisted = step.relisted(ZONE, &shard_held(&gone), active, third, &[], &[], &[]);
        let relisted = (relisted.map(drop), writes(&sent));
        let witness = Detachable::forged(ZONE, active, third, seq, instance);
        let (mut step, sent) = recorded(&gone, row);
        let held = shard_held(&gone);
        let retried = step.release_attach(
            gate,
            &held,
            held.standby,
            &[],
            &witness,
            &settled,
            SETTLE,
            &[],
            &[],
            last,
        );
        let retried = (retried, writes(&sent));
        let expected = match exits {
            true => (Ok(()), vec![]),
            false => (refused, vec![]),
        };
        assert_eq!(
            (relisted, retried, kind(&gone)),
            (expected.clone(), expected, Some(EventKind::Gone)),
            "{row:?}: the gone entry"
        );
    }
}

/// The exit's reads against a write that lands behind them. The scene is the row of the exit above, and the
/// step's store runs one more write when the step's census read returns, behind its read of the volume record
/// and ahead of its write. The end of the live entry and the gone mark of the ended one each write the volume
/// record under the version they read, so a volume write in that window refuses them on that condition: the
/// candidate's enrollment, which pins a pair to the entry the pair test read unpinned, leaves the entry live and
/// the pair recorded, and a write that leaves the record's value as it was leaves the entry ended.
#[test]
fn a_volume_write_behind_the_exit_s_reads_refuses_the_end_and_the_gone_mark_on_their_version_condition()
 {
    let gate = &StandbyGate::qualified();
    let active = record().active;
    let third = host(SPARE);
    let moved = Err(ReconcileError::Store(StoreError::Refused(
        Refusal::Condition,
    )));
    let kind =
        |store: &Shared| (stored_volume(store, active).latest(third)).map(|(_, event)| event.kind);
    let racing = |store: &Shared, write: fn(&Shared)| {
        let inner = store.clone();
        let hook = hooked(store, Key::Standbys(ZONE), Point::AfterRead, move || {
            write(&inner)
        });
        Reconciler::new(Client::open(AsReconciler(hook), MemLog::default()).unwrap())
    };

    let live = standby_world(&[SPARE], &[]);
    stand_beside(&live, Beside::Exit);
    name_the_active_volume(&live, another_shard());
    let seq = latest_seq(&live, SPARE);
    let enroll = |store: &Shared| {
        edit_volume(store, record().active, |held| {
            held.enroll(host(SPARE), attach_pair(held, SPARE), &wide())
                .unwrap()
                .unwrap()
        });
    };
    let ended = racing(&live, enroll).end_attach_bound(
        gate,
        ZONE,
        sid(),
        active,
        third,
        seq,
        &[],
        &[],
        &[],
        crate::failover::reconcile::Judged::Exempt,
    );
    assert_eq!(ended.map(drop), moved);
    assert_eq!(kind(&live), Some(EventKind::Attach));
    assert!(stored_volume(&live, active).enrolled(third).is_some());

    let ended = standby_world(&[SPARE], &[]);
    (reconciler(&ended).end_attach(gate, sid(), active, third, seq)).unwrap();
    stand_beside(&ended, Beside::Exit);
    name_the_active_volume(&ended, another_shard());
    let clean = vec![
        crate::failover::sim::instance_of_host(host(OWNER))
            .as_str()
            .to_owned(),
    ];
    let settled = [400, 700].map(|at| Listing {
        at,
        instances: &clean,
    });
    let instance = crate::failover::sim::instance_of_host(third);
    let witness = Detachable::forged(ZONE, active, third, seq, instance);
    let rewrite = |store: &Shared| edit_volume(store, record().active, VolumeRecord::clone);
    let before = commits(&ended, Key::Volume(active));
    let released = racing(&ended, rewrite).release_attach(
        gate,
        &shard_held(&ended),
        shard_held(&ended).standby,
        &[],
        &witness,
        &settled,
        SETTLE,
        &[],
        &[],
        || Ok(clean.clone()),
    );
    assert_eq!(released, moved);
    assert_eq!(commits(&ended, Key::Volume(active)), before + 1);
    assert_eq!(kind(&ended), Some(EventKind::Ended));
}

#[test]
fn a_gone_write_beside_a_live_owner_lists_last_where_the_volume_names_another_shard() {
    use crate::failover::attachments::Unlisted;
    use crate::failover::sim::instance_of_host;
    let gate = &StandbyGate::qualified();
    let active = record().active;
    let (third, marked) = (host(SPARE), host(SPARE + 1));
    // The volume that the other shard's record names active: `active`, until the last row names another.
    let elsewhere = std::cell::Cell::new(active);
    // The other shard's standby: the asking shard's owner, until the rows that tell the two hosts apart.
    let named_standby = std::cell::Cell::new(OWNER);
    let world = |named: Option<Shard>| {
        let store = standby_world(&[SPARE, SPARE + 1], &[SPARE + 1]);
        let seq = latest_seq(&store, SPARE);
        (reconciler(&store).end_attach(gate, sid(), active, third, seq)).unwrap();
        edit_volume(&store, active, |held| ended(held, SPARE + 1));
        edit_volume(&store, active, |held| {
            let mut next = held.clone();
            next.push(EventKind::Detach, marked, ERA).unwrap();
            next
        });
        // A standby apart from the asking shard's owner attaches and enrolls behind the two ended entries,
        // which leave the record room for its live attach.
        let apart = Some(named_standby.get()).filter(|&standby| standby != OWNER);
        if let Some(apart) = apart {
            let standby = host(apart);
            let binding = crate::failover::sim::binding(standby);
            reconciler(&store)
                .record_standby(gate, sid(), active, standby, ERA, &wide(), &binding)
                .unwrap();
            edit_volume(&store, active, |held| {
                let pair = attach_pair(held, apart);
                held.enroll(standby, pair, &wide()).unwrap().unwrap()
            });
        }
        let own = entry_of(&store, SPARE).unwrap();
        let census = crate::failover::standbys::tests::listing(ZONE, sid(), own);
        client(&store).create(Key::Standbys(ZONE), census).unwrap();
        let other = ShardRecord {
            shard: another_shard().unwrap(),
            owner: marked,
            standby: Some(host(named_standby.get())),
            spare: None,
            active: elsewhere.get(),
            ..shard_held(&store)
        };
        crate::storage::store_tests::seed_shard(&store, other);
        name_the_active_volume(&store, named);
        let held = stored_volume(&store, active);
        assert!(held.live(host(OWNER)).is_some() && held.marked(marked).is_some());
        store
    };
    let clean = vec![instance_of_host(host(OWNER)).as_str().to_owned()];
    let beside = |instance: &str| [clean.clone(), vec![instance.to_owned()]].concat();
    let shows = beside(instance_of_host(marked).as_str());
    let stray = beside(instance_of_host(host(SPARE + 9)).as_str());
    let release = |store: &Shared, later: &[String], last: Result<Vec<String>, Unlisted>| {
        let (seq, instance) = (latest_seq(store, SPARE), instance_of_host(third));
        let witness = Detachable::forged(ZONE, active, third, seq, instance);
        let timed = [(400, &clean[..]), (700, later)];
        let timed = timed.map(|(at, instances)| Listing { at, instances });
        let before = commits(store, Key::Volume(active));
        let mut listed = 0;
        let newest = || {
            listed += 1;
            last
        };
        let held = shard_held(store);
        let released = reconciler(store).release_attach(
            gate,
            &held,
            held.standby,
            &[],
            &witness,
            &timed,
            SETTLE,
            &[],
            &[],
            newest,
        );
        let wrote = commits(store, Key::Volume(active)) - before;
        let complete = stored_volume(store, active).fenced_beside(host(OWNER));
        (released, listed, wrote, complete.is_ok())
    };
    let conflict = || Err(ReconcileError::Conflict);
    for (row, later, last, expected) in [
        ("marked, later", &shows, Ok(clean.clone()), (conflict(), 0)),
        ("stray, later", &stray, Ok(clean.clone()), (conflict(), 0)),
        ("marked, last", &clean, Ok(shows.clone()), (conflict(), 1)),
        ("stray, last", &clean, Ok(stray.clone()), (conflict(), 1)),
        (
            "unlisted",
            &clean,
            Err(Unlisted),
            (Err(ReconcileError::Unlisted), 1),
        ),
        (
            "the named shard's standby omitted, last",
            &clean,
            Ok(Vec::new()),
            (Err(ReconcileError::Stale), 1),
        ),
    ] {
        let store = world(another_shard());
        let (refused, listed) = expected;
        let released = release(&store, later, last);
        assert_eq!(released, (refused, listed, 0, false), "{row}");
    }
    let store = world(another_shard());
    let released = release(&store, &clean, Ok(clean.clone()));
    assert_eq!(released, (Ok(()), 1, 1, true), "a clean last listing");
    for named in [None, Some(sid())] {
        let store = world(named);
        let released = release(&store, &shows, Err(Unlisted));
        assert_eq!(released, (Ok(()), 0, 1, true), "the record names {named:?}");
    }
    // The fence is the named shard's only where that shard's record names the volume active: under a record
    // of it that names another volume, the asking shard's live owner decides, and the write goes out.
    elsewhere.set(vol("vol-0e"));
    let store = world(another_shard());
    let released = release(&store, &clean, Ok(Vec::new()));
    let row = "the named shard names another volume active, its standby omitted last";
    assert_eq!(released, (Ok(()), 1, 1, true), "{row}");
    // The asking shard's stored record is read where the write can complete the fence, on a volume whose record
    // names another shard that names it active as on every other: one that names another volume active by then
    // refuses, and a failed read of its key ends the call, each ahead of the last listing and with no write.
    elsewhere.set(active);
    let flipped = Err(ReconcileError::Conflict);
    let unread = Err(ReconcileError::Store(StoreError::Unavailable));
    for (row, fails, expected) in [
        (
            "the asking shard's stored record names another volume active",
            false,
            flipped,
        ),
        (
            "the read of the asking shard's stored record fails",
            true,
            unread,
        ),
    ] {
        let store = world(another_shard());
        let surveyed = shard_held(&store);
        let key = Key::Shard(sid());
        if !fails {
            let read = client(&store).read::<ShardRecord>(key).unwrap();
            let moved = ShardRecord {
                active: vol("vol-0e"),
                ..*read.value()
            };
            crate::storage::store_tests::overwrite(&store, &read, &moved);
        }
        let recorder = crate::storage::store::sim::Recorder::new(&store);
        let failing = Unread(recorder, fails.then_some(key));
        let opened = Client::open(AsReconciler(failing), MemLog::default()).unwrap();
        let (seq, instance) = (latest_seq(&store, SPARE), instance_of_host(third));
        let witness = Detachable::forged(ZONE, active, third, seq, instance);
        let timed = [400, 700].map(|at| Listing {
            at,
            instances: &clean,
        });
        let before = commits(&store, Key::Volume(active));
        let mut listed = 0;
        let newest = || {
            listed += 1;
            Ok(clean.clone())
        };
        let released = Reconciler::new(opened).release_attach(
            gate,
            &surveyed,
            surveyed.standby,
            &[],
            &witness,
            &timed,
            SETTLE,
            &[],
            &[],
            newest,
        );
        let wrote = commits(&store, Key::Volume(active)) - before;
        assert_eq!((released, listed, wrote), (expected, 0, 0), "{row}");
    }
    // The named shard's standby apart from the asking shard's owner: a last listing that shows the owner's
    // instance alone omits the standby's row and holds the write back, and the write goes once the listing
    // shows the standby's instance as well. A wait that asks the asking shard's owner in the standby's place
    // writes under the first listing.
    named_standby.set(SPARE + 2);
    let store = world(another_shard());
    let released = release(&store, &clean, Ok(clean.clone()));
    let row = "the asking shard's owner listed last, the named shard's standby omitted";
    assert_eq!(released, (Err(ReconcileError::Stale), 1, 0, false), "{row}");
    let both = beside(instance_of_host(host(SPARE + 2)).as_str());
    let released = release(&store, &clean, Ok(both));
    let row = "the named shard's standby listed last beside the asking shard's owner";
    assert_eq!(released, (Ok(()), 1, 1, false), "{row}");
}

/// The scene of the two cases below. Shard 7's record and the record of the shard after it both name the
/// volume active, and the volume's record names that other shard. Shard 7's owner stands marked on the volume,
/// the entry of its candidate `SPARE` is ended with no pair under shard 7's census slot, and `SPARE + 2` holds
/// a live entry with its enrolled pair and its instance. The other shard's record names `SPARE + 1` owner and
/// no standby; that owner stands marked as well with `marked`, and keeps its live, enrolled attach without.
fn crossed_exit(gate: &StandbyGate, marked: bool) -> Shared {
    exit_beside(gate, marked, &[SPARE + 2], &[])
}

/// The scene of [`crossed_exit`] with each host of `enrolled` holding a live entry with its enrolled pair and its
/// instance, and each host of `bound` a live entry with its instance and no pair.
fn exit_beside(gate: &StandbyGate, marked: bool, enrolled: &[u64], bound: &[u64]) -> Shared {
    let active = record().active;
    let deposed = |store: &Shared, h: u64| {
        edit_volume(store, active, |held| {
            let mut next = ended(held, h);
            next.push(EventKind::Detach, host(h), ERA).unwrap();
            next
        });
    };
    let store = standby_world(&[SPARE, SPARE + 1], &[SPARE + 1]);
    let seq = latest_seq(&store, SPARE);
    (reconciler(&store).end_attach(gate, sid(), active, host(SPARE), seq)).unwrap();
    if marked {
        deposed(&store, SPARE + 1);
    }
    for &h in enrolled.iter().chain(bound) {
        let binding = crate::failover::sim::binding(host(h));
        reconciler(&store)
            .record_standby(gate, sid(), active, host(h), ERA, &wide(), &binding)
            .unwrap();
    }
    for &h in enrolled {
        edit_volume(&store, active, |held| {
            let pair = attach_pair(held, h);
            held.enroll(host(h), pair, &wide()).unwrap().unwrap()
        });
    }
    deposed(&store, OWNER);
    let own = entry_of(&store, SPARE).unwrap();
    let census = crate::failover::standbys::tests::listing(ZONE, sid(), own);
    client(&store).create(Key::Standbys(ZONE), census).unwrap();
    let named = ShardRecord {
        shard: another_shard().unwrap(),
        owner: host(SPARE + 1),
        standby: None,
        spare: None,
        ..shard_held(&store)
    };
    crate::storage::store_tests::seed_shard(&store, named);
    name_the_active_volume(&store, another_shard());
    store
}

/// The takers of a gone mark under another shard's fence. The volume's record names the shard after shard 7,
/// whose record names the volume active under a marked owner and names no standby. Shard 7's owner stands
/// marked as well, its candidate's entry is ended with no pair, and one more host holds a live entry with its
/// enrolled pair and its instance: the one host left unfenced beside the candidate, and one that a designation
/// can name. The gone mark waits for that host's row whether or not a shard record names the host. Under a
/// last listing that omits its instance the call refuses `Stale` with no write, also where the other shard's
/// designation of the host commits inside the callback that gives that listing, behind the call's read of
/// that shard's record and ahead of its write. Under a last listing that shows the instance the write goes
/// and the fence reads complete. A wait that takes the standby from the call's read of the other shard's
/// record writes under the empty listing in both rows, and the fence reads complete beside a host whose row
/// no listing was asked for; a wait that asks that read again, or the asking shard's owner, still writes in
/// the row where no record names the host.
#[test]
fn a_gone_write_under_another_shard_s_fence_waits_for_each_enrolled_host_of_the_volume_s_record() {
    use crate::failover::sim::instance_of_host;
    let gate = &StandbyGate::qualified();
    let active = record().active;
    let (third, taker) = (host(SPARE), host(SPARE + 2));
    let other = another_shard().unwrap();
    let world = || {
        let store = crossed_exit(gate, true);
        let held = stored_volume(&store, active);
        let open = held.events.iter().map(|event| event.host);
        let open: Vec<Host> = open.filter(|&host| !held.fenced(host)).collect();
        assert_eq!(open, [third, taker], "the hosts left unfenced");
        assert!(held.enrolled(taker).is_some());
        store
    };
    let shown = vec![instance_of_host(taker).as_str().to_owned()];
    let stale = || Err(ReconcileError::Stale);
    for (row, designates, last, expected) in [
        (
            "a designation inside the last listing, which omits the host",
            true,
            Vec::new(),
            (stale(), 0, false),
        ),
        (
            "a designation inside the last listing, which shows the host",
            true,
            shown.clone(),
            (Ok(()), 1, true),
        ),
        (
            "a host that no record names, omitted last",
            false,
            Vec::new(),
            (stale(), 0, false),
        ),
        (
            "a host that no record names, listed last",
            false,
            shown.clone(),
            (Ok(()), 1, true),
        ),
    ] {
        let store = world();
        let (seq, instance) = (latest_seq(&store, SPARE), instance_of_host(third));
        let witness = Detachable::forged(ZONE, active, third, seq, instance);
        let timed = [400, 700].map(|at| Listing {
            at,
            instances: &shown,
        });
        // The designation's writer reads the other shard's record ahead of the call, so its write stands on
        // the version that the call's own read of that record sees.
        let mut naming = Client::open(AsReconciler(store.clone()), MemLog::default()).unwrap();
        let read = naming.read::<ShardRecord>(Key::Shard(other)).unwrap();
        let before = commits(&store, Key::Volume(active));
        let newest = || {
            if designates {
                let target = Target::of(read.value());
                naming.designate(&read, target, taker).unwrap();
            }
            Ok(last)
        };
        let held = shard_held(&store);
        let released = reconciler(&store).release_attach(
            gate,
            &held,
            held.standby,
            &[],
            &witness,
            &timed,
            SETTLE,
            &[],
            &[],
            newest,
        );
        let wrote = commits(&store, Key::Volume(active)) - before;
        let complete = stored_volume(&store, active).fenced_beside(taker).is_ok();
        assert_eq!((released, wrote, complete), expected, "{row}");
        let named = stored_shard(&store, other).standby;
        assert_eq!(named, designates.then_some(taker), "{row}: the designation");
    }
}

/// The asking shard's own wait on a volume whose record names another shard that names it active. The other
/// shard's owner holds a live attach, so that shard's fence waits for nobody. Shard 7's owner stands marked,
/// and shard 7's record names a standby whose live entry binds its instance, so shard 7's own test asks for
/// that standby's row, as it does on a volume that names no other shard. Under a last listing that shows the
/// other shard's owner alone the call refuses `Stale` with no write, and under one that shows the standby's
/// instance as well the write goes. A wait that asks the other shard's owner and standby in the place of shard
/// 7's writes under the first listing.
#[test]
fn a_gone_write_under_another_shard_s_name_waits_for_the_asking_shard_s_own_standby_as_well() {
    use crate::failover::sim::instance_of_host;
    let gate = &StandbyGate::qualified();
    let active = record().active;
    let (third, named_owner, standby) = (host(SPARE), host(SPARE + 1), host(SPARE + 2));
    let row_of = |host: Host| instance_of_host(host).as_str().to_owned();
    let both = vec![row_of(named_owner), row_of(standby)];
    for (row, last, expected) in [
        (
            "the asking shard's standby omitted last",
            vec![row_of(named_owner)],
            (Err(ReconcileError::Stale), 0),
        ),
        (
            "the asking shard's standby listed last",
            both.clone(),
            (Ok(()), 1),
        ),
    ] {
        let store = crossed_exit(gate, false);
        let read = client(&store)
            .read::<ShardRecord>(Key::Shard(sid()))
            .unwrap();
        let naming = ShardRecord {
            standby: Some(standby),
            ..*read.value()
        };
        crate::storage::store_tests::overwrite(&store, &read, &naming);
        let held = stored_volume(&store, active);
        assert!(held.live(host(OWNER)).is_none(), "the asking shard's owner");
        assert!(held.live(named_owner).is_some(), "the other shard's owner");
        let (seq, instance) = (latest_seq(&store, SPARE), instance_of_host(third));
        let witness = Detachable::forged(ZONE, active, third, seq, instance);
        let timed = [400, 700].map(|at| Listing {
            at,
            instances: &both,
        });
        let before = commits(&store, Key::Volume(active));
        let asking = shard_held(&store);
        let released = reconciler(&store).release_attach(
            gate,
            &asking,
            asking.standby,
            &[],
            &witness,
            &timed,
            SETTLE,
            &[],
            &[],
            || Ok(last),
        );
        let wrote = commits(&store, Key::Volume(active)) - before;
        assert_eq!((released, wrote), expected, "{row}");
    }
}

/// Whose name the volume's record holds in a row of the case below, and whether the named shard's fence waits.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Named {
    /// The record names shard 7, the asking shard.
    Asking,
    /// The record names the shard after shard 7, whose owner `SPARE + 1` keeps its live, enrolled attach, so that
    /// shard's fence waits for no host.
    OtherIdle,
    /// The record names the shard after shard 7, whose owner stands marked, so that shard's fence waits.
    OtherWaiting,
}

/// The takers of a gone mark under the asking shard's own fence. Shard 7's owner stands marked, its
/// candidate's entry is ended with no pair and is the last one that the fence waits for, and `SPARE + 2` holds a
/// live entry with its enrolled pair and its instance: a host that a designation can name. The mark waits for
/// that host's row whether or not the shard's record names the host. On a volume whose record names shard 7,
/// under a last listing that omits the instance the call refuses `Stale` with no write, also where
/// `Reconciler::designate_over` names the host standby under its census slot inside the callback that gives
/// that listing, behind the call's read of the shard's record and ahead of its write, and where that
/// designation takes the place of a standby that stands fenced already. A host that the caller reads lost is
/// left out, and that host alone: with one such host and no other the mark is written under an empty listing,
/// and with a second enrolled host beside it the mark waits for the second one's row.
///
/// The same holds on a volume whose record names another shard while that shard's fence waits for nobody: its
/// owner keeps its live, enrolled attach and is the second host there. While that shard's fence waits, no
/// reading of the caller's ends the wait, and the lost host's row is awaited.
///
/// A wait that asks the stored record's standby alone writes in each row that refuses here, and the fence
/// reads complete beside a host whose row no listing was asked for; a wait that one lost host ends for every
/// host writes in the rows of the second host; and a wait that a lost host ends under the other shard's
/// waiting fence writes in the last row.
#[test]
fn a_gone_write_under_the_shard_s_own_fence_waits_for_each_enrolled_host_that_its_caller_does_not_read_lost()
 {
    use crate::failover::sim::instance_of_host;
    let gate = &StandbyGate::qualified();
    let active = record().active;
    let (third, beside) = (host(SPARE), host(SPARE + 1));
    let (taker, second) = (host(SPARE + 2), host(SPARE + 3));
    let row_of = |host: Host| instance_of_host(host).as_str().to_owned();
    let stale = || Err(ReconcileError::Stale);
    let (one, two): (&[u64], &[u64]) = (&[SPARE + 2], &[SPARE + 2, SPARE + 3]);
    let rows = [
        (
            "a designation inside the last listing, which omits the host",
            (Named::Asking, false, true, one),
            (vec![], vec![]),
            (stale(), 0, false),
        ),
        (
            "a designation inside the last listing, which shows the host",
            (Named::Asking, false, true, one),
            (vec![], vec![row_of(taker)]),
            (Ok(()), 1, true),
        ),
        (
            "a designation in the place of a fenced standby inside the last listing, which omits the host",
            (Named::Asking, true, true, one),
            (vec![], vec![]),
            (stale(), 0, false),
        ),
        (
            "a host that no record names, omitted last",
            (Named::Asking, false, false, one),
            (vec![], vec![]),
            (stale(), 0, false),
        ),
        (
            "one host that the caller reads lost, omitted last, and no other",
            (Named::Asking, false, false, one),
            (vec![taker], vec![]),
            (Ok(()), 1, true),
        ),
        (
            "one host that the caller reads lost and a second one, both omitted last",
            (Named::Asking, false, false, two),
            (vec![taker], vec![]),
            (stale(), 0, false),
        ),
        (
            "one host that the caller reads lost, omitted last, and a second one, listed last",
            (Named::Asking, false, false, two),
            (vec![taker], vec![row_of(second)]),
            (Ok(()), 1, false),
        ),
        (
            "under another shard's name, a host that no record names, omitted last",
            (Named::OtherIdle, false, false, one),
            (vec![], vec![row_of(beside)]),
            (stale(), 0, false),
        ),
        (
            "under another shard's name, one host that the caller reads lost, omitted last",
            (Named::OtherIdle, false, false, one),
            (vec![taker], vec![row_of(beside)]),
            (Ok(()), 1, false),
        ),
        (
            "under another shard's name, one host that the caller reads lost and that shard's owner, both omitted",
            (Named::OtherIdle, false, false, one),
            (vec![taker], vec![]),
            (stale(), 0, false),
        ),
        (
            "under another shard's waiting fence, one host that the caller reads lost, omitted last",
            (Named::OtherWaiting, false, false, one),
            (vec![taker], vec![]),
            (stale(), 0, false),
        ),
    ];
    let mut wrong = Vec::new();
    for (row, (named, names_fenced, designates, enrolled), (lost, last), expected) in rows {
        let marked = named != Named::OtherIdle;
        let store = exit_beside(gate, marked, enrolled, &[]);
        if named == Named::Asking {
            name_the_active_volume(&store, Some(sid()));
        }
        if names_fenced {
            let read = client(&store)
                .read::<ShardRecord>(Key::Shard(sid()))
                .unwrap();
            let naming = ShardRecord {
                standby: Some(beside),
                ..*read.value()
            };
            crate::storage::store_tests::overwrite(&store, &read, &naming);
        }
        let held = stored_volume(&store, active);
        assert_eq!(held.fenced(beside), marked, "{row}");
        assert!(held.enrolled(taker).is_some(), "{row}");
        let slot = designates.then(|| slot_for(&store, SPARE + 2));
        let (seq, instance) = (latest_seq(&store, SPARE), instance_of_host(third));
        let witness = Detachable::forged(ZONE, active, third, seq, instance);
        let live = (!marked).then_some(SPARE + 1);
        let live = live.iter().chain(enrolled);
        let shown: Vec<String> = live.map(|&h| row_of(host(h))).collect();
        let timed = [400, 700].map(|at| Listing {
            at,
            instances: &shown,
        });
        let before = commits(&store, Key::Volume(active));
        let newest = || {
            if let Some(slot) = &slot {
                let named = reconciler(&store).designate_over(gate, slot, active, None);
                assert_eq!(named.unwrap().value().standby, Some(taker), "{row}");
            }
            Ok(last)
        };
        let asking = shard_held(&store);
        let released = reconciler(&store).release_attach(
            gate,
            &asking,
            asking.standby,
            &lost,
            &witness,
            &timed,
            SETTLE,
            &[],
            &[],
            newest,
        );
        let wrote = commits(&store, Key::Volume(active)) - before;
        let complete = stored_volume(&store, active).fenced_beside(taker).is_ok();
        let standby = match (designates, names_fenced) {
            (true, _) => Some(taker),
            (false, true) => Some(beside),
            (false, false) => None,
        };
        let stored = stored_shard(&store, sid()).standby;
        assert_eq!(stored, standby, "{row}: the shard's standby");
        if (released, wrote, complete) != expected {
            wrong.push((row, released, wrote, complete));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A live entry that binds no instance has no row to wait for. `SPARE + 2` holds a live entry with its enrolled
/// pair, so a designation can name it, and the stored entry binds no instance. The gone mark of the last host
/// that the fence waits for is written under two clean listings and a last listing that are all empty, on a
/// volume whose record names the asking shard and on one whose record names another shard with a waiting
/// fence, and the fence then reads complete beside that host. A wait that refuses while such a host stands
/// holds the mark for a row that no listing can show.
#[test]
fn a_gone_write_waits_for_no_row_of_an_enrolled_host_whose_live_entry_binds_no_instance() {
    use crate::failover::sim::instance_of_host;
    let gate = &StandbyGate::qualified();
    let active = record().active;
    let (third, taker) = (host(SPARE), host(SPARE + 2));
    for named in [Some(sid()), another_shard()] {
        let store = exit_beside(gate, true, &[SPARE + 2], &[]);
        name_the_active_volume(&store, named);
        edit_volume(&store, active, |held| {
            let mut next = held.clone();
            let seq = next.live(taker).unwrap();
            let entry = next.events.iter_mut().find(|entry| entry.seq == seq);
            entry.unwrap().instance = None;
            next
        });
        let held = stored_volume(&store, active);
        let bound = held.live(taker).and_then(|seq| held.event(seq)?.instance);
        assert_eq!(bound, None, "{named:?}: the stored entry's instance");
        assert!(held.enrolled(taker).is_some(), "{named:?}: its pair");
        let (seq, instance) = (latest_seq(&store, SPARE), instance_of_host(third));
        let witness = Detachable::forged(ZONE, active, third, seq, instance);
        let timed = [400, 700].map(|at| Listing { at, instances: &[] });
        let before = commits(&store, Key::Volume(active));
        let asking = shard_held(&store);
        let released = reconciler(&store).release_attach(
            gate,
            &asking,
            asking.standby,
            &[],
            &witness,
            &timed,
            SETTLE,
            &[],
            &[],
            || Ok(Vec::new()),
        );
        let wrote = commits(&store, Key::Volume(active)) - before;
        let complete = stored_volume(&store, active).fenced_beside(taker).is_ok();
        assert_eq!((released, wrote, complete), (Ok(()), 1, true), "{named:?}");
    }
}

/// Each wait of a gone mark under another shard's waiting fence asks for its own host. Both owners stand
/// marked. In the first scene three hosts hold a live entry with its instance: the asking shard's standby and
/// the named shard's standby, neither with a pair, and one host with its enrolled pair that no record names.
/// So each of the three is awaited by one wait alone: the asking shard's own test, the named shard's standby,
/// and the hosts that a designation can name. In the second scene two hosts hold their enrolled pair and no
/// record names a standby. Under a last listing that shows every such host the mark is written, and under one
/// that omits any one of them the call refuses `Stale` with no write. A call that drops one of the three
/// waits writes in that wait's row, and one that asks the first enrolled host alone writes where the second
/// is omitted.
#[test]
fn a_gone_write_under_another_shard_s_waiting_fence_asks_each_of_its_waits_for_its_own_host() {
    use crate::failover::sim::instance_of_host;
    let gate = &StandbyGate::qualified();
    let active = record().active;
    let other = another_shard().unwrap();
    let third = host(SPARE);
    let (first, second) = (host(SPARE + 2), host(SPARE + 3));
    let planted = host(SPARE + 4);
    let row_of = |host: Host| instance_of_host(host).as_str().to_owned();
    type Scene<'a> = (bool, &'a [(&'a str, Host)]);
    let apart: Scene<'_> = (
        true,
        &[
            ("the host that a designation can name", first),
            ("the asking shard's standby", second),
            ("the named shard's standby", planted),
        ],
    );
    let paired: Scene<'_> = (
        false,
        &[
            ("the first host that a designation can name", first),
            ("the second host that a designation can name", second),
        ],
    );
    for (standbys, awaited) in [apart, paired] {
        let all: Vec<String> = awaited.iter().map(|&(_, host)| row_of(host)).collect();
        let omitted = awaited.iter().map(|&(what, host)| (what, Some(host)));
        for (what, omitted) in [("no host", None)].into_iter().chain(omitted) {
            let store = match standbys {
                true => exit_beside(gate, true, &[SPARE + 2], &[SPARE + 3]),
                false => exit_beside(gate, true, &[SPARE + 2, SPARE + 3], &[]),
            };
            if standbys {
                edit_volume(&store, active, |held| {
                    let mut next = held.clone();
                    next.push(EventKind::Attach, planted, ERA).unwrap();
                    next.events.last_mut().unwrap().instance = Some(instance_of_host(planted));
                    next
                });
                for (shard, standby) in [(sid(), second), (other, planted)] {
                    let read = client(&store)
                        .read::<ShardRecord>(Key::Shard(shard))
                        .unwrap();
                    let naming = ShardRecord {
                        standby: Some(standby),
                        ..*read.value()
                    };
                    crate::storage::store_tests::overwrite(&store, &read, &naming);
                }
            }
            let held = stored_volume(&store, active);
            for &(_, host) in awaited {
                let paired = !standbys || host == first;
                assert!(held.live(host).is_some(), "{what}: {host:?}");
                assert_eq!(held.enrolled(host).is_some(), paired, "{what}: {host:?}");
            }
            let (seq, instance) = (latest_seq(&store, SPARE), instance_of_host(third));
            let witness = Detachable::forged(ZONE, active, third, seq, instance);
            let timed = [400, 700].map(|at| Listing {
                at,
                instances: &all,
            });
            let shown = |id: &&String| omitted.is_none_or(|host| **id != row_of(host));
            let last: Vec<String> = all.iter().filter(shown).cloned().collect();
            let before = commits(&store, Key::Volume(active));
            let asking = shard_held(&store);
            let released = reconciler(&store).release_attach(
                gate,
                &asking,
                asking.standby,
                &[],
                &witness,
                &timed,
                SETTLE,
                &[],
                &[],
                || Ok(last),
            );
            let wrote = commits(&store, Key::Volume(active)) - before;
            let expected = match omitted {
                None => (Ok(()), 1),
                Some(_) => (Err(ReconcileError::Stale), 0),
            };
            assert_eq!((released, wrote), expected, "{what} omitted last");
        }
    }
}

/// Behind a gone mark that left a lost host out, no takeover by that host passes on a listing that omits it.
/// The scene is the third place of the end at a lost host: the volume's record names the shard after shard 7,
/// whose owner `SPARE + 1` keeps its live, enrolled attach, so shard 7's fence alone waits, and shard 7's
/// caller reads `SPARE + 2` lost. Shard 7's release writes its candidate's gone mark under a last listing that
/// omits that host's row. Then the named shard names the host its standby and its owner's entry ends, so that
/// shard's fence begins to wait, and its last write is the mark of its owner. `Reconciler::mark_deposed`
/// takes its own last listing and no reading of a lost host: under one that omits the standby's instance it
/// refuses `Stale` with no write and the fence does not read complete beside the standby, and under one that
/// shows the instance it writes the mark. A mark that a lost standby's missing row lets through completes
/// the fence of a standby that no listing showed.
#[test]
fn the_owner_s_mark_behind_a_gone_mark_that_left_a_lost_host_out_waits_for_that_host_s_row() {
    use crate::failover::sim::instance_of_host;
    let gate = &StandbyGate::qualified();
    let active = record().active;
    let other = another_shard().unwrap();
    let (third, owner, lost) = (host(SPARE), host(SPARE + 1), host(SPARE + 2));
    let row_of = |host: Host| instance_of_host(host).as_str().to_owned();
    for (row, last, expected) in [
        (
            "the owner's mark under a last listing that omits the standby",
            vec![],
            (Err(ReconcileError::Stale), 0, false),
        ),
        (
            "the owner's mark under a last listing that shows the standby",
            vec![row_of(lost)],
            (Ok(()), 1, true),
        ),
    ] {
        let store = exit_beside(gate, false, &[SPARE + 2], &[]);
        let (seq, instance) = (latest_seq(&store, SPARE), instance_of_host(third));
        let witness = Detachable::forged(ZONE, active, third, seq, instance);
        let both = vec![row_of(owner), row_of(lost)];
        let timed = [400, 700].map(|at| Listing {
            at,
            instances: &both,
        });
        let asking = shard_held(&store);
        let released = reconciler(&store).release_attach(
            gate,
            &asking,
            asking.standby,
            &[lost],
            &witness,
            &timed,
            SETTLE,
            &[],
            &[],
            || Ok(vec![row_of(owner)]),
        );
        assert_eq!(released, Ok(()), "{row}: the gone mark beside a lost host");
        assert!(stored_volume(&store, active).fenced(third), "{row}");
        let read = client(&store)
            .read::<ShardRecord>(Key::Shard(other))
            .unwrap();
        let naming = ShardRecord {
            standby: Some(lost),
            ..*read.value()
        };
        crate::storage::store_tests::overwrite(&store, &read, &naming);
        edit_volume(&store, active, |held| ended(held, SPARE + 1));
        let target = Target::of(&naming);
        let deposed = reconciler(&store).deposition(gate, other, target, lost, owner, &[], &[]);
        let deposed = deposed.unwrap();
        let shown = vec![row_of(lost)];
        let settled = [400, 700].map(|at| Listing {
            at,
            instances: &shown,
        });
        let before = commits(&store, Key::Volume(active));
        let marked =
            reconciler(&store)
                .mark_deposed(gate, &deposed, &[], &settled, &[], SETTLE, || Ok(last));
        let wrote = commits(&store, Key::Volume(active)) - before;
        let complete = stored_volume(&store, active).fenced_beside(lost).is_ok();
        assert_eq!((marked, wrote, complete), expected, "{row}");
    }
}

#[test]
fn a_release_keeps_the_slot_of_a_host_whose_exit_under_another_shard_s_name_has_not_reached_its_gone_mark()
 {
    use EventKind::{Attach, Ended, Gone};
    let gate = &StandbyGate::qualified();
    let active = record().active;
    let third = host(SPARE);
    let rows = [
        (another_shard(), Beside::Exit, Attach, true),
        (another_shard(), Beside::Exit, Ended, true),
        (another_shard(), Beside::OtherStandby, Ended, true),
        (another_shard(), Beside::OtherAbsent, Ended, true),
        (another_shard(), Beside::Exit, Gone, false),
        (another_shard(), Beside::Pinned, Attach, false),
        (another_shard(), Beside::Unbound, Ended, false),
        (Some(sid()), Beside::Exit, Attach, false),
        (None, Beside::Exit, Ended, false),
    ];
    for (named, row, state, kept) in rows {
        let enrolled: &[u64] = if row == Beside::Pinned { &[SPARE] } else { &[] };
        let store = standby_world(&[SPARE], enrolled);
        if state != Attach {
            let seq = latest_seq(&store, SPARE);
            (reconciler(&store).end_attach(gate, sid(), active, third, seq)).unwrap();
        }
        if state == Gone {
            detach_and_release(&store, SPARE);
        }
        stand_beside(&store, row);
        bump(&store);
        edit_volume(&store, active, |held| {
            let mut held = held.clone();
            held.shard = named;
            let latest = held.events.iter_mut().rfind(|event| event.host == third);
            let latest = latest.unwrap();
            assert_eq!(latest.kind, state);
            latest.instance = latest.instance.filter(|_| row != Beside::Unbound);
            held
        });
        let slot = slot_held(&store);
        assert_ne!(slot.target, Target::of(&shard_held(&store)));
        let released =
            reconciler(&store).release(gate, ZONE, sid(), slot, |_, _, _| true, |_, _, _| false);
        let left = census_held(&store).slot(sid());
        let expected = (Ok(kept), kept.then_some(slot));
        assert_eq!((released, left), expected, "{named:?} {row:?} {state:?}");
    }
}

/// The stated limit of the exit's reads: its census read and its read of the named shard's record stand on no
/// version, so a slot of the named shard that moves onto the host behind them meets the entry ended. The scene
/// is the row of the exit above, and the step's store writes the named shard's slot onto the candidate when the
/// step's census read returns. The end commits. The next step reads the census again: the witness of the
/// entry's detach is refused `ForeignVolume`, so the entry stays ended and its attachment stays.
#[test]
fn a_slot_of_the_named_shard_that_moves_onto_the_host_behind_the_exit_s_reads_meets_the_entry_ended()
 {
    use crate::failover::standbys::tests::joined;
    let gate = &StandbyGate::qualified();
    let active = record().active;
    let third = host(SPARE);
    let store = standby_world(&[SPARE], &[]);
    stand_beside(&store, Beside::Exit);
    name_the_active_volume(&store, another_shard());
    let seq = latest_seq(&store, SPARE);
    let inner = store.clone();
    let hook = hooked(&store, Key::Standbys(ZONE), Point::AfterRead, move || {
        let mut census = client(&inner);
        let read = census.read::<Census>(Key::Standbys(ZONE)).unwrap();
        let own = entry_of(&inner, SPARE).unwrap();
        let moved = joined(read.value(), another_shard().unwrap(), own).unwrap();
        census.replace(&read, moved).unwrap();
    });
    let mut racing = Reconciler::new(Client::open(AsReconciler(hook), MemLog::default()).unwrap());
    let judged = crate::failover::reconcile::Judged::Exempt;
    let ended =
        racing.end_attach_bound(gate, ZONE, sid(), active, third, seq, &[], &[], &[], judged);
    assert_eq!(ended.map(drop), Ok(()));
    let kind = (stored_volume(&store, active).latest(third)).map(|(_, event)| event.kind);
    assert_eq!(kind, Some(EventKind::Ended));
    let given = reconciler(&store).detachable(ZONE, &shard_held(&store), active, third, &[], &[]);
    assert_eq!(given, Err(ReconcileError::ForeignVolume));
}
