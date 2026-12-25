//! A retirement request names the shard whose holder issued it, and a step of another shard refuses it
//! (STALE-REQUEST-REFUSED in `failover::retire`).
//!
//! Two shard records equal in generation, owner and attempts name one active volume and one spare, the pair a
//! provisioning call that names another shard's volume leaves. A holder of the first shard issues a request from
//! its own check of that shard's record: the fresh check for the active volume, the spare check for the spare.
//! The request then reaches the second shard: its admission, its flip, its spare retirement in each of the
//! three cases of `Reconciler::retire_spare`, and the store client's spare removal. Each refuses with the stale
//! target's refusal and sends the store no write, and the table stands as it was. The same holder's request over
//! the second shard's record is served by that shard, so the refusal turns on the issuing shard alone.
//!
//! Each row runs on a table of its own and counts the store writes of the one call it judges.

use std::cell::Cell;
use std::rc::Rc;

use super::attachments::InstanceId;
use super::fresh::tests::{holder, shard_record, store_naming, volume_record};
use super::poll::{Holder, Reads, Verdict, fresh, spare};
use super::poll_tests::{FOREIGN, listed};
use super::reconcile::{Flip, OperatorRelease, ReconcileError, Reconciler};
use super::records::{Namespace, ShardRecord, VolumeRecord, VolumeState};
use super::retire::{Admitted, Retirement, Role, Stale, Target};
use crate::net::ownership::Shard;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Item, Key, Outcome, Store, StoreError, Unavailable, Write};
use crate::storage::store_tests::{client, seed_shard, shard};

/// The shard whose holder issues the requests.
fn issuing() -> Shard {
    shard()
}

/// The shard the requests are routed to.
fn other() -> Shard {
    Shard::new(shard().get() + 1).unwrap()
}

/// The record of `shard`: the seeded record's `(g, owner, E)`, active volume and spare under that shard's name.
fn record_of(shard: Shard) -> ShardRecord {
    ShardRecord {
        shard,
        ..shard_record(0)
    }
}

/// A table that holds both shard records, the active volume's record, which names no shard, and the spare's
/// record, fresh and naming [`other`], so that shard's flip and spare retirement find the volumes they write.
fn table() -> Shared {
    let table = store_naming(record_of(issuing()), volume_record(), Some(other()));
    seed_shard(&table, record_of(other()));
    table
}

fn spare_record(table: &Shared) -> VolumeRecord {
    let (spare, _) = shard_record(0).spare.unwrap();
    let read = client(table).read::<VolumeRecord>(Key::Volume(spare));
    read.unwrap().into_value()
}

/// The request the fresh check issues for the active volume over `record`: the holder's listing shows an
/// instance no check admits.
fn active_request(record: &ShardRecord) -> Retirement {
    let (holder, active) = (holder(), volume_record());
    let listing = listed(&[holder.instance.as_str(), FOREIGN]);
    let reads = Reads {
        shard: Some(record),
        volume: Some(&active),
        listed: Some(&listing),
        peers: &[],
    };
    match fresh(&holder, &reads) {
        Verdict::Retire(request) => request,
        verdict => panic!("the fresh check issued no request: {verdict:?}"),
    }
}

/// The request the spare check issues for the spare over `record` and the spare's record in `table`, the same
/// way.
fn spare_request(table: &Shared, record: &ShardRecord) -> Retirement {
    let (volume, host) = record.spare.unwrap();
    let standby = Holder {
        volume,
        host,
        instance: InstanceId::new("i-0aaaaaaaaaaaaaaa0").unwrap(),
    };
    let (idle, listing) = (
        spare_record(table),
        listed(&[standby.instance.as_str(), FOREIGN]),
    );
    let reads = Reads {
        shard: Some(record),
        volume: Some(&idle),
        listed: Some(&listing),
        peers: &[],
    };
    match spare(&standby, &reads) {
        Verdict::Retire(request) => request,
        verdict => panic!("the spare check issued no request: {verdict:?}"),
    }
}

/// A store that counts the writes sent through it.
struct Counted {
    inner: Shared,
    writes: Rc<Cell<usize>>,
}

impl Store for Counted {
    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.writes.set(self.writes.get() + 1);
        self.inner.write(key, write)
    }
}

