//! The guarded entries over a shard record of `Instance` or `Attached` reach, at `E = 0` and `E = 2`: each of
//! `reserve`, `designate`, `add_spare`, `replacement`, `enroll_standby`, `record_standby`, `flip` and `flip_for`
//! returns `SingleReach` behind its shard read, with no write request and the store's commits unchanged. The same
//! fixture at `Shared` reach returns each entry's own answer past the guard.

use super::*;
use crate::failover::poll::Holder;
use crate::failover::reconcile::{
    Displacement, Fence, Readiness, StandbyRefusal, enroll_standby, records_admit_standby,
};
use crate::failover::records::{CodecError, Enrollment, Execution, Reach};
use crate::failover::takeover::tests::rewrite;
use crate::storage::FormatId;
use crate::storage::store::sim::{Recorder, Request};

const SINGLE: [Reach; 2] = [Reach::Instance, Reach::Attached];

const ENTRIES: [&str; 8] = [
    "reserve",
    "designate",
    "add_spare",
    "replacement",
    "enroll_standby",
    "record_standby",
    "flip",
    "flip_for",
];

fn all_commits(store: &Shared) -> usize {
    let held = store.0.borrow();
    held.keys().map(|key| held.commit_count(key)).sum()
}

struct Inputs {
    slot: Slot,
    attached: AttachRecorded,
    holder: Holder,
    request: Retirement,
}

fn fixture(reach: Reach, attempts: u32) -> (Shared, Inputs) {
    let reserved = activated();
    bump(&reserved);
    bump(&reserved);
    let slot = slot_for(&reserved, SPARE);
    let store = activated();
    for _ in 0..attempts {
        bump(&store);
    }
    let attached = attach(&mut reconciler(&store), vol("vol-0b"), SPARE);
    rewrite(&store, |record| ShardRecord { reach, ..record });
    let stored = shard_held(&store);
    assert_eq!((stored.reach, stored.attempts), (reach, attempts));
    let active = stored.active;
    let holder = Holder {
        volume: active,
        host: host(SPARE),
        instance: crate::failover::sim::instance_of_host(host(SPARE)),
    };
    let request = Retirement::new(
        sid(),
        active,
        Role::Active,
        Target::of(&stored),
        Trigger::VolumeState,
    );
    let inputs = Inputs {
        slot,
        attached,
        holder,
        request: request.unwrap(),
    };
    (store, inputs)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    Step(Result<(), ReconcileError>),
    Standby(Result<(), StandbyRefusal>),
}

fn step<T>(result: Result<T, ReconcileError>) -> Answer {
    Answer::Step(result.map(drop))
}

/// The stored tenure with `E` raised by one.
fn stale(store: &Shared) -> Target {
    let target = crate::storage::store_tests::target_now(store, sid());
    Target {
        attempts: target.attempts + 1,
        ..target
    }
}

/// A guarded entry's answer, the store's commits before and after it, and the requests it made.
struct Run {
    answer: Answer,
    commits: (usize, usize),
    requests: Vec<Request>,
}

fn recorded(recorder: &Recorder) -> Reconciler<Recorder, MemLog> {
    Reconciler::new(Client::open(recorder.clone(), MemLog::default()).unwrap())
}

fn run(store: &Shared, inputs: &Inputs, name: &str, stale_target: bool) -> Run {
    let gate = StandbyGate::qualified();
    let release = OperatorRelease::diagnosed();
    let active = record().active;
    let target = match stale_target {
        true => stale(store),
        false => crate::storage::store_tests::target_now(store, sid()),
    };
    let recorder = Recorder::new(store);
    let mut steps = recorded(&recorder);
    let before = all_commits(store);
    let answer = match name {
        "reserve" => step(steps.reserve(
            &gate,
            &Population { cap: 8 },
            &wide(),
            ZONE,
            sid(),
            target,
            &roomy(host(SPARE)),
            |_| None,
            |_, _, _| false,
        )),
        "designate" => step(steps.designate(&gate, &inputs.slot, active)),
        "add_spare" => step(steps.add_spare(sid(), target, &inputs.attached)),
        "replacement" => step(steps.replacement(&gate, sid(), (active, Health::Lost), 0, layout())),
        "enroll_standby" => {
            let mut client = Client::open(recorder.clone(), MemLog::default()).unwrap();
            let enrolled =
                enroll_standby(&gate, sid(), &inputs.holder, &wide(), &mut client, |_| {
                    panic!("a refused enrollment persists nothing")
                });
            Answer::Standby(enrolled.map(drop))
        }
        "record_standby" => step(steps.record_standby(
            &gate,
            sid(),
            active,
            host(SPARE),
            ERA,
            &wide(),
            &crate::failover::sim::binding(host(SPARE)),
        )),
        "flip" => step(steps.flip(&gate, sid(), target)),
        "flip_for" => step(steps.flip_for(&release, sid(), &inputs.request)),
        _ => unreachable!("{name} is no guarded entry"),
    };
    Run {
        answer,
        commits: (before, all_commits(store)),
        requests: recorder.take(),
    }
}

fn refused(name: &str) -> Answer {
    match name {
        "enroll_standby" => Answer::Standby(Err(StandbyRefusal::SingleReach)),
        _ => Answer::Step(Err(ReconcileError::SingleReach)),
    }
}

