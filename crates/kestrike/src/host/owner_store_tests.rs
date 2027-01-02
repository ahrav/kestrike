//! The cases of the owner's store session, over the store's test double: the seed with the host's number, the
//! reopen over the log the first session wrote, the write at a stale version, the log's first record, which
//! the reset writes and no open, and what stands ahead of the log's first read and of the store's first
//! request.

use std::fs;

use super::{Seed, WATERMARK_NAME, first_log, log_entry, opened, paged, recorded_layout, seeded};
use crate::bind::mappings_tests::sample;
use crate::bind::record_step::{RecordStep, Scripted, scripted_run};
use crate::bind::{DeviceKind, NvmeBinding, OwnerLock};
use crate::failover::attachments::InstanceId;
use crate::failover::fresh::Refusals;
use crate::failover::fresh::tests::{Card, Log, fresh_of, own, plane_of, records};
use crate::failover::poll::Holder;
use crate::failover::records::{
    AttachmentEvent, EventKind, Host, Layout, NamedCheckpoint, Reach, Record, ShardRecord,
    VolumeId, VolumeRecord, VolumeState,
};
use crate::host::config::tests::Scratch;
use crate::host::recover::{Role, role};
use crate::net::ownership::Shard;
use crate::storage::gate_fixture::{bounds_of, limits};
use crate::storage::page_coverage::{ENTRY_LEN, page_len, page_of};
use crate::storage::seeded::SplitMix64;
use crate::storage::store::sim::{Arm, MemLog, Point, Shared, hooked};
use crate::storage::store::{
    Client, ITEM_LIMIT, Key, Outcome, Read, Refusal, Store, StoreError, Tracked, Version,
    WatermarkLog, Write,
};

/// The volume and the instance of the sample mappings.
const VOLUME: &str = "vol-0123456789abcdef0";
const INSTANCE: &str = "i-0123456789abcdef0";

/// A layout the volume's creation admits.
const LAYOUT: Layout = Layout {
    units: 64,
    slots: 3,
    slot_units: 3,
    entries: 64,
};

/// A state directory that holds the sample mappings, with their controller's binding.
fn host(prefix: &str) -> (Scratch, NvmeBinding) {
    let state = Scratch::new(prefix);
    let mappings = sample(None);
    mappings.write(&state.path("mappings")).unwrap();
    (state, mappings.nvme.expect("the sample's controller"))
}

fn lock(state: &Scratch) -> OwnerLock {
    OwnerLock::acquire(&state.path("")).expect("the state directory's lock")
}

/// The lock of `state` behind a reset's last act, the watermark log's first record.
fn reset(state: &Scratch) -> OwnerLock {
    let mut lock = lock(state);
    first_log(&mut lock).expect("the log's first record");
    lock
}

/// The seed of host `number`: the sample's instance, the cases' layout and 1,024 keys.
fn seed(number: u64) -> Seed {
    Seed {
        owner: (
            Host::new(number).unwrap(),
            InstanceId::new(INSTANCE).unwrap(),
        ),
        layout: LAYOUT,
        keys: 1024,
    }
}

fn shard() -> Shard {
    Shard::new(1).unwrap()
}

fn volume() -> VolumeId {
    VolumeId::new(VOLUME).unwrap()
}

/// The record the double holds under `key`, with its version.
fn held<R: Record>(store: &Shared, key: Key) -> (u64, R) {
    let sim = store.0.borrow();
    let item = sim.current(&key).expect("the record stands");
    (
        item.version.get(),
        R::decode(&item.value).expect("the record decodes"),
    )
}

/// A session of the owner under `lock` over `store`, with its read of the cell's one shard.
fn read_back<'l>(
    lock: &'l mut OwnerLock,
    nvme: &NvmeBinding,
    store: &Shared,
) -> (
    Client<Shared, impl WatermarkLog + use<'l>>,
    Result<Read<ShardRecord>, StoreError>,
) {
    let (_, mut client, (named, _)) = opened(lock, nvme, store.clone()).unwrap();
    assert_eq!(named, shard());
    let read = client.read::<ShardRecord>(Key::Shard(named));
    (client, read)
}

/// The reset at a cycle's start, under `lock`: the session's watermark log and the local records removed,
/// and the log's first record written, as the reset of one owner ends.
fn cycle_reset(lock: &mut OwnerLock) {
    crate::soak::store::emptied(lock, &[]).expect("the reset's removals");
    first_log(lock).expect("the log's first record");
}

/// A start of host 7, whole, over the session that `lock` holds behind a cycle's reset and seed: the role
/// its records give the host, which is the first one, and the first acquisition through the session's own
/// client (`Fresh::run`), over the device and the local record of that acquisition's own cases. It
/// enrolls the host in the volume's record and bumps the shard's record to `E = 1`; its confirm and its
/// close leave that record at version 4.
fn started(lock: &mut OwnerLock, nvme: &NvmeBinding, store: &Shared) {
    let holder = Holder {
        volume: volume(),
        host: Host::new(7).unwrap(),
        instance: InstanceId::new(INSTANCE).unwrap(),
    };
    let (_, mut client, (named, _)) = opened(lock, nvme, store.clone()).expect("the session");
    let first = role(&mut client, named, &holder);
    assert_eq!(first, Ok(Role::Fresh), "premise: a first start");
    let log = Log::default();
    let activated = fresh_of(named, holder).run(
        &mut client,
        &mut plane_of(&holder),
        &mut records(&log),
        &mut Card::new(&log),
        &mut Refusals::default(),
    );
    let activated = activated.expect("the first acquisition");
    assert_eq!(activated.session().epoch().get(), 2, "the session of E = 1");
}

/// The commits the double holds, summed over every key.
fn committed(store: &Shared) -> usize {
    let sim = store.0.borrow();
    sim.keys().map(|key| sim.commit_count(key)).sum()
}

/// The seed's refusal over a table that a cycle used: the shard's record it found at `version` with
/// `E = attempts`, and the writes the seed made.
fn used(version: u64, attempts: u32, wrote: &str) -> Result<String, String> {
    Err(format!(
        "owner store: the seed of shard 1 found the table's record of the shard at version {version}, \
         which reads E = {attempts}: a cycle used this table, and a new cycle takes a table that no \
         cycle used; {wrote}"
    ))
}

