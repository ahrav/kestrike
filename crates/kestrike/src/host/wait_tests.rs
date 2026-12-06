use std::sync::atomic::{AtomicBool, Ordering};

use super::recover::{Role, role};
use super::recover_tests::two_reads;
use super::serve::{Surveyed, wait, wait_with};
use super::{Exit, HostGate, Rerun};
use crate::failover::records::Namespace;
use crate::failover::records::{ShardRecord, VolumeId, VolumeRecord, VolumeState};
use crate::failover::restart::tests::{host as owner_host, shard_record, store};
use crate::failover::takeover::tests::{b_host, c_host, holder_of, rewrite, with_c_and_b};
use crate::storage::store::sim::{Arm, MemLog, Recorder, Request, Shared};
use crate::storage::store::{
    Alarm, Client, Item, Key, Outcome, Regression, SharedVolume, Store, StoreError, Unavailable,
    Version, WatermarkLog, Write, volume_decodes,
};
use crate::storage::store_tests::{client as store_client, shard};

/// The requests `recorder` recorded since the last call, each as `(write, key)`.
pub(super) fn keyed(recorder: &Recorder) -> Vec<(bool, Key)> {
    (recorder.take().into_iter())
        .filter_map(|request| match request {
            Request::Read(key) => Some((false, key)),
            Request::Write(key, _) => Some((true, key)),
            Request::Device(_) => None,
        })
        .collect()
}

/// What a wait did: its exit, the view periods it took, and every store request it issued.
struct Waited {
    exit: Exit,
    periods: u32,
    calls: Vec<(bool, Key)>,
}

/// `wait` in `waiting` for `host` over `store`; `script` runs at each view period with the period's number and the
/// stop flag.
fn waited(
    store: &Shared,
    host: crate::failover::records::Host,
    waiting: Role,
    script: impl FnMut(u32, &AtomicBool),
) -> Waited {
    waited_over(store, MemLog::default(), host, waiting, script)
}

/// [`waited`] whose client records its watermark in `log`.
fn waited_over(
    store: &Shared,
    log: MemLog,
    host: crate::failover::records::Host,
    waiting: Role,
    script: impl FnMut(u32, &AtomicBool),
) -> Waited {
    let recorder = Recorder::new(store);
    let mut client = Client::open(recorder.clone(), log).unwrap();
    waited_on(&recorder, &mut client, host, waiting, script)
}

/// [`waited`] over `client`, whose store requests `recorder` records; the calls are those since the recorder's last
/// read.
fn waited_on<S: Store, L: WatermarkLog>(
    recorder: &Recorder,
    client: &mut Client<S, L>,
    host: crate::failover::records::Host,
    waiting: Role,
    mut script: impl FnMut(u32, &AtomicBool),
) -> Waited {
    let stop = AtomicBool::new(false);
    let mut periods = 0;
    let exit = wait(
        &HostGate::qualified(),
        waiting,
        (shard(), &holder_of(host)),
        client,
        &stop,
        || {
            periods += 1;
            assert!(periods < 100, "the wait never ended");
            script(periods, &stop);
        },
    );
    let calls = keyed(recorder);
    Waited {
        exit,
        periods,
        calls,
    }
}

