//! The GET and the held PUT DATA reach the owner on the same turn.

use crate::storage::device::stamps::{self, Point, Stamp};

use super::super::fetch::Outcome;
use super::super::frame::Kind;
use super::super::outside_hit_path_tests::clocks;
use super::super::owner_tests::key;
use super::super::rules::{Chain, Effect, Rule, Selector};
use super::super::upload::UploadOutcome;
use super::{
    CLASSES, STEPS, Scene, TAPPED, TURN_US, Upload, WAIT_US, objects, setting, with_scene,
};

fn bit(kind: Kind) -> u32 {
    1 << (kind as u8 & 31)
}

struct Round<'o> {
    put: Option<([u8; 32], u64, &'o [u8], u32)>,
    get: Option<([u8; 32], usize)>,
    delay: u64,
    timed: bool,
}

/// `Beside` measures each event in turns since arrival.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Beside {
    first: Option<u64>,
    whole: Option<u64>,
    complete: Option<u64>,
    published: Option<u64>,
}

impl Scene<'_, '_> {
    /// Datagrams arrive after `delay` turns, except that PUT DATA sent while `self.turn < arrive` arrives on turn
    /// `arrive`.
    fn hold(&mut self, delay: u64, arrive: u64) {
        let mut rules = vec![Rule::new(Selector::Any, Effect::Delay(delay))];
        if arrive > self.turn {
            let held = Effect::Delay(arrive - self.turn);
            rules.push(Rule::new(Selector::Kind(Kind::PutData), held));
        }
        let chain = Chain::new(rules, &[], &TAPPED).unwrap();
        self.net.borrow_mut().set_rules(chain);
    }

    fn beside(&mut self, round: &Round<'_>) -> (Beside, Vec<Stamp>) {
        let arrive = self.turn + 5 * round.delay + 16;
        let mut live: Vec<Upload<'_>> = Vec::new();
        if let Some((key, version, object, metadata)) = round.put {
            live.push(self.put(key, version, object, metadata).unwrap());
        }
        let put = live.first().map(|upload| upload.id);
        let (mut get, mut bytes, mut seen) = (None, 0, Beside::default());
        for _ in 0..STEPS {
            self.hold(round.delay, arrive);
            if let Some((key, _)) = round.get
                && self.turn + round.delay == arrive
            {
                let now = self.turn * TURN_US;
                get = Some(self.client.get(key, 64, 1 << 20, now, WAIT_US).unwrap());
            }
            if round.timed && self.turn == arrive {
                stamps::arm(1 << 14);
            }
            self.step(&mut live);
            let at = self.turn - 1;
            if let (Some(id), Some((_, len))) = (get, round.get) {
                while let Some(fragment) = self.client.take(id) {
                    bytes += fragment.bytes().len();
                    seen.first.get_or_insert(at);
                }
                if bytes == len {
                    seen.whole.get_or_insert(at);
                }
                if self.client.outcome(id).is_some() {
                    seen.complete.get_or_insert(at);
                }
            }
            if let Some(id) = put
                && self.client.put_outcome(id).is_some()
            {
                seen.published.get_or_insert(at);
            }
            let got = round.get.is_none() || seen.complete.is_some();
            let stored = round.put.is_none() || seen.published.is_some();
            if got && stored && at >= arrive && self.held() == 0 {
                break;
            }
        }
        let trace = if round.timed {
            stamps::disarm()
        } else {
            Vec::new()
        };
        if let Some(id) = get {
            assert_eq!(self.client.outcome(id), Some(Outcome::Complete));
            assert!(self.client.retire(id));
        }
        if let Some(id) = put {
            let outcome = self.client.put_outcome(id);
            assert_eq!(outcome, Some(UploadOutcome::Published));
            assert!(self.client.retire(id));
        }
        let from = |turn: Option<u64>| turn.map(|turn| turn - arrive);
        let seen = Beside {
            first: from(seen.first),
            whole: from(seen.whole),
            complete: from(seen.complete),
            published: from(seen.published),
        };
        (seen, trace)
    }
}

