//! These flip tests measure GET outcomes when the client's shard route advances to the successor's tenure.
//!
//! [`routed`] merges one frame of the successor's tenure into the route table of the stage's client a number of
//! owner turns after the flip commits. The frame is a Candidate, as an ownership frame merges, or a READY, as a
//! second session of the same application merges. Each row counts the GETs the client sends from that turn on.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::*;
use crate::failover::identity::Exhid;
use crate::failover::route::{FrameKind, HighWater, HolderFrame};
use crate::net::ownership::{ActivatedEpoch, Tenure};

/// The frame of the successor's tenure that reaches the client's route table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Raise {
    Candidate,
    Ready,
}

/// The client's readings from the owner turn of the raise on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Raised {
    /// Serving-clock microseconds from the flip's commit to the owner turn of the raise.
    at: Option<u64>,
    /// The GETs sent from that turn on that returned the object's bytes.
    hits: u64,
    /// The GETs the client refused to send from that turn on, by refusal.
    refused: BTreeMap<String, u64>,
    /// `Some(true)` when the route ends Bound at the successor's tenure, `Some(false)` when it ends a Candidate there.
    route: Option<bool>,
}

/// [`pump`], which also counts in `behind` each hit of a GET sent at or after `raise`.
fn pump_behind(
    rounds: &Rounds<'_>,
    now: u64,
    point: Option<u64>,
    held: (&RefCell<Pending>, &RefCell<Option<Vec<u8>>>),
    row: &RefCell<Row>,
    (raise, behind): (Option<u64>, &Cell<u64>),
) {
    let sent = held.0.borrow().as_ref().map(|(_, sent, _)| *sent);
    let before = row.borrow().hits;
    pump(rounds, now, point, held, row);
    let after = sent.zip(raise).is_some_and(|(sent, raise)| sent >= raise);
    if after && row.borrow().hits > before {
        behind.set(behind.get() + 1);
    }
}

/// [`send`], which also counts in `refused` each GET the client refuses from `raise` on.
fn send_counted(
    rounds: &Rounds<'_>,
    now: u64,
    pending: &RefCell<Pending>,
    stopping: bool,
    (raise, refused): (Option<u64>, &RefCell<BTreeMap<String, u64>>),
) {
    let active = rounds.client.borrow().state() == SessionState::Active;
    let mut held = pending.borrow_mut();
    if held.is_some() || !active || stopping {
        return;
    }
    match rounds.try_get(1) {
        Ok(id) => *held = Some((id, now, Vec::new())),
        Err(refusal) if raise.is_some_and(|raise| now >= raise) => {
            *refused
                .borrow_mut()
                .entry(format!("{refusal:?}"))
                .or_default() += 1;
        }
        Err(_) => {}
    }
}