#[test]
fn each_guarded_entry_refuses_a_single_reach_shard_before_any_write() {
    for reach in SINGLE {
        for attempts in [0, 2] {
            for name in ENTRIES {
                let stale_targets: &[bool] = match name {
                    "reserve" | "add_spare" => &[false, true],
                    _ => &[false],
                };
                for &stale_target in stale_targets {
                    let (store, inputs) = fixture(reach, attempts);
                    let seen = run(&store, &inputs, name, stale_target);
                    let case = format!("{name} at {reach:?}, E = {attempts}, stale {stale_target}");
                    assert_eq!(seen.answer, refused(name), "{case}");
                    assert_eq!(seen.commits.0, seen.commits.1, "{case}");
                    let writes = seen
                        .requests
                        .iter()
                        .filter(|request| matches!(request, Request::Write(..)));
                    assert_eq!(writes.count(), 0, "{case}: {:?}", seen.requests);
                    let shard = Request::Read(Key::Shard(sid()));
                    let active = Request::Read(Key::Volume(record().active));
                    let expected = match name {
                        "reserve" => vec![Request::Read(Key::Standbys(ZONE)), shard],
                        "designate" | "enroll_standby" | "record_standby" => vec![active, shard],
                        _ => vec![shard],
                    };
                    assert_eq!(
                        seen.requests, expected,
                        "{case}: one shard read, then the refusal"
                    );
                }
            }
            let (store, inputs) = fixture(reach, attempts);
            let behind = run(&store, &inputs, "flip", true);
            assert_eq!(behind.answer, Answer::Step(Err(ReconcileError::Stale)));
            let ready = reconciler(&store).standby_ready(sid(), record().active, host(SPARE));
            assert_eq!(ready, Ok(Readiness::Refused), "{reach:?}, E = {attempts}");
        }
    }
}

#[test]
fn the_flip_guard_stands_behind_its_callers_past_stale_and_spare_checks() {
    let gate = StandbyGate::qualified();
    let release = OperatorRelease::diagnosed();
    let only_shard_read =
        |recorder: &Recorder| recorder.take() == [Request::Read(Key::Shard(sid()))];
    for reach in SINGLE {
        for attempts in [0, 2] {
            let case = format!("{reach:?}, E = {attempts}");
            let (store, inputs) = fixture(reach, attempts);
            let recorder = Recorder::new(&store);
            let before = all_commits(&store);
            let behind = Retirement::new(
                sid(),
                inputs.request.volume,
                Role::Active,
                stale(&store),
                Trigger::VolumeState,
            )
            .unwrap();
            let answer = recorded(&recorder).flip_for(&release, sid(), &behind);
            assert_eq!(answer, Err(ReconcileError::Stale), "{case}");
            assert!(only_shard_read(&recorder), "{case}");
            let exact = crate::storage::store_tests::target_now(&store, sid());
            let generation = ShardGeneration::new(exact.generation.get() + 1).unwrap();
            let namespace = record().namespace;
            let request = crate::failover::loss::Request {
                namespace,
                shard: sid(),
                generation,
            };
            let spare = (vol("vol-0b"), host(SPARE));
            let place = (record().active, spare);
            let witness = Displacement::forged((sid(), exact), (request, 1), place, Vec::new());
            let listings = witness.emptied([1, 2]);
            let timing = Settle {
                requested: 0,
                settle: 1,
            };
            let fence = Fence {
                witness: &witness,
                listings: &listings,
                timing,
            };
            let to = recorded(&recorder).flip_to(&gate, fence);
            assert_eq!(to, Err(ReconcileError::Conflict), "{case}");
            assert!(only_shard_read(&recorder), "{case}");
            rewrite(&store, |record| ShardRecord {
                generation: ShardGeneration::new(record.generation.get() + 1).unwrap(),
                ..record
            });
            let moved = all_commits(&store);
            assert_eq!(
                recorded(&recorder).flip(&gate, sid(), exact),
                Ok(Flip::Past),
                "{case}"
            );
            assert!(only_shard_read(&recorder), "{case}");
            let past = recorded(&recorder).flip_for(&release, sid(), &inputs.request);
            assert_eq!(past, Ok(Flip::Past), "{case}");
            assert!(only_shard_read(&recorder), "{case}");
            assert_eq!(all_commits(&store), moved, "{case}");
            assert_eq!(moved, before + 1, "{case}: the rewrite alone commits");
        }
    }
}