/// A client on `table` and the count of the writes it sends.
fn counted(table: &Shared) -> (Client<Counted, MemLog>, Rc<Cell<usize>>) {
    let writes = Rc::new(Cell::new(0));
    let store = Counted {
        inner: table.clone(),
        writes: Rc::clone(&writes),
    };
    (Client::open(store, MemLog::default()).unwrap(), writes)
}

/// The version and the value of both shard records and of both volume records.
type Snapshot = ([(u64, ShardRecord); 2], [(u64, VolumeRecord); 2]);

fn snapshot(table: &Shared) -> Snapshot {
    let mut reader = client(table);
    let shards = [issuing(), other()].map(|shard| {
        let read = reader.read::<ShardRecord>(Key::Shard(shard)).unwrap();
        (read.version().get(), *read.value())
    });
    let (active, (spare, _)) = (shard_record(0).active, shard_record(0).spare.unwrap());
    let volumes = [active, spare].map(|volume| {
        let read = reader.read::<VolumeRecord>(Key::Volume(volume)).unwrap();
        (read.version().get(), read.into_value())
    });
    (shards, volumes)
}

/// Moves the record the table holds for [`other`] to `next`, as another writer of the table.
fn rewrite_other(table: &Shared, next: impl FnOnce(ShardRecord) -> ShardRecord) {
    let mut writer = client(table);
    let read = writer.read::<ShardRecord>(Key::Shard(other())).unwrap();
    let next = next(*read.value());
    writer.replace(&read, next).unwrap();
}

/// Writes the retired state on the spare's record, as another writer of the table.
fn retire_spare_record(table: &Shared) {
    let mut writer = client(table);
    let (spare, _) = shard_record(0).spare.unwrap();
    let read = writer.read::<VolumeRecord>(Key::Volume(spare)).unwrap();
    let next = VolumeRecord {
        state: VolumeState::Retired,
        ..read.value().clone()
    };
    writer.replace(&read, next).unwrap();
}

/// One step of [`other`] over a request of [`issuing`]: what the step returned, in the refusal's words, the
/// writes it sent, and whether the table stands as it was.
fn routed<T: std::fmt::Debug, E: std::fmt::Debug>(
    prepare: impl FnOnce(&Shared),
    request: impl FnOnce(&Shared) -> Retirement,
    step: impl FnOnce(Client<Counted, MemLog>, &Retirement) -> Result<T, E>,
) -> (String, usize, bool) {
    let table = table();
    prepare(&table);
    let request = request(&table);
    let before = snapshot(&table);
    let (client, writes) = counted(&table);
    let returned = match step(client, &request) {
        Ok(served) => format!("served: {served:?}"),
        Err(refused) => format!("{refused:?}"),
    };
    (returned, writes.get(), snapshot(&table) == before)
}

/// STALE-REQUEST-REFUSED across shards. The first shard's request is refused by the second shard's admission and
/// by each of its writes: the flip, the spare retirement where the volume record reads retired, where the shard
/// record names the spare and where it names the volume in no role, and the store client's spare removal. Each
/// refusal is the stale target's, ahead of every write, and the table stands as it was. An admission that
/// compares `(g, owner, E)` and the volume alone admits the request under each row, since the two records are
/// equal in both, and each step then writes: the flip moves the second shard to its spare, and the retirement
/// clears that shard's spare and retires the volume. `admit` is the admission the first two rows judge.
fn another_shard_s_request_is_refused_before_any_write(
    admit: fn(&Retirement, &ShardRecord) -> Result<Admitted, Stale>,
) {
    let issued = record_of(issuing());
    let active = |_: &Shared| active_request(&issued);
    let spare = |table: &Shared| spare_request(table, &issued);
    // The admission is a judgment of two values: it sends the store nothing, so its row holds no write and the
    // table as it was by its form.
    let admitted = |request: Retirement| {
        let judged = admit(&request, &record_of(other()));
        (format!("{judged:?}"), 0, true)
    };
    let unadmitted = format!("{:?}", Err::<Admitted, _>(Stale::Target));
    let stale = format!("{:?}", ReconcileError::Stale);
    let unnamed = |table: &Shared| {
        rewrite_other(table, |record| ShardRecord {
            spare: None,
            ..record
        });
    };
    let flip = |client, request: &Retirement| {
        Reconciler::new(client).flip_for(&OperatorRelease::diagnosed(), other(), request)
    };
    let retire =
        |client, request: &Retirement| Reconciler::new(client).retire_spare(other(), request);
    let removal = |mut client: Client<Counted, MemLog>, request: &Retirement| {
        let read = client.read::<ShardRecord>(Key::Shard(other())).unwrap();
        client.retire(&read, request)
    };
    let rows = [
        (
            "the admission of the active request",
            admitted(active(&table())),
            unadmitted.clone(),
        ),
        (
            "the admission of the spare request",
            admitted(spare(&table())),
            unadmitted,
        ),
        ("the flip", routed(|_| (), active, flip), stale.clone()),
        (
            "the spare retirement over a retired volume record",
            routed(retire_spare_record, spare, retire),
            stale.clone(),
        ),
        (
            "the spare retirement of the spare the shard record names",
            routed(|_| (), spare, retire),
            stale.clone(),
        ),
        (
            "the spare retirement of a volume the shard record names in no role",
            routed(unnamed, spare, retire),
            stale,
        ),
        (
            "the store client's spare removal",
            routed(|_| (), spare, removal),
            format!("{:?}", StoreError::Stale(Stale::Target)),
        ),
    ];
    let wrong: Vec<String> = rows
        .into_iter()
        .filter(|(_, seen, refusal)| *seen != (refusal.clone(), 0, true))
        .map(|(row, seen, _)| format!("{row}: {seen:?}"))
        .collect();
    assert!(
        wrong.is_empty(),
        "a step served another shard's request, or wrote before it refused: {wrong:#?}"
    );
}

