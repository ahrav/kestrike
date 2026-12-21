use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::*;
use crate::failover::loss::{Decision, Evidence, single_reach};
use crate::failover::records::{
    EventKind, Label, LabelState, Reach, Record, TenureBinding, VolumeRecord,
};
use crate::failover::retire::Target;
use crate::failover::takeover::tests::{
    b_host, b_pair, holder_of, instance_of, lineage, rewrite, volume_now,
};
use crate::failover::zone_loop::evidence::InstanceState;
use crate::host::inputs_tests::inputs_of;
use crate::host::recover_tests::Identity;
use crate::host::renewal::Renewal;
use crate::host::serve::tests::{Wire, attachment, content, endpoint_on, inline, unread};
use crate::net::link::{Faults, network};
use crate::net::owner_tests::{collect, sourced_client};
use crate::net::{Outcome as Fetched, Releases, SessionState};
use crate::storage::store::{Key, Outcome, Store, Write};
use crate::storage::warm_sim::object_key;
use crate::storage::{EngineBudget, MetadataOutcome, Operation};

fn rewrite_volume(store: &Shared, edit: impl FnOnce(VolumeRecord) -> VolumeRecord) {
    let key = Key::Volume(volume_now(store).volume);
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let write = Write::Exact {
        expect: item.version,
        value: edit(VolumeRecord::decode(&item.value).unwrap()).encode(),
    };
    let mut raw = store.clone();
    let written = Store::write(&mut raw, &key, &write);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
}

fn committed_label(device: &Media) -> Option<Label> {
    let id = crate::storage::volume_fixture::root_formats(device, 4096)[0]
        .expect("the roots' format ID");
    Some(Label {
        state: LabelState::Committed,
        id,
    })
}