#[test]
fn each_guarded_entry_over_the_shared_fixture_reaches_past_the_guard() {
    use crate::failover::flip::FlipRefusal;
    let no_spare = || {
        Answer::Step(Err(ReconcileError::Store(StoreError::Flip(
            FlipRefusal::NoSpare,
        ))))
    };
    let ineligible = Answer::Step(Err(ReconcileError::Population(
        PopulationRefusal::Ineligible,
    )));
    for attempts in [0, 2] {
        let expected = |name: &str| match (name, attempts) {
            ("reserve", 0) => ineligible.clone(),
            ("designate", 0) => Answer::Step(Err(ReconcileError::Stale)),
            ("designate", _) => Answer::Step(Err(ReconcileError::Store(StoreError::Absent))),
            ("enroll_standby", 0) => Answer::Standby(Err(StandbyRefusal::Tenure)),
            ("enroll_standby", _) => {
                Answer::Standby(Err(StandbyRefusal::Enrollment(Enrollment::Unattached)))
            }
            ("record_standby", 0) => Answer::Step(Err(ReconcileError::Conflict)),
            ("flip" | "flip_for", _) => no_spare(),
            _ => Answer::Step(Ok(())),
        };
        for name in ENTRIES {
            let (store, inputs) = fixture(Reach::Shared, attempts);
            let seen = run(&store, &inputs, name, false);
            assert_eq!(seen.answer, expected(name), "{name} at E = {attempts}");
            let writes = seen.answer == Answer::Step(Ok(()));
            assert_eq!(
                seen.commits.1 > seen.commits.0,
                writes,
                "{name} at E = {attempts}"
            );
        }
        for name in ["reserve", "add_spare", "flip"] {
            let (store, inputs) = fixture(Reach::Shared, attempts);
            let seen = run(&store, &inputs, name, true);
            assert_eq!(
                seen.answer,
                Answer::Step(Err(ReconcileError::Stale)),
                "{name} stale at E = {attempts}"
            );
        }
    }
}

#[test]
fn each_guarded_entry_refuses_a_shared_shard_of_format_5_or_6_before_any_write() {
    let _narrow = crate::storage::store_tests::narrow_writer();
    use crate::storage::store_tests::ending_at;
    const NARROW_END: u64 = 0xFFFF_FFFF;
    let stored_format = |store: &Shared| {
        let held = store.0.borrow();
        held.current(&Key::Shard(sid())).unwrap().value[5]
    };
    for format in [5, 6] {
        let named = (format == 6).then(|| host(SPARE + 1));
        for name in ENTRIES {
            let stale_targets: &[bool] = match name {
                "reserve" | "add_spare" => &[false, true],
                _ => &[false],
            };
            for &stale_target in stale_targets {
                let (store, inputs) = fixture(Reach::Shared, 2);
                rewrite(&store, |record| ShardRecord {
                    standby: named,
                    ..ending_at(record, NARROW_END + 1)
                });
                assert_eq!(stored_format(&store), format);
                let seen = run(&store, &inputs, name, stale_target);
                let case = format!("{name} over format {format}, stale {stale_target}");
                let refusal = match name {
                    "enroll_standby" => Answer::Standby(Err(StandbyRefusal::Tenure)),
                    _ => Answer::Step(Err(ReconcileError::Conflict)),
                };
                assert_eq!(seen.answer, refusal, "{case}");
                assert_eq!(seen.commits.0, seen.commits.1, "{case}");
                let shard = Request::Read(Key::Shard(sid()));
                let active = Request::Read(Key::Volume(record().active));
                let expected = match name {
                    "reserve" => vec![Request::Read(Key::Standbys(ZONE)), shard],
                    "designate" | "enroll_standby" | "record_standby" => vec![active, shard],
                    _ => vec![shard],
                };
                assert_eq!(seen.requests, expected, "{case}");
            }
        }
        let (store, _) = fixture(Reach::Shared, 2);
        rewrite(&store, |record| ShardRecord {
            standby: named,
            ..ending_at(record, NARROW_END + 1)
        });
        let ready = reconciler(&store).standby_ready(sid(), record().active, host(SPARE));
        assert_eq!(ready, Ok(Readiness::Refused), "format {format}");
    }
    for name in ENTRIES {
        let (store, inputs) = fixture(Reach::Shared, 2);
        rewrite(&store, |record| ending_at(record, NARROW_END));
        assert_eq!(stored_format(&store), 2);
        let seen = run(&store, &inputs, name, false);
        let guard = [
            Answer::Standby(Err(StandbyRefusal::Tenure)),
            Answer::Step(Err(ReconcileError::Conflict)),
        ];
        assert!(
            !guard.contains(&seen.answer),
            "{name} over a chain that ends at 2^32 - 1: {:?}",
            seen.answer
        );
    }
}

#[test]
fn each_guarded_entry_refuses_a_follower_s_shard_by_name_before_any_write() {
    let follow = |under| crate::failover::records::Follow {
        leader: Shard::new(sid().get() + 1).unwrap(),
        range: crate::failover::identity::Split::new(2, 1).unwrap(),
        under,
    };
    for (attempts, under) in [(0, 0), (2, 5)] {
        for name in ENTRIES {
            let (store, inputs) = fixture(Reach::Shared, attempts);
            rewrite(&store, |record| ShardRecord {
                follow: Some(follow(under)),
                ..record
            });
            let seen = run(&store, &inputs, name, false);
            let refusal = match name {
                "enroll_standby" => Answer::Standby(Err(StandbyRefusal::Tenure)),
                _ => Answer::Step(Err(ReconcileError::Follower)),
            };
            assert_eq!(seen.answer, refusal, "{name} at E = {attempts}");
            assert_eq!(seen.commits.0, seen.commits.1, "{name}");
            let writes = |request: &&Request| matches!(request, Request::Write(..));
            assert_eq!(seen.requests.iter().filter(writes).count(), 0, "{name}");
        }
    }
}