fn waits(trace: &[Stamp]) -> Option<[u64; 6]> {
    let clock = clocks(trace);
    let begins = |stamp: &Stamp| stamp.point == Point::TurnBegins;
    let origin = trace.iter().position(begins)?;
    let takes = |stamp: &Stamp| {
        stamp.point == Point::Receive && stamp.count > 0 && stamp.detail & bit(Kind::Get) != 0
    };
    let got = trace.iter().position(takes)?;
    let reads = |stamp: &Stamp| stamp.point == Point::SubmitRead && stamp.count > 0;
    let read = got + trace[got..].iter().position(reads)?;
    let sends = |stamp: &Stamp| {
        stamp.point == Point::Send && stamp.count > 0 && stamp.detail & bit(Kind::Data) != 0
    };
    let data = got + trace[got..].iter().position(sends)?;
    let turns = trace[..=got].iter().filter(|stamp| begins(stamp)).count() as u64;
    let carried =
        |stamp: &&Stamp| stamp.point == Point::Receive && stamp.detail & bit(Kind::PutData) != 0;
    let ahead = trace[..=got].iter().filter(carried);
    let ahead = ahead.map(|stamp| u64::from(stamp.count)).sum();
    Some([
        clock[got] - clock[origin],
        clock[read] - clock[origin],
        clock[data] - clock[origin],
        turns,
        ahead,
        (trace.len() as u64).min(1 << 14),
    ])
}

fn spread(values: &mut [u64]) -> [u64; 5] {
    values.sort_unstable();
    let at = |part: usize| values[(values.len() - 1) * part / 100];
    [at(0), at(10), at(50), at(90), at(100)]
}