/// A table's name serves one lab cycle: a seed over a table that a cycle used ends with a no. The first
/// cycle runs whole over the double: its reset's log, its seed and one start, whose bump commits. The next
/// cycle's reset and its seed over the same table end with the seed's no, which names the version and the
/// `E` the seed read, and the double holds no commit more: a seed that returned its line over the record a
/// start bumped fails here, and behind it a write of the former cycle that is still out could commit on
/// records made anew. The twin: behind a further reset, the same seed over a second table of the double,
/// which no cycle used, returns its ordinary line. The no says which writes the seed made. Over the used
/// table its first read found the shard's record and it made none. Over a third table the seed's first
/// read finds no record of the shard, so it creates the volume's record and the page, and ahead of its
/// create of the shard's record another writer's record stands at version 2 with `E = 1`: its line names
/// those writes, where a seed that always said "no write" would state what it did not do.
#[test]
fn a_seed_over_a_table_that_a_cycle_used_ends_with_a_no_and_over_one_no_cycle_used_it_seeds() {
    let (state, nvme) = host("owner-store-used");
    let table = Shared::new();
    let mut lock = reset(&state);
    let line = seeded(&mut lock, &nvme, table.clone(), &seed(7)).expect("the cycle's seed");
    started(&mut lock, &nvme, &table);
    let (version, record) = held::<ShardRecord>(&table, Key::Shard(shard()));
    assert_eq!((version, record.attempts), (4, 1), "the start's bump");

    cycle_reset(&mut lock);
    let stood = committed(&table);
    assert_eq!(
        seeded(&mut lock, &nvme, table.clone(), &seed(7)),
        used(4, 1, "the seed made no write")
    );
    assert_eq!(committed(&table), stood, "the refused seed commits nothing");

    cycle_reset(&mut lock);
    let unused = Shared::new();
    assert_eq!(
        seeded(&mut lock, &nvme, unused.clone(), &seed(7)),
        Ok(line),
        "a table that no cycle used"
    );

    cycle_reset(&mut lock);
    let (raced, key) = (Shared::new(), Key::Shard(shard()));
    let first = unused.0.borrow().current(&key).unwrap().value.clone();
    let mut bumped = ShardRecord::decode(&first).expect("the seed's record");
    bumped.attempts = 1;
    let mut other = raced.clone();
    let another = move || {
        let created = other.write(&key, &Write::Create(first));
        assert_eq!(created, Outcome::Committed(Version::FIRST));
        let bump = Write::Exact {
            expect: Version::FIRST,
            value: bumped.encode(),
        };
        assert!(matches!(other.write(&key, &bump), Outcome::Committed(_)));
    };
    let racing = hooked(&raced, key, Point::BeforeWrite, another);
    let wrote = format!(
        "the seed created the table's record of volume {VOLUME} and each coverage page that did \
         not stand"
    );
    assert_eq!(
        seeded(&mut lock, &nvme, racing, &seed(7)),
        used(2, 1, &wrote)
    );
    let keys = [key, Key::Page(shard(), 0), Key::Volume(volume())];
    let commits = keys.map(|key| raced.0.borrow().commit_count(&key));
    assert_eq!(
        commits,
        [2, 1, 1],
        "the other writer's two and the seed's two"
    );
    // STORE-PACED: the seed's whole session runs over the store it is handed, so over a store with a pace
    // the seed of a table that no cycle used takes that pace for each of its seven requests or longer: the
    // two reads of the shard's record ahead of its create, the creates of the volume's record, of the page
    // and of the shard's record, the read of the volume's record and the grouped read of the declared
    // page. A door that handed the seed its store without the pace ends sooner.
    cycle_reset(&mut lock);
    let least = std::time::Duration::from_millis(20);
    let paced = crate::soak::store::Paced::over(Shared::new(), 20_000);
    let began = std::time::Instant::now();
    let seeded = seeded(&mut lock, &nvme, paced, &seed(7));
    let took = began.elapsed();
    assert!(seeded.is_ok(), "{seeded:?}");
    assert!(took >= 7 * least, "seven requests of 20 ms each: {took:?}");
}

/// The premise of the cycle's words, held by a case: over records that are made anew in a table that a
/// cycle used, a write of that cycle commits. This row is no red leg. It reads the same ahead of the seed's
/// no and behind it, since it states what the store does and nothing of the seed: an exact-version write
/// is held to the version alone, and no record names its cycle. It turns the day a condition learns of a
/// cycle.
///
/// The former cycle runs whole: its reset's log, its seed and its start, which leaves the shard's record
/// at version 4 with `E = 1`. One later write of it, a session's bump on version 4, is held by the double
/// with no answer, as a request that is still out. The table's records of the volume are then removed
/// from the double and the new cycle runs whole over that table: its reset's log, its seed, which creates
/// the three records at their first versions and returns its ordinary line, and its start, which brings
/// the shard's record to version 4 again. The held write is let go, and it commits version 5 on the new
/// cycle's record, which then reads `E = 2` under no session of the new cycle.
///
/// The removal is the double's own hand (`SimStore::remove`): the store's contract holds no removal of an
/// item, and no program of the tree has such an act. A table emptied so reads to a seed as one that no
/// cycle used, which is why a new cycle takes a table's name that no cycle used and no text prescribes the
/// emptying.
#[test]
fn a_write_of_a_former_cycle_commits_on_records_made_anew_at_the_version_it_expects() {
    let (state, nvme) = host("owner-store-late");
    let table = Shared::new();
    let mut lock = reset(&state);
    let line = seeded(&mut lock, &nvme, table.clone(), &seed(7)).expect("the former cycle's seed");
    started(&mut lock, &nvme, &table);
    let key = Key::Shard(shard());
    let (mut client, read) = read_back(&mut lock, &nvme, &table);
    let read = read.expect("the record the start left");
    assert_eq!((read.version().get(), read.value().attempts), (4, 1));
    table.schedule(Arm::Hold);
    assert_eq!(client.bump(&read).err(), Some(StoreError::Unknown));
    drop(client);
    let waiting = |table: &Shared| table.0.borrow().deferred(&key).count();
    assert_eq!(waiting(&table), 1, "the former cycle's write is still out");

    let keys = [key, Key::Page(shard(), 0), Key::Volume(volume())];
    let removed = keys.map(|key| table.0.borrow_mut().remove(&key));
    assert_eq!(removed, [4, 2, 2], "the former cycle's versions");
    cycle_reset(&mut lock);
    assert_eq!(
        seeded(&mut lock, &nvme, table.clone(), &seed(7)),
        Ok(line),
        "the emptied table reads as one that no cycle used"
    );
    started(&mut lock, &nvme, &table);
    let (version, record) = held::<ShardRecord>(&table, key);
    assert_eq!((version, record.attempts), (4, 1), "the new cycle's start");
    assert_eq!(waiting(&table), 1, "the held write outlasts the removal");

    let fifth = Version::new(5).expect("a version");
    assert_eq!(table.release(), [Outcome::Committed(fifth)]);
    let (version, record) = held::<ShardRecord>(&table, key);
    assert_eq!(
        (version, record.attempts),
        (5, 2),
        "the former cycle's write stands on the new cycle's record"
    );
}