#[test]
fn the_records_part_of_the_standby_precondition_is_false_where_the_enrollment_refuses_single_reach()
{
    for reach in SINGLE {
        let (store, inputs) = fixture(reach, 2);
        let (_, tenure) = stored(&store);
        let volume = stored_volume(&store, record().active);
        assert!(
            !records_admit_standby(&tenure, &volume, host(SPARE)),
            "{reach:?}"
        );
        let seen = run(&store, &inputs, "enroll_standby", false);
        assert_eq!(seen.answer, refused("enroll_standby"));
        let read = |request: &Request| match request {
            Request::Read(key) => Some(*key),
            _ => None,
        };
        let reads: Vec<Key> = seen.requests.iter().filter_map(read).collect();
        assert_eq!(reads, [Key::Volume(record().active), Key::Shard(sid())]);
        assert_eq!(seen.requests.len(), 2);
    }
}

#[test]
fn create_shard_refuses_a_label_or_a_binding_and_compares_the_reach_it_finds() {
    use crate::failover::records::{Label, LabelState, TenureBinding};
    let label = Label {
        state: LabelState::Pending,
        id: FormatId([1; 16]),
    };
    let binding = TenureBinding {
        instance: crate::failover::sim::instance_of_host(host(OWNER)),
        execution: Execution::new([2; 8]),
    };
    let single = ShardRecord {
        reach: Reach::Instance,
        ..empty()
    };
    for unclean in [
        ShardRecord {
            label: Some(label),
            ..single
        },
        ShardRecord {
            binding: Some(binding),
            ..single
        },
    ] {
        use crate::storage::store::sim::{Counting, Requests};
        let store = Shared::new();
        let requests = Requests::default();
        let counted = Counting {
            store: AsProvisioner(store.clone()),
            requests: requests.clone(),
        };
        let mut steps = Reconciler::new(Client::open(counted, MemLog::default()).unwrap());
        assert_eq!(
            steps.create_shard_witnessed(unclean),
            Err(ReconcileError::Unclean)
        );
        assert_eq!(
            requests.seen(),
            (0, 0),
            "no read and no write, forwarded or denied"
        );
        assert_eq!(all_commits(&store), 0);
    }
    let store = Shared::new();
    provisioner(&store).create_shard_witnessed(empty()).unwrap();
    rewrite(&store, |record| ShardRecord {
        reach: Reach::Instance,
        ..record
    });
    assert_eq!(
        provisioner(&store)
            .create_shard_witnessed(single)
            .map(|read| read.value().reach),
        Ok(Reach::Instance)
    );
    for other in [Reach::Shared, Reach::Attached] {
        let before = all_commits(&store);
        assert_eq!(
            provisioner(&store).create_shard_witnessed(ShardRecord {
                reach: other,
                ..single
            }),
            Err(ReconcileError::Conflict),
            "{other:?}"
        );
        assert_eq!(all_commits(&store), before);
    }
}

#[test]
fn create_shard_compares_the_range_it_finds_with_the_one_it_creates() {
    use crate::failover::identity::Split;
    use crate::failover::records::Follow;
    let led = |count| ShardRecord {
        follow: Some(Follow {
            leader: sid(),
            range: Split::new(count, 0).unwrap(),
            under: 0,
        }),
        ..empty()
    };
    let _split = crate::host::plan::SplitVolumes::admitted();
    let records = [empty(), led(2), led(3)];
    for (found, held) in records.iter().enumerate() {
        let store = Shared::new();
        provisioner(&store).create_shard_witnessed(*held).unwrap();
        let before = all_commits(&store);
        for (asked, record) in records.iter().enumerate() {
            let answer = provisioner(&store).create_shard_witnessed(*record);
            let expected = match found == asked {
                true => Ok(held.follow),
                false => Err(ReconcileError::Conflict),
            };
            assert_eq!(answer.map(|read| read.value().follow), expected);
        }
        assert_eq!(all_commits(&store), before);
    }
}

#[test]
fn create_shard_over_an_absent_record_writes_no_single_reach_record() {
    for reach in SINGLE {
        let store = Shared::new();
        let recorder = Recorder::new(&store);
        let single = ShardRecord { reach, ..empty() };
        assert_eq!(
            recorded(&recorder).create_shard_witnessed(single).map(drop),
            Err(ReconcileError::Store(StoreError::Codec(
                CodecError::Version
            ))),
            "{reach:?}"
        );
        assert_eq!(recorder.take(), [Request::Read(Key::Shard(sid()))]);
        assert_eq!(all_commits(&store), 0, "{reach:?}");
    }
}

#[test]
fn create_shard_over_an_absent_record_writes_a_single_reach_record_at_generation_1() {
    use crate::net::ownership::ShardGeneration;
    for reach in SINGLE {
        let store = Shared::new();
        let single = ShardRecord {
            reach,
            generation: ShardGeneration::new(1).unwrap(),
            ..empty()
        };
        let created = provisioner(&store).create_shard_witnessed(single);
        assert_eq!(created.map(Read::into_value), Ok(single), "{reach:?}");
        let stored = store.0.borrow().current(&Key::Shard(sid())).cloned();
        let bytes = stored.expect("the created record").value;
        assert_eq!(
            u16::from_be_bytes([bytes[4], bytes[5]]),
            4,
            "{reach:?}: the record's version field"
        );
        assert_eq!(ShardRecord::decode(&bytes), Ok(single), "{reach:?}");
    }
}