#[test]
fn outside_probe_places_a_get_behind_a_held_window() {
    if std::env::var_os("OUTSIDE_PLAN").is_none() {
        return;
    }
    let objects = objects();
    let window = setting("OUTSIDE_WIRE_WINDOW", 4);
    let delay = setting("OUTSIDE_WIRE_DELAY", 8) as u64;
    let rounds = setting("OUTSIDE_PLAN_ROUNDS", 3);
    let timed = setting("OUTSIDE_PLAN_TIMED", 0) == 1;
    with_scene(1, |scene| {
        for (class, object) in objects.iter().enumerate() {
            scene.one(key(class as u8 + 1), 1, object, CLASSES[class].1 as u32);
        }
        let mut version = 10;
        for hit in [Some(0_usize), Some(3), None] {
            for filled in [None, Some(0_usize), Some(3)] {
                if hit.is_none() && filled.is_none() {
                    continue;
                }
                let (mut rows, mut ticks) = (Vec::new(), Vec::new());
                for _ in 0..rounds {
                    version += 1;
                    let put = filled.map(|class| {
                        let metadata = CLASSES[class].1 as u32;
                        (key(50), version, objects[class].as_slice(), metadata)
                    });
                    let get = hit.map(|class| (key(class as u8 + 1), objects[class].len()));
                    let round = Round {
                        put,
                        get,
                        delay,
                        timed,
                    };
                    let (seen, trace) = scene.beside(&round);
                    rows.push(seen);
                    if timed && let Some(row) = waits(&trace) {
                        ticks.push(row);
                    }
                }
                let last = rows[rows.len() - 1];
                if !timed {
                    assert!(rows[1..].iter().all(|row| *row == last), "{rows:?}");
                }
                println!(
                    "plan-beside window {window} delay {delay} hit {hit:?} put {filled:?} rounds {rounds} first {:?} \
                     whole {:?} complete {:?} published {:?} first_round {:?}",
                    last.first, last.whole, last.complete, last.published, rows[0]
                );
                if ticks.is_empty() {
                    continue;
                }
                let per = 1e9 / stamps::frequency() as f64;
                for (at, name) in ["got", "read", "data", "turns", "ahead", "stamps"]
                    .iter()
                    .enumerate()
                {
                    let mut column: Vec<u64> = ticks.iter().map(|row| row[at]).collect();
                    let [least, tenth, median, ninetieth, most] = spread(&mut column);
                    let scale = if at < 3 { per } else { 1.0 };
                    println!(
                        "plan-beside-clock window {window} hit {hit:?} put {filled:?} {name} n {} least {:.0} p10 {:.0} \
                         median {:.0} p90 {:.0} most {:.0}",
                        column.len(),
                        least as f64 * scale,
                        tenth as f64 * scale,
                        median as f64 * scale,
                        ninetieth as f64 * scale,
                        most as f64 * scale
                    );
                }
            }
        }
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Loss {
    None,
    Data(u32),
    Run(u32, u32),
    Ack(u32),
    Ready,
    Result,
}

fn lossy(delay: u64, loss: Loss) -> Chain {
    let mut rules = vec![Rule::new(Selector::Any, Effect::Delay(delay))];
    let once = |selector, skip| Rule::new(selector, Effect::Drop).window(skip, 1);
    match loss {
        Loss::None => {}
        Loss::Data(index) => {
            let fragment = Selector::Fragments {
                first: index,
                last: index,
            };
            let data = Selector::All(vec![Selector::Kind(Kind::PutData), fragment]);
            rules.push(once(data, 0));
        }
        Loss::Run(first, last) => {
            let fragments = Selector::Fragments { first, last };
            let data = Selector::All(vec![Selector::Kind(Kind::PutData), fragments]);
            rules.push(Rule::new(data, Effect::Drop).window(0, last - first + 1));
        }
        Loss::Ack(skip) => rules.push(once(Selector::Kind(Kind::PutAck), skip)),
        Loss::Ready => rules.push(once(Selector::Kind(Kind::PutReady), 0)),
        Loss::Result => rules.push(once(Selector::Kind(Kind::PutResult), 0)),
    }
    let taps = [rules.len()];
    Chain::new(rules, &taps, &TAPPED).unwrap()
}

const COUNTED: [Kind; 7] = [
    Kind::PutBegin,
    Kind::PutPrepare,
    Kind::PutData,
    Kind::PutAuthority,
    Kind::PutReady,
    Kind::PutAck,
    Kind::PutResult,
];

#[test]
fn outside_probe_drops_one_datagram_of_a_put() {
    if std::env::var_os("OUTSIDE_PLAN").is_none() {
        return;
    }
    let objects = objects();
    let window = setting("OUTSIDE_WIRE_WINDOW", 4) as u32;
    let delay = setting("OUTSIDE_WIRE_DELAY", 8) as u64;
    let class = setting("OUTSIDE_WIRE_CLASS", 3);
    let object = &objects[class];
    let metadata = CLASSES[class].1 as u32;
    let count = object.len().div_ceil(super::FRAGMENT) as u32;
    let first = window.min(count);
    with_scene(1, |scene| {
        let mut version = 0;
        let mut run = |scene: &mut Scene<'_, '_>, loss: Loss| {
            let mut rows = Vec::new();
            for _ in 0..2 {
                version += 1;
                scene.rules(lossy(delay, loss));
                let compared = super::super::put::RESEND_COMPARISONS.with(std::cell::Cell::get);
                let turns = scene.one(key(60), version, object, metadata);
                let compared =
                    super::super::put::RESEND_COMPARISONS.with(std::cell::Cell::get) - compared;
                let net = scene.net.borrow();
                let captures = net.rules().captures();
                let sent = COUNTED.map(|kind| {
                    let of = captures.iter().filter(|capture| capture.kind == Some(kind));
                    of.count()
                });
                let dropped = captures
                    .iter()
                    .filter(|capture| capture.decision.drop.is_some());
                rows.push((turns, sent, dropped.count(), compared));
            }
            assert_eq!(rows[0], rows[1], "{loss:?}");
            let (turns, sent, dropped, compared) = rows[1];
            println!(
                "plan-loss window {window} delay {delay} class {class} fragments {count} loss {loss:?} published {} \
                 taken {} held {} begin {} prepare {} data {} authority {} ready {} ack {} result {} dropped {dropped} \
                 compared {compared}",
                turns[0],
                turns[1],
                turns[2],
                sent[0],
                sent[1],
                sent[2],
                sent[3],
                sent[4],
                sent[5],
                sent[6]
            );
            sent[5] as u32
        };
        let acks = run(scene, Loss::None);
        let mut losses = vec![Loss::Data(0), Loss::Data(first / 2), Loss::Data(first - 1)];
        losses.push(Loss::Data(count - 1));
        losses.extend([
            Loss::Ready,
            Loss::Ack(0),
            Loss::Ack(acks.saturating_sub(1)),
            Loss::Result,
        ]);
        if first >= 8 {
            losses.push(Loss::Run(2, 5));
            losses.push(Loss::Run(first - 4, first - 1));
        }
        losses.push(Loss::Run(0, first - 1));
        if count >= 4 {
            losses.push(Loss::Run(count - 4, count - 1));
        }
        losses.dedup();
        for loss in losses {
            run(scene, loss);
        }
    });
}

fn shaped(puts: u32, peer_puts: u32, window: u32) -> super::OwnerConfig {
    let put = super::super::put::PutConfig {
        puts,
        peer_puts,
        window,
        ..super::OWNER.put
    };
    super::OwnerConfig {
        caps: super::super::session::Caps { slots: 4, window },
        request_slots: 8,
        peer_requests: 4,
        put,
        ..super::OWNER
    }
}

#[test]
fn outside_probe_prints_the_endpoint_s_charges() {
    if std::env::var_os("OUTSIDE_PLAN").is_none() {
        return;
    }
    let (storage, buffers) = super::stack(4);
    let (volume, _control) =
        crate::storage::volume_fixture::attach_with(&storage, &buffers, 16_384);
    for (puts, peer_puts) in [(2, 1), (4, 2)] {
        for window in [4, 8, 16, 32] {
            let config = shaped(puts, peer_puts, window);
            let charges = super::WireOwner::charges(&config, &volume, 2).unwrap();
            println!(
                "plan-charges puts {puts} peer_puts {peer_puts} window {window} total {:?} {charges:?} lane_packets {} \
                 lane_bytes {}",
                charges.total(),
                puts * window,
                u64::from(puts * window) * 16_384
            );
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Miss {
    None,
    Data(u32, u32),
    Ack(u32),
    Start,
    Complete,
}

fn missing(delay: u64, miss: Miss) -> Chain {
    let mut rules = vec![Rule::new(Selector::Any, Effect::Delay(delay))];
    let once = |selector, skip| Rule::new(selector, Effect::Drop).window(skip, 1);
    match miss {
        Miss::None => {}
        Miss::Data(first, last) => {
            let fragments = Selector::Fragments { first, last };
            let data = Selector::All(vec![Selector::Kind(Kind::Data), fragments]);
            rules.push(Rule::new(data, Effect::Drop).window(0, last - first + 1));
        }
        Miss::Ack(skip) => rules.push(once(Selector::Kind(Kind::Ack), skip)),
        Miss::Start => rules.push(once(Selector::Kind(Kind::Start), 0)),
        Miss::Complete => rules.push(once(Selector::Kind(Kind::Complete), 0)),
    }
    let taps = [rules.len()];
    Chain::new(rules, &taps, &TAPPED).unwrap()
}

const FETCHED: [Kind; 5] = [
    Kind::Get,
    Kind::Start,
    Kind::Data,
    Kind::Ack,
    Kind::Complete,
];

#[test]
fn outside_probe_drops_one_datagram_of_a_get() {
    if std::env::var_os("OUTSIDE_PLAN").is_none() {
        return;
    }
    let objects = objects();
    let window = setting("OUTSIDE_WIRE_WINDOW", 4) as u32;
    let delay = setting("OUTSIDE_WIRE_DELAY", 8) as u64;
    let class = setting("OUTSIDE_WIRE_CLASS", 3);
    let buffer = setting("OUTSIDE_WIRE_BUFFER", 16_384);
    let object = &objects[class];
    let count = object.len().div_ceil(super::FRAGMENT) as u32;
    let first = window.min(count);
    with_scene(1, |scene| {
        let resident = key(class as u8 + 1);
        scene.one(resident, 1, object, CLASSES[class].1 as u32);
        let run = |scene: &mut Scene<'_, '_>, miss: Miss| {
            let mut rows = Vec::new();
            for _ in 0..2 {
                scene.rules(missing(delay, miss));
                let turns = scene.get(resident, object.len());
                let net = scene.net.borrow();
                let captures = net.rules().captures();
                let sent = FETCHED.map(|kind| {
                    let of = captures.iter().filter(|capture| capture.kind == Some(kind));
                    of.count()
                });
                let dropped = captures
                    .iter()
                    .filter(|capture| capture.decision.drop.is_some());
                rows.push((turns, sent, dropped.count()));
            }
            assert_eq!(rows[0], rows[1], "{miss:?}");
            let (turns, sent, dropped) = rows[1];
            println!(
                "plan-miss window {window} buffer {buffer} delay {delay} class {class} fragments {count} miss {miss:?} \
                 complete {} whole {} get {} start {} data {} ack {} completes {} dropped {dropped}",
                turns[0], turns[1], sent[0], sent[1], sent[2], sent[3], sent[4]
            );
            sent[3] as u32
        };
        let acks = run(scene, Miss::None);
        let mut misses = vec![Miss::Data(0, 0), Miss::Data(first / 2, first / 2)];
        misses.extend([
            Miss::Data(first - 1, first - 1),
            Miss::Data(count - 1, count - 1),
        ]);
        if first >= 8 {
            misses.push(Miss::Data(2, 5));
        }
        misses.push(Miss::Data(0, first - 1));
        misses.extend([
            Miss::Start,
            Miss::Ack(0),
            Miss::Ack(acks.saturating_sub(1)),
            Miss::Complete,
        ]);
        misses.dedup();
        for miss in misses {
            run(scene, miss);
        }
    });
}