/// The seed returns its line only over a seed's own first state: under a shard's record at its first
/// version and `E = 0`, the volume's record holds no enrollment and every coverage page that the shard's
/// record declares stands. The seed here is of 2,048 keys, whose 8,192 entries take two pages. Its twin is
/// the repeat over that untouched first state, which returns the first seed's line.
///
/// Each leg builds its state by two hands alone and runs no start. In the first, an enrollment of the
/// seed's host is written into the volume's record, by the record's own act (`VolumeRecord::enroll`) and
/// one exact-version write of the double, as a first acquisition leaves it ahead of the shard's first
/// bump. The seed then ends with its no, where a seed that read no enrollment returns its line over the
/// mark of a start. In the second, over a second table, the double's own hand removes page 1
/// (`SimStore::remove`; no program has such an act), and behind the next cycle's reset, whose log holds no
/// mark of the page, the seed ends with a no that names page 1 of the 2: a seed that read no page, or
/// page 0 alone, returns its line there. Behind each no the double holds no commit more, so the seed made
/// no page in the absent one's place. A declared page whose read fails otherwise, here page 1 with the
/// store away at the seed's fourth request, ends the seed with that error and not as an absent page: a
/// seed that took every failed read for absence would send its operator to a new table over a store that
/// only did not answer.
///
/// A shard's record at its first version and `E = 0` that holds more than a create writes ends the seed
/// with a no as well. Each row is a table whose volume record and two pages are a seed's own, with a
/// shard record that differs from the seed's in the fields the row names: a spare, a checkpoint, a
/// checkpoint with a cut, a standby. The seed names those fields and commits nothing, and over the seed's
/// own record in the same table it returns its line. A seed that compares the fields of a create alone
/// returns its line in every row. No row holds a cut with no checkpoint, which the record's decoder
/// refuses, an ancestry or a label, which it refuses at `E = 0`, or a binding, which the encoding of this
/// reach leaves out.
#[test]
fn a_seed_ends_with_a_no_over_an_enrollment_or_an_absent_page_beside_a_first_shard_record() {
    let (state, nvme) = host("owner-store-first-state");
    let wide = Seed {
        keys: 2048,
        ..seed(7)
    };
    let table = Shared::new();
    let mut lock = reset(&state);
    let line = format!(
        "shard 1 at version 1 names host 7 owner of volume {VOLUME}; coverage pages: 2 of 262195 bytes"
    );
    let seeds = |lock: &mut OwnerLock, table: &Shared| seeded(lock, &nvme, table.clone(), &wide);
    assert_eq!(seeds(&mut lock, &table), Ok(line.clone()));
    assert_eq!(seeds(&mut lock, &table), Ok(line.clone()), "the twin");
    for arm in [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Unavailable] {
        table.schedule(arm);
    }
    let unread = "owner store: behind the seed of shard 1 the table's coverage page 1, of the 2 that \
                  the shard's record declares, does not read: Unavailable; the seed made no further \
                  write";
    assert_eq!(seeds(&mut lock, &table), Err(unread.to_owned()));

    let key = Key::Volume(volume());
    let (version, record) = held::<VolumeRecord>(&table, key);
    let enrolled = record.enroll(Host::new(7).unwrap(), own(), &bounds_of(limits()));
    let enrolled = enrolled.expect("the record admits the pair");
    let write = Write::Exact {
        expect: Version::new(version).unwrap(),
        value: enrolled.expect("a pair not yet recorded").encode(),
    };
    let written = table.clone().write(&key, &write);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    let stood = committed(&table);
    let mark = format!(
        "owner store: behind the seed of shard 1 the table's record of volume {VOLUME} holds an \
         enrollment of the seed's host under a shard record at E = 0: a cycle used this table, and a \
         new cycle takes a table that no cycle used; the seed made no further write"
    );
    assert_eq!(seeds(&mut lock, &table), Err(mark));
    assert_eq!(committed(&table), stood, "the seed commits nothing");

    let second = Shared::new();
    cycle_reset(&mut lock);
    assert_eq!(
        seeds(&mut lock, &second),
        Ok(line.clone()),
        "a second table"
    );
    let removed = second.0.borrow_mut().remove(&Key::Page(shard(), 1));
    assert_eq!(removed, 1, "page 1 at its first version");
    cycle_reset(&mut lock);
    let stood = committed(&second);
    let absent = "owner store: behind the seed of shard 1 the table's coverage page 1, of the 2 that \
                  the shard's record declares, is absent: a new cycle takes a table that no cycle used; \
                  the seed made no page in its place and no further write";
    assert_eq!(seeds(&mut lock, &second), Err(absent.to_owned()));
    assert_eq!(committed(&second), stood, "the seed makes no page");

    let third = Shared::new();
    cycle_reset(&mut lock);
    assert_eq!(seeds(&mut lock, &third), Ok(line.clone()), "a third table");
    let key = Key::Shard(shard());
    let first = held::<ShardRecord>(&third, key).1;
    let spare = VolumeId::new("vol-0fedcba9876543210").unwrap();
    let named = NamedCheckpoint {
        slot: 0,
        session: (1 << 32) | 2,
        capture: 1,
        units: 1,
    };
    let (spare, checkpoint) = (Some((spare, Host::new(8).unwrap())), Some(named));
    let (cut, standby) = (1, Host::new(8));
    let rows = [
        (ShardRecord { spare, ..first }, Some("a spare")),
        (
            ShardRecord {
                checkpoint,
                ..first
            },
            Some("a checkpoint"),
        ),
        (
            ShardRecord {
                checkpoint,
                cut,
                ..first
            },
            Some("a checkpoint and a cut"),
        ),
        (ShardRecord { standby, ..first }, Some("a standby")),
        (first, None),
    ];
    let beside = [
        Key::Volume(volume()),
        Key::Page(shard(), 0),
        Key::Page(shard(), 1),
    ];
    let (ends, expected): (Vec<_>, Vec<_>) = (rows.into_iter())
        .map(|(record, more)| {
            let mut made = Shared::new();
            let values = beside.map(|key| third.0.borrow().current(&key).unwrap().value.clone());
            let creates = values.into_iter().chain([record.encode()]);
            for (key, value) in beside.into_iter().chain([key]).zip(creates) {
                let created = made.write(&key, &Write::Create(value));
                assert_eq!(created, Outcome::Committed(Version::FIRST));
            }
            assert_eq!(held::<ShardRecord>(&made, key), (1, record), "{more:?}");
            cycle_reset(&mut lock);
            let end = seeds(&mut lock, &made);
            assert_eq!(committed(&made), 4, "the seed commits nothing: {more:?}");
            let expected = more.map(|more| {
                format!(
                    "owner store: behind the seed of shard 1 the table's record of the shard, at its \
                     first version and E = 0, holds {more}, where a create writes none: a cycle used \
                     this table, and a new cycle takes a table that no cycle used; the seed made no \
                     further write"
                )
            });
            (end, expected.map_or(Ok(line.clone()), Err))
        })
        .unzip();
    assert_eq!(ends, expected);
}