#[test]
fn a_direct_create_refuses_a_single_reach_shard_before_the_issue_write_and_the_provider() {
    for reach in SINGLE {
        let store = world();
        bump(&store);
        let open = receipt_after(&store, 0);
        rewrite(&store, |record| ShardRecord { reach, ..record });
        let before = all_commits(&store);
        let mut provider = Provisioner::default();
        let recorder = Recorder::new(&store);
        let answer = recorded(&recorder).create_replacement(
            &StandbyGate::qualified(),
            sid(),
            0,
            &mut provider,
        );
        assert_eq!(
            answer.map(drop),
            Err(ReconcileError::SingleReach),
            "{reach:?}"
        );
        assert_eq!(
            recorder.take(),
            [
                Request::Read(Key::Replacement(sid())),
                Request::Read(Key::Shard(sid()))
            ],
            "{reach:?}"
        );
        assert_eq!(provider.calls, 0, "{reach:?}");
        assert_eq!(all_commits(&store), before, "{reach:?}");
        let held = client(&store)
            .read::<Receipt>(Key::Replacement(sid()))
            .unwrap();
        assert_eq!(held.value(), open.value(), "{reach:?}");
    }
}

#[test]
fn a_direct_create_beside_another_impaired_volume_latches_the_hold_ahead_of_its_shard_read() {
    for (reach, admitted) in [Reach::Shared, Reach::Instance, Reach::Attached]
        .into_iter()
        .flat_map(|reach| [(reach, false), (reach, true)])
    {
        let store = world();
        bump(&store);
        let open = receipt_after(&store, 0).into_value();
        assert!(!open.held && !open.released, "{reach:?}");
        rewrite(&store, |record| ShardRecord { reach, ..record });
        let before = all_commits(&store);
        let gate = StandbyGate::qualified();
        let mut provider = Provisioner::default();
        let recorder = Recorder::new(&store);
        let mut steps = recorded(&recorder);
        let answer = match admitted {
            true => {
                steps
                    .create_attempt(&gate, (open.request, open.attempt), 1, &mut provider)
                    .0
            }
            false => steps.create_replacement(&gate, sid(), 1, &mut provider),
        };
        assert_eq!(
            answer.map(drop),
            Err(ReconcileError::Held),
            "{reach:?} {admitted}"
        );
        let latched = Receipt { held: true, ..open };
        let requests: Vec<(bool, Key)> = (recorder.take().into_iter())
            .map(|request| match request {
                Request::Read(key) => (false, key),
                Request::Write(key, _) => (true, key),
                Request::Device(command) => panic!("a create sends no device command: {command}"),
            })
            .collect();
        assert_eq!(
            requests,
            [
                (false, Key::Replacement(sid())),
                (true, Key::Replacement(sid()))
            ],
            "{reach:?} {admitted}"
        );
        assert_eq!(provider.calls, 0, "{reach:?} {admitted}");
        assert_eq!(all_commits(&store), before + 1, "{reach:?} {admitted}");
        assert_eq!(stored_receipt(&store), latched, "{reach:?} {admitted}");
        assert_eq!(shard_held(&store).reach, reach, "{admitted}");
    }
}

#[test]
fn a_direct_create_over_a_held_receipt_returns_held_ahead_of_its_shard_read() {
    for (reach, admitted) in [Reach::Shared, Reach::Instance, Reach::Attached]
        .into_iter()
        .flat_map(|reach| [(reach, false), (reach, true)])
    {
        let store = world();
        bump(&store);
        let open = receipt_after(&store, 0).into_value();
        rewrite(&store, |record| ShardRecord { reach, ..record });
        let gate = StandbyGate::qualified();
        let mut provider = Provisioner::default();
        let latch = reconciler(&store).create_replacement(&gate, sid(), 1, &mut provider);
        assert_eq!(
            latch.map(drop),
            Err(ReconcileError::Held),
            "{reach:?} {admitted}"
        );
        let held = stored_receipt(&store);
        assert!(held.held, "{reach:?} {admitted}");
        let before = all_commits(&store);
        let recorder = Recorder::new(&store);
        let mut steps = recorded(&recorder);
        let answer = match admitted {
            true => {
                steps
                    .create_attempt(&gate, (open.request, open.attempt), 0, &mut provider)
                    .0
            }
            false => steps.create_replacement(&gate, sid(), 0, &mut provider),
        };
        assert_eq!(
            answer.map(drop),
            Err(ReconcileError::Held),
            "{reach:?} {admitted}"
        );
        assert_eq!(
            recorder.take(),
            [Request::Read(Key::Replacement(sid()))],
            "{reach:?} {admitted}"
        );
        assert_eq!(provider.calls, 0, "{reach:?} {admitted}");
        assert_eq!(all_commits(&store), before, "{reach:?} {admitted}");
        assert_eq!(stored_receipt(&store), held, "{reach:?} {admitted}");
    }
}

