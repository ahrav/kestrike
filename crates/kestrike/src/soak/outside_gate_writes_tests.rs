//! The soak tests exercise the Register, Acquire and Report gate on a simulated disk. Changed offsets identify bytes that differ from the pre-run snapshot after `Soak::close`.

use std::cell::Cell;

use super::super::bound::{
    SMOKE_BOUND, arena_with, attach, shape_admitted, storage_config, storage_indexed, tenure,
};
use super::*;
use crate::failover::bounds::Bounds;
use crate::failover::evidence::{Pair, Registrant};
use crate::failover::fresh::tests::registrant;
use crate::storage::device::ReservationCommand;
use crate::storage::device::sim::SimConfig;
use crate::storage::gate_fixture::{self, foreign, own};
use crate::storage::owner_fixture::set_clock;
use crate::storage::volume_fixture::facts_for;
use crate::storage::{
    AttachShape, GateRefusal, GateStep, ReservationLimits, ServingClock, test_recovery,
};

const SHAPE: AttachShape = AttachShape::EBS;

#[derive(Clone)]
struct Stepped(Rc<Cell<u64>>);

impl ServingClock for Stepped {
    fn now_us(&self) -> Option<u64> {
        Some(self.0.get())
    }
}

struct Gated {
    failure: Option<SoakFailure>,
    writes: usize,
    changed: usize,
    medium: usize,
    sent: Vec<&'static str>,
    left: (Vec<Registrant>, u8),
}

fn seeded_bound() -> Media {
    let _fill = Fill::RANDOM.hold();
    media(SMOKE_BOUND.raw_bytes as u64)
}

fn gated(store: &Media, entries: Vec<Registrant>, rtype: u8) -> Gated {
    let before = store.borrow().clone();
    let bounds = Bounds::new(3, 1, 4_002, 2_000, 1_000, 1).expect("the least window");
    let limits = ReservationLimits::new(3, 2, bounds.report_deadline(), 1_000_000).unwrap();
    let validated =
        storage_config(&SMOKE, &SMOKE_BOUND, test_recovery(), &SHAPE).expect("smoke config");
    let storage = storage_indexed(&validated, &SMOKE_BOUND, TestPlatform::heap(4096)).unwrap();
    set_clock(&storage, &[Some(1)]);
    let arena =
        arena_with(TestPlatform::heap(4096), Some(limits), &SHAPE).expect("the soak's arena");
    let capacity = SMOKE_BOUND.raw_bytes as u64;
    let (disk, control) = sim_attached(
        SimConfig {
            capacity,
            queue_depth: u32::from(SHAPE.table_depth),
            max_transfer: SHAPE.buffer_bytes,
            ..config_for(7)
        },
        Rc::clone(store),
        facts_for(capacity, SHAPE.buffer_bytes),
    );
    let registry = gate_fixture::registry();
    {
        let mut registry = registry.borrow_mut();
        registry.entries = entries;
        registry.rtype = rtype;
    }
    let disk = gate_fixture::reserving_as(disk, &registry, own(), 10).with_limits(limits);
    shape_admitted(&storage, &arena, &disk, &SHAPE).expect("the attach shape");
    let clock = Stepped(Rc::new(Cell::new(1_000_000)));
    let authority = tenure(
        bounds,
        session_at(1, 0),
        own(),
        Box::new(clock.clone()),
        None,
    );
    let volume = attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        authority,
        SHAPE.table_depth,
    )
    .map_err(|(error, _)| error)
    .expect("the soak's attach");
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, SMOKE, Vec::new());
    soak.device = Some(control.clone());
    for _ in 0..2_000 {
        let _ = soak.step_with(None);
        if soak.failure().is_some() {
            break;
        }
        clock.0.set(clock.0.get() + 10);
    }
    let failure = soak.close().failure;
    let media = store.borrow();
    let changed = (0..media.len())
        .filter(|&at| media[at] != before[at])
        .count();
    let registry = registry.borrow();
    let mut sent = Vec::new();
    for command in &registry.log {
        let name = match command {
            ReservationCommand::Register { .. } => "register",
            ReservationCommand::Acquire { .. } => "acquire",
            ReservationCommand::Report { .. } => "report",
            _ => "preempt",
        };
        if sent.last() != Some(&name) {
            sent.push(name);
        }
    }
    Gated {
        failure,
        writes: control.accepted(Operation::Write),
        changed,
        medium: registry.medium,
        sent,
        left: (registry.entries.clone(), registry.rtype),
    }
}

#[test]
fn a_gated_first_soak_over_an_image_the_guard_holds_back_writes_nothing_and_leaves_its_pair_holding()
 {
    let (mut kept, mut formatted) = (0, 0);
    for image in images(4096) {
        let store = seeded_bound();
        image.written(&mut store.borrow_mut());
        let run = gated(&store, Vec::new(), 0);
        let name = &image.name;
        assert_eq!(run.sent, ["register", "acquire", "report"], "{name}");
        assert_eq!(run.left, (vec![registrant(own(), 10, true)], 2), "{name}");
        if image.held == Held::Formats {
            assert_eq!(run.failure, None, "{name}");
            formatted += 1;
            continue;
        }
        assert_eq!(run.failure, REFUSED, "{name}");
        assert_eq!((run.writes, run.changed), (0, 0), "{name}");
        kept += 1;
    }
    assert_eq!((kept, formatted), (35, 12));
}

#[test]
fn a_gated_soak_that_its_gate_refuses_sends_no_medium_command_and_leaves_its_registration() {
    let alias = Pair {
        exhid: own().exhid,
        key: foreign().key,
    };
    let unfenced = |refusal| {
        Some(SoakFailure::Metadata {
            outcome: MetadataOutcome::Unfenced(refusal),
        })
    };
    let holds = |pair, cntlid| registrant(pair, cntlid, true);
    let waits = |pair, cntlid| registrant(pair, cntlid, false);
    type Table = (Vec<Registrant>, u8);
    let cases: [(&str, Table, GateRefusal, &[&str], Table); 4] = [
        (
            "another pair holds",
            (vec![holds(foreign(), 2)], 2),
            GateRefusal::CommandFailed(GateStep::Acquire),
            &["register", "acquire", "report"],
            (vec![holds(foreign(), 2), waits(own(), 10)], 2),
        ),
        (
            "another pair is registered and none holds",
            (vec![waits(foreign(), 2)], 0),
            GateRefusal::ForeignRegistrant,
            &["register", "acquire", "report"],
            (vec![waits(foreign(), 2), holds(own(), 10)], 2),
        ),
        (
            "the own host ID holds under another key",
            (vec![holds(alias, 3)], 2),
            GateRefusal::CommandFailed(GateStep::Register),
            &["register", "report"],
            (vec![holds(alias, 3)], 2),
        ),
        (
            "the own host ID is registered under another key",
            (vec![waits(alias, 3)], 0),
            GateRefusal::CommandFailed(GateStep::Register),
            &["register", "report"],
            (vec![waits(alias, 3)], 0),
        ),
    ];
    for (case, (entries, rtype), refusal, sent, left) in cases {
        let store = seeded_bound();
        let run = gated(&store, entries, rtype);
        assert_eq!(run.failure, unfenced(refusal), "{case}");
        assert_eq!((run.medium, run.writes, run.changed), (0, 0, 0), "{case}");
        assert_eq!(run.sent, sent, "{case}");
        assert_eq!(run.left, left, "{case}: the table behind the refused run");
    }
}