/// A session seeds the shard's record with the host number it is given and the volume's record with that
/// host's first attach, bound to its instance: host 7 here, so a seed that named every owner host 1
/// fails. The coverage is one page for 4 intervals of each of 1,024 keys:
/// their 4,096 entries are three quarters of 5,462, rounded up. A reopen reads the record back at its version, and it reads it under the log the first
/// session wrote: behind a bump to version 2, a store that answers the reopened session's read with version
/// 1 again is refused as a regression, which an open that recorded a new watermark would take as current. A
/// write at a stale version is refused: with the session's read at version 2, a second client over the same
/// store, as a second host's is, bumps the record to version 3, and the session's own bump from version 2
/// ends on the condition with the record as the second client left it.
#[test]
fn a_session_seeds_with_its_host_number_reads_back_across_a_reopen_and_refuses_a_stale_write() {
    let (state, nvme) = host("owner-store-seed");
    let store = Shared::new();
    let mut lock = reset(&state);
    let cap = page_len(5462);
    let line = format!(
        "shard 1 at version 1 names host 7 owner of volume {VOLUME}; coverage pages: 1 of {cap} bytes"
    );
    assert_eq!(seeded(&mut lock, &nvme, store.clone(), &seed(7)), Ok(line));
    let (version, record) = held::<ShardRecord>(&store, Key::Shard(shard()));
    assert_eq!(
        (version, record.owner.get(), record.active, record.attempts),
        (1, 7, volume(), 0)
    );
    assert_eq!(
        (record.generation.get(), record.pages.get(), record.reach),
        (1, 1, Reach::Shared)
    );
    assert_eq!(record.page_cap.get() as usize, cap);
    assert_eq!((record.standby, record.spare), (None, None));
    let (version, recorded) = held::<VolumeRecord>(&store, Key::Volume(volume()));
    let attach = AttachmentEvent {
        seq: 0,
        kind: EventKind::Attach,
        host: Host::new(7).unwrap(),
        era: 2,
        instance: Some(InstanceId::new(INSTANCE).unwrap()),
    };
    assert_eq!((version, recorded.state), (1, VolumeState::Fresh));
    assert_eq!(
        (recorded.layout, recorded.shard, recorded.events),
        (LAYOUT, Some(shard()), vec![attach])
    );
    // The attach a creating seed records binds the seed's instance and not the mappings': over a new store,
    // a seed that names another instance than the sample mappings' records that one.
    let (apart, mapped) = host("owner-store-seed-instance");
    let (created, named) = (
        Shared::new(),
        InstanceId::new("i-0fedcba9876543210").unwrap(),
    );
    let another = Seed {
        owner: (Host::new(7).unwrap(), named),
        ..seed(7)
    };
    seeded(&mut reset(&apart), &mapped, created.clone(), &another).expect("the seed");
    let (_, bound) = held::<VolumeRecord>(&created, Key::Volume(volume()));
    assert_eq!(bound.events[0].instance, Some(named));
    assert_eq!(
        store.0.borrow().commit_count(&Key::Page(shard(), 0)),
        1,
        "the shard's one coverage page"
    );

    let (mut client, read) = read_back(&mut lock, &nvme, &store);
    let read = read.expect("the reopened session reads the seed");
    assert_eq!(
        (read.version(), read.value().owner.get()),
        (Version::FIRST, 7)
    );
    client.bump(&read).expect("the session's bump");
    drop(client);
    store.schedule(Arm::StaleCurrentRead);
    let (client, rolled_back) = read_back(&mut lock, &nvme, &store);
    assert!(
        matches!(rolled_back, Err(StoreError::Regression(_))),
        "{:?}",
        rolled_back.map(|read| read.version())
    );
    drop(client);

    let (mut client, read) = read_back(&mut lock, &nvme, &store);
    let read = read.expect("the record at its current version");
    assert_eq!((read.version().get(), read.value().attempts), (2, 1));
    let mut second = Client::open(store.clone(), MemLog::default()).unwrap();
    let theirs = second.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    second.bump(&theirs).expect("the second host's bump");
    assert_eq!(
        client.bump(&read).err(),
        Some(StoreError::Refused(Refusal::Condition))
    );
    let (version, record) = held::<ShardRecord>(&store, Key::Shard(shard()));
    assert_eq!((version, record.attempts), (3, 2));
}

/// No open records a watermark: over a state directory with no log an open and a seed are each refused with
/// the word that resets, leave no entry under the log's name and send the store no request, where an open
/// that recorded the empty watermark would take a lost log for a first start. The reset's last act writes
/// the log's first record, and behind it a host that seeds nothing opens its session, with the store sent
/// no request, as a standby's host does behind its reset: the count is of every request the store took, so
/// an open that read the shard's record and dropped it fails the case. A second first record over the log
/// that stands is refused and leaves the log's bytes.
#[test]
fn no_open_records_a_watermark_log_and_behind_a_reset_s_record_a_host_that_seeds_nothing_opens() {
    let (state, nvme) = host("owner-store-unseeded");
    let store = Shared::new();
    let mut lock = lock(&state);
    let absent = "owner store: the state directory holds no watermark log, and an open records none: a \
                  reset records it (`reset --config FILE`), and a log that stood and is gone is a lost \
                  log, behind which the cycle starts again at a reset";
    let refused = opened(&mut lock, &nvme, store.clone()).map(drop);
    assert_eq!(refused, Err(absent.to_owned()));
    let refused = seeded(&mut lock, &nvme, store.clone(), &seed(7));
    assert_eq!(refused, Err(absent.to_owned()));
    assert!(!fs::exists(state.path(WATERMARK_NAME)).unwrap());
    assert_eq!(store.0.borrow().asked(), 0);

    assert_eq!(first_log(&mut lock), Ok(()));
    let named = opened(&mut lock, &nvme, store.clone()).map(|(_, _, (named, _))| named);
    assert_eq!(named, Ok(shard()));
    assert_eq!(
        store.0.borrow().asked(),
        0,
        "an open sends no read and no write"
    );
    let recorded = fs::read(state.path(WATERMARK_NAME)).unwrap();
    let again = first_log(&mut lock);
    assert!(
        again.as_ref().is_err_and(|text| {
            text.starts_with("owner store: the watermark log's first record: ")
        }),
        "{again:?}"
    );
    assert_eq!(fs::read(state.path(WATERMARK_NAME)).unwrap(), recorded);
}

/// The session asks the state directory's rule ahead of its log, the check the soak store's client asks
/// ahead of its own (`OwnerLock::check_authority_directory`): a log that a session works under is a
/// durable record, and the rule is what holds its directory to a private one on a file system that keeps
/// it. Over a locked state directory whose mode admits its group, the reset's first record, the open and
/// the seed each end with the rule's line: no log is recorded where none stood, a log that stands keeps
/// its bytes, a staging entry of the log stands unswept, and the store takes no request. A session that
/// went to its log with no check records the first log here and opens over it. With the directory back
/// under its rule the same open sweeps the staging entry and opens.
#[test]
fn a_state_directory_outside_its_rule_refuses_the_first_record_the_open_and_the_seed_ahead_of_the_log()
 {
    use std::os::unix::fs::PermissionsExt;
    let (state, nvme) = host("owner-store-rule");
    let store = Shared::new();
    let mut lock = lock(&state);
    let mode = |mode: u32| {
        fs::set_permissions(state.path(""), fs::Permissions::from_mode(mode)).unwrap();
    };
    let rule = format!(
        "owner store: the state directory must be {}: StateDirectory",
        crate::bind::STATE_DIRECTORY_RULE
    );
    mode(0o750);
    assert_eq!(first_log(&mut lock), Err(rule.clone()));
    assert!(!fs::exists(state.path(WATERMARK_NAME)).unwrap());
    mode(0o700);
    assert_eq!(first_log(&mut lock), Ok(()));
    let recorded = fs::read(state.path(WATERMARK_NAME)).unwrap();
    let staged = state.path("owner-watermark.tmp");
    fs::write(&staged, b"").unwrap();

    mode(0o750);
    let refused = opened(&mut lock, &nvme, store.clone()).map(drop);
    assert_eq!(refused, Err(rule.clone()));
    let refused = seeded(&mut lock, &nvme, store.clone(), &seed(7));
    assert_eq!(refused, Err(rule));
    assert!(fs::exists(&staged).unwrap(), "no sweep ahead of the rule");
    assert_eq!(fs::read(state.path(WATERMARK_NAME)).unwrap(), recorded);
    assert_eq!(store.0.borrow().asked(), 0);

    mode(0o700);
    let named = opened(&mut lock, &nvme, store.clone()).map(|(_, _, (named, _))| named);
    assert_eq!(named, Ok(shard()));
    assert!(!fs::exists(&staged).unwrap(), "the open's sweep");
}