#[test]
fn a_direct_abandon_refuses_a_single_reach_shard_and_keeps_the_receipt() {
    let gate = StandbyGate::qualified();
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let store = world();
        bump(&store);
        receipt_after(&store, 0);
        let made = create(&store, &mut Provisioner::default()).unwrap();
        let observed = stored_receipt(&store);
        let witness = retired(&store, made.value().volume);
        rewrite(&store, |record| ShardRecord { reach, ..record });
        let before = all_commits(&store);
        let recorder = Recorder::new(&store);
        let answer = recorded(&recorder).abandon(&gate, sid(), &observed, &witness, 0, false);
        let requests = recorder.take();
        if reach == Reach::Shared {
            let next = answer.unwrap();
            assert_eq!((next.value().attempt, next.value().phase), (2, Phase::Open));
            assert_eq!(all_commits(&store), before + 1);
            continue;
        }
        assert_eq!(answer, Err(ReconcileError::SingleReach), "{reach:?}");
        assert_eq!(
            requests,
            [
                Request::Read(Key::Replacement(sid())),
                Request::Read(Key::Shard(sid()))
            ],
            "{reach:?}"
        );
        assert_eq!(all_commits(&store), before, "{reach:?}");
        assert_eq!(stored_receipt(&store), observed, "{reach:?}");
    }
}

#[test]
fn release_refuses_a_single_reach_shard_behind_its_shard_read_and_keeps_the_census() {
    use crate::failover::standbys::Entry;
    let gate = StandbyGate::qualified();
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let store = activated();
        bump(&store);
        let slot = slot_for(&store, SPARE);
        bump(&store);
        rewrite(&store, |record| ShardRecord { reach, ..record });
        let held = Entry {
            target: slot.target(),
            host: slot.host(),
        };
        let before = all_commits(&store);
        let recorder = Recorder::new(&store);
        let answer =
            recorded(&recorder).release(&gate, ZONE, sid(), held, |_, _, _| true, |_, _, _| false);
        let requests = recorder.take();
        if reach == Reach::Shared {
            assert_eq!(answer, Ok(false));
            assert_eq!(all_commits(&store), before + 1);
            continue;
        }
        assert_eq!(answer, Err(ReconcileError::SingleReach), "{reach:?}");
        let reads = [
            Request::Read(Key::Standbys(ZONE)),
            Request::Read(Key::Shard(sid())),
        ];
        assert_eq!(requests, reads, "{reach:?}");
        assert_eq!(all_commits(&store), before, "{reach:?}");
    }
}

#[test]
fn a_direct_end_of_an_attach_refuses_a_single_reach_shard_behind_its_shard_read() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let store = standby_world(&[SPARE], &[SPARE]);
        let seq = latest_seq(&store, SPARE);
        rewrite(&store, |record| ShardRecord { reach, ..record });
        let before = all_commits(&store);
        let held = stored_volume(&store, active);
        let recorder = Recorder::new(&store);
        let answer = recorded(&recorder).end_attach(&gate, sid(), active, host(SPARE), seq);
        let requests = recorder.take();
        if reach == Reach::Shared {
            assert!(!answer.unwrap().named());
            assert_eq!(all_commits(&store), before + 2);
            assert_eq!(stored_volume(&store, active), ended(&held, SPARE));
            continue;
        }
        assert_eq!(
            answer.map(drop),
            Err(ReconcileError::SingleReach),
            "{reach:?}"
        );
        let reads = [Key::Volume(active), Key::Shard(sid())].map(Request::Read);
        assert_eq!(requests, reads, "{reach:?}");
        assert_eq!(all_commits(&store), before, "{reach:?}");
        assert_eq!(stored_volume(&store, active), held, "{reach:?}");
    }
}

/// END-BINDS under each reach: the end that takes an instance to bind refuses a record of `Instance` or
/// `Attached` reach as the plain end does, behind its shard read, with an instance to bind and with none. At
/// `Shared` reach it ends an entry that binds its own instance as it stands, whatever it is handed.
#[test]
fn an_end_that_binds_refuses_a_single_reach_shard_behind_its_shard_read() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let own = crate::failover::sim::instance_of_host(host(SPARE));
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        for lookup in [None, Some(own)] {
            let store = standby_world(&[SPARE], &[SPARE]);
            let seq = latest_seq(&store, SPARE);
            rewrite(&store, |record| ShardRecord { reach, ..record });
            let before = all_commits(&store);
            let held = stored_volume(&store, active);
            let recorder = Recorder::new(&store);
            let answer = recorded(&recorder).end_attach_bound(
                &gate,
                ZONE,
                sid(),
                active,
                host(SPARE),
                seq,
                &row(host(SPARE), lookup),
                &[],
                &[],
                crate::failover::reconcile::Judged::Exempt,
            );
            let requests = recorder.take();
            let context = format!("{reach:?} {lookup:?}");
            if reach == Reach::Shared {
                assert!(!answer.unwrap().named(), "{context}");
                assert_eq!(all_commits(&store), before + 2, "{context}");
                assert_eq!(
                    stored_volume(&store, active),
                    ended(&held, SPARE),
                    "{context}"
                );
                continue;
            }
            assert_eq!(
                answer.map(drop),
                Err(ReconcileError::SingleReach),
                "{context}"
            );
            let reads = [Key::Volume(active), Key::Shard(sid())].map(Request::Read);
            assert_eq!(requests, reads, "{context}");
            assert_eq!(all_commits(&store), before, "{context}");
            assert_eq!(stored_volume(&store, active), held, "{context}");
        }
    }
}

