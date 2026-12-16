//! The owners of generations `g` and `g + 1` share a single-reach shard and a scripted clock. The owner of `g`
//! serves inside a record window it renewed. The owner of `g + 1` runs the production fresh sequence and bring-up
//! on another device. [`overlap`] reads both owners' GET gates at every step from the successor write to past the
//! end of the window of `g`.

use std::cell::Cell;
use std::rc::Rc;

use super::super::super::{
    DELTA, OFFSET, STEP, Serving, Timed, VIEW, ViewDuties, World, live_with_duties, next_view,
    serve_turn,
};
use super::{Locals, entry, reconciler, successor, successor_volume};
use crate::failover::loss::tests::single_reach::lost_alone;
use crate::failover::poll::Holder;
use crate::failover::records::{Reach, ShardRecord};
use crate::failover::restart::tests::shard_now;
use crate::failover::serving::State;
use crate::failover::supersede_tests::assert_started;
use crate::failover::takeover::tests::rewrite;
use crate::host::recover_reach_tests::{recovered_clocked, tenure};
use crate::host::renewal::Renewal;
use crate::host::serve::tests::{Wire, attachment, endpoint};
use crate::host::serve::{Rising, start_up, turn_up};
use crate::host::{HostGate, Inputs};
use crate::storage::device::sim::{SimControl, media};
use crate::storage::gate_fixture::{OwnerClock, Strategy, arena_with, bounds_with, limits};
use crate::storage::page_coverage::Progress;
use crate::storage::store_tests::{client, shard};
use crate::storage::volume_fixture::MEDIA;
use crate::storage::warm_sim::storage;
use crate::storage::{EngineBudget, Readiness};

/// `Reads` models the old owner's store reads after the successor write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reads {
    /// The owner withholds views to model a read that stays in flight.
    Held,
    /// The store returns its record for each view.
    Answered,
    /// The store returns no value for each view.
    Unavailable,
}

/// Each time field counts serving-clock microseconds from the successor write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Overlap {
    window_left: u64,
    successor_admits: u64,
    old_stops: u64,
    both: u64,
    /// `last_both` records the last time both GET gates admit, or `None` for zero overlap.
    last_both: Option<u64>,
}

fn admits(owner: &Serving<'_, '_, '_>) -> bool {
    let report = owner.authority_report();
    owner.authority_state() == State::Serving && report.refusal.is_none() && !report.withheld
}

/// The shared store and clock give both owners the same record history and time base; each `World` controls its
/// own simulated outages and latency.
fn beside(world: &World) -> World {
    let timed = Timed {
        inner: world.store.clone(),
        clock: Rc::clone(&world.clock),
        outage: Rc::new(Cell::new((0, 0))),
        latency: Rc::new(Cell::new(0)),
        write_latency: Rc::new(Cell::new(0)),
        reads: Rc::default(),
        writes: Rc::default(),
        fail: Rc::default(),
    };
    World {
        store: world.store.clone(),
        media: None,
        timed,
        clock: Rc::clone(&world.clock),
        faults: Rc::default(),
        samples: Rc::default(),
        jump: Rc::default(),
    }
}

fn overlap(gap: u64, pace: u64, reads: Reads) -> Overlap {
    assert!(gap.is_multiple_of(STEP) && gap + 3 * STEP < VIEW, "{gap}");
    let measured = Cell::new(None);
    live_with_duties(|world, owner, duties, control, _| {
        rewrite(&world.store, |held| ShardRecord {
            reach: Reach::Attached,
            ..held
        });
        let (sent_at, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None);
        for _ in 0..gap / STEP {
            assert_eq!(serve_turn(owner, duties, control, world), None);
        }
        let end = sent_at + DELTA;
        assert_eq!(
            owner.serving_window(),
            (Some(sent_at), Some(end), None),
            "premise: the old owner's last naming read is the view sent at {sent_at}"
        );
        let held = shard_now(&world.store);
        let started =
            reconciler(&world.store).supersede(shard(), lost_alone(&held), successor(&held));
        assert_started(&started, successor(&held));
        let written = world.serving();
        assert!(admits(owner), "premise: the old owner admits a GET");
        if reads == Reads::Unavailable {
            world.timed.outage.set((world.now(), u64::MAX));
        }

        let other = beside(world);
        let clock = OwnerClock {
            strategy: Strategy::Honest {
                offset_us: OFFSET,
                error_us: 0,
            },
            now: Rc::clone(&world.clock),
        };
        let arena = arena_with(16, 9);
        let blank = media(MEDIA);
        let local = Locals::default();
        let holder = Holder {
            volume: successor_volume(),
            ..*crate::host::recover_tests::inputs().holder()
        };
        let inputs = Inputs::new(
            shard(),
            holder,
            bounds_with(limits(), DELTA, 0),
            limits(),
            4,
        )
        .unwrap();
        let (recovery, device) = recovered_clocked(
            &world.store,
            (&blank, true),
            &arena,
            (&inputs, |_| local.clone()),
            Box::new(clock),
        );
        let mut owned = tenure(recovery);
        assert_eq!(
            owned.authority.session().generation().get(),
            held.generation.get() + 1
        );
        assert_eq!(
            owned
                .fencing
                .cover_page(&mut client(&world.store), &[entry(3, 5)]),
            Ok(Progress::Done),
            "the successor acknowledges an invalidation"
        );
        let mut records = other.client();
        let mut renewal = Renewal::new(&mut records);
        let pool = storage(1);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let gate = HostGate::qualified();
        let started = start_up(
            &gate,
            owned,
            attachment(&pool),
            endpoint(&wire, &receive),
            &mut budget,
            Some(&mut renewal),
        );
        let mut next = started
            .unwrap_or_else(|unbrought| panic!("the successor's start ended {:?}", unbrought.exit));
        measured.set(Some(stepped(
            (world, owner, duties, control),
            (&mut next, &mut renewal, &device, &gate),
            (pace, reads, written, end),
        )));
    });
    measured.take().expect("the run measured")
}