/// Two hosts read one store: behind host 7's seed, a second host's seed over the same store, under its own
/// state directory, finds the shard's record with another owner and is refused, and its session then opens
/// and reads the record that names host 7.
#[test]
fn a_second_host_s_seed_is_refused_over_the_first_s_record_and_its_session_reads_that_record() {
    let (first, nvme) = host("owner-store-first");
    let (second, _) = host("owner-store-second");
    let store = Shared::new();
    seeded(&mut reset(&first), &nvme, store.clone(), &seed(7)).expect("the first host's seed");
    let mut theirs = reset(&second);
    let keys = [
        Key::Shard(shard()),
        Key::Page(shard(), 0),
        Key::Volume(volume()),
    ];
    let commits = |store: &Shared| keys.map(|key| store.0.borrow().commit_count(&key));
    let stood = commits(&store);
    let conflict = format!(
        "owner store: the seed of shard 1 and of volume {VOLUME}: Conflict; a record of the volume may \
         stand in the table"
    );
    assert_eq!(
        seeded(&mut theirs, &nvme, store.clone(), &seed(8)),
        Err(conflict)
    );
    assert_eq!(commits(&store), stood, "the refused seed writes nothing");
    let (_, mut client, _) = opened(&mut theirs, &nvme, store.clone()).unwrap();
    let read = client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    assert_eq!(
        (read.version(), read.value().owner.get()),
        (Version::FIRST, 7)
    );
}

/// A seed over a standing shard record is held to the volume's record, which the create does not read
/// there. The control is the matching repeat: the second seed of host 7 over its own records returns the
/// first one's line. Behind a session's bump of the shard's record the table is one that a cycle used: a
/// third seed ends with that no, which states version 2 and `E = 1` and writes nothing, where a seed that
/// printed a constant version would state version 1. A seed of
/// host 7 under another instance, and one with another layout, are each refused over those records by the
/// volume's record, ahead of that no, and a
/// seed over a store that holds the shard's record and its page and no volume record, as a table that
/// holds no record of the volume beside them does, is refused as well. A seed that read no volume record behind its create
/// would end with the used table's no in the first two and return its line in the third. The seed's host is held to its live attach alone: over a record
/// that keeps an attach of host 7 under an earlier instance, the detach behind it and a live attach under
/// the seed's, the seed passes the volume's record and ends with the used table's no, where a seed that held every retained attach would refuse it by its instance,
/// and a seed under the earlier instance is refused. No refusal commits a write. Those rows stand behind
/// the session's bump, at `E = 1`. At `E = 0` the seed asks the first acquisition's rule of the volume's
/// record, the host's one attach as its whole history: a seed that held the live attach alone there
/// would return its line over a record with no attach of its host, and over the replaced instance's
/// history, and a start behind it would refuse both. Bytes under the volume's key that are no volume
/// record end the seed with "does not read".
#[test]
fn a_seed_over_a_standing_shard_record_is_held_to_the_volume_s_record() {
    let (state, nvme) = host("owner-store-fit");
    let store = Shared::new();
    let mut lock = reset(&state);
    let line = seeded(&mut lock, &nvme, store.clone(), &seed(7)).expect("the first seed");
    assert_eq!(seeded(&mut lock, &nvme, store.clone(), &seed(7)), Ok(line));
    let (mut client, read) = read_back(&mut lock, &nvme, &store);
    let read = read.expect("the seed's record");
    client.bump(&read).expect("the session's bump");
    drop(client);
    let bumped = used(2, 1, "the seed made no write");
    assert_eq!(
        seeded(&mut lock, &nvme, store.clone(), &seed(7)),
        bumped.clone()
    );
    let keys = [
        Key::Shard(shard()),
        Key::Page(shard(), 0),
        Key::Volume(volume()),
    ];
    let commits = |store: &Shared| keys.map(|key| store.0.borrow().commit_count(&key));
    let unfit = |what: &str| {
        Err(format!(
            "owner store: behind the seed of shard 1 the table's record of volume {VOLUME} {what}; the \
             seed made no further write"
        ))
    };
    let other = Seed {
        owner: (
            Host::new(7).unwrap(),
            InstanceId::new("i-0fedcba9876543210").unwrap(),
        ),
        ..seed(7)
    };
    assert_eq!(
        seeded(&mut lock, &nvme, store.clone(), &other),
        unfit("binds the host's attach to another instance than the seed's")
    );
    let wider = Seed {
        layout: Layout {
            units: 128,
            ..LAYOUT
        },
        ..seed(7)
    };
    assert_eq!(
        seeded(&mut lock, &nvme, store.clone(), &wider),
        unfit("names another shard or layout than the seed's")
    );
    assert_eq!(
        commits(&store),
        [2, 1, 1],
        "no seed behind the bump commits a write"
    );
    // The host's instance was replaced: the record keeps its attach under the earlier instance, the detach
    // behind it and a live attach under the seed's instance.
    let key = Key::Volume(volume());
    let (expect, value) = {
        let sim = store.0.borrow();
        let standing = sim.current(&key).expect("the volume's record");
        (standing.version, standing.value.clone())
    };
    let mut replaced = VolumeRecord::decode(&value).expect("the record decodes");
    let attach = replaced.events[0];
    replaced.events = vec![
        AttachmentEvent {
            instance: other.owner.1.into(),
            ..attach
        },
        AttachmentEvent {
            seq: 1,
            kind: EventKind::Detach,
            instance: None,
            ..attach
        },
        AttachmentEvent { seq: 2, ..attach },
    ];
    replaced.next = 3;
    let exact = Write::Exact {
        expect,
        value: replaced.encode(),
    };
    assert!(matches!(
        store.clone().write(&key, &exact),
        Outcome::Committed(_)
    ));
    assert_eq!(
        seeded(&mut lock, &nvme, store.clone(), &seed(7)),
        bumped,
        "a live attach under the seed's instance behind an ended one under another"
    );
    assert_eq!(
        seeded(&mut lock, &nvme, store.clone(), &other),
        unfit("binds the host's attach to another instance than the seed's"),
        "the live attach is the seed's host's latest"
    );
    assert_eq!(commits(&store), [2, 1, 2], "neither seed commits a write");

    let (bare, nvme) = host("owner-store-fit-bare");
    let mut emptied = Shared::new();
    for key in &keys[..2] {
        let value = store.0.borrow().current(key).unwrap().value.clone();
        let created = emptied.write(key, &Write::Create(value));
        assert_eq!(created, Outcome::Committed(Version::FIRST));
    }
    assert_eq!(
        seeded(&mut reset(&bare), &nvme, emptied.clone(), &seed(7)),
        unfit("is absent")
    );
    assert_eq!(commits(&emptied), [1, 1, 0], "no refusal commits a write");

    // At `E = 0`, as a seed leaves the shard's record, the volume's record is held to the rule of the
    // first acquisition, the host's one attach as its whole history: an attach of another host alone, and
    // the history of a replaced instance, are each refused there. The one attach that binds no instance
    // passes that rule and is refused by the instance, and a record that names another shard by its name.
    let (fresh, nvme) = host("owner-store-fit-first");
    let (first, mut lock) = (Shared::new(), reset(&fresh));
    seeded(&mut lock, &nvme, first.clone(), &seed(7)).expect("the seed");
    let attach = held::<VolumeRecord>(&first, key).1.events[0];
    let event = |seq, kind, host, instance| AttachmentEvent {
        seq,
        kind,
        host,
        instance,
        ..attach
    };
    let (own, other, bound) = (attach.host, Host::new(8).unwrap(), attach.instance);
    let (attached, ended) = (EventKind::Attach, EventKind::Detach);
    let once = "does not hold the one attach of the seed's host alone";
    let unbound = "binds the host's attach to no instance";
    let replaced = vec![
        attach,
        event(1, ended, own, None),
        event(2, attached, own, bound),
    ];
    let rows = [
        (vec![event(0, attached, other, bound)], 1, once),
        (replaced, 1, once),
        (vec![event(0, attached, own, None)], 1, unbound),
        (
            vec![attach],
            2,
            "names another shard or layout than the seed's",
        ),
    ];
    let (ends, expected): (Vec<_>, Vec<_>) = (rows.into_iter())
        .map(|(events, named, what)| {
            let (version, mut record) = held::<VolumeRecord>(&first, key);
            record.next = u32::try_from(events.len()).unwrap();
            (record.events, record.shard) = (events, Shard::new(named));
            let (expect, value) = (Version::new(version).unwrap(), record.encode());
            let written = first.clone().write(&key, &Write::Exact { expect, value });
            assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
            let end = seeded(&mut lock, &nvme, first.clone(), &seed(7));
            (end, unfit(what))
        })
        .unzip();
    assert_eq!(ends, expected);
    assert_eq!(commits(&first), [1, 1, 5], "no refusal commits a write");

    // Bytes under the volume's key that decode as no volume record, behind the standing shard record: the
    // seed says that the record does not read. A seed that took them for an absent record would say so.
    let version = Version::new(held::<VolumeRecord>(&first, key).0).unwrap();
    let junk = Write::Exact {
        expect: version,
        value: b"no volume record".to_vec(),
    };
    let written = first.clone().write(&key, &junk);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    let unread = seeded(&mut lock, &nvme, first.clone(), &seed(7)).expect_err("no volume record");
    let opening = format!(
        "owner store: behind the seed of shard 1 the table's record of volume {VOLUME} does not read: "
    );
    assert!(
        unread.starts_with(&opening) && unread.ends_with("; the seed made no further write"),
        "{unread}"
    );
    assert_eq!(commits(&first), [1, 1, 6], "the seed commits no write");
}

