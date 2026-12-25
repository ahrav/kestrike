use super::unheld_park::{fired, sealed, watched};
use super::*;
use crate::bind::authority_tests::{marker_path, owner_records, owner_setup};
use crate::bind::record_step::{RecordStep, Scripted, scripted_run};
use crate::failover::records::RecordedPair;
use crate::failover::report::{RecoveryCheck, RecoveryNext, RecoveryOutcome, StoreClass};
use crate::failover::restart::{Local, LocalSource};
use crate::failover::retire::{Admitted, Stale};
use crate::storage::store_tests::client;

/// Each store request as `(write, key)`, in issue order.
fn keyed(requests: &[Request]) -> Vec<(bool, Key)> {
    let key = |request: &Request| match request {
        Request::Read(key) => (false, *key),
        Request::Write(key, _) => (true, *key),
        Request::Device(name) => panic!("the store recorder holds the device command {name}"),
    };
    requests.iter().map(key).collect()
}

type Labels = (
    Option<RecoveryKind>,
    Option<RecoveryOutcome>,
    Option<RecoveryCheck>,
    Option<RecoveryNext>,
    Option<StoreClass>,
);

fn labels(status: &RecoveryStatus) -> Labels {
    let part = status.recovery(0);
    (part.kind, part.outcome, part.check, part.next, part.store)
}

const PARK_PERIODS: u32 = 70;
const _: () = assert!(PARK_PERIODS as u64 * STATUS_US > RESTART_GRACE_US + STALE_US);