#[test]
fn an_end_beside_a_single_reach_shard_refuses_ahead_of_the_volume_and_attempt_conflicts() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        for (unattempted, volume) in [(false, vol("vol-0b")), (true, active)] {
            let store = match unattempted {
                true => activated(),
                false => standby_world(&[SPARE], &[SPARE]),
            };
            let seq = latest_seq(&store, SPARE);
            rewrite(&store, |record| ShardRecord { reach, ..record });
            assert_eq!(shard_held(&store).attempts == 0, unattempted);
            let before = all_commits(&store);
            let recorder = Recorder::new(&store);
            let answer = recorded(&recorder).end_attach(&gate, sid(), volume, host(SPARE), seq);
            let refusal = match reach {
                Reach::Shared => ReconcileError::Conflict,
                Reach::Instance | Reach::Attached => ReconcileError::SingleReach,
            };
            let context = format!("{reach:?} E = 0 {unattempted}");
            assert_eq!(answer.map(drop), Err(refusal), "{context}");
            assert_eq!(
                recorder.take(),
                [Key::Volume(volume), Key::Shard(sid())].map(Request::Read),
                "{context}"
            );
            assert_eq!(all_commits(&store), before, "{context}");
        }
    }
}

#[test]
fn an_admitted_create_refuses_a_single_reach_shard_before_the_issue_write_and_the_provider() {
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let store = world();
        bump(&store);
        let open = receipt_after(&store, 0).into_value();
        rewrite(&store, |record| ShardRecord { reach, ..record });
        let before = all_commits(&store);
        let mut provider = Provisioner::default();
        let recorder = Recorder::new(&store);
        let (answer, _) = recorded(&recorder).create_attempt(
            &StandbyGate::qualified(),
            (open.request, open.attempt),
            0,
            &mut provider,
        );
        let requests = recorder.take();
        let reads = [
            Request::Read(Key::Replacement(sid())),
            Request::Read(Key::Shard(sid())),
        ];
        if reach == Reach::Shared {
            answer.unwrap();
            assert_eq!(requests[..2], reads);
            assert_eq!(provider.calls, 1);
            assert!(stored_receipt(&store).phase.volume().is_some());
            continue;
        }
        assert_eq!(
            answer.map(drop),
            Err(ReconcileError::SingleReach),
            "{reach:?}"
        );
        assert_eq!(requests, reads, "{reach:?}");
        assert_eq!(provider.calls, 0, "{reach:?}");
        assert_eq!(all_commits(&store), before, "{reach:?}");
        assert_eq!(stored_receipt(&store), open, "{reach:?}");
    }
}

/// A store whose active volume holds host `SPARE`'s entry ended with its pair dropped, or gone, with the detach
/// witness of the ended entry, and the shard record rewritten to `reach`.
fn reclaimed(reach: Reach, gone: bool) -> (Shared, Detachable) {
    let store = standby_world(&[SPARE], &[SPARE]);
    let seq = latest_seq(&store, SPARE);
    reconciler(&store)
        .end_attach(
            &StandbyGate::qualified(),
            sid(),
            record().active,
            host(SPARE),
            seq,
        )
        .unwrap();
    drop_ended_pair(&store, SPARE);
    let witness = reconciler(&store)
        .detachable(
            ZONE,
            &shard_held(&store),
            record().active,
            host(SPARE),
            &[],
            &[],
        )
        .unwrap();
    if gone {
        detach_and_release(&store, SPARE);
    }
    rewrite(&store, |record| ShardRecord { reach, ..record });
    (store, witness)
}

fn settled_listings(store: &Shared, witness: &Detachable) -> Vec<String> {
    let detached = witness.instance().as_str().to_owned();
    (attached_now(store).into_iter())
        .filter(|listed| *listed != detached)
        .collect()
}

#[test]
fn each_reclaim_step_refuses_a_single_reach_shard_with_no_store_request() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let reads = [Request::Read(Key::Volume(active))];
    for gone in [false, true] {
        for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
            let context = format!("{reach:?} gone {gone}");
            let single = reach != Reach::Shared;
            let (store, witness) = reclaimed(reach, gone);
            let held = stored_volume(&store, active);
            let before = all_commits(&store);

            let recorder = Recorder::new(&store);
            let detach = recorded(&recorder).detachable(
                ZONE,
                &shard_held(&store),
                active,
                host(SPARE),
                &[],
                &[],
            );
            let expected = match (single, gone) {
                (true, _) => Err(ReconcileError::SingleReach),
                (false, true) => Err(ReconcileError::Conflict),
                (false, false) => Ok(()),
            };
            assert_eq!(detach.map(drop), expected, "detachable {context}");
            let requests = recorder.take();
            assert_eq!(
                requests,
                reads[..1 - usize::from(single)],
                "detachable {context}"
            );

            let recorder = Recorder::new(&store);
            let relist = recorded(&recorder).relisted(
                ZONE,
                &shard_held(&store),
                active,
                host(SPARE),
                &[],
                &[],
                &[],
            );
            let expected = match (single, gone) {
                (true, _) => Err(ReconcileError::SingleReach),
                (false, true) => Ok(()),
                (false, false) => Err(ReconcileError::Conflict),
            };
            assert_eq!(relist.map(drop), expected, "relisted {context}");
            let requests = recorder.take();
            assert_eq!(
                requests,
                reads[..1 - usize::from(single)],
                "relisted {context}"
            );

            let clean = settled_listings(&store, &witness);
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
            let recorder = Recorder::new(&store);
            let release = recorded(&recorder).release_attach(
                &gate,
                &shard_held(&store),
                shard_held(&store).standby,
                &witness,
                &listings,
                SETTLE,
                &[],
                &[],
                || Err(crate::failover::attachments::Unlisted),
            );
            let requests = recorder.take();
            if single {
                assert_eq!(
                    release,
                    Err(ReconcileError::SingleReach),
                    "release {context}"
                );
                assert_eq!(requests, [], "release {context}");
                assert_eq!(all_commits(&store), before, "{context}");
                assert_eq!(stored_volume(&store, active), held, "{context}");
                continue;
            }
            assert_eq!(release, Ok(()), "release {context}");
            assert_eq!(requests[..1], reads, "release {context}");
            assert_eq!(
                all_commits(&store),
                before + usize::from(!gone),
                "release {context}"
            );
            let kind = stored_volume(&store, active)
                .latest(host(SPARE))
                .map(|(_, event)| event.kind);
            assert_eq!(kind, Some(EventKind::Gone), "release {context}");
        }
    }
}