/// A seed that ended behind the volume's record and ahead of the shard's leaves a table that every later
/// seed refuses. The first seed here is cut at its fourth request, the create of the shard's coverage page,
/// which the store answers as unavailable: the volume's record stands at its first version and neither the
/// page nor the shard's record does. A second seed is refused `VolumeRecorded`, and the three keys stand as
/// the first seed left them; no later seed completes such a table, and the cycle takes a table's name that
/// no cycle used. A seed that adopted the standing volume record would go on to the page and the shard's
/// record over a volume record it did not write.
#[test]
fn a_seed_cut_behind_the_volume_s_record_leaves_a_table_that_a_later_seed_refuses() {
    let (state, nvme) = host("owner-store-cut");
    let store = Shared::new();
    let mut lock = reset(&state);
    let keys = [
        Key::Shard(shard()),
        Key::Page(shard(), 0),
        Key::Volume(volume()),
    ];
    let commits = |store: &Shared| keys.map(|key| store.0.borrow().commit_count(&key));
    for arm in [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Unavailable] {
        store.schedule(arm);
    }
    let cut = seeded(&mut lock, &nvme, store.clone(), &seed(7));
    assert!(cut.is_err(), "{cut:?}");
    assert_eq!(commits(&store), [0, 0, 1], "the volume's record alone");
    let refused = seeded(&mut lock, &nvme, store.clone(), &seed(7));
    let recorded =
        format!("owner store: the seed of shard 1 and of volume {VOLUME}: VolumeRecorded(");
    assert!(
        refused
            .as_ref()
            .is_err_and(|text| text.starts_with(&recorded)
                && text.ends_with("; a record of the volume may stand in the table")),
        "{refused:?}"
    );
    assert_eq!(
        commits(&store),
        [0, 0, 1],
        "the refused seed writes nothing"
    );
}

/// A session opens over no mapping of a single reach, and a seed writes over none, whatever this build's
/// device acceptance serves: with no kind selected, with the other kind selected and with the mapping's own
/// kind selected, the open and the seed are each refused in the session's own words, and the store took no
/// request. A session that asked the acceptance would open, and its seed would create a shard's record of
/// a single reach, on the thread that selected the mapping's kind.
#[test]
fn a_session_turns_away_a_single_reach_mapping_whatever_the_acceptance_serves() {
    use crate::storage::device::assume_supplies;
    let serial = crate::bind::serial_of("vol-0a").unwrap();
    let rows = [
        (
            DeviceKind::Nvme,
            0xcd01,
            Reach::Instance,
            "AWS1F2E3D4C5B6A7980",
        ),
        (DeviceKind::Hdd, 0x8061, Reach::Attached, serial.as_str()),
    ];
    for (kind, device, reach, serial) in rows {
        let other = match kind {
            DeviceKind::Nvme => DeviceKind::Hdd,
            _ => DeviceKind::Nvme,
        };
        let state = Scratch::new(&format!("owner-store-single-{kind}"));
        let nvme = NvmeBinding {
            volume: "vol-0a".into(),
            kind,
            serial: serial.into(),
            pci: (0x1d0f, device),
            ..sample(None).nvme.expect("the sample's controller")
        };
        let mappings = crate::bind::Mappings {
            nvme: Some(nvme.clone()),
            ..sample(None)
        };
        mappings.write(&state.path("mappings")).unwrap();
        let store = Shared::new();
        let mut lock = reset(&state);
        let refused = Err(format!(
            "the mappings record kind {kind} on reach {reach:?}, and the owner's store session takes the reach Shared alone, since an owner over the table fences by reservations"
        ));
        let open = |lock: &mut OwnerLock| opened(lock, &nvme, store.clone()).map(drop);
        let sown = |lock: &mut OwnerLock| seeded(lock, &nvme, store.clone(), &seed(7)).map(drop);
        assert_eq!(open(&mut lock), refused, "{kind}");
        assert_eq!(sown(&mut lock), refused, "{kind}: a seed");
        assert_eq!(
            store.0.borrow().asked(),
            0,
            "{kind}: no request ahead of a selection"
        );
        for selected in [other, kind] {
            let _assumed = assume_supplies(selected);
            assert_eq!(open(&mut lock), refused, "{kind} beside {selected}");
            assert_eq!(sown(&mut lock), refused, "{kind}: a seed beside {selected}");
        }
        assert_eq!(store.0.borrow().asked(), 0, "{kind}: no request");
    }
}

