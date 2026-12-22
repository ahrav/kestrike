//! The test checks the detach fence by sending client GETs to the displaced tenure after the generation flip.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::{Events, Listing, view_duties};
use crate::failover::records::{
    AttachmentEvent, CreationSource, ERA, EventKind, Lineage, ShardRecord, VolumeId, VolumeRecord,
    VolumeState,
};
use crate::failover::restart::tests::{host, shard_now, volume_id};
use crate::failover::serving::{Cause, State};
use crate::failover::withhold::W_US;
use crate::host::Exit;
use crate::host::duties::Open;
use crate::host::duties::tests::TEST_VIEW_US;
use crate::host::serve::loop_tests::{ROUND_US, Rounds, staged};
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::DeviceStatus;
use crate::storage::device::sim::Fault;
use crate::storage::store::Key;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client as store_client, shard};
use crate::storage::warm_sim::layout;

const DETACHED: u16 = (0x3 << 9) | (0x70 << 1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reads {
    Answered,
    Unavailable,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Row {
    hits: u64,
    last_hit: Option<u64>,
    exposed: usize,
    misses: u64,
    first_miss: Option<u64>,
    others: u64,
    withheld: Option<u64>,
    ended: Option<(u64, Exit)>,
    cause: Option<Cause>,
    views: usize,
}

#[unit_fixture]
fn flip(store: &Shared) {
    let mut reconciler = store_client(store);
    let volume = VolumeId::new("vol-a1").unwrap();
    let record = VolumeRecord {
        volume,
        state: VolumeState::Fresh,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout: layout(),
        next: 1,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: vec![AttachmentEvent {
            seq: 0,
            kind: EventKind::Attach,
            host: host(),
            era: ERA,
            instance: None,
        }],
        shard: None,
    };
    reconciler.create(Key::Volume(volume), record).unwrap();
    let read = reconciler.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let spared = ShardRecord {
        spare: Some((volume, host())),
        ..*read.value()
    };
    let read = reconciler.replace(&read, spared).unwrap();
    reconciler.flip(&read).unwrap();
    let old = reconciler
        .read::<VolumeRecord>(Key::Volume(volume_id()))
        .unwrap();
    let retired = VolumeRecord {
        state: VolumeState::Retired,
        ..old.value().clone()
    };
    reconciler.replace(&old, retired).unwrap();
}

type Pending = Option<(RequestId, u64, Vec<u8>)>;

#[unit_fixture]
fn pump(
    rounds: &Rounds<'_>,
    now: u64,
    point: Option<u64>,
    (pending, expected): (&RefCell<Pending>, &RefCell<Option<Vec<u8>>>),
    row: &RefCell<Row>,
) {
    let mut held = pending.borrow_mut();
    let done = held.as_mut().and_then(|(id, sent, bytes)| {
        rounds
            .fetched(*id, bytes)
            .map(|outcome| (*sent, outcome, core::mem::take(bytes)))
    });
    let Some((sent, outcome, bytes)) = done else {
        return;
    };
    *held = None;
    let mut expected = expected.borrow_mut();
    let exact = expected.as_ref().is_some_and(|known| *known == bytes);
    let mut row = row.borrow_mut();
    match (point.filter(|at| sent >= *at), outcome) {
        (None, Fetched::Complete) => {
            expected.get_or_insert(bytes);
        }
        (Some(at), Fetched::Complete) if exact => {
            row.hits += 1;
            row.last_hit = Some(now - at);
            row.exposed += bytes.len();
        }
        (Some(at), Fetched::Missing) => {
            row.misses += 1;
            row.first_miss.get_or_insert(now - at);
            row.exposed += bytes.len();
        }
        (Some(_), _) => {
            row.others += 1;
            row.exposed += bytes.len();
        }
        (None, _) => {}
    }
}

#[unit_fixture]
fn send(rounds: &Rounds<'_>, now: u64, pending: &RefCell<Pending>, stopping: bool) {
    let active = rounds.client.borrow().state() == SessionState::Active;
    let mut held = pending.borrow_mut();
    if held.is_none()
        && active
        && !stopping
        && let Ok(id) = rounds.try_get(1)
    {
        *held = Some((id, now, Vec::new()));
    }
}

#[unit_fixture]
fn displaced_under(
    detached: bool,
    phase: u64,
    reads: Reads,
    jump: (u64, u64),
    horizon: u64,
) -> Row {
    let row = RefCell::new(Row::default());
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, logged) = view_duties(&stage, Some(listing));
        let store = stage.store.clone();
        let (fail, views) = (Rc::clone(&logged.fail), Rc::clone(&logged.shard_reads));
        let flipped = Cell::new(None::<u64>);
        let pending: RefCell<Pending> = RefCell::new(None);
        let expected = RefCell::new(None::<Vec<u8>>);
        let (mut base, mut due, mut turns, mut viewed) = (None, None, 0_u64, 0);
        let before = shard_now(&stage.store).generation.get();
        let last = Cell::new(0);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                if let Some(at) = flipped.get() {
                    if jump.0 > 0 && turn % jump.0 == 0 {
                        rounds.skip.set(rounds.skip.get() + jump.1);
                    }
                    if turn * ROUND_US + rounds.skip.get() >= at + horizon {
                        stop.store(true, Ordering::Release);
                    }
                }
                let now = turn * ROUND_US + rounds.skip.get();
                if detached && flipped.get().is_some() {
                    for command in rounds.control.held() {
                        if !command.moved && !command.posted {
                            let status = DeviceStatus::Nvme(DETACHED);
                            let _ = rounds
                                .control
                                .try_fault(command.token, Fault::Status(status));
                        }
                    }
                }
                pump(rounds, now, flipped.get(), (&pending, &expected), &row);
                send(rounds, now, &pending, stop.load(Ordering::Acquire));
            },
            |owner, now| {
                turns += 1;
                last.set(now);
                if flipped.get().is_none() && duties.open == Open::Opened {
                    let seen = views.borrow().len();
                    let base = *base.get_or_insert(seen);
                    if due.is_none() && seen >= base + 3 {
                        due = Some(turns + phase);
                    }
                    if due == Some(turns) {
                        let known = expected.borrow().as_ref().map(Vec::len);
                        assert!(known.is_some_and(|len| len > 0), "premise: a GET's bytes");
                        assert_eq!(owner.authority_report().state, State::Serving);
                        flip(&store);
                        flipped.set(Some(now));
                        fail.set(reads == Reads::Unavailable);
                        viewed = seen;
                    }
                }
                let exit = duties.turn(owner, now);
                if let Some(at) = flipped.get() {
                    let mut row = row.borrow_mut();
                    if owner.authority_report().withheld {
                        row.withheld.get_or_insert(now - at);
                    }
                    row.cause = owner.authority_report().withdrawal.or(row.cause);
                    row.views = views.borrow().len() - viewed;
                    if let Some(exit) = &exit {
                        row.ended = Some((now - at, exit.clone()));
                    }
                }
                exit
            },
        );
        let at = flipped.get().expect("the flip committed");
        let mut row = row.borrow_mut();
        if row.ended.is_none() && served.exit != Exit::Stopped {
            row.ended = Some((last.get() - at, served.exit));
        }
        assert_eq!(shard_now(&stage.store).generation.get(), before + 1);
    });
    row.into_inner()
}