/// [`displaced`] with `raise` merged into the client's route table `raise.0` owner turns after the flip.
fn routed(
    raise: Option<(u64, Raise)>,
    phase: u64,
    reads: Reads,
    peers: Peers,
    jump: (u64, u64),
    horizon: u64,
) -> (Row, Raised) {
    let row = RefCell::new(Row::default());
    let raised = RefCell::new(Raised::default());
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, logged) = view_duties(&stage, Some(listing));
        let store = stage.store.clone();
        let routes = Arc::clone(stage.rounds.client.borrow().routes());
        let (fail, views) = (Rc::clone(&logged.fail), Rc::clone(&logged.shard_reads));
        let flipped = Cell::new(None::<(u64, u64)>);
        let (raised_at, behind) = (Cell::new(None::<u64>), Cell::new(0_u64));
        let refused = RefCell::new(BTreeMap::new());
        let successor = Cell::new(None::<Tenure>);
        let pending: RefCell<Pending> = RefCell::new(None);
        let expected = RefCell::new(None::<Vec<u8>>);
        let (mut base, mut due, mut turns, mut viewed) = (None, None, 0_u64, 0);
        let last = Cell::new(0);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                if let Some((at, _)) = flipped.get() {
                    if jump.0 > 0 && turn % jump.0 == 0 {
                        rounds.skip.set(rounds.skip.get() + jump.1);
                    }
                    if turn * ROUND_US + rounds.skip.get() >= at + horizon {
                        stop.store(true, Ordering::Release);
                    }
                }
                let now = turn * ROUND_US + rounds.skip.get();
                let point = flipped.get().map(|(at, _)| at);
                let held = (&pending, &expected);
                pump_behind(rounds, now, point, held, &row, (raised_at.get(), &behind));
                let stopping = stop.load(Ordering::Acquire);
                send_counted(rounds, now, &pending, stopping, (raised_at.get(), &refused));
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
                        assert!(expected.borrow().is_some(), "premise: a GET's bytes");
                        assert_eq!(owner.authority_report().state, State::Serving);
                        flip(&store);
                        flipped.set(Some((now, turns)));
                        fail.set(reads == Reads::Unavailable);
                        viewed = seen;
                    }
                }
                if let Some((at, turn)) = flipped.get() {
                    if let Some((delay, kind)) = raise
                        && turns == turn + delay
                    {
                        let tenure = Tenure {
                            generation: shard_now(&store).generation,
                            epoch: ActivatedEpoch::new(2).unwrap(),
                            host: Exhid::new([0x66; 16]).unwrap(),
                        };
                        match kind {
                            Raise::Candidate => {
                                let frame = HolderFrame {
                                    tenure,
                                    kind: FrameKind::Candidate,
                                };
                                routes.observe(shard(), frame);
                            }
                            Raise::Ready => assert!(routes.ready(shard(), tenure, None)),
                        }
                        successor.set(Some(tenure));
                        raised_at.set(Some(now));
                        raised.borrow_mut().at = Some(now - at);
                    }
                    let read_at = match peers {
                        Peers::Silent => None,
                        Peers::Reading => Some(now),
                        Peers::Failing => Some(at.saturating_sub(1)),
                    };
                    if read_at.is_some() {
                        owner.authority_event(Event::Peer { read_at }, now);
                    }
                }
                let exit = duties.turn(owner, now);
                if let Some((at, _)) = flipped.get() {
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
        let (at, _) = flipped.get().expect("the flip committed");
        let mut row = row.borrow_mut();
        if row.ended.is_none() && served.exit != Exit::Stopped {
            row.ended = Some((last.get() - at, served.exit));
        }
        let mut raised = raised.borrow_mut();
        raised.hits = behind.get();
        raised.refused = refused.take();
        raised.route = successor.get().map(|tenure| match routes.route(shard()) {
            Some(HighWater::Bound(held)) => {
                assert_eq!(held, tenure);
                true
            }
            Some(HighWater::Candidate(held)) => {
                assert_eq!(held, tenure);
                false
            }
            other => panic!("the route left the successor's tenure: {other:?}"),
        });
    });
    (row.into_inner(), raised.into_inner())
}

#[test]
fn a_route_raised_to_the_successor_ends_the_displaced_tenures_bytes_at_the_client() {
    let horizon = 3 * W_US;
    let present = |peers| routed(None, 0, Reads::Unavailable, peers, JUMP, horizon).0;
    let (silent, reading) = (present(Peers::Silent), present(Peers::Reading));
    println!("ROUTE present unavailable Silent {silent:?}");
    println!("ROUTE present unavailable Reading {reading:?}");
    assert_eq!(
        silent,
        displaced(0, Reads::Unavailable, Peers::Silent, JUMP, horizon),
        "control: the row with no raise is the parent module's row"
    );
    for kind in [Raise::Candidate, Raise::Ready] {
        for delay in [0, 10, 100, 1000] {
            for (peers, base) in [(Peers::Silent, &silent), (Peers::Reading, &reading)] {
                let raise = Some((delay, kind));
                let (row, raised) = routed(raise, 0, Reads::Unavailable, peers, JUMP, horizon);
                println!("ROUTE {kind:?} delay={delay} unavailable {peers:?} {row:?} {raised:?}");
                assert_eq!(raised.hits, 0, "a GET sent behind the raise returned bytes");
                let bound = raised.at.expect("the raise ran") + ROUND_US;
                assert!(row.last_hit.is_none_or(|last| last <= bound), "{row:?}");
                assert!(row.hits <= base.hits);
                assert_eq!(raised.route, Some(kind == Raise::Ready));
                assert!(
                    raised
                        .refused
                        .get("Unrouted")
                        .is_some_and(|count| *count > 0)
                );
                assert_eq!((&row.ended, row.cause), (&None, None));
            }
        }
    }
}

#[test]
fn a_route_raised_to_the_successor_precedes_the_displaced_tenures_own_view() {
    let horizon = 20 * TEST_VIEW_US;
    for phase in [0, VIEW_ROUNDS / 3, 2 * VIEW_ROUNDS / 3] {
        let (present, _) = routed(None, phase, Reads::Answered, Peers::Silent, (0, 0), horizon);
        println!("ROUTE present answered phase={phase} {present:?}");
        for kind in [Raise::Candidate, Raise::Ready] {
            let raise = Some((0, kind));
            let (row, raised) = routed(
                raise,
                phase,
                Reads::Answered,
                Peers::Silent,
                (0, 0),
                horizon,
            );
            println!("ROUTE {kind:?} delay=0 answered phase={phase} {row:?} {raised:?}");
            assert_eq!(raised.hits, 0, "a GET sent behind the raise returned bytes");
            assert!(row.hits <= present.hits);
            assert_eq!(row.ended, present.ended);
        }
    }
}