fn attached_scene() -> (Shared, Media) {
    let (store, device) = crate::host::serve::tests::warm_volume();
    let label = committed_label(&device);
    rewrite(&store, |record| ShardRecord {
        reach: Reach::Attached,
        spare: None,
        standby: None,
        label,
        binding: Some(TenureBinding {
            instance: inputs().holder().instance,
            execution: execution_bytes(),
        }),
        ..record
    });
    rewrite_volume(&store, |held| VolumeRecord {
        layout: held.layout,
        ..lineage(&[])
    });
    (store, device)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moved {
    Unrecorded,
    Unenrolled,
    BothLive,
    OwnerEnded,
    OwnerGone,
}

const MOVES: [Moved; 5] = [
    Moved::Unrecorded,
    Moved::Unenrolled,
    Moved::BothLive,
    Moved::OwnerEnded,
    Moved::OwnerGone,
];

fn record_move(store: &Shared, moved: Moved) {
    if moved == Moved::Unrecorded {
        return;
    }
    let owner = inputs().holder().host;
    rewrite_volume(store, |held| {
        let mut volume = VolumeRecord {
            layout: held.layout,
            ..lineage(&[(b_host(), b_pair())])
        };
        let entry = |volume: &mut VolumeRecord, kind| {
            let event = volume
                .events
                .iter_mut()
                .find(|event| event.host == owner)
                .expect("the owner's attach entry");
            event.kind = kind;
            event.instance = Some(instance_of(owner));
        };
        match moved {
            Moved::Unrecorded | Moved::BothLive => {}
            Moved::Unenrolled => volume.pairs.retain(|pair| pair.host != b_host()),
            Moved::OwnerEnded => entry(&mut volume, EventKind::Ended),
            Moved::OwnerGone => {
                entry(&mut volume, EventKind::Gone);
                volume.pairs.retain(|pair| pair.host != owner);
            }
        }
        volume
    });
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Ended {
    Tenure,
    Waits,
    Exit(Exit),
}

#[derive(Debug)]
struct Started {
    role: Role,
    ended: Ended,
    connected: bool,
    attempts: (u32, u32),
    owner: crate::failover::records::Host,
    bound: bool,
    commits: usize,
    sent: u64,
    live: Option<(crate::storage::Readiness, MetadataOutcome)>,
    unbrought: Option<Exit>,
    residents: usize,
    keys: usize,
    reads: usize,
    writes: usize,
    served: (usize, usize),
}

fn start(identity: Identity, local: bool, store: &Shared, device: &Media) -> Started {
    start_on(identity, (local, true), store, device)
}

fn start_on(
    identity: Identity,
    (local, attached): (bool, bool),
    store: &Shared,
    device: &Media,
) -> Started {
    use crate::failover::restart::tests::{commits, writes};
    let inputs = inputs_of(identity.host);
    let arena = arena_with(16, 9);
    let before = (shard_now(store).attempts, commits(store), writes(store));
    let (role, _, record) = survey(&mut client(store), shard(), inputs.holder()).unwrap();
    let pair = identity.pair;
    let (disk, control) = disk_over(device, Some(record.reach), pair);
    let connected = Rc::new(Cell::new(false));
    let reached = Rc::clone(&connected);
    let connect = crate::host::fencer::Admitted(move |_| {
        if !attached {
            return Err(crate::storage::device::connect::ConnectError::Attach(
                crate::storage::SpdkAttachError::Connect,
            ));
        }
        reached.set(true);
        Ok((disk, pair, compared()))
    });
    let log = fresh_tests::Log::default();
    let mut records = match local {
        true => fresh_tests::holding(&log, (identity.local)()),
        false => fresh_tests::records(&log),
    };
    let recovery = recovered_over(
        store,
        (role, record),
        (&inputs, &mut records),
        connect,
        &arena,
    );
    let (ended, tenure) = match recovery {
        Recovery::Tenure(tenure) => (Ended::Tenure, Some(*tenure)),
        Recovery::Ended(ended) => (Ended::Exit(ended.exit.clone()), None),
        Recovery::Waits => (Ended::Waits, None),
    };
    let storage = crate::storage::warm_sim::storage(1);
    let mut raw = client(store);
    let mut renewal = Renewal::new(&mut raw);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let link = crate::host::link::Link::default();
    let reader_wire = Wire::new();
    let reader_pool = reader_wire.pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (reader_end, owner_end, net) = network(64, 8384, 21, [Faults::default(); 2]);
    let reader = RefCell::new(sourced_client(
        0,
        &reader_pool,
        &releases,
        reader_end,
        Box::default(),
        |nonce: &mut [u8; 16]| {
            nonce[0] = 2;
            Ok(())
        },
    ));
    let turn = Cell::new(0_u64);
    let round = || {
        let now = turn.get() * 100;
        assert!(turn.get() < 20_000, "the tenure never ended");
        net.borrow_mut().advance(turn.get());
        let _ = reader.borrow_mut().poll(now);
        control.tick(64);
        turn.set(turn.get() + 1);
        now
    };
    let brought = tenure.map(|tenure| {
        let handover = crate::host::serve::Handover {
            holder: holder_of(identity.host),
            ..unread(&link)
        };
        inline(|| {
            crate::host::serve::bring_up(
                &gate,
                tenure,
                attachment(&storage),
                endpoint_on(&wire, &receive, owner_end),
                &mut budget,
                Some(&mut renewal),
                &round,
                handover,
            )
        })
    });
    let mut opened = (0, 0);
    let mut keys = 0;
    let (live, unbrought, residents) = match brought {
        None => (None, None, 0),
        Some(Err(unbrought)) => (None, Some(unbrought.exit.clone()), 0),
        Some(Ok(mut owner)) => {
            let live = (owner.readiness(), owner.volume_metadata_outcome());
            let residents = crate::storage::owner_fixture::residents(&storage);
            opened = (
                control.accepted(Operation::Read),
                control.accepted(Operation::Write),
            );
            reader.borrow_mut().session(turn.get() * 100);
            for (n, stored) in [(1, 1), (2, 0xee), (3, 3), (4, 4)] {
                while reader.borrow().state() != SessionState::Active {
                    owner.poll(round());
                }
                let id = (reader.borrow_mut())
                    .get(
                        object_key(n),
                        1 << 16,
                        1 << 20,
                        turn.get() * 100,
                        30_000_000,
                    )
                    .expect("an admitted GET");
                let mut bytes = Vec::new();
                let outcome = loop {
                    owner.poll(round());
                    let mut reader = reader.borrow_mut();
                    collect(&mut reader, id, &mut bytes);
                    if let Some(outcome) = reader.outcome(id) {
                        let _ = reader.retire(id);
                        break outcome;
                    }
                };
                keys += usize::from((outcome, bytes) == (Fetched::Complete, content(n, stored)));
            }
            (Some(live), None, residents)
        }
    };
    let after = shard_now(store);
    Started {
        role,
        ended,
        connected: connected.get(),
        attempts: (before.0, after.attempts),
        owner: after.owner,
        bound: (after.binding).is_some_and(|bound| bound.instance == inputs.holder().instance),
        commits: commits(store) - before.1,
        sent: writes(store) - before.2,
        live,
        unbrought,
        residents,
        keys,
        reads: opened.0,
        writes: opened.1,
        served: (
            control.accepted(Operation::Read) - opened.0,
            control.accepted(Operation::Write) - opened.1,
        ),
    }
}

fn moved_scene(moved: Moved, owner: Option<crate::failover::records::Host>) -> (Shared, Media) {
    let (store, device) = attached_scene();
    record_move(&store, moved);
    if let Some(owner) = owner {
        rewrite(&store, |record| ShardRecord { owner, ..record });
    }
    (store, device)
}

fn idle(started: &Started) -> bool {
    let requests = (started.commits, started.sent);
    let commands = (started.reads, started.writes);
    !started.connected && requests == (0, 0) && commands == (0, 0) && started.live.is_none()
}

#[test]
fn an_attached_volume_whose_owner_ended_is_retained_and_a_host_its_record_names_in_no_role_waits() {
    let (store, _) = attached_scene();
    let record = shard_now(&store);
    let binding = record.binding.expect("the scene's binding");
    for state in [InstanceState::Stopped, InstanceState::Terminated] {
        let ended = Evidence::instance(binding, state);
        let on_instance_storage = ShardRecord {
            reach: Reach::Instance,
            ..record
        };
        assert!(
            matches!(
                single_reach(&on_instance_storage, &ended),
                Decision::Provision(_)
            ),
            "premise: {state:?} is the loss of a device of instance reach"
        );
        assert_eq!(single_reach(&record, &ended), Decision::Retain, "{state:?}");
    }
    for moved in MOVES {
        for local in [true, false] {
            let (store, device) = moved_scene(moved, None);
            let before = shard_now(&store);
            let started = start(Identity::third(), local, &store, &device);
            let case = format!("{moved:?}, local record {local}: {started:?}");
            assert_eq!(
                (started.role, &started.ended),
                (Role::Unnamed, &Ended::Waits),
                "{case}"
            );
            assert!(idle(&started), "{case}");
            assert_eq!(shard_now(&store), before, "{case}");
        }
    }
}

#[test]
fn a_restart_by_the_host_an_attached_record_names_owner_loads_the_pool_its_former_owner_wrote() {
    use crate::storage::Readiness;
    let (store, device) = attached_scene();
    let own = start(Identity::owner(), true, &store, &device);
    assert_eq!(
        own.live,
        Some((Readiness::Live, MetadataOutcome::Open)),
        "premise: the pool loads under the host that wrote it"
    );
    assert!(own.residents > 0, "premise: the warm open restores entries");
    assert_eq!(
        own.keys, 4,
        "premise: the writing host serves each of the four keys whole"
    );
    for moved in [Moved::BothLive, Moved::OwnerEnded, Moved::OwnerGone] {
        let (store, device) = moved_scene(moved, Some(b_host()));
        let started = start(Identity::third(), true, &store, &device);
        let case = format!("{moved:?}: {started:?}");
        assert_eq!(
            (started.role, &started.ended),
            (Role::Restart, &Ended::Tenure),
            "{case}"
        );
        assert_eq!(started.attempts, (4, 5), "{case}");
        assert!(started.bound, "{case}: the bump binds the restarting host");
        assert_eq!(started.live, own.live, "{case}");
        assert_eq!(
            (started.residents, started.reads, started.writes),
            (own.residents, own.reads, 0),
            "{case}: the entries and the reads of the writing host's own restart"
        );
        assert_eq!(
            (started.keys, started.served),
            (own.keys, own.served),
            "{case}: each key read back whole, for the reads the writing host's GETs take"
        );
        let former = start(Identity::owner(), true, &store, &device);
        let case = format!("{moved:?}, the former owner: {former:?}");
        assert_eq!(
            (former.role, &former.ended),
            (Role::Unnamed, &Ended::Waits),
            "{case}"
        );
        assert!(idle(&former), "{case}");
    }
}

#[test]
fn a_named_owner_s_restart_refuses_before_its_connect_without_its_attach_entry_pair_or_local_record()
 {
    use crate::failover::restart::Local;
    use crate::failover::retire::Trigger;
    for (moved, local, check) in [
        (
            Moved::Unrecorded,
            true,
            SingleReachCheck::Volume(Trigger::Events),
        ),
        (
            Moved::Unenrolled,
            true,
            SingleReachCheck::Local(Local::Unenrolled),
        ),
        (
            Moved::OwnerEnded,
            false,
            SingleReachCheck::Local(Local::Absent),
        ),
    ] {
        let (store, device) = moved_scene(moved, Some(b_host()));
        let before = shard_now(&store);
        let started = start(Identity::third(), local, &store, &device);
        let case = format!("{moved:?}, local record {local}: {started:?}");
        let refused = Exit::Refused(crate::host::exit::Refusal::SingleReach(check));
        assert_eq!(
            (started.role, &started.ended),
            (Role::Restart, &Ended::Exit(refused)),
            "{case}"
        );
        assert!(idle(&started), "{case}");
        assert_eq!(shard_now(&store), before, "{case}");
    }
}

#[test]
fn a_named_owner_whose_connect_finds_no_volume_holds_at_the_record_s_tenure_with_no_bump() {
    let (store, device) = moved_scene(Moved::OwnerEnded, Some(b_host()));
    let before = shard_now(&store);
    let started = start_on(Identity::third(), (true, false), &store, &device);
    let held = Exit::Held {
        recovery: Target::of(&before),
    };
    assert_eq!(
        (started.role, &started.ended),
        (Role::Restart, &Ended::Exit(held)),
        "{started:?}"
    );
    assert!(idle(&started), "{started:?}");
    assert_eq!(shard_now(&store), before, "{started:?}");
    let attached = start(Identity::third(), true, &store, &device);
    assert_eq!(attached.ended, Ended::Tenure, "{attached:?}");
    assert_eq!(attached.attempts, (4, 5), "{attached:?}");
}

fn line(case: &str, host: &str, local: bool, started: &Started) {
    println!(
        "OUTSIDE move case={case} host={host} local_record={local} role={:?} ended={:?} connected={} \
         E={}->{} owner={:?} binds_this_host={} commits={} writes_sent={} live={:?} unbrought={:?} \
         residents={} keys_read_back={} device_reads={} device_writes={} gets_reads={} gets_writes={}",
        started.role,
        started.ended,
        started.connected,
        started.attempts.0,
        started.attempts.1,
        started.owner,
        started.bound,
        started.commits,
        started.sent,
        started.live,
        started.unbrought,
        started.residents,
        started.keys,
        started.reads,
        started.writes,
        started.served.0,
        started.served.1
    );
}

#[test]
fn outside_probe_a_replacement_host_over_an_attached_volume() {
    if std::env::var_os("OUTSIDE_MOVE").is_none() {
        return;
    }
    let (store, device) = attached_scene();
    let own = start(Identity::owner(), true, &store, &device);
    line("own-host", "A", true, &own);
    for named in [None, Some(b_host())] {
        for moved in MOVES {
            for local in [true, false] {
                let (store, device) = moved_scene(moved, named);
                let case = match named {
                    None => format!("as-it-stands/{moved:?}"),
                    Some(_) => format!("owner-named-b/{moved:?}"),
                };
                let first = start(Identity::third(), local, &store, &device);
                line(&case, "B", local, &first);
                if named.is_none() {
                    continue;
                }
                let former = start(Identity::owner(), true, &store, &device);
                line(&format!("{case}/former-owner-starts"), "A", true, &former);
                let again = start(Identity::third(), local, &store, &device);
                line(&format!("{case}/b-restarts"), "B", local, &again);
                let (store, device) = moved_scene(moved, named);
                let absent = start_on(Identity::third(), (local, false), &store, &device);
                line(&format!("{case}/volume-not-attached"), "B", local, &absent);
            }
        }
    }
    let (store, _) = attached_scene();
    let said = |decision: Decision| match decision {
        Decision::Retain => "retain".to_owned(),
        Decision::Provision(request) => format!("provision g={}", request.generation.get()),
        Decision::Hold(_) => "hold".to_owned(),
    };
    for reach in [Reach::Instance, Reach::Attached] {
        let record = ShardRecord {
            reach,
            ..shard_now(&store)
        };
        let binding = record.binding.expect("the scene's binding");
        for state in [
            InstanceState::Pending,
            InstanceState::Running,
            InstanceState::Stopping,
            InstanceState::Stopped,
            InstanceState::ShuttingDown,
            InstanceState::Terminated,
        ] {
            let decision = single_reach(&record, &Evidence::instance(binding, state));
            println!(
                "OUTSIDE loss reach={reach:?} evidence=instance:{state:?} decision={}",
                said(decision)
            );
        }
        for outcome in [MetadataOutcome::BlankDevice, MetadataOutcome::OtherDevice] {
            let evidence = Evidence::opened(outcome, record.label, Target::of(&record))
                .expect("a foreign outcome");
            println!(
                "OUTSIDE loss reach={reach:?} evidence=opened:{outcome:?} decision={}",
                said(single_reach(&record, &evidence))
            );
        }
    }
}

#[test]
fn outside_probe_the_takeover_s_record_write_under_an_attached_record() {
    if std::env::var_os("OUTSIDE_MOVE").is_none() {
        return;
    }
    use crate::failover::takeover::tests::c_host;
    let (store, device) = crate::host::serve::tests::warm_volume();
    let label = committed_label(&device);
    rewrite(&store, |record| {
        let taken = crate::failover::flip::taken_over(&record, Target::of(&record), c_host())
            .expect("the record names C its standby");
        ShardRecord {
            reach: Reach::Attached,
            spare: None,
            label,
            binding: Some(TenureBinding {
                instance: inputs().holder().instance,
                execution: execution_bytes(),
            }),
            ..taken
        }
    });
    let taken = start(Identity::standby(), true, &store, &device);
    line("takeover-write", "C", true, &taken);
    let former = start(Identity::owner(), true, &store, &device);
    line("takeover-write/former-owner-starts", "A", true, &former);
}