#[test]
fn a_request_issued_for_one_shard_is_refused_by_every_step_of_another_before_any_write() {
    another_shard_s_request_is_refused_before_any_write(Retirement::admit);
}

/// The planted admission: it compares the request's `(g, owner, E)` and its volume in its role with the record,
/// and no shard.
fn admits_under_any_shard(request: &Retirement, record: &ShardRecord) -> Result<Admitted, Stale> {
    if Target::of(record) != request.target {
        return Err(Stale::Target);
    }
    match request.role {
        Role::Active if record.active == request.volume => Ok(Admitted::Flip),
        Role::Spare
            if record
                .spare
                .is_some_and(|(spare, _)| spare == request.volume) =>
        {
            Ok(Admitted::DropSpare)
        }
        _ => Err(Stale::Volume),
    }
}

/// Negative control for the admission's rows: under the planted admission the second shard's record admits the
/// first shard's request for the active volume, and the case fails at that row.
#[test]
#[should_panic(expected = "a step served another shard's request, or wrote before it refused")]
fn negative_control_an_admission_that_compares_no_shard_admits_another_shard_s_request() {
    another_shard_s_request_is_refused_before_any_write(admits_under_any_shard);
}

/// The control of the case above: a request is admitted by the record it was issued over, and the same holder's
/// request over the second shard's record is served by that shard's flip and by its spare retirement, on the
/// same table. So the case above is refused for the issuing shard and for nothing else of its table.
#[test]
fn a_request_is_admitted_and_served_by_the_shard_whose_record_it_was_issued_over() {
    for shard in [issuing(), other()] {
        let record = record_of(shard);
        assert_eq!(
            active_request(&record).admit(&record),
            Ok(Admitted::Flip),
            "{shard:?}"
        );
        assert_eq!(
            spare_request(&table(), &record).admit(&record),
            Ok(Admitted::DropSpare),
            "{shard:?}"
        );
    }
    let own = record_of(other());
    let request = active_request(&own);
    assert_eq!(
        (request.role, request.target),
        (Role::Active, Target::of(&own))
    );
    let table = table();
    let (client, writes) = counted(&table);
    let flipped =
        Reconciler::new(client).flip_for(&OperatorRelease::diagnosed(), other(), &request);
    assert!(matches!(flipped, Ok(Flip::Flipped(_))), "{flipped:?}");
    assert!(writes.get() > 0);
    let ([_, (_, after)], _) = snapshot(&table);
    assert_eq!(
        after.active,
        own.spare.unwrap().0,
        "the flip names the spare active"
    );

    let table = self::table();
    let request = spare_request(&table, &own);
    let (client, writes) = counted(&table);
    let retired = Reconciler::new(client).retire_spare(other(), &request);
    assert!(retired.is_ok(), "{retired:?}");
    assert!(writes.get() > 0);
    let ([_, (_, after)], [_, (_, spare)]) = snapshot(&table);
    assert_eq!(
        (after.spare, spare.state),
        (None, VolumeState::Retired),
        "the retirement clears the spare and retires its record"
    );
}
