//! A retirement request names the shard it was issued for, and a step of another shard refuses it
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
//! Each row runs on a table of its own and records the store requests of the one call it judges.

use super::attachments::InstanceId;
use super::fresh::tests::{holder, shard_record, store_naming, volume_record};
use super::poll::{Holder, Reads, Verdict, fresh, spare};
use super::poll_tests::{FOREIGN, listed};
use super::reconcile::{Flip, OperatorRelease, ReconcileError, Reconciler};
use super::records::{Record, ShardRecord, VolumeRecord, VolumeState};
use super::retire::{Admitted, Retirement, Role, Stale, Target};
use crate::net::ownership::{Shard, ShardGeneration};
use crate::storage::store::sim::{MemLog, Recorder, Request, Shared};
use crate::storage::store::{Client, Key, Outcome, Store, StoreError, Write};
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
    let unnamed = VolumeRecord {
        shard: None,
        ..volume_record()
    };
    let table = store_naming(record_of(issuing()), unnamed, Some(other()));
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
        led: None,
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
        led: None,
    };
    match spare(&standby, &reads) {
        Verdict::Retire(request) => request,
        verdict => panic!("the spare check issued no request: {verdict:?}"),
    }
}

/// A client on `table` and the record of the requests it sends the store.
fn recorded(table: &Shared) -> (Client<Recorder, MemLog>, Recorder) {
    let recorder = Recorder::new(table);
    let client = Client::open(recorder.clone(), MemLog::default()).unwrap();
    (client, recorder)
}