const JUMP: (u64, u64) = (30, 400_000);
const VIEW_ROUNDS: u64 = TEST_VIEW_US / ROUND_US;

/// A `Live` Report-basis tenure serves a client's GETs through the production duties while the shard record flips
/// to the next generation on another volume. The `detached` case models loss of access to the displaced volume from
/// the generation flip onward. The attached case verifies that the displaced tenure can serve a GET under the same
/// conditions.
#[test]
fn a_displaced_tenure_behind_a_settled_detach_returns_no_byte_behind_the_flip() {
    let cases = [
        (Reads::Answered, 0, (0, 0), 20 * TEST_VIEW_US),
        (Reads::Unavailable, 0, JUMP, 3 * W_US),
        (Reads::Unavailable, VIEW_ROUNDS / 2, JUMP, 3 * W_US),
    ];
    for (reads, phase, jump, horizon) in cases {
        let attached = displaced_under(false, phase, reads, jump, horizon);
        println!("ROW attached {reads:?} phase={phase} {attached:?}");
        assert!(
            attached.hits > 0,
            "{reads:?} phase {phase}: the plant reads no byte: {attached:?}"
        );
        let fenced = displaced_under(true, phase, reads, jump, horizon);
        println!("ROW detached {reads:?} phase={phase} {fenced:?}");
        assert_eq!(
            (fenced.hits, fenced.last_hit, fenced.exposed),
            (0, None, 0),
            "{reads:?} phase {phase}: {fenced:?}"
        );
        assert!(
            fenced.misses + fenced.others > 0,
            "{reads:?} phase {phase}: no GET behind the flip: {fenced:?}"
        );
    }
}