/// A mapping the locked directory does not record, and one of a single reach, are refused ahead of the log
/// and of the store: no entry stands under the log's name, the store took no request, and an empty staging
/// entry of the log stands behind each refused open and seed, which an open or a seed that swept the log
/// ahead of its mapping check would remove. The recorded mapping's open then sweeps that entry, ahead of
/// its refusal over a directory with no log.
#[test]
fn a_mapping_of_another_binding_or_of_a_single_reach_is_refused_ahead_of_the_log_and_the_store() {
    let (state, nvme) = host("owner-store-mapping");
    let store = Shared::new();
    let mut lock = lock(&state);
    let (recorded, staged) = (nvme.clone(), state.path("owner-watermark.tmp"));
    fs::write(&staged, b"").unwrap();
    let moved = NvmeBinding {
        bdf: "0000:00:1e.0".into(),
        ..nvme.clone()
    };
    let another = "owner store: the mappings of the locked state directory record another binding";
    // A volume ID that is no canonical name is refused in the session's own words, as the layout's read
    // refuses it: a session that passed the soak store's text on would name a store no table session has.
    let unnamed = NvmeBinding {
        volume: "vol-0123456789ABCDEF0".into(),
        ..nvme.clone()
    };
    let uncanonical = "owner store: the mappings' volume ID";
    // A refusal that quotes the mapping's serial keeps the serial as the mapping states it: a session that
    // rewrote every place of the soak store's words would print another serial than the record's.
    let quoted = NvmeBinding {
        serial: "soak store: 1".into(),
        ..nvme.clone()
    };
    let serial = "the mappings record kind ebs with serial \"soak store: 1\", whose identity row";
    let local = NvmeBinding {
        kind: DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        ..nvme
    };
    let single = "the mappings record kind nvme on reach Instance, and the owner's store session takes the \
                  reach Shared alone, since an owner over the table fences by reservations";
    let rows = [
        (&moved, another),
        (&local, single),
        (&unnamed, uncanonical),
        (&quoted, serial),
    ];
    for (mapping, refusal) in rows {
        let refused = opened(&mut lock, mapping, store.clone()).map(drop);
        assert!(
            refused
                .as_ref()
                .is_err_and(|text| text.starts_with(refusal)),
            "{refused:?}"
        );
        let refused = seeded(&mut lock, mapping, store.clone(), &seed(7));
        assert!(
            refused
                .as_ref()
                .is_err_and(|text| text.starts_with(refusal)),
            "{refused:?}"
        );
        assert!(fs::exists(&staged).unwrap(), "{refusal}: no sweep");
    }
    assert!(!fs::exists(state.path(WATERMARK_NAME)).unwrap());
    assert_eq!(store.0.borrow().asked(), 0);
    let unlogged = opened(&mut lock, &recorded, store.clone()).map(drop);
    let absent = "owner store: the state directory holds no watermark log";
    assert!(unlogged.is_err_and(|text| text.starts_with(absent)));
    assert!(
        !fs::exists(&staged).unwrap(),
        "the recorded mapping's sweep"
    );
}

/// The layout ahead of the plan is the one the volume's record holds: none over a store with no record, the
/// seed's layout behind a seed, the rewritten layout behind a rewrite of the record, and a refusal for a
/// record under the volume's key that names another volume, for a value there that is no volume record,
/// and for a mapping whose volume ID is no canonical name.
#[test]
fn the_layout_ahead_of_the_plan_is_the_volume_record_s_and_none_where_no_record_stands() {
    let (state, nvme) = host("owner-store-layout");
    let mut store = Shared::new();
    assert_eq!(recorded_layout(&mut store, &nvme), Ok(None));
    seeded(&mut reset(&state), &nvme, store.clone(), &seed(7)).expect("the seed");
    assert_eq!(recorded_layout(&mut store, &nvme), Ok(Some(LAYOUT)));
    // The layout is read at each call: behind a rewrite of the record with another region the next read
    // returns the rewritten layout, where a read that kept its first answer would return the seed's.
    let (version, mut rewritten) = held::<VolumeRecord>(&store, Key::Volume(volume()));
    rewritten.layout = Layout {
        units: 128,
        ..LAYOUT
    };
    let (expect, value) = (Version::new(version).unwrap(), rewritten.encode());
    let written = store
        .clone()
        .write(&Key::Volume(volume()), &Write::Exact { expect, value });
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    let again = Layout {
        units: 128,
        ..LAYOUT
    };
    assert_eq!(recorded_layout(&mut store, &nvme), Ok(Some(again)));

    let (_, recorded) = held::<VolumeRecord>(&store, Key::Volume(volume()));
    let other = NvmeBinding {
        volume: "vol-0123456789abcdef1".into(),
        ..nvme
    };
    let key = Key::Volume(VolumeId::new(&other.volume).unwrap());
    let mut planted = store.clone();
    crate::storage::store::Store::write(&mut planted, &key, &Write::Create(recorded.encode()));
    let refused = "owner store: the volume record ahead of the plan: the record names another volume than \
                   vol-0123456789abcdef1";
    assert_eq!(recorded_layout(&mut store, &other), Err(refused.to_owned()));

    // A value under the volume's key that is no volume record is refused in the read's own words. A read
    // that took it for a store with no record would plan the volume as a new one, and one that answered it
    // in the words of a store that returned no value would send the operator to the table and not to the
    // record.
    let third = NvmeBinding {
        volume: "vol-0123456789abcdef2".into(),
        ..other.clone()
    };
    let key = Key::Volume(VolumeId::new(&third.volume).unwrap());
    let junk = Write::Create(b"no volume record".to_vec());
    crate::storage::store::Store::write(&mut planted, &key, &junk);
    let unread = recorded_layout(&mut store, &third).expect_err("no volume record");
    let read = "owner store: the volume record ahead of the plan: ";
    assert!(
        unread.starts_with(read)
            && !unread.contains("names another")
            && !unread.contains("returned no value"),
        "{unread}"
    );
    // A mapping whose volume ID is no canonical name is refused in the mappings' words.
    let unnamed = NvmeBinding {
        volume: "vol-0123456789ABCDEF0".into(),
        ..other
    };
    let uncanonical = "owner store: the mappings' volume ID";
    assert_eq!(
        recorded_layout(&mut store, &unnamed),
        Err(uncanonical.to_owned())
    );
}

