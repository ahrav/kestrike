//! When an Instance-reach shard record's chain ends at `LSN_LIMIT + 1`, a restart under a committed label opens warm,
//! and its open returns `WriteRefused::Spent`.

use super::{World, key, no_instance, rise, shard_now, start_up, turn_up, warm_tenure};
use crate::failover::records::{Label, LabelState, Reach, ShardRecord};
use crate::host::duties::capture_tests::replaced;
use crate::host::duties::{Duties, Records};
use crate::host::lane::Lane;
use crate::host::recover_reach_tests::{recovered, tenure};
use crate::host::renewal::Renewal;
use crate::host::serve::Rising;
use crate::host::serve::tests::{Wire, attachment, endpoint_on, inline};
use crate::host::{Exit, HostGate};
use crate::net::link::{Faults, network};
use crate::net::owner_tests::{collect, sourced_client};
use crate::net::{Outcome as Fetched, Releases, RequestId, SessionState};
use crate::storage::checkpoint::WriteRefused;
use crate::storage::device::sim::Media;
use crate::storage::gate_fixture::arena_with;
use crate::storage::owner_fixture::{reserve_at, residents};
use crate::storage::page_coverage::Interval;
use crate::storage::store_tests::client;
use crate::storage::warm_sim::{object_key, storage};
use crate::storage::{
    CacheVersion, EngineBudget, FillPublishError, FormatId, InvalidateError, Labeled, Readiness,
    SuffixShort, WorkBudget,
};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Seen {
    readiness: Readiness,
    residents: usize,
    pub(super) format: Option<FormatId>,
    opens: Vec<Result<bool, WriteRefused>>,
    stopped: bool,
    spent: bool,
    rolls: (Option<bool>, Option<bool>, Option<bool>),
    entry_spent: Option<bool>,
    fill: Option<Result<(), FillPublishError>>,
    invalidate: Option<Result<(), InvalidateError>>,
    /// The `invalidate_interval` result for object 9, a key outside the warm load's residents.
    absent: Option<Result<(), InvalidateError>>,
    direct: Option<Result<(), InvalidateError>>,
    wire_sent: Option<bool>,
    invalidated: bool,
    held: usize,
    served: Vec<(u8, Fetched, Vec<u8>)>,
    /// The shard record's, the volume record's and the coverage pages' commits from the open's stop to the run's end.
    writes: usize,
    attempts: u32,
    exit: Option<Exit>,
}

fn commits(world: &World) -> usize {
    let volume = crate::storage::store::Key::Volume(shard_now(&world.store).1.active);
    let paged = crate::host::duties::spent_tests::page_commits(&world.store);
    let store = world.store.0.borrow();
    store.commit_count(&key()) + store.commit_count(&volume) + paged
}