#[test]
fn today_a_first_acquisition_whose_bump_answer_is_lost_whose_marker_write_fails_and_whose_bump_then_commits_ends_parked_with_no_local_record_a_stale_request_and_no_report_entry()
 {
    use RecordStep as Step;
    let created = ShardRecord {
        spare: None,
        ..fresh_tests::shard_record(0)
    };
    let world = World {
        store: fresh_tests::store(created, fresh_tests::volume_record()),
        ..World::fresh()
    };
    let mut setup = owner_setup();
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let record_key = Key::Shard(shard);
    let link: &'static Link = Box::leak(Box::default());
    let (turn, turns) = watched(holder.host, &world.store, link);
    let turn = Rc::new(RefCell::new(turn));
    let authority_files = |setup: &crate::bind::authority_tests::Setup| {
        let mut names: Vec<String> = (std::fs::read_dir(&setup.state).unwrap())
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with("authority"))
            .collect();
        names.sort();
        names
    };
    assert_eq!(
        authority_files(&setup),
        ["authority"],
        "premise: the state directory holds the local record and no refusal marker"
    );

    // The first start's sixth store request is its bump: the role read and the sequence read the volume record
    // and the shard record, and the sequence writes its enrollment.
    for arm in [Arm::Pass; 5].into_iter().chain([Arm::Hold]) {
        world.store.schedule(arm);
    }
    let in_park = Rc::new(RefCell::new(Vec::new()));
    let (agent, store, seen) = (Rc::clone(&turn), world.store.clone(), Rc::clone(&in_park));
    let mut park = move || {
        (agent.borrow_mut())();
        let parked: Vec<Key> = (store.0.borrow().parked().iter())
            .map(|(key, _)| *key)
            .collect();
        seen.borrow_mut().push((shard_now(&store).attempts, parked));
        if seen.borrow().len() == 2 {
            let landed = store.release();
            assert!(
                matches!(landed[..], [Outcome::Committed(_)]),
                "today: the store commits the bump behind the refusal: {landed:?}"
            );
        }
    };
    let outcomes = [
        (Step::Create, Scripted::Pass),
        (Step::Create, Scripted::Errno(libc::ENOSPC)),
    ];
    let (first, reached) = scripted_run(
        &outcomes,
        |_| {},
        || {
            let drive = Drive {
                park: &mut park,
                park_periods: 3,
                ..Drive::plain()
            };
            incarnation_over(&world, link, drive, &mut owner_records(&setup))
        },
    );
    let full = Some(Scripted::Errno(libc::ENOSPC));
    assert_eq!(
        reached,
        [
            (Step::Create, Some(Scripted::Pass)),
            (Step::Write, None),
            (Step::FileSync, None),
            (Step::Link, None),
            (Step::Rename, None),
            (Step::DirectoryOpen, None),
            (Step::DirectorySync, None),
            (Step::Create, full),
            (Step::Unlink, None),
            (Step::DirectoryOpen, None),
            (Step::DirectorySync, None),
        ],
        "today: the local record's write passes, the marker's write fails at its create on a full disk, \
         and the retention removes the local record"
    );
    let read = Target::of(&created);
    let ending = (first.ending.as_ref()).expect("a fresh role runs its sequence");
    let check = fresh::Check::Retention {
        original: Box::new(fresh::Check::Bump(StoreError::Unknown)),
        error: AdmissionError::DurableWrite,
    };
    assert_eq!(
        (&ending.exit, &ending.open),
        (
            &Exit::Retire(read),
            &Opening::Refused(Cause::Fresh(check.clone()))
        ),
        "today: the first start asks for the volume's retirement at the E = 0 it read"
    );
    assert_eq!(
        open_lines(&first),
        [
            "open volume=vol-0123456789abcdef0 incarnation=3 refused fresh::Check::Retention \
          original=Bump(Unknown) error=DurableWrite"
        ],
        "today: the open line names the failed retention over the unknown bump and no tenure"
    );
    let fresh_labels = (
        Some(RecoveryKind::Fresh),
        Some(RecoveryOutcome::Refused),
        Some(RecoveryCheck::Retention),
        Some(RecoveryNext::Flip),
        Some(StoreClass::Unknown),
    );
    assert_eq!(labels(&first.status), fresh_labels);
    let volume_key = Key::Volume(holder.volume);
    let reads = [(false, volume_key), (false, record_key)];
    let writes = [(true, volume_key), (true, record_key)];
    assert_eq!(
        keyed(&first.before_stop),
        [&reads[..], &reads[..], &writes[..]].concat(),
        "today: the role read, the sequence's two reads, the enrollment write and the bump"
    );
    assert_eq!(
        *in_park.borrow(),
        [(0, vec![record_key]), (0, vec![record_key])],
        "today: in each period of the first start's park the record holds E = 0 and the store still \
         holds the bump"
    );
    assert_eq!(
        (&first.events[..], first.custody, ending.left.clone()),
        (
            &["told", "stop", "park", "park"][..],
            Some(Handed::Transport),
            Some(Exit::Rerun(Rerun::RoleChanged))
        ),
        "today: the park's role read behind the bump's commit reads the restart role and ends the process"
    );
    let landed = ShardRecord {
        attempts: 1,
        ..created
    };
    let request = fresh::Refused {
        check,
        flip: Some(read),
    };
    let request = request
        .retirement(holder.volume)
        .expect("today: the refusal asks for the active volume's retirement");
    assert_eq!(
        (request.admit(&created), request.admit(&landed)),
        (Ok(Admitted::Flip), Err(Stale::Target)),
        "today: the request names the read E = 0 alone, so the record the bump left at E = 1 refuses it \
         as stale"
    );
    assert_eq!(
        (owner_records(&setup).local(), authority_files(&setup)),
        (Err(Local::Absent), Vec::new()),
        "today: behind the first start the state directory holds neither the local record nor a marker"
    );

    setup.relock();
    let agent = Rc::clone(&turn);
    let mut park = move || (agent.borrow_mut())();
    let drive = Drive {
        run: run(3),
        park: &mut park,
        park_periods: PARK_PERIODS,
        ..Drive::plain()
    };
    let second = incarnation_over(&world, link, drive, &mut owner_records(&setup));
    let ending = (second.ending.as_ref()).expect("a restart role runs its sequence");
    let absent = restart::Check::Local(Local::Absent);
    assert_eq!(
        (&ending.exit, &ending.open, ending.left.clone()),
        (
            &Exit::Refused(Refusal::Restart(absent.clone())),
            &Opening::Refused(Cause::Restart(absent)),
            Some(Exit::Stopped)
        ),
        "today: the next start is a restart that finds no local record, asks for nothing and stays \
         parked until its process is stopped"
    );
    assert_eq!(
        open_lines(&second),
        [
            "open volume=vol-0123456789abcdef0 incarnation=4 refused restart::Check::Local local=Absent"
        ]
    );
    let restart_labels = (
        Some(RecoveryKind::Restart),
        Some(RecoveryOutcome::Refused),
        Some(RecoveryCheck::Local),
        Some(RecoveryNext::Stop),
        None,
    );
    assert_eq!(labels(&second.status), restart_labels);
    assert_eq!(
        (keyed(&second.before_stop), second.custody),
        ([&reads[..], &reads[..]].concat(), Some(Handed::Transport)),
        "today: the restart reads its role and its step-1 records and writes nothing"
    );

    let commits = {
        let store = world.store.0.borrow();
        let acknowledged = store.acknowledged(&record_key).to_vec();
        (store.commit_count(&record_key), acknowledged)
    };
    assert_eq!(
        (shard_now(&world.store), commits),
        (landed, (2, vec![1])),
        "today: the shard record ends at E = 1 with this host as owner, no checkpoint, no spare and no \
         standby, by a bump whose commit no client was told of"
    );
    let enrolled = RecordedPair {
        host: holder.host,
        pair: fresh_tests::local_record().pair(),
        attach: 0,
    };
    let volume = client(&world.store)
        .read::<VolumeRecord>(volume_key)
        .unwrap()
        .into_value();
    assert_eq!(
        volume,
        VolumeRecord {
            pairs: vec![enrolled],
            ..fresh_tests::volume_record()
        },
        "today: the volume record ends with the removed local record's pair enrolled for this host's \
         live attach, and holds nothing else of the first start"
    );
    assert_eq!(
        (owner_records(&setup).local(), authority_files(&setup)),
        (Err(Local::Absent), Vec::new()),
        "today: the state directory ends with neither the local record nor a marker"
    );
    assert!(
        commands(&world.registry).is_empty(),
        "today: neither start issued a device command, so the device holds no registration"
    );

    let retire = Status {
        ended: Some(Label::Retire),
        ..Status::idle(shard, holder.volume, run(2), Phase::Parked)
    };
    let starting = Status::idle(shard, holder.volume, run(3), Phase::Starting);
    let mut statuses = vec![vec![retire], vec![retire], vec![starting]];
    statuses.resize(2 + PARK_PERIODS as usize, Vec::new());
    let took: Vec<Vec<Status>> = (turns.borrow().iter())
        .map(|turn| turn.took.clone())
        .collect();
    assert_eq!(
        took, statuses,
        "today: the agent takes a parked status labelled retire with no entry and no target while the \
         request stands, then the restart's Starting status, then nothing"
    );
    assert!(
        turns.borrow().iter().all(|turn| turn.healthy),
        "today: the record names no standby, so the host's health bit stays true past the restart grace"
    );
    assert!(
        sealed(&turns).iter().all(Vec::is_empty),
        "today: no report of either start carries an entry for the shard"
    );
    assert_eq!(
        fired(&turns),
        BTreeMap::from([("producer-missing".to_owned(), ("ticket", 3))]),
        "today: the one report row that fires is the telemetry ticket for an owned role with no entry, \
         from the third report on"
    );
}