/// The coverage of a seed is the fewest pages of one cap that a creator sizes for the intervals inside the
/// store's limit and that the create of a shard's record admits. The keys' entries stand at or under three
/// quarters of the pages' entries: the 4,096 entries of 1,024 keys of 4 intervals take one page of 5,462,
/// which is 16,384 / 3 rounded up, 19 + 48 x 5,462 = 262,195 bytes. For 10,000 keys, 40,000 entries and
/// 53,334 of allowance, a page inside 409,600 bytes holds at most 8,532 entries of 48 bytes, so the
/// allowance takes seven pages of 7,620. A page takes 1,704 entries or more at four a key, 81,811 bytes,
/// which is what no key at all takes. For each count each page stands inside the limit and at or above that
/// floor, the entries are at most three quarters of the pages', and one page fewer of the largest cap the
/// limit admits falls short of that. A limit that holds no page of the floor, and a count of keys whose
/// entries pass the width of a count, give no pages.
///
/// Keys whose first eight bytes a seeded generator draws are placed by `page_of`: of 2,134 keys, the first
/// count that takes two pages, no page is past its entries. A sizing at exactly the entries gives two pages
/// of 4,268, each full under a split of 1,067 keys and 1,067, so every other split puts a page past them.
///
/// The create's ceiling of 3,670,015 entries is held over the pages' entries in sum. The 688,125 keys whose
/// allowance is 3,670,000 entries do not fit the fewest pages the limit gives, 431 of 8,516, which take
/// 3,670,396; the first count whose sum fits is 438 pages of 8,379, 3,670,002 entries and 402,211 bytes a
/// page, by hand, and the create's own ceiling stands between the two sums. The most keys a seed sizes are
/// 688,127: their 2,752,508 entries have an allowance of 3,670,011, four under the ceiling, so a count of
/// pages fits only where its equal share, rounded up, passes the allowance by four entries or fewer in
/// sum. From 431 pages on, the fewest whose share a page holds, the first such count is 678, of 5,413
/// entries: 3,670,014 in sum and 19 + 48 x 5,413 = 259,843 bytes a page, by hand. A sizing that tried no
/// count above the few hundred the smaller rows need gives these keys none. The allowance of 688,128 keys
/// is 3,670,016, one above the ceiling, and they and 1,000,000 keys fit no pages. The limit is the least
/// over the pages' numbers: where page 0 takes 8,000 entries and each later page 4,000, the 12,000 entries
/// of allowance of 2,250 keys take three pages of 4,000, and a sizing by page 0's limit alone gives two of
/// 6,000, which the create refuses.
#[test]
fn a_seed_s_coverage_is_the_fewest_pages_of_one_cap_that_hold_its_intervals_inside_the_limit() {
    let pages =
        |keys, limit: usize| paged(keys, 4, |_| limit).map(|(pages, cap)| (pages.get(), cap.get()));
    assert_eq!(pages(1024, ITEM_LIMIT), Some((1, 262_195)));
    assert_eq!(pages(10_000, ITEM_LIMIT), Some((7, page_len(7620) as u32)));
    assert_eq!(pages(0, ITEM_LIMIT), Some((1, 81_811)));
    assert_eq!(pages(688_125, ITEM_LIMIT), Some((438, 402_211)));
    assert_eq!(pages(688_127, ITEM_LIMIT), Some((678, 259_843)));
    assert_eq!(pages(688_128, ITEM_LIMIT), None);
    assert_eq!(pages(1_000_000, ITEM_LIMIT), None);
    // The create's own check takes the sizing's pages: a seed's shard record with the pages and the cap
    // of each count, the smallest and the three at the bounds above, passes `ShardRecord::creation` over
    // a store of that limit. A sizing that stood outside one of the create's bounds would be refused.
    let (state, nvme) = host("owner-store-paged");
    let store = Shared::new();
    seeded(&mut reset(&state), &nvme, store.clone(), &seed(7)).expect("a seed's record");
    let (_, made) = held::<ShardRecord>(&store, Key::Shard(shard()));
    for keys in [0, 1024, 688_125, 688_127] {
        let (pages, page_cap) = paged(keys, 4, |_| ITEM_LIMIT).expect("the seed's pages");
        let sized = ShardRecord {
            pages,
            page_cap,
            ..made
        };
        let created = sized.creation(&Key::Shard(shard()), &store).map(drop);
        assert!(created.is_ok(), "{keys} keys: {created:?}");
    }
    let (count, cap) = paged(2134, 4, |_| ITEM_LIMIT).expect("pages for 2,134 keys");
    let each = (cap.get() as usize - page_len(0)) / ENTRY_LEN;
    let mut placed = vec![0; usize::from(count.get())];
    let mut drawn = SplitMix64::new(17);
    for _ in 0..2134 {
        let mut key = [0; 32];
        key[..8].copy_from_slice(&drawn.next_u64().to_le_bytes());
        placed[usize::from(page_of(&key, count))] += 4;
    }
    assert_eq!((count.get(), placed.iter().sum::<usize>()), (2, 8536));
    assert!(
        placed.iter().all(|entries| *entries <= each),
        "{placed:?} entries on pages of {each}"
    );
    let ceiling = crate::host::plan::coverage_ceiling();
    assert!(
        (438 * 8379..431 * 8516).contains(&ceiling),
        "the create's ceiling stands between the two sums: {ceiling}"
    );
    let narrowing = |page: u16| page_len(if page == 0 { 8000 } else { 4000 });
    let narrowed = paged(2250, 4, narrowing).map(|(pages, cap)| (pages.get(), cap.get()));
    assert_eq!(narrowed, Some((3, page_len(4000) as u32)));
    let most = (ITEM_LIMIT - page_len(0)) / ENTRY_LEN;
    for keys in [1, 7, 2133, 2134, 4266, 4267, 100_000] {
        let (count, cap) = pages(keys, ITEM_LIMIT).expect("pages inside the limit");
        let (entries, cap) = (keys as usize * 4, cap as usize);
        let each = (cap - page_len(0)) / ENTRY_LEN;
        assert!(
            cap <= ITEM_LIMIT && each >= 1704,
            "{keys}: a page of {cap} bytes"
        );
        assert!(
            usize::from(count) * each * 3 >= entries * 4,
            "{keys}: {count} pages of {each}"
        );
        assert!(
            (usize::from(count) - 1) * most * 3 < entries * 4,
            "{keys}: {count} pages"
        );
    }
    assert_eq!(pages(1024, page_len(1704) - 1), None);
    assert_eq!(pages(u64::MAX, ITEM_LIMIT), None);
    assert_eq!(pages(u64::from(u16::MAX) * most as u64, ITEM_LIMIT), None);
}

/// A reset removes the session's watermark log ahead of the volume's local records: with the removal of the
/// second entry failing, the log is gone and the authority record stands, so the session's next open is
/// refused behind the cut. A reset that removed the local records first would leave the log beside a host
/// with no authority record. A reset that runs to its end removes the log, its staging entry and the entry a
/// conversion displaced it to, and keeps the mappings.
#[test]
fn a_reset_removes_the_watermark_log_ahead_of_the_local_records() {
    let (state, nvme) = host("owner-store-reset");
    let store = Shared::new();
    let mut lock = reset(&state);
    seeded(&mut lock, &nvme, store.clone(), &seed(7)).expect("the seed");
    fs::write(state.path("authority"), b"a local record").unwrap();
    let outcomes = [
        (RecordStep::Unlink, Scripted::Pass),
        (RecordStep::Unlink, Scripted::Errno(libc::EIO)),
    ];
    let reset = || crate::soak::store::emptied(&mut lock, &[]);
    let (ended, _) = scripted_run(&outcomes, |_| {}, reset);
    let ended = ended.expect_err("the second removal failed");
    assert!(
        ended.starts_with("local records: the entry \"authority\""),
        "{ended}"
    );
    let stands = |name: &str| fs::exists(state.path(name)).unwrap();
    assert_eq!((stands(WATERMARK_NAME), stands("authority")), (false, true));
    let refused = opened(&mut lock, &nvme, store.clone()).map(drop);
    assert!(refused.is_err_and(|text| {
        text.starts_with("owner store: the state directory holds no watermark log")
    }),);

    fs::write(state.path(WATERMARK_NAME), b"a log").unwrap();
    fs::write(state.path("owner-watermark.tmp"), b"a staged log").unwrap();
    fs::write(state.path("owner-watermark.displaced"), b"a displaced log").unwrap();
    assert_eq!(crate::soak::store::emptied(&mut lock, &[]), Ok(4));
    let left = [
        "authority",
        "owner-watermark",
        "owner-watermark.tmp",
        "owner-watermark.displaced",
    ]
    .map(stands);
    assert_eq!((left, stands("mappings")), ([false; 4], true));
}

/// The names of the log's entries: the log, its staging entry and its displaced entry, in any ASCII case and
/// with a trailing period behind the staging suffix, as the staging names of every record are told. A name
/// that only begins with the log's, and the staging name of another record, are none, and neither are the
/// three names under the stem `watermark`, which a reconciler's state directory and a soak store's
/// directory hold: a log told by that stem would have a reset remove a reconciler's file.
#[test]
fn the_log_s_entries_are_the_log_its_staging_entry_and_its_displaced_entry_in_any_ascii_case() {
    assert_eq!(WATERMARK_NAME, "owner-watermark");
    for name in [
        "owner-watermark",
        "Owner-WaterMark",
        "owner-watermark.tmp",
        "OWNER-WATERMARK.TMP",
        "owner-watermark.tmp.",
        "owner-watermark.displaced",
        "Owner-Watermark.Displaced",
    ] {
        assert!(log_entry(name.as_bytes()), "{name}");
    }
    for name in [
        "owner-watermarks",
        "owner-watermark.old",
        "authority.tmp",
        "an-owner-watermark",
        "owner-watermark\u{e9}",
        "watermark",
        "watermark.tmp",
        "watermark.displaced",
    ] {
        assert!(!log_entry(name.as_bytes()), "{name}");
    }
}