/// The owner reaches `Live` after a restart over `world`. With `serving` enabled, serving duties run beside the
/// owner's turns, and the run tries four operations after the open stops: a FILL of object 9, an INVALIDATE of object
/// 1, and an INVALIDATE of object 9 through both `invalidate_interval` and the wire.
pub(super) fn spent_incarnation(world: &World, serving: bool) -> Seen {
    let arena = arena_with(16, 9);
    let (tenure, control) = if serving {
        let media = world.media.as_ref().expect("a warm world");
        let (recovery, control) = recovered(&world.store, (media, true), &arena);
        (tenure(recovery), control)
    } else {
        let (mut tenure, control) = warm_tenure(world, &arena);
        tenure.authority = tenure.authority.labeled(Labeled::Shared);
        let bumped = client(&world.store).read::<ShardRecord>(key());
        let bumped = bumped.expect("the bumped record");
        tenure.enrolled = Some(crate::host::recover::Enrollment::planted(bumped));
        (tenure, control)
    };
    let at = std::cell::Cell::new(0_u64);
    let tick = || {
        at.set(at.get() + 100);
        control.tick(64);
        at.get()
    };
    let mut records = world.client();
    let mut renewal = Renewal::new(&mut records);
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let client_wire = Wire::new();
    let client_pool = client_wire.pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 21, [Faults::default(); 2]);
    let nonce = |nonce: &mut [u8; 16]| {
        nonce[0] = 2;
        Ok(())
    };
    let mut getter = sourced_client(
        0,
        &client_pool,
        &releases,
        client_end,
        Box::default(),
        nonce,
    );
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage),
        endpoint_on(&wire, &receive, owner_end),
        &mut budget,
        Some(&mut renewal),
    );
    let mut owner =
        started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
    inline(|| {
        if serving {
            for _ in 0..4_000 {
                match turn_up(&gate, &mut owner, Some(&mut renewal), tick) {
                    Rising::Initializing => {}
                    Rising::Live => break,
                    Rising::Short(exit) => panic!("the bring-up ended {exit:?}"),
                }
            }
        } else {
            rise(&mut owner, &control, &gate, &mut renewal, world);
        }
        let (readiness, residents) = (owner.readiness(), residents(&storage));
        let format = owner.volume_format_id();
        let mut seen = Seen {
            readiness,
            residents,
            format,
            opens: Vec::new(),
            stopped: false,
            spent: false,
            rolls: (None, None, None),
            entry_spent: None,
            fill: None,
            invalidate: None,
            absent: None,
            direct: None,
            wire_sent: None,
            invalidated: false,
            held: 0,
            served: Vec::new(),
            writes: 0,
            attempts: shard_now(&world.store).1.attempts,
            exit: None,
        };
        if !serving {
            return seen;
        }
        let records = Records {
            holder: crate::failover::poll::Holder {
                volume: owner.tenure().active(),
                ..crate::failover::fresh::tests::holder()
            },
            instance: &no_instance,
        };
        let lane = Lane::inline(world.client(), owner.storage());
        let gates = (&gate, crate::failover::reconcile::StandbyGate::qualified());
        let bounds = crate::host::lane::tests::bounds();
        let periods = crate::host::duties::tests::periods();
        let mut duties = Duties::new(gates, lane, records, None, bounds, periods);
        let (mut stopped_at, mut at_stop, mut filling) = (None, 0, None);
        let mut sent: Option<(u8, RequestId, Vec<u8>)> = None;
        getter.session(at.get());
        for step in 0..8_000 {
            let now = tick();
            net.borrow_mut().advance(step);
            getter.poll(now);
            turn_up(&gate, &mut owner, Some(&mut renewal), || now);
            owner.poll(now);
            if stopped_at.is_some() {
                seen.held = seen.held.max(owner.held_invalidations());
            }
            seen.invalidated |= getter.take_invalidated().is_some();
            let active = getter.state() == SessionState::Active;
            if active && seen.invalidate.is_some() && seen.wire_sent.is_none() {
                let (low, high) = crate::host::duties::spent_tests::ABSENT;
                seen.wire_sent = Some(getter.invalidate(object_key(9), low, high).is_ok());
            }
            if active && seen.invalidate.is_some() && sent.is_none() && seen.served.len() < 4 {
                let n = [1, 2, 3, 9][seen.served.len()];
                let id = getter.get(object_key(n), 1 << 16, 1 << 20, now, 30_000_000);
                sent = Some((n, id.expect("an admitted GET"), Vec::new()));
            }
            if let Some((n, id, bytes)) = sent.as_mut() {
                collect(&mut getter, *id, bytes);
                if let Some(outcome) = getter.outcome(*id) {
                    let _ = getter.retire(*id);
                    seen.served.push((*n, outcome, std::mem::take(bytes)));
                    sent = None;
                }
            }
            seen.exit = duties.turn(&mut owner, now);
            if seen.exit.is_some() {
                break;
            }
            if duties.open() == crate::host::duties::Open::Stopped && stopped_at.is_none() {
                (stopped_at, at_stop) = (Some(step), commits(world));
            }
            let Some(stop) = stopped_at else {
                continue;
            };
            let mut work = WorkBudget::new(1 << 20);
            if seen.fill.is_none() {
                if filling.is_none() {
                    let fill = reserve_at(&storage, &object_key(9), CacheVersion(0), 4, 40);
                    filling = Some((fill.expect("a FILL reserves while the log is closed"), 0));
                }
                let payload = crate::host::serve::tests::content(9, 9);
                let (fill, taken) = filling.as_mut().expect("a FILL in flight");
                if !owner.fill_progress(fill).is_ready() {
                    let mut io = WorkBudget::with_io(0, usize::MAX, usize::MAX);
                    if let Ok(more) = owner.receive_fill(fill, &payload[*taken..], &mut io) {
                        *taken += more;
                    }
                } else if let Some((fill, _)) = filling.take() {
                    seen.fill = Some(owner.publish_fill(fill, u64::MAX, 2, &mut work).map(drop));
                }
            } else if seen.invalidate.is_none() {
                let refused = owner.invalidate(&object_key(1), 4, &mut work);
                seen.invalidate = Some(refused.map(drop));
                let direct = owner.invalidate(&object_key(9), 4, &mut work);
                seen.direct = Some(direct.map(drop));
                let (low, high) = crate::host::duties::spent_tests::ABSENT;
                let interval = Interval::new(CacheVersion(low), CacheVersion(high));
                let interval = interval.expect("an ordered interval");
                let refused = owner.invalidate_interval(&object_key(9), interval, 4, &mut work);
                seen.absent = Some(refused.map(drop));
            }
            seen.held = seen.held.max(owner.held_invalidations());
            let entry = owner.report_entry(now, &duties.observed());
            seen.entry_spent = entry.map(|entry| entry.spent);
            let wired = seen.wire_sent.is_some();
            if step >= stop + 2_000 && wired && seen.served.len() == 4 {
                break;
            }
        }
        seen.opens = duties.inline_opens();
        seen.stopped = duties.open() == crate::host::duties::Open::Stopped;
        let observed = duties.observed();
        seen.spent = observed.spent;
        seen.rolls = (
            observed.roll_due,
            observed.roll_active,
            observed.publication_due,
        );
        seen.writes = commits(world) - at_stop;
        seen.attempts = shard_now(&world.store).1.attempts;
        seen
    })
}