#[test]
fn a_reach_that_changes_behind_the_standby_write_returns_no_witness_and_no_single_reach() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let spare = crate::failover::sim::instance_of_host(host(SPARE));
    let holder = Holder {
        volume: active,
        host: host(SPARE),
        instance: spare,
    };
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let hook_on = |store: &Shared| {
            let racing = store.clone();
            hooked(store, Key::Volume(active), Point::AfterWrite, move || {
                if reach != Reach::Shared {
                    rewrite(&racing, |record| ShardRecord { reach, ..record });
                }
            })
        };
        let store = standby_world(&[], &[]);
        let before = commits(&store, Key::Volume(active));
        let mut steps = Reconciler::new(
            Client::open(AsReconciler(hook_on(&store)), MemLog::default()).unwrap(),
        );
        let binding = crate::failover::sim::binding(host(SPARE));
        let standby =
            steps.record_standby(&gate, sid(), active, host(SPARE), ERA, &wide(), &binding);
        assert_eq!(
            commits(&store, Key::Volume(active)),
            before + 1,
            "{reach:?}"
        );
        let store = standby_world(&[SPARE], &[]);
        let before = commits(&store, Key::Volume(active));
        let mut host_client = Client::open(hook_on(&store), MemLog::default()).unwrap();
        let enrolled = enroll_standby(&gate, sid(), &holder, &wide(), &mut host_client, |key| {
            let exhid = crate::failover::evidence_tests::exhid(SPARE as u8);
            Ok(standby_record(
                holder.instance.as_str(),
                Pair { exhid, key },
            ))
        });
        assert_eq!(
            commits(&store, Key::Volume(active)),
            before + 1,
            "{reach:?}"
        );
        if reach == Reach::Shared {
            assert!(
                standby.is_ok() && enrolled.is_ok(),
                "the Shared twin returns both witnesses"
            );
            continue;
        }
        assert_eq!(
            standby.map(drop),
            Err(ReconcileError::Conflict),
            "{reach:?}"
        );
        assert_eq!(enrolled.map(drop), Err(StandbyRefusal::Tenure), "{reach:?}");
    }
}

#[test]
fn each_retirement_refuses_a_shard_record_of_format_5_or_6_before_its_volume_or_receipt_write() {
    let _narrow = crate::storage::store_tests::narrow_writer();
    use crate::storage::store_tests::ending_at;
    const NARROW_END: u64 = 0xFFFF_FFFF;
    for (end, named, format) in [
        (NARROW_END, None, 2),
        (NARROW_END + 1, None, 5),
        (NARROW_END + 1, Some(host(SPARE + 1)), 6),
    ] {
        let (store, _) = spared();
        let mut reconciler = reconciler(&store);
        attach(&mut reconciler, vol("vol-0e"), 15);
        rewrite(&store, |record| ShardRecord {
            standby: named,
            ..ending_at(record, end)
        });
        let stored_format = store.0.borrow().current(&Key::Shard(sid())).unwrap().value[5];
        assert_eq!(stored_format, format);
        let target = Target::of(&stored(&store).1);
        let before = all_commits(&store);
        let active = reconciler.retire(sid(), record().active).map(drop);
        let refusal = match format {
            2 => ReconcileError::Named,
            _ => ReconcileError::Conflict,
        };
        assert_eq!(active, Err(refusal), "format {format}");
        let displaced = reconciler.retire(sid(), vol("vol-0e")).map(drop);
        let after_displaced = all_commits(&store);
        let request = drop_request(sid(), vol("vol-0b"), target);
        let spare = reconciler.retire_spare(sid(), &request).map(drop);
        let after_spare = all_commits(&store);
        match format {
            2 => {
                assert_eq!((displaced, spare), (Ok(()), Ok(())));
                assert!(after_displaced > before && after_spare > after_displaced);
            }
            _ => {
                assert_eq!(displaced, Err(ReconcileError::Conflict), "format {format}");
                assert_eq!(spare, Err(ReconcileError::Conflict), "format {format}");
                assert_eq!(
                    (after_displaced, after_spare),
                    (before, before),
                    "format {format}"
                );
            }
        }
    }
}