/// HOST-LOSS-KEEPS-VOLUME: a process parked after `Exit::Retire` keeps the role the records name it, `Restart`,
/// while the record still names it owner. Each view period issues one role read, two store reads, and nothing else.
/// The park ends with `Rerun(RoleChanged)` when a record names the host standby, so the next incarnation runs the
/// wait that holds the work of that role. A flip that names another active volume, while this volume's record
/// still shows it active, reads `Retired` and keeps the park until its stop request.
#[test]
fn a_parked_process_rereads_its_role_once_per_view_period_and_leaves_on_a_standby_or_unnamed_role()
{
    let designated = store(shard_record(4), with_c_and_b());
    let before = designated.0.borrow().commit_count(&Key::Shard(shard()));
    let left = waited(&designated, owner_host(), Role::Restart, |period, _| {
        if period == 3 {
            rewrite(&designated, |record| ShardRecord {
                owner: c_host(),
                attempts: record.attempts + 1,
                standby: Some(owner_host()),
                ..record
            });
        }
    });
    assert_eq!(left.exit, Exit::Rerun(Rerun::RoleChanged));
    assert_eq!(left.periods, 3);
    assert_eq!(left.calls, two_reads().repeat(3));
    assert_eq!(
        designated.0.borrow().commit_count(&Key::Shard(shard())),
        before + 1,
        "the one write is the script's"
    );

    let flipped = store(shard_record(4), with_c_and_b());
    let elsewhere = VolumeId::new("vol-0c").unwrap();
    let holder = holder_of(owner_host());
    let read_role = || role(&mut store_client(&flipped), shard(), &holder).unwrap();
    let kept = waited(&flipped, owner_host(), Role::Restart, |period, stop| {
        match period {
            2 => assert_eq!(read_role(), Role::Restart),
            3 => rewrite(&flipped, |record| ShardRecord {
                active: elsewhere,
                ..record
            }),
            4 => assert_eq!(read_role(), Role::Retired, "the flip alone"),
            _ => {}
        }
        stop.store(period == 6, Ordering::Release);
    });
    assert_eq!(kept.exit, Exit::Stopped, "the flip keeps the park");
    assert_eq!(kept.calls, two_reads().repeat(5));
}

/// A park entered in a standby or unnamed role ends `Rerun(RoleChanged)` at its first role read, with the record
/// unchanged: those roles wait in `stand_by`.
#[test]
fn a_park_entered_in_a_standby_or_unnamed_role_hands_off_at_its_first_read() {
    let named = ShardRecord {
        standby: Some(c_host()),
        ..shard_record(4)
    };
    let standby = Role::Standby {
        target: crate::failover::retire::Target::of(&named),
    };
    for (host, waiting) in [(b_host(), Role::Unnamed), (c_host(), standby)] {
        let store = store(named, with_c_and_b());
        let waited = waited(&store, host, waiting, |_, _| {});
        assert_eq!(waited.exit, Exit::Rerun(Rerun::RoleChanged));
        assert_eq!(waited.calls, two_reads());
    }
}

/// A retired volume keeps a park, entered as `Retired` or as `Restart`, with one role read a period until its stop
/// request.
#[test]
fn a_park_on_a_retired_volume_ends_only_on_its_stop_request() {
    let retired = VolumeRecord {
        state: VolumeState::Retired,
        ..with_c_and_b()
    };
    for waiting in [Role::Retired, Role::Restart] {
        let store = store(shard_record(4), retired.clone());
        let read = role(&mut store_client(&store), shard(), &holder_of(owner_host()));
        assert_eq!(read, Ok(Role::Retired), "the retirement record");
        let waited = waited(&store, owner_host(), waiting, |period, stop| {
            stop.store(period == 4, Ordering::Release);
        });
        assert_eq!(waited.exit, Exit::Stopped);
        assert_eq!(waited.calls, two_reads().repeat(3));
    }
}

/// A role read that fails keeps the park and issues no retry inside its period, and a stop request ends the park
/// `Stopped` before that period's read.
#[test]
fn a_failed_role_read_keeps_the_wait_and_a_stop_request_ends_it() {
    let store = store(shard_record(4), with_c_and_b());
    let waited = waited(
        &store,
        owner_host(),
        Role::Restart,
        |period, stop| match period {
            2 => store.schedule(Arm::Unavailable),
            5 => stop.store(true, Ordering::Release),
            _ => {}
        },
    );
    assert_eq!(waited.exit, Exit::Stopped);
    let mut expected = two_reads().repeat(4);
    // Period 2's volume read failed, so its role read issued no shard read.
    expected.remove(3);
    assert_eq!(waited.calls, expected);
}