#[test]
fn an_instance_reach_restart_behind_a_spent_sequence_opens_warm_stops_its_open_and_a_restart_holds_the_same()
 {
    let (store, media) = crate::host::duties::spent_tests::spent_volume();
    let world = World {
        media: Some(Media::clone(&media)),
        ..World::over(store)
    };
    assert_eq!(shard_now(&world.store).1.reach, Reach::Instance, "premise");
    let probe = spent_incarnation(&world, false);
    let id = probe.format.expect("the roots' format ID");
    crate::failover::takeover::tests::rewrite(&world.store, |record| ShardRecord {
        label: Some(Label {
            state: LabelState::Committed,
            id,
        }),
        ..record
    });
    for case in ["first", "restart"] {
        let before = shard_now(&world.store).1.attempts;
        let seen = spent_incarnation(&world, true);
        assert_eq!(seen.exit, None, "{case}: the tenure keeps serving");
        assert_eq!(
            (seen.readiness, seen.residents),
            (Readiness::Live, 3),
            "{case}: warm, with objects 1, 2 and 4 restored and object 3 invalidated"
        );
        assert_eq!(seen.opens, [Err(WriteRefused::Spent)], "{case}: one open");
        assert_eq!((seen.stopped, seen.spent), (true, true), "{case}");
        assert_eq!(
            seen.entry_spent,
            Some(true),
            "{case}: the owner entry reads spent"
        );
        assert_eq!(seen.wire_sent, Some(true), "{case}: the wire INVALIDATE");
        assert!(
            !seen.invalidated,
            "{case}: no INVALIDATED reaches the client"
        );
        assert_eq!(seen.held, 0, "{case}: the owner holds no INVALIDATE");
        assert_eq!(seen.writes, 0, "{case}: no write behind the stop");
        assert_eq!(
            seen.absent,
            Some(Err(InvalidateError::History)),
            "{case}: object 9"
        );
        assert_eq!(
            seen.direct,
            Some(Err(InvalidateError::History)),
            "{case}: object 9, direct"
        );
        assert_eq!(
            seen.fill,
            Some(Err(FillPublishError::History(SuffixShort::Unopened))),
            "{case}"
        );
        assert_eq!(
            seen.invalidate,
            Some(Err(InvalidateError::History)),
            "{case}"
        );
        let hits = [
            (1, Fetched::Complete, replaced(1)),
            (2, Fetched::Complete, replaced(2)),
            (3, Fetched::Missing, Vec::new()),
            (9, Fetched::Missing, Vec::new()),
        ];
        assert_eq!(seen.served, hits, "{case}: hits from the warm load");
        assert_eq!(
            seen.rolls,
            (None, Some(false), None),
            "{case}: no step and no roll"
        );
        assert_eq!(
            seen.attempts,
            before + 1,
            "{case}: the restart's bump alone"
        );
    }
}
