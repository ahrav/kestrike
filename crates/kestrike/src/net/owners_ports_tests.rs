use std::cell::RefCell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::composed_tests::{Composed, composed};
use super::fetch::Outcome;
use super::owner_tests::{key, payload};
use crate::bind::BootMarkRefusal;
use crate::bind::authority_tests::Setup;
use crate::failover::report::{Ended, Phase};
use crate::host::owners::tests::{Line, Seat, Stage, began, ran_held, status};
use crate::host::owners::{Ending, Over, Ran, Start};
use crate::host::supervise::BACKOFF_US;
use crate::native::mock::MockPort;
use crate::native::{Port, RecoveryStage};
use crate::storage::owner_fixture::storage;

const OBJECT: usize = 20_000;

fn object(owner: usize) -> Vec<u8> {
    payload(OBJECT, 11 + owner as u64)
}

struct Kept(MockPort);

// SAFETY: a kept port has stopped or has yet to run, so it holds no chain and no posted buffer, and one
// thread at a time holds the value.
unsafe impl Send for Kept {}

fn read_back(c: &mut Composed<'_>, object: &[u8]) -> bool {
    let now_us = c.turn * 100;
    let id = (c.client.get(key(1), 0, 1 << 20, now_us, 30_000_000)).unwrap();
    let mut bytes = Vec::new();
    for _ in 0..4_000 {
        c.turn();
        while let Some(fragment) = c.client.take(id) {
            bytes.extend_from_slice(fragment.bytes());
        }
        if c.client.outcome(id).is_some() {
            break;
        }
    }
    let complete = c.client.outcome(id) == Some(Outcome::Complete);
    let retired = c.client.retire(id);
    c.turns(16);
    complete && retired && bytes == object
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Round {
    owner: usize,
    again: bool,
    own: bool,
}

struct Ports {
    kept: [Mutex<Option<Kept>>; 2],
    fails: AtomicBool,
    rounds: Mutex<Vec<Round>>,
    unproven: AtomicBool,
}

impl Ports {
    fn two() -> Self {
        Self {
            kept: [(); 2].map(|()| Mutex::new(Some(Kept(MockPort::open())))),
            fails: AtomicBool::new(false),
            rounds: Mutex::default(),
            unproven: AtomicBool::new(false),
        }
    }

    fn served(&self, owner: usize, again: bool) -> usize {
        let rounds = self.rounds.lock().unwrap();
        let counted = |round: &&Round| round.owner == owner && (round.again || !again);
        rounds.iter().filter(counted).count()
    }

    fn port(&self, owner: usize) -> MockPort {
        let kept = self.kept[owner].lock().unwrap().take();
        kept.expect("the owner's port waits between its incarnations")
            .0
    }

    /// Each incarnation reuses its owner's port. If `port.stops > 0`, the incarnation resets, reinitializes,
    /// and starts the port before serving.
    fn incarnation(&self, stage: &Stage, start: Start<'_, Seat<'_>, u64>) -> Ending<u64> {
        let Start {
            owner,
            incarnation,
            ended,
            seat,
            entry,
            stop,
            pulse,
            proof,
            ..
        } = start;
        stage.log(Line::Began {
            owner,
            entry,
            ended,
        });
        pulse.seated();
        let mut port = self.port(owner);
        let mut label = Ended::Stopped;
        let held;
        if port.stops > 0 {
            let fails = owner == 0 && self.fails.load(Ordering::Acquire);
            (port.receive, port.restart_error) = (None, fails.then_some(libc::EIO));
            let reset = Port::reset(&mut port);
            let reinitialized = reset.and_then(|()| Port::reinitialize(&mut port));
            if reinitialized.and_then(|()| Port::start(&mut port)).is_err() {
                label = Ended::Rerun;
            }
        }
        if label == Ended::Stopped {
            let (storage, object) = (storage(8), object(owner));
            let c = RefCell::new(composed(&storage, &[(key(1), 0, &object)], |fresh| {
                let (receive, cleanup) = (fresh.receive, fresh.cleanup);
                *fresh = port;
                (fresh.receive, fresh.cleanup) = (receive, cleanup);
            }));
            let serving = status(incarnation, Phase::Serving);
            stage.until(owner, |_| {
                let own = read_back(&mut c.borrow_mut(), &object);
                let again = entry.is_some();
                (self.rounds.lock().unwrap()).push(Round { owner, again, own });
                pulse.status(&serving);
                stop.load(Ordering::Acquire)
            });
            let mut c = c.into_inner();
            if owner == 0 && self.unproven.load(Ordering::Acquire) {
                c.port().proven_stops = 0;
            }
            held = Port::stop(c.port()).is_err();
            port = std::mem::replace(c.port(), MockPort::open());
        } else {
            held = Port::stop(&mut port).is_err();
        }
        *self.kept[owner].lock().unwrap() = Some(Kept(port));
        drop(seat);
        stage.log(Line::Cleaned(owner));
        stage.leave_to_join(owner, proof);
        Ending {
            label: Some(label),
            planned: label == Ended::Stopped,
            unpublished: None,
            entry: entry.or(Some(100 + owner as u64)),
            last: false,
            held,
            lost: held,
            done: false,
        }
    }
}

const RESTART: [RecoveryStage; 3] = [
    RecoveryStage::Reset,
    RecoveryStage::Reinitialize,
    RecoveryStage::Restart,
];

#[test]
fn two_owners_each_serve_their_own_client_over_their_own_port_and_one_stops_and_starts_beside_the_other()
 {
    assert_ne!(object(0), object(1), "premise: two objects under one key");
    let (stage, ports) = (Stage::default(), Ports::two());
    let (mut told, mut beside) = (None, None);
    let mut script = || {
        if told.is_none() && ports.served(0, false) >= 1 && ports.served(1, false) >= 1 {
            told = Some(ports.served(1, false));
            stage.words[0].store(true, Ordering::Release);
        }
        if beside.is_none() && ports.served(0, true) >= 1 {
            beside = Some(ports.served(1, false));
            stage.stop.store(true, Ordering::Release);
            stage.log(Line::AskedAll);
        }
    };
    let body = |start: Start<'_, Seat<'_>, u64>| ports.incarnation(&stage, start);
    let ended = ran_held(&stage, 2, &mut script, &body);
    assert_eq!(ended, (Over::Requested, Vec::new()));

    let rounds = ports.rounds.lock().unwrap().clone();
    let foreign: Vec<_> = rounds.iter().filter(|round| !round.own).collect();
    assert!(foreign.is_empty(), "each client reads its own: {foreign:?}");
    assert!(
        beside > told,
        "the other owner served on: {told:?} to {beside:?}"
    );
    assert_eq!(stage.count(began(0)), 2);
    assert_eq!(
        stage.count(began(1)),
        1,
        "the other owner's one incarnation"
    );
    let [first, second] = [ports.port(0), ports.port(1)];
    let stopped = [RecoveryStage::Stop];
    assert_eq!(first.stages, [&stopped[..], &RESTART, &stopped].concat());
    assert_eq!(
        second.stages, stopped,
        "the other port ran to the process's stop"
    );
    assert_eq!((second.stops, second.restarts), (1, 0));
}

#[test]
fn an_owner_whose_port_fails_its_start_serves_nothing_and_the_other_owner_serves_on() {
    let (stage, ports) = (Stage::default(), Ports::two());
    let (mut told, mut beside) = (None, None);
    let mut script = || {
        if told.is_none() && ports.served(0, false) >= 1 && ports.served(1, false) >= 1 {
            told = Some(ports.served(1, false));
            ports.fails.store(true, Ordering::Release);
            stage.words[0].store(true, Ordering::Release);
        }
        if beside.is_none() && stage.count(began(0)) >= 3 {
            beside = Some(ports.served(1, false));
            stage.stop.store(true, Ordering::Release);
            stage.log(Line::AskedAll);
        }
    };
    let body = |start: Start<'_, Seat<'_>, u64>| ports.incarnation(&stage, start);
    let ended = ran_held(&stage, 2, &mut script, &body);
    assert_eq!(ended, (Over::Requested, Vec::new()));

    let rounds = ports.rounds.lock().unwrap().clone();
    let foreign: Vec<_> = rounds.iter().filter(|round| !round.own).collect();
    assert!(foreign.is_empty(), "each client reads its own: {foreign:?}");
    assert_eq!(ports.served(0, true), 0, "no started port, no round");
    assert!(
        beside > told,
        "the other owner served on: {told:?} to {beside:?}"
    );
    assert_eq!(
        stage.count(began(1)),
        1,
        "the other owner's one incarnation"
    );
    let [failed, other] = [ports.port(0), ports.port(1)];
    let starts = stage.count(began(0)) as u32 - 1;
    assert_eq!((failed.restarts, failed.stops), (starts, starts + 1));
    assert_eq!(other.stages, [RecoveryStage::Stop]);
}

#[test]
fn an_owner_whose_port_s_stop_is_unproven_starts_no_more_and_is_named_while_the_other_serves_on() {
    let (stage, ports) = (Stage::default(), Ports::two());
    let (mut told, mut beside) = (None, None);
    let mut script = || {
        if told.is_none() && ports.served(0, false) >= 1 && ports.served(1, false) >= 1 {
            told = Some(ports.served(1, false));
            ports.unproven.store(true, Ordering::Release);
            stage.words[0].store(true, Ordering::Release);
        }
        let cleaned = stage.at(Line::Cleaned(0));
        let backed = cleaned.is_some_and(|cleaned| stage.now() >= cleaned + 3 * BACKOFF_US);
        let waited = told.is_some_and(|told| ports.served(1, false) >= told + 30);
        if beside.is_none() && backed && waited {
            beside = Some(ports.served(1, false));
            stage.stop.store(true, Ordering::Release);
            stage.log(Line::AskedAll);
        }
    };
    let body = |start: Start<'_, Seat<'_>, u64>| ports.incarnation(&stage, start);
    let ended = ran_held(&stage, 2, &mut script, &body);
    assert_eq!(ended, (Over::Requested, vec![0]));

    let counts = (stage.count(began(0)), stage.count(began(1)));
    assert_eq!(
        counts,
        (1, 1),
        "the stop came three backoffs of a restart behind owner 0's clean-up"
    );
    let rounds = ports.rounds.lock().unwrap().clone();
    let foreign: Vec<_> = rounds.iter().filter(|round| !round.own).collect();
    assert!(foreign.is_empty(), "each client reads its own: {foreign:?}");
    assert!(
        beside > told,
        "the other owner served on: {told:?} to {beside:?}"
    );
    let left = ports.port(0);
    assert_eq!(
        (left.stops, left.proven_stops),
        (1, 0),
        "the port stopped once and was not shown quiet"
    );
    assert_eq!(ports.port(1).stages, [RecoveryStage::Stop]);
}

#[test]
fn behind_an_owner_s_lost_port_the_other_owner_ends_and_does_not_start_again() {
    let (stage, ports) = (Stage::default(), Ports::two());
    let (mut told, mut asked) = (false, None);
    let mut script = || {
        if !told && ports.served(0, false) >= 1 && ports.served(1, false) >= 1 {
            told = true;
            ports.unproven.store(true, Ordering::Release);
            stage.words[0].store(true, Ordering::Release);
        }
        let cleaned = |owner: usize| stage.count(|line| *line == Line::Cleaned(owner)) == 1;
        if cleaned(0) && !cleaned(1) {
            stage.words[1].store(true, Ordering::Release);
        }
        if cleaned(1) && asked.is_none() {
            asked = Some(stage.now());
        }
        if asked.is_some_and(|asked| stage.now() >= asked + 10_000_000) {
            stage.stop.store(true, Ordering::Release);
        }
    };
    let body = |start: Start<'_, Seat<'_>, u64>| ports.incarnation(&stage, start);
    let ended = ran_held(&stage, 2, &mut script, &body);
    assert_eq!(
        ended,
        (Over::Done, vec![0]),
        "behind a lost port both owners ended for good, so the loop returns with no stop asked"
    );
    let counts = (stage.count(began(0)), stage.count(began(1)));
    assert_eq!(
        counts,
        (1, 1),
        "behind its end the other owner has not started again"
    );
    assert_eq!(
        ports.port(1).stages,
        [RecoveryStage::Stop],
        "its own port was shown quiet"
    );
}

const BOOT: &str = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";

#[test]
fn the_loop_s_caller_lifts_the_boot_s_mark_only_where_no_ending_left_its_registration_held() {
    let ran = |held: &[usize]| Ran {
        over: Over::Requested,
        holder: (),
        held: held.to_vec(),
    };
    let held = Setup::new();
    let laid = held.lock.lay_boot_mark(BOOT).unwrap();
    assert!(ran(&[1]).lifts(Some(laid)).is_none());
    assert!(
        matches!(held.lock.lay_boot_mark(BOOT), Err(BootMarkRefusal::Taken)),
        "the mark stands behind an ending that left its registration held"
    );
    assert!(held.lock.admit_boot(Some(BOOT)).is_err());

    let clean = Setup::new();
    let laid = clean.lock.lay_boot_mark(BOOT).unwrap();
    let mark = ran(&[]).lifts(Some(laid)).expect("no held ending");
    clean.lock.lift_boot_mark(mark).unwrap();
    assert!(clean.lock.admit_boot(Some(BOOT)).is_ok());
    assert!(ran(&[]).lifts(None).is_none(), "a drive with no mark");
}