/// When the log fails to record the raised watermark, the role read withdraws the client and the park ends
/// `Rerun(Records)` at that read. Only the script commits to the shard record during the park.
#[test]
fn a_role_read_that_withdraws_the_client_ends_the_park() {
    let store = store(shard_record(4), with_c_and_b());
    let before = store.0.borrow().commit_count(&Key::Shard(shard()));
    let log = MemLog::default();
    let fail = log.fail.clone();
    let waited = waited_over(&store, log, owner_host(), Role::Restart, |period, _| {
        if period == 2 {
            // A write that keeps the record's value raises its version, which the role read must log.
            rewrite(&store, |record| record);
            fail.set(true);
        }
    });
    assert_eq!(waited.exit, Exit::Rerun(Rerun::Records));
    assert_eq!(waited.periods, 2);
    assert_eq!(waited.calls, two_reads().repeat(2));
    assert_eq!(
        store.0.borrow().commit_count(&Key::Shard(shard())),
        before + 1,
        "the one write is the script's"
    );
}

/// A store whose every commit is reported one version above the version it committed at.
struct Misreports(Recorder);

impl Store for Misreports {
    fn namespace(&self) -> Namespace {
        self.0.namespace()
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.0.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        match self.0.write(key, write) {
            Outcome::Committed(version) => {
                Outcome::Committed(Version::new(version.get() + 1).unwrap())
            }
            outcome => outcome,
        }
    }
}

/// Bumps the shard record through `client` after `fault` ran, asserts that the bump returned `error` behind a
/// commit and left the client withdrawn on `alarm`, and then parks over that client. The park ends
/// `Rerun(Records)` at its first view period, and its role read issues no store request: the withdrawn client
/// refuses it.
fn a_committed_bump_withdraws_and_ends_the_park<S: Store>(
    (store, recorder): (&Shared, &Recorder),
    mut client: Client<S, MemLog>,
    fault: impl FnOnce(),
    (error, alarm): (StoreError, Alarm),
) {
    let key = Key::Shard(shard());
    let before = store.0.borrow().commit_count(&key);
    let read = client.read::<ShardRecord>(key).unwrap();
    assert_eq!(client.alarm(), Alarm::Clear);
    fault();
    assert_eq!(client.bump(&read).map(drop), Err(error));
    assert_eq!(
        store.0.borrow().commit_count(&key),
        before + 1,
        "the store committed the bump"
    );
    assert_eq!(client.alarm(), alarm);
    assert!(client.withdrawn());
    keyed(recorder);
    let waited = waited_on(
        recorder,
        &mut client,
        owner_host(),
        Role::Restart,
        |_, _| {},
    );
    assert_eq!(waited.exit, Exit::Rerun(Rerun::Records));
    assert_eq!(waited.periods, 1);
    assert_eq!(waited.calls, [], "a withdrawn client issues no request");
}

/// A bump that returns `Log` committed in the store and withdrew the client on the log alarm: the watermark log
/// refused the mark the commit raised. A process that parks over that client leaves the park at its first role
/// read.
#[test]
fn a_park_over_a_client_whose_bump_returned_log_ends_at_its_first_role_read() {
    let store = store(shard_record(0), with_c_and_b());
    let recorder = Recorder::new(&store);
    let log = MemLog::default();
    let fail = log.fail.clone();
    let client = Client::open(recorder.clone(), log).unwrap();
    a_committed_bump_withdraws_and_ends_the_park(
        (&store, &recorder),
        client,
        || fail.set(true),
        (StoreError::Log, Alarm::Log),
    );
}

/// A bump that returns `Regression` committed in the store and withdrew the client on the regression alarm: the
/// store reported the commit at a version other than the one after the bump's condition. A process that parks over
/// that client leaves the park at its first role read.
#[test]
fn a_park_over_a_client_whose_bump_returned_regression_ends_at_its_first_role_read() {
    let store = store(shard_record(0), with_c_and_b());
    let recorder = Recorder::new(&store);
    let client = Client::open(Misreports(recorder.clone()), MemLog::default()).unwrap();
    a_committed_bump_withdraws_and_ends_the_park(
        (&store, &recorder),
        client,
        || {},
        (
            StoreError::Regression(Regression::Value(Key::Shard(shard()))),
            Alarm::Regression,
        ),
    );
}