fn wrote(requests: &[Request]) -> bool {
    let write = |request: &Request| matches!(request, Request::Write(..));
    requests.iter().any(write)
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

/// Puts the record the table holds for [`other`] one generation later: a store write, since the client admits
/// a later generation from a flip alone and the row asks what the step answers over such a record, whichever
/// write left it.
fn advance_other(table: &Shared) {
    let read = client(table).read::<ShardRecord>(Key::Shard(other()));
    let read = read.unwrap();
    let next = ShardRecord {
        generation: ShardGeneration::new(read.value().generation.get() + 1).unwrap(),
        ..*read.value()
    };
    let exact = Write::Exact {
        expect: read.version(),
        value: next.encode(),
    };
    let wrote = table.clone().write(&Key::Shard(other()), &exact);
    assert!(matches!(wrote, Outcome::Committed(_)), "{wrote:?}");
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
/// requests it sent the store, and whether the table stands as it was.
fn routed<T: std::fmt::Debug, E: std::fmt::Debug>(
    prepare: impl FnOnce(&Shared),
    request: impl FnOnce(&Shared) -> Retirement,
    step: impl FnOnce(Client<Recorder, MemLog>, &Retirement) -> Result<T, E>,
) -> (String, Vec<Request>, bool) {
    let table = table();
    prepare(&table);
    let request = request(&table);
    let before = snapshot(&table);
    let (client, recorder) = recorded(&table);
    let returned = match step(client, &request) {
        Ok(served) => format!("served: {served:?}"),
        Err(refused) => format!("{refused:?}"),
    };
    (returned, recorder.take(), snapshot(&table) == before)
}

/// STALE-REQUEST-REFUSED across shards. The first shard's request is refused by the second shard's admission and
/// by each of its writes: the flip, the spare retirement where the volume record reads retired, where the shard
/// record names the spare and where it names the volume in no role, each through `retire_spare` and through
/// `judge_spare`, the judgment that the replacement of a volume calls by itself, and the store client's spare
/// removal. Each of those refusals is the stale target's, ahead of every write, and the table stands as it was.
/// The flip and the spare
/// retirement refuse ahead of their first store request, so the flip gives the stale refusal also where the
/// second shard's record stands a generation later, which a flip that read that record first would answer as a
/// flip already made. The removal's one request is the row's own read of the record it judges. Two rows hand a
/// step the first shard's request of the other role than the step serves, the spare request to the flip and the
/// active request to the spare retirement: each is refused `Conflict` with no store request, since a step tests
/// the role ahead of the shard, where a step that tests the shard first answers `Stale`.
///
/// Which guard each row tests: the admission (`Retirement::admit`) holds the two admission rows, where `admit`
/// stands in for it, and the store client's removal. An admission that compares `(g, owner, E)` and the volume
/// alone admits the request in the two admission rows, since the two records are equal in both. The flip and the
/// spare retirement hold their own test of the issuing shard, ahead of their first store request. The rows of
/// the record a generation later, of the retired volume record and of the volume the shard record names in no
/// role are there because the admission does not decide them: the flip answers a later generation from the
/// generation, and the spare retirement writes in those two cases under any `(g, owner, E)`.
fn another_shard_s_request_is_refused_before_any_write(
    admit: fn(&Retirement, &ShardRecord) -> Result<Admitted, Stale>,
) {
    let issued = record_of(issuing());
    let active = |_: &Shared| active_request(&issued);
    let spare = |table: &Shared| spare_request(table, &issued);
    // The admission is a judgment of two values: it sends the store nothing, so its row holds no request and
    // the table as it was by its form.
    let admitted = |request: Retirement| {
        let judged = admit(&request, &record_of(other()));
        (format!("{judged:?}"), Vec::new(), true)
    };
    let unadmitted = format!("{:?}", Err::<Admitted, _>(Stale::Target));
    let stale = format!("{:?}", ReconcileError::Stale);
    let conflict = format!("{:?}", ReconcileError::Conflict);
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
    let judge = |client, request: &Retirement| {
        let judged = Reconciler::new(client).judge_spare(other(), request);
        judged.map(drop)
    };
    let removal = |mut client: Client<Recorder, MemLog>, request: &Retirement| {
        let read = client.read::<ShardRecord>(Key::Shard(other())).unwrap();
        client.retire(&read, request)
    };
    let judged = vec![Request::Read(Key::Shard(other()))];
    let rows = [
        (
            "the admission of the active request",
            admitted(active(&table())),
            (unadmitted.clone(), Vec::new()),
        ),
        (
            "the admission of the spare request",
            admitted(spare(&table())),
            (unadmitted, Vec::new()),
        ),
        (
            "the flip",
            routed(|_| (), active, flip),
            (stale.clone(), Vec::new()),
        ),
        (
            "the flip over a record a generation later",
            routed(advance_other, active, flip),
            (stale.clone(), Vec::new()),
        ),
        (
            "the spare retirement over a retired volume record",
            routed(retire_spare_record, spare, retire),
            (stale.clone(), Vec::new()),
        ),
        (
            "the spare retirement of the spare the shard record names",
            routed(|_| (), spare, retire),
            (stale.clone(), Vec::new()),
        ),
        (
            "the spare retirement of a volume the shard record names in no role",
            routed(unnamed, spare, retire),
            (stale.clone(), Vec::new()),
        ),
        (
            "the spare judgment over a retired volume record",
            routed(retire_spare_record, spare, judge),
            (stale.clone(), Vec::new()),
        ),
        (
            "the spare judgment of the spare the shard record names",
            routed(|_| (), spare, judge),
            (stale.clone(), Vec::new()),
        ),
        (
            "the spare judgment of a volume the shard record names in no role",
            routed(unnamed, spare, judge),
            (stale, Vec::new()),
        ),
        (
            "the store client's spare removal",
            routed(|_| (), spare, removal),
            (format!("{:?}", StoreError::Stale(Stale::Target)), judged),
        ),
        (
            "the flip over the first shard's spare request",
            routed(|_| (), spare, flip),
            (conflict.clone(), Vec::new()),
        ),
        (
            "the spare retirement over the first shard's active request",
            routed(|_| (), active, retire),
            (conflict, Vec::new()),
        ),
    ];
    let wrong: Vec<String> = rows
        .into_iter()
        .filter(|(_, seen, (refusal, requests))| *seen != (refusal.clone(), requests.clone(), true))
        .map(|(row, seen, _)| format!("{row}: {seen:?}"))
        .collect();
    assert!(
        wrong.is_empty(),
        "a step served another shard's request, or wrote before it refused:\n{}",
        wrong.join("\n")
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
/// first shard's request for the active volume, and the case fails at that row, which the expected text names
/// with the row's wrong result.
#[test]
#[should_panic(expected = "the admission of the active request: (\"Ok(Flip)\", [], true)")]
fn negative_control_an_admission_that_compares_no_shard_admits_another_shard_s_request() {
    another_shard_s_request_is_refused_before_any_write(admits_under_any_shard);
}

/// The control of the case above: a request is admitted by the record it was issued over, and the same holder's
/// request over the second shard's record is served by that shard's flip and by its spare retirement, each on a
/// fresh table that holds what the tables of the rows above hold. So the case above is refused for the issuing
/// shard and for nothing else of its table.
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
    let (client, recorder) = recorded(&table);
    let flipped =
        Reconciler::new(client).flip_for(&OperatorRelease::diagnosed(), other(), &request);
    assert!(matches!(flipped, Ok(Flip::Flipped(_))), "{flipped:?}");
    assert!(wrote(&recorder.take()));
    let ([_, (_, after)], _) = snapshot(&table);
    assert_eq!(
        after.active,
        own.spare.unwrap().0,
        "the flip names the spare active"
    );

    let table = self::table();
    let request = spare_request(&table, &own);
    let (client, recorder) = recorded(&table);
    let retired = Reconciler::new(client).retire_spare(other(), &request);
    assert!(retired.is_ok(), "{retired:?}");
    assert!(wrote(&recorder.take()));
    let ([_, (_, after)], [_, (_, spare)]) = snapshot(&table);
    assert_eq!(
        (after.spare, spare.state),
        (None, VolumeState::Retired),
        "the retirement clears the spare and retires its record"
    );
}

/// A recovering request across both shards. `Retirement::recovering` is admitted at its `(g, owner, E)` and at
/// `E + 1`, the record that a bump leaves when it commits behind the request. That allowance is the issuing
/// shard's alone: one recovering request of the first shard is admitted by that shard's record at `E` and at
/// `E + 1`, and is refused the stale target by the second shard's record at both, each record equal to the
/// first shard's in every field but the shard.
#[test]
fn a_recovering_request_is_admitted_at_e_and_at_e_plus_one_by_its_issuing_shard_alone() {
    let issued = record_of(issuing());
    let trigger = active_request(&issued).trigger().clone();
    let request = Retirement::recovering(issuing(), issued.active, Target::of(&issued), trigger);
    let request = request.unwrap();
    for bumps in [0, 1] {
        let at = |shard: Shard| ShardRecord {
            attempts: issued.attempts + bumps,
            ..record_of(shard)
        };
        assert_eq!(
            request.admit(&at(issuing())),
            Ok(Admitted::Flip),
            "the issuing shard at E + {bumps}"
        );
        assert_eq!(
            request.admit(&at(other())),
            Err(Stale::Target),
            "the other shard at E + {bumps}"
        );
    }
}