type Old<'r, 's, 'a, 'm, 'l> = (
    &'r World,
    &'r mut Serving<'s, 'a, 'm>,
    &'r mut ViewDuties<'l>,
    &'r SimControl,
);

type New<'r, 's, 'a, 'm, 'c> = (
    &'r mut Serving<'s, 'a, 'm>,
    &'r mut Renewal<'c>,
    &'r SimControl,
    &'r HostGate,
);

fn stepped(
    (world, owner, duties, control): Old<'_, '_, '_, '_, '_>,
    (next, renewal, device, gate): New<'_, '_, '_, '_, '_>,
    (pace, reads, written, end): (u64, Reads, u64, u64),
) -> Overlap {
    let (mut live, mut both, mut last_both) = (false, 0, None);
    let (mut successor_admits, mut old_stops) = (None, None);
    for _ in 0..400_000 {
        world.clock.set(world.now() + pace);
        let now = world.now();
        control.tick(64);
        owner.poll(now);
        if reads != Reads::Held {
            let _ = duties.turn(owner, now);
        }
        device.tick(64);
        if live {
            if renewal.due(next, now) {
                let _ = renewal.read(next, now);
            }
            next.poll(now);
        } else {
            match turn_up(gate, next, Some(&mut *renewal), || now) {
                Rising::Initializing => {}
                Rising::Live => live = true,
                Rising::Short(exit) => panic!("the successor's bring-up ended {exit:?}"),
            }
        }
        let at = world.serving() - written;
        let new = live && next.readiness() == Readiness::Live && admits(next);
        let old = admits(owner);
        if new && successor_admits.is_none() {
            successor_admits = Some(at);
        }
        if !old && old_stops.is_none() {
            old_stops = Some(at);
        }
        if new && old {
            both += 1;
            last_both = Some(at);
        }
        if successor_admits.is_some() && world.serving() >= end + 2 * STEP {
            break;
        }
    }
    Overlap {
        window_left: end - written,
        successor_admits: successor_admits.expect("the successor reaches Live and admits"),
        old_stops: old_stops.expect("the old owner stops admitting"),
        both,
        last_both,
    }
}

const GAPS: [u64; 4] = [0, 50, 100, 150];
const PACES: [u64; 4] = [1, 2, 5, 10];

#[test]
fn a_successor_on_another_device_admits_gets_inside_the_old_owner_s_record_window() {
    for gap in GAPS {
        for pace in PACES {
            let held = overlap(gap, pace, Reads::Held);
            println!("OVERLAP reads=Held gap={gap} pace={pace} {held:?}");
            assert_eq!(
                held.old_stops, held.window_left,
                "the old owner admits GETs to the end of its window"
            );
            assert!(held.successor_admits < held.window_left, "{held:?}");
            assert_eq!(
                held.last_both,
                Some((held.window_left - 1) / pace * pace),
                "both owners admit GETs at the last step inside the old owner's window"
            );
            for reads in [Reads::Answered, Reads::Unavailable] {
                let viewed = overlap(gap, pace, reads);
                println!("OVERLAP reads={reads:?} gap={gap} pace={pace} {viewed:?}");
                assert_eq!(viewed.successor_admits, held.successor_admits);
                assert!(
                    viewed.old_stops + gap <= VIEW + pace,
                    "the old owner's next view ends its admission: {viewed:?}"
                );
                let before = viewed.successor_admits < viewed.old_stops;
                assert_eq!(viewed.both > 0, before, "{viewed:?}");
            }
        }
    }
}