/// The volume record each of `periods` view periods' role reads returned to the wait of `host` over `client`
/// ([`wait_with`], the loop [`wait`] and `stand_by` share), each as the read shares it with the client's memo and
/// all of them held to the wait's end. `script` runs at each view period, before its read, with the period's number.
fn surveyed<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    host: crate::failover::records::Host,
    periods: usize,
    mut script: impl FnMut(usize),
) -> Vec<SharedVolume> {
    let stop = AtomicBool::new(false);
    let mut period = 0;
    let mut seen = Vec::new();
    let ended = wait_with(
        &HostGate::qualified(),
        (shard(), &holder_of(host)),
        client,
        &stop,
        || {
            period += 1;
            script(period);
        },
        |read: Surveyed, _: &mut Client<S, L>| {
            let (_, volume, _) = read.expect("the role read");
            seen.push(volume);
            (seen.len() == periods).then_some(Ok::<(), Exit>(()))
        },
    );
    assert_eq!(ended, Ok(()));
    seen
}

/// The records `seen` holds, in its order.
fn records(seen: &[SharedVolume]) -> Vec<VolumeRecord> {
    seen.iter().map(|record| (**record).clone()).collect()
}

/// VOLUME-MEMO: a wait's role reads of an unchanged volume record return one allocation, the one the client's memo
/// keeps. The role reads behind another client's write return the written record in another allocation, and the
/// records the wait holds from the periods before the write stay the record those periods read.
#[test]
fn role_reads_share_the_kept_volume_record_and_held_records_keep_their_value_past_a_write() {
    let store = store(shard_record(4), with_c_and_b());
    let named = VolumeRecord {
        shard: Some(shard()),
        ..with_c_and_b()
    };
    let mut client = store_client(&store);
    let seen = surveyed(&mut client, owner_host(), 4, |period| {
        if period == 3 {
            let mut writer = store_client(&store);
            let read = writer
                .read::<VolumeRecord>(Key::Volume(named.volume))
                .unwrap();
            writer.replace(&read, named.clone()).unwrap();
        }
    });
    assert!(
        SharedVolume::ptr_eq(&seen[0], &seen[1]),
        "two role reads of an unchanged volume record return one allocation"
    );
    assert_eq!(
        records(&seen[2..]),
        [named.clone(), named],
        "each role read behind the write returns the written record"
    );
    assert!(SharedVolume::ptr_eq(&seen[2], &seen[3]));
    assert_eq!(
        records(&seen[..2]),
        [with_c_and_b(), with_c_and_b()],
        "the records held from before the write keep their value"
    );
}

/// VOLUME-MEMO: a waiting host's role reads of a volume record that no write changed between them decode its stored
/// bytes once, and each returns the stored record.
#[test]
fn two_role_reads_of_an_unchanged_volume_record_decode_it_once() {
    let store = store(shard_record(4), with_c_and_b());
    let mut client = store_client(&store);
    let before = volume_decodes();
    let seen = surveyed(&mut client, owner_host(), 2, |_| {});
    assert_eq!(records(&seen), [with_c_and_b(), with_c_and_b()]);
    assert_eq!(
        volume_decodes() - before,
        1,
        "two role reads of an unchanged volume record decode it once"
    );
}

/// VOLUME-MEMO: a role read behind a write of the volume record decodes the written bytes and returns the written
/// record; the reads before the write and after it decode nothing more. The write is another client's: the record
/// names its shard, as a flip names it.
#[test]
fn a_role_read_behind_a_write_returns_the_written_volume_record_from_one_more_decode() {
    let store = store(shard_record(4), with_c_and_b());
    let named = VolumeRecord {
        shard: Some(shard()),
        ..with_c_and_b()
    };
    let mut client = store_client(&store);
    let before = volume_decodes();
    let seen = surveyed(&mut client, owner_host(), 5, |period| {
        if period == 3 {
            let mut writer = store_client(&store);
            let read = writer
                .read::<VolumeRecord>(Key::Volume(named.volume))
                .unwrap();
            writer.replace(&read, named.clone()).unwrap();
        }
    });
    assert_eq!(records(&seen[..2]), [with_c_and_b(), with_c_and_b()]);
    assert_eq!(
        records(&seen[2..]),
        [named.clone(), named.clone(), named],
        "each role read behind the write returns the written record"
    );
    assert_eq!(
        volume_decodes() - before,
        3,
        "the wait decodes the first record and the written one, and the writer's read decodes once"
    );
}
